//! The HAL mark extruded into 3D and rasterised to characters with a z-buffer
//! and lighting (reference/logo3d.py). The mask comes from assets/hal_logo.png,
//! precomputed into `assets/logo_mask.txt`, so no image decoding at runtime.

use crate::term::{BG, BLUE, CYAN, Rgb, TURQ, WHITE, mix};
use std::sync::OnceLock;

const RAMP: &[char] = &[' ', '.', ',', ':', ';', '=', '+', '*', '#', '%', '@'];
const MASK: &str = include_str!("../assets/logo_mask.txt");

pub struct Logo3D {
    /// Points (x, y, z), normals, and kind: 0 front, 1 back, 2 side wall.
    p: Vec<[f64; 3]>,
    n: Vec<[f64; 3]>,
    kind: Vec<u8>,
    asp: f64,
    origin: (f64, f64),
}

/// One lit cell of the rendered mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogoCell {
    pub x: i32,
    pub y: i32,
    pub ch: char,
    pub col: Rgb,
}

fn load_mask() -> Vec<Vec<bool>> {
    MASK.lines()
        .filter(|l| !l.is_empty())
        .map(|l| l.bytes().map(|b| b == b'1').collect())
        .collect()
}

/// Two passes of a 3×3 box blur with edge padding (numpy `_blur`).
fn blur(a: &[Vec<f64>], n: usize) -> Vec<Vec<f64>> {
    let h = a.len() as i32;
    let w = a[0].len() as i32;
    let mut cur = a.to_vec();
    for _ in 0..n {
        let get = |g: &Vec<Vec<f64>>, y: i32, x: i32| {
            g[y.clamp(0, h - 1) as usize][x.clamp(0, w - 1) as usize]
        };
        let mut next = vec![vec![0.0; w as usize]; h as usize];
        for y in 0..h {
            for x in 0..w {
                // Same summation order as the numpy generator: dy outer, dx inner.
                let mut s = 0.0;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        s += get(&cur, y + dy, x + dx);
                    }
                }
                next[y as usize][x as usize] = s / 9.0;
            }
        }
        cur = next;
    }
    cur
}

impl Logo3D {
    pub fn new(zsteps: usize) -> Self {
        let mask = load_mask();
        let mh = mask.len();
        let mw = mask[0].len();
        let asp = mw as f64 / mh as f64;
        let k = mh as f64 / 2.0;
        let mut pts: Vec<(f64, f64)> = vec![];
        for (y, row) in mask.iter().enumerate() {
            for (x, &v) in row.iter().enumerate() {
                if v {
                    pts.push((
                        (x as f64 + 0.5 - mw as f64 / 2.0) / k,
                        -(y as f64 + 0.5 - mh as f64 / 2.0) / k,
                    ));
                }
            }
        }
        let mut p = vec![];
        let mut n = vec![];
        let mut kind = vec![];
        for (z, nz, kd) in [(1.0, 1.0, 0u8), (-1.0, -1.0, 1u8)] {
            for &(x, y) in &pts {
                p.push([x, y, z]);
                n.push([0.0, 0.0, nz]);
                kind.push(kd);
            }
        }
        // Side walls with smoothed outward normals.
        let b = blur(
            &mask
                .iter()
                .map(|r| r.iter().map(|&v| if v { 1.0 } else { 0.0 }).collect())
                .collect::<Vec<_>>(),
            2,
        );
        let at = |y: i32, x: i32| -> bool {
            y >= 0
                && x >= 0
                && (y as usize) < mh
                && (x as usize) < mw
                && mask[y as usize][x as usize]
        };
        let bp = |y: i32, x: i32| -> f64 {
            // np.pad(B, 1, mode='edge') indexed at (y, x) in padded coordinates
            let yy = (y - 1).clamp(0, mh as i32 - 1) as usize;
            let xx = (x - 1).clamp(0, mw as i32 - 1) as usize;
            b[yy][xx]
        };
        let mut edges: Vec<(i32, i32)> = vec![];
        for y in 0..mh as i32 {
            for x in 0..mw as i32 {
                if at(y, x) && !(at(y - 1, x) && at(y + 1, x) && at(y, x - 1) && at(y, x + 1)) {
                    edges.push((y, x));
                }
            }
        }
        let normals: Vec<(f64, f64)> = edges
            .iter()
            .map(|&(ey, ex)| {
                let gx = bp(ey + 1, ex + 2) - bp(ey + 1, ex);
                let gy = bp(ey + 2, ex + 1) - bp(ey, ex + 1);
                let (nx, ny) = (-gx, gy);
                let ln = nx.hypot(ny) + 1e-9;
                (nx / ln, ny / ln)
            })
            .collect();
        for i in 0..zsteps {
            let z = -1.0 + 2.0 * i as f64 / (zsteps - 1) as f64;
            for (&(ey, ex), &(nx, ny)) in edges.iter().zip(&normals) {
                p.push([
                    (ex as f64 + 0.5 - mw as f64 / 2.0) / k,
                    -(ey as f64 + 0.5 - mh as f64 / 2.0) / k,
                    z,
                ]);
                n.push([nx, ny, 0.0]);
                kind.push(2);
            }
        }
        Logo3D {
            p,
            n,
            kind,
            asp,
            origin: (-0.0, 0.43),
        }
    }

    pub fn shared() -> &'static Logo3D {
        static L: OnceLock<Logo3D> = OnceLock::new();
        L.get_or_init(|| Logo3D::new(11))
    }

    /// Rasterise to a `cols × rows` grid. `reveal` grows the mark outward from
    /// the inner diamond (L1 distance) with a bright wavefront `band` wide.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &self,
        cols: i32,
        rows: i32,
        ay: f64,
        ax: f64,
        depth: f64,
        reveal: Option<f64>,
        width: Option<f64>,
        cy: Option<f64>,
    ) -> Vec<LogoCell> {
        let band = 0.18;
        let cell_aspect = 0.46;
        let (lx, ly, lz) = (-0.38f64, 0.42f64, 0.82f64);
        let ll = (lx * lx + ly * ly + lz * lz).sqrt();
        let light = [lx / ll, ly / ll, lz / ll];
        let (ca, sa, cb, sb) = (ay.cos(), ay.sin(), ax.cos(), ax.sin());
        let rot = |v: [f64; 3]| {
            let x = v[0] * ca + v[2] * sa;
            let z = -v[0] * sa + v[2] * ca;
            let y = v[1] * cb - z * sb;
            let z2 = v[1] * sb + z * cb;
            (x, y, z2)
        };
        let width = width.unwrap_or(cols as f64 * 0.9);
        let scale = width / (2.0 * self.asp);
        let cx = cols as f64 / 2.0;
        let cy = cy.unwrap_or(rows as f64 / 2.0);
        const D: f64 = 10.0;
        struct Hit {
            sx: i32,
            sy: i32,
            z: f64,
            i: usize,
            r: f64,
        }
        let mut hits: Vec<Hit> = vec![];
        for i in 0..self.p.len() {
            if depth < 0.015 && self.kind[i] != 0 {
                continue;
            }
            let pt = self.p[i];
            let r = (pt[0] - self.origin.0).abs() + (pt[1] - self.origin.1).abs() * 1.15;
            if reveal.is_some_and(|rv| r > rv) {
                continue;
            }
            let (x, y, z) = rot([pt[0], pt[1], pt[2] * depth]);
            let s = D / (D - z);
            let sx = (cx + x * s * scale).floor() as i32;
            let sy = (cy - y * s * scale * cell_aspect).floor() as i32;
            if sx >= 0 && sx < cols && sy >= 0 && sy < rows {
                hits.push(Hit { sx, sy, z, i, r });
            }
        }
        // Nearest point per cell: stable sort by -z, first per cell wins.
        hits.sort_by(|a, b| b.z.partial_cmp(&a.z).unwrap_or(std::cmp::Ordering::Equal));
        let mut seen = vec![false; (cols * rows) as usize];
        let mut out = vec![];
        for h in hits {
            let cell = (h.sy * cols + h.sx) as usize;
            if seen[cell] {
                continue;
            }
            seen[cell] = true;
            let (nx, ny, nz) = rot(self.n[h.i]);
            let lum = (nx * light[0] + ny * light[1] + nz * light[2]).clamp(0.0, 1.0);
            let l = (0.18 + 0.82 * lum).clamp(0.0, 1.0);
            let x0 = self.p[h.i][0];
            let y0 = self.p[h.i][1];
            let t = (0.5 + 0.42 * x0 / self.asp - 0.22 * y0).clamp(0.0, 1.0);
            let mut base = mix(TURQ, BLUE, t);
            if self.kind[h.i] == 2 {
                base = mix(base, BLUE, 0.35);
            }
            let mut col = mix(BG, base, 0.30 + 0.70 * l);
            if l > 0.86 {
                col = mix(col, WHITE, (l - 0.86) * 2.2);
            }
            let mut ch = RAMP[(RAMP.len() - 1).min(1 + (l * (RAMP.len() - 2) as f64) as usize)];
            if let Some(rv) = reveal
                && rv - h.r < band
            {
                let f = 1.0 - (rv - h.r) / band;
                col = mix(col, mix(CYAN, WHITE, 0.6), f);
                if f > 0.5 {
                    ch = '@';
                }
            }
            out.push(LogoCell {
                x: h.sx,
                y: h.sy,
                ch,
                col,
            });
        }
        out
    }
}
