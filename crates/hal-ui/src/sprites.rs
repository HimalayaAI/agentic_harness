//! The HAL yeti: truecolor pixel art drawn with half-blocks (▀ ▄ █), two
//! vertical pixels per cell. A port of UI/hal-cli-ui/reference/sprites.py:
//! the 20×23 px body built from a mirrored half, face variants, props, and one
//! animation per harness function. An original design: no shirt, no text on
//! the body, brand-blue scarf with a turquoise knot.

use crate::pyrand::PyRandom;
use crate::term::{BLUE, BLUE_L, CYAN, DIM, NAVY, Rgb, TURQ, Term, WHITE, hx};

/// Pixel colour for a palette letter ('.' and ' ' are transparent).
pub fn pal(c: char) -> Option<Rgb> {
    Some(match c {
        'W' => hx("#F6F9FD"),
        'w' => hx("#DCE5EF"),
        'g' => hx("#A9B7C9"),
        'F' => hx("#AEDDF2"),
        'E' => hx("#0B1D3A"),
        'h' => WHITE,
        'm' => hx("#3A5778"),
        'p' => hx("#F4B6C9"),
        'K' => hx("#050608"),
        'k' => hx("#1A1D24"),
        'T' => TURQ,
        'B' => BLUE,
        'b' => BLUE_L,
        'C' => CYAN,
        'Y' => hx("#7E5F45"),
        'y' => hx("#A9845E"),
        'P' => hx("#F3EAD3"),
        's' => hx("#33507A"),
        'S' => hx("#8E9CAE"),
        'd' => hx("#62728A"),
        'R' => hx("#B47D4B"),
        'f' => hx("#5C9DFF"),
        'D' => DIM,
        'n' => hx("#1E3B66"),
        'G' => hx("#93CB90"),
        'v' => hx("#B08AF0"),
        'O' => hx("#04080F"),
        _ => return None,
    })
}

/// Left half of the yeti (outlined, fluffy), mirrored to 20 px wide.
const HALF: [&str; 23] = [
    "......O.O.",
    ".....OWOWO",
    "...OOWWWWW",
    "..OWWWWWWW",
    ".OWWWWwWWW",
    ".OWWWOOOOO",
    "OWWwOFFFFF",
    "OWWOFFFFFF",
    "OWWOFFhEFF",
    ".OWOFFEEFF",
    "OWWOFFEEFF",
    "OWWOFpFFmF",
    ".OWWOFFFFm",
    "OWWwWOOOOO",
    ".OWWWWWWWW",
    "..OBBBBBBB",
    ".OWOWWWWWW",
    "OWWOWWwWWW",
    "OWWOWWWWWW",
    ".OOOwWWWWW",
    "...OWWWO..",
    "...OTTTO..",
    "....OOO...",
];

fn yeti() -> Vec<Vec<char>> {
    let mut g: Vec<Vec<char>> = HALF
        .iter()
        .map(|r| {
            let mut v: Vec<char> = r.chars().collect();
            let rev: Vec<char> = r.chars().rev().collect();
            v.extend(rev);
            v
        })
        .collect();
    // The face sits straight in the fur, no helmet outline.
    for row in g.iter_mut().take(14).skip(5) {
        for c in row.iter_mut().take(17).skip(3) {
            if *c == 'O' {
                *c = 'W';
            }
        }
    }
    // Round the face into an oval.
    for (y, xs) in [
        (6usize, &[5usize, 6, 13, 14][..]),
        (7, &[5, 14][..]),
        (11, &[5, 14][..]),
        (12, &[5, 6, 13, 14][..]),
    ] {
        for &x in xs {
            g[y][x] = 'W';
        }
    }
    g[11][6] = 'p';
    g[11][13] = 'p';
    // Scarf knot and tail.
    g[15][9] = 'T';
    g[15][10] = 'T';
    g[16][11] = 'T';
    g[17][11] = 'C';
    g
}

pub struct Label {
    pub px_x: i32,
    pub px_y: i32,
    pub text: String,
    pub fg: Rgb,
    pub bg: Rgb,
}

/// A pixel canvas; `dx` shifts everything stamped without `raw`.
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Option<Rgb>>,
    pub labels: Vec<Label>,
    pub dx: i32,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        Canvas {
            w,
            h,
            px: vec![None; (w * h) as usize],
            labels: vec![],
            dx: 0,
        }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        self.px[(y * self.w + x) as usize]
    }

    fn put_px(&mut self, x: i32, y: i32, c: Option<Rgb>) {
        if x >= 0 && x < self.w && y >= 0 && y < self.h {
            self.px[(y * self.w + x) as usize] = c;
        }
    }

    pub fn stamp<S: AsRef<str>>(&mut self, rows: &[S], mut ox: i32, oy: i32, raw: bool) {
        if !raw {
            ox += self.dx;
        }
        for (y, r) in rows.iter().enumerate() {
            for (x, c) in r.as_ref().chars().enumerate() {
                if c != '.' && c != ' ' {
                    self.put_px(ox + x as i32, oy + y as i32, pal(c));
                }
            }
        }
    }

    /// Set one pixel; `None` clears it.
    pub fn set(&mut self, mut x: i32, y: i32, c: Option<char>, raw: bool) {
        if !raw {
            x += self.dx;
        }
        self.put_px(x, y, c.and_then(pal));
    }

    pub fn label(&mut self, px_x: i32, px_y: i32, text: &str, fg: Rgb, bg: Rgb) {
        self.labels.push(Label {
            px_x: px_x + self.dx,
            px_y,
            text: text.into(),
            fg,
            bg,
        });
    }

    /// Draw onto the grid at cell (cx, cy): top pixel as foreground, bottom
    /// pixel as background, so each cell carries two pixels.
    pub fn blit(&self, term: &mut Term, cx: i32, cy: i32) {
        for row in (0..self.h).step_by(2) {
            for x in 0..self.w {
                let t = self.get(x, row);
                let b = if row + 1 < self.h {
                    self.get(x, row + 1)
                } else {
                    None
                };
                let (xx, yy) = (cx + x, cy + row / 2);
                match (t, b) {
                    (None, None) => {}
                    (Some(t), Some(b)) if t == b => {
                        term.put(xx, yy, "█", t, None, false);
                        term.set_ink(xx, yy, 1, crate::term::Ink::Art);
                    }
                    (Some(t), Some(b)) => {
                        term.put(xx, yy, "▀", t, Some(b), false);
                        term.set_ink(xx, yy, 1, crate::term::Ink::Art);
                    }
                    (Some(t), None) => {
                        term.put(xx, yy, "▀", t, None, false);
                        term.set_ink(xx, yy, 1, crate::term::Ink::Art);
                    }
                    (None, Some(b)) => {
                        term.put(xx, yy, "▄", b, None, false);
                        term.set_ink(xx, yy, 1, crate::term::Ink::Art);
                    }
                }
            }
        }
        for l in &self.labels {
            term.put(
                cx + l.px_x,
                cy + l.px_y / 2,
                &l.text,
                l.fg,
                Some(l.bg),
                true,
            );
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Face {
    Open,
    Blink,
    Happy,
    Up,
    Right,
    Worry,
}

// Index loops mirror the reference's g[y][x] edits one for one.
#[allow(clippy::needless_range_loop)]
fn base(c: &mut Canvas, ox: i32, oy: i32, face: Face) {
    let mut g = yeti();
    const L: [usize; 2] = [6, 7];
    const R: [usize; 2] = [12, 13];
    let clear_eyes = |g: &mut Vec<Vec<char>>| {
        for y in 7..=10 {
            for x in L.iter().chain(R.iter()) {
                g[y][*x] = 'F';
            }
        }
    };
    // Highlight top-left on both eyes.
    g[8][12] = 'h';
    g[8][13] = 'E';
    match face {
        Face::Open => {}
        Face::Blink => {
            clear_eyes(&mut g);
            for x in L.iter().chain(R.iter()) {
                g[10][*x] = 'E';
            }
        }
        Face::Happy => {
            clear_eyes(&mut g);
            for x in L.iter().chain(R.iter()) {
                g[8][*x] = 'E';
            }
            for x in [5, 8, 11, 14] {
                g[9][x] = 'E';
            }
        }
        Face::Up => {
            clear_eyes(&mut g);
            for y in 7..=9 {
                for x in L.iter().chain(R.iter()) {
                    g[y][*x] = 'E';
                }
            }
            g[7][6] = 'h';
            g[7][12] = 'h';
        }
        Face::Right => {
            clear_eyes(&mut g);
            for y in 8..=10 {
                for x in [7, 8, 13, 14] {
                    g[y][x] = 'E';
                }
            }
            g[8][7] = 'h';
            g[8][13] = 'h';
        }
        Face::Worry => {
            g[11][8] = 'F';
            g[11][11] = 'F';
            g[12][9] = 'F';
            g[12][10] = 'F';
            g[11][9] = 'm';
            g[11][10] = 'm';
            g[7][6] = 'm';
            g[7][13] = 'm';
        }
    }
    let rows: Vec<String> = g.iter().map(|r| r.iter().collect()).collect();
    c.stamp(&rows, ox, oy, true);
}

/// Raise the right arm beside the head.
fn arm_up(c: &mut Canvas, ox: i32, oy: i32) {
    for y in 16..20 {
        for x in 17..20 {
            c.set(ox + x, oy + y, None, true);
        }
    }
    c.stamp(
        &[
            "..OOO", ".OWWO", ".OWWO", "OWWO.", "OWO..", "OWO..", "OWO..",
        ],
        ox + 17,
        oy + 9,
        true,
    );
}

// ------------------------------------------------------------- props
const SCROLL: [&str; 9] = [
    "YyyyyyyyyY",
    ".PPPPPPPP.",
    ".PssssssP.",
    ".PPPPPPPP.",
    ".PsssssPP.",
    ".PPPPPPPP.",
    ".PssssssP.",
    ".PPPPPPPP.",
    "YyyyyyyyyY",
];
const BINOC: [&str; 4] = [
    ".KKKK....KKKK.",
    "KCCCCKkkKCCCCK",
    "KChCCK..KChCCK",
    ".KKKK....KKKK.",
];
const WHEEL: [&str; 11] = [
    "..YyyyY..",
    ".TTTTTTT.",
    ".TBTBTBT.",
    ".TTTTTTT.",
    ".TBTBTBT.",
    ".TTTTTTT.",
    "..YyyyY..",
    "....y....",
    "....y....",
    "....y....",
    "....y....",
];
const STONE: [&str; 10] = [
    "...SSSSSS...",
    ".SSSSSSSSSS.",
    "SSSSSSSSSSSS",
    "SSSSSSSSSSSd",
    "SSSSSSSSSSSd",
    "SSSSSSSSSSSd",
    "SSSSSSSSSSdd",
    "SSSSSSSSSSdd",
    ".dSSSSSSSdd.",
    "..dddddddd..",
];
const CUP: [&str; 7] = [
    "WWWWWWWW.",
    "WRRRRRRW.",
    "WTTTTTTWWW",
    "WWWWWWWW.W",
    "WWWWWWWWWW",
    ".WWWWWW...",
    "..wwww....",
];
const PACK: [&str; 9] = [
    "..nnnnnn..",
    ".nbbbbbbn.",
    "nbbbbbbbbn",
    "nbBBBBBBbn",
    "nbBTTTTBbn",
    "nbBBBBBBbn",
    "nbbbbbbbbn",
    "nbbbbbbbbn",
    ".nnnnnnnn.",
];
const SIGN: [&str; 9] = [
    "yyyyyyyyyyyy",
    "yPPPPPPPPPPy",
    "yPPPPPPPPPPy",
    "yPPPPPPPPPPy",
    "yyyyyyyyyyyy",
    ".....yy.....",
    ".....yy.....",
    ".....yy.....",
    ".....yy.....",
];
const FLAG: [&str; 9] = [
    "yTTTT", "yTTT.", "yTT..", "y....", "y....", "y....", "y....", "y....", "y....",
];
const FLAGB: [&str; 9] = [
    "yTTTT", "y.TTT", "yTT..", "y....", "y....", "y....", "y....", "y....", "y....",
];

/// One pose per harness function. Names follow the reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pose {
    Idle,
    Think,
    Read,
    Scout,
    Web,
    Carve,
    Chiya,
    Flags,
    Pack,
    Ask,
    Whiteout,
    Summit,
    Commons,
    Keys,
    Rope,
    Lantern,
    Caravan,
    Hearth,
    Denied,
}

pub struct PoseInfo {
    pub key: &'static str,
    pub verb: &'static str,
    pub fn_: &'static str,
    pub blurb: &'static str,
    /// Frames in the loop.
    pub n: u32,
}

impl Pose {
    /// The sheet order: ORDER then ORDER2.
    pub const ALL: [Pose; 19] = [
        Pose::Idle,
        Pose::Think,
        Pose::Read,
        Pose::Scout,
        Pose::Web,
        Pose::Carve,
        Pose::Chiya,
        Pose::Flags,
        Pose::Pack,
        Pose::Ask,
        Pose::Whiteout,
        Pose::Summit,
        Pose::Commons,
        Pose::Keys,
        Pose::Rope,
        Pose::Lantern,
        Pose::Caravan,
        Pose::Hearth,
        Pose::Denied,
    ];

    pub fn info(self) -> PoseInfo {
        let (key, verb, fn_, blurb, n) = match self {
            Pose::Idle => (
                "idle",
                "Ready",
                "idle",
                "breathes and blinks as you type",
                3,
            ),
            Pose::Think => (
                "think",
                "Thinking",
                "think",
                "eyes up, thought cloud fills",
                3,
            ),
            Pose::Read => (
                "read",
                "Reading scrolls",
                "read",
                "scans the scroll line by line",
                3,
            ),
            Pose::Scout => (
                "scout",
                "Scouting",
                "grep · glob",
                "binoculars sweep; sparks = hits",
                3,
            ),
            Pose::Web => (
                "web",
                "Spinning the prayer wheel",
                "web.search · fetch",
                "wheel turns as pages arrive",
                2,
            ),
            Pose::Carve => (
                "carve",
                "Carving",
                "write · edit",
                "chisels lines into a mani stone",
                3,
            ),
            Pose::Chiya => (
                "chiya",
                "Brewing chiya",
                "bash · run",
                "steam curls while it runs",
                2,
            ),
            Pose::Flags => (
                "flags",
                "Hanging prayer flags",
                "plan · todo",
                "a flag lights up per done task",
                2,
            ),
            Pose::Pack => (
                "pack",
                "Packing the rucksack",
                "compact",
                "folds old context into the pack",
                2,
            ),
            Pose::Ask => (
                "ask",
                "Asking first",
                "permission",
                "holds up a sign, waits for yes",
                3,
            ),
            Pose::Whiteout => (
                "whiteout",
                "Whiteout",
                "error · retry",
                "snowed in; regroups and retries",
                3,
            ),
            Pose::Summit => (
                "summit",
                "Summit reached",
                "done",
                "plants the flag on the peak",
                2,
            ),
            Pose::Commons => (
                "commons",
                "Checking the village notebook",
                "commons",
                "looks up what teammates found",
                3,
            ),
            Pose::Keys => (
                "keys",
                "Handing out keys",
                "iam",
                "issues and revokes member keys",
                2,
            ),
            Pose::Rope => (
                "rope",
                "Roping in Claude Code",
                "claude bridge",
                "passes the task along the rope",
                3,
            ),
            Pose::Lantern => (
                "lantern",
                "Consulting the advisor",
                "advisor",
                "lifts a lantern to a wiser model",
                2,
            ),
            Pose::Caravan => (
                "caravan",
                "Leading the yak caravan",
                "batch · schedule",
                "many requests, half the price",
                2,
            ),
            Pose::Hearth => (
                "hearth",
                "Running on the home hearth",
                "local model",
                "your own GPU, no tokens billed",
                2,
            ),
            Pose::Denied => (
                "denied",
                "Needs admin approval",
                "role limit",
                "this role cannot do that yet",
                1,
            ),
        };
        PoseInfo {
            key,
            verb,
            fn_,
            blurb,
            n,
        }
    }

    pub fn from_key(k: &str) -> Option<Pose> {
        Pose::ALL.into_iter().find(|p| p.info().key == k)
    }
}

/// The pose at animation frame `frame` (34 × 24 px, 34 × 12 cells).
pub fn pose_canvas(pose: Pose, frame: u32) -> Canvas {
    let mut c = Canvas::new(34, 24);
    let bob = (frame % 2) as i32;
    let (ox, oy) = (0, 1 - bob);
    c.dx = 2;
    let f = frame as i32;
    let fu = frame;
    let s = |v: &str| v.to_string();
    match pose {
        Pose::Idle => base(
            &mut c,
            ox,
            oy,
            if fu % 3 == 2 { Face::Blink } else { Face::Open },
        ),
        Pose::Think => {
            base(&mut c, ox, oy, Face::Up);
            let dots = (fu % 3 + 1) as usize;
            c.stamp(
                &[
                    "..WWWWWWW..",
                    ".WWWWWWWWW.",
                    "WWWWWWWWWWW",
                    ".WWWWWWWWW.",
                    "..WWWWWWW..",
                ],
                20,
                0,
                false,
            );
            c.set(20, 7, Some('W'), false);
            c.set(19, 9, Some('w'), false);
            let text = format!("{:<3}", "•".repeat(dots));
            c.label(22, 2, &text, NAVY, pal('W').unwrap());
        }
        Pose::Read => {
            base(
                &mut c,
                ox,
                oy,
                if fu % 2 == 1 { Face::Right } else { Face::Open },
            );
            c.stamp(&SCROLL, 20, 9 - bob, false);
            let line = 2 + 2 * (f % 3);
            for x in 2..8 {
                c.set(20 + x, 9 - bob + line, Some('T'), false);
            }
        }
        Pose::Scout => {
            base(&mut c, ox, oy, Face::Open);
            c.stamp(&BINOC, 3 + (f % 2), oy + 7, true);
            arm_up(&mut c, ox, oy);
            let sx = 24 + 3 * (f % 3);
            c.stamp(&["..T..", ".TTT.", "TThTT", ".TTT.", "..T.."], sx, 4, false);
        }
        Pose::Web => {
            base(&mut c, ox, oy, Face::Open);
            let mut w: Vec<String> = WHEEL.iter().map(|r| s(r)).collect();
            if f % 2 == 1 {
                w[2] = s(".TTBTBTT.");
                w[4] = s(".TTBTBTT.");
            }
            c.stamp(&w, 21, 3, false);
            let x = 21 + if f % 2 == 1 { 8 } else { 0 };
            c.set(x, 5, Some('C'), false);
            c.set(x, 6, Some('C'), false);
            c.stamp(&["yy"], 19, 14, false);
        }
        Pose::Carve => {
            base(&mut c, ox, oy, Face::Right);
            c.stamp(&STONE, 20, 11, false);
            for (yy, n) in [(3, 8), (5, 7), (7, 5 + (f % 3))] {
                for x in 2..2 + n {
                    c.set(20 + x, 11 + yy, Some('T'), false);
                }
            }
            let cx = 18 + (f % 2);
            c.stamp(&["yyyS"], cx, 15, false);
            if f % 2 == 1 {
                c.set(23, 12, Some('h'), false);
                c.set(24, 11, Some('C'), false);
            }
        }
        Pose::Chiya => {
            base(&mut c, ox, oy, Face::Happy);
            c.stamp(&CUP, 21, 13, false);
            let off = f % 2;
            let steam = [
                (23, 11),
                (24, 10),
                (23, 9),
                (24, 8),
                (26, 11),
                (27, 10),
                (26, 9),
                (27, 8),
            ];
            for (i, (x, y)) in steam.into_iter().enumerate() {
                c.set(x + if i < 4 { off } else { -off }, y, Some('w'), false);
            }
            c.stamp(
                &[if off == 1 { "f.f.f.f" } else { ".f.f.f." }],
                21,
                21,
                false,
            );
        }
        Pose::Flags => {
            base(&mut c, ox, oy, Face::Open);
            arm_up(&mut c, ox, oy);
            let done = 3 + (f % 2);
            for i in 0..5 {
                let x = 19 + i * 3;
                let y = 6 + i / 2;
                c.set(x, y - 1, Some('g'), false);
                c.set(x + 1, y - 1, Some('g'), false);
                c.set(x + 2, y - 1, Some('g'), false);
                let col = if i < done {
                    ['T', 'b', 'W', 'C', 'T'][i as usize]
                } else {
                    'D'
                };
                let two: String = [col, col].iter().collect();
                c.stamp(&[two, col.to_string()], x, y, false);
            }
        }
        Pose::Pack => {
            base(&mut c, ox, oy, Face::Open);
            c.stamp(&PACK, 21, 10, false);
            let it = if f % 2 == 0 {
                [(23, 4), (28, 6)]
            } else {
                [(24, 7), (27, 3)]
            };
            c.stamp(&["TT", "TT"], it[0].0, it[0].1, false);
            c.stamp(&["CC", "CC"], it[1].0, it[1].1, false);
        }
        Pose::Ask => {
            base(
                &mut c,
                ox,
                oy,
                if fu % 3 == 2 { Face::Blink } else { Face::Open },
            );
            c.stamp(&SIGN, 19, 2, false);
            c.label(20, 4, "May I?", NAVY, pal('P').unwrap());
            c.set(18, 14, Some('y'), false);
            c.set(19, 14, Some('y'), false);
        }
        Pose::Whiteout => {
            base(&mut c, ox, oy, Face::Worry);
            let mut rnd = PyRandom::new(frame as u64);
            for _ in 0..26 {
                let x = rnd.randrange(32) as i32;
                let y = rnd.randrange(24) as i32;
                let ch = rnd.choice(&['W', 'W', 'w']);
                c.set(x, y, Some(ch), false);
            }
        }
        Pose::Summit => {
            base(&mut c, ox, oy, Face::Happy);
            arm_up(&mut c, ox, oy);
            c.stamp(if f % 2 == 0 { &FLAG } else { &FLAGB }, 19, 0, false);
            c.stamp(
                &[
                    "....SSS.....",
                    "...SSSSS....",
                    "..SSSSSSdd..",
                    ".SSSSSSSSdd.",
                    "SSSSSSSSSSdd",
                ],
                20,
                19,
                false,
            );
            c.stamp(&["WW", "W"], 24, 19, false);
        }
        Pose::Commons => {
            base(&mut c, ox, oy, Face::Right);
            c.stamp(
                &[
                    ".nnnn..nnnn.",
                    "nPPPPnnPPPPn",
                    "nPssPnnPssPn",
                    "nPPPPnnPPPPn",
                    "nPssPnnPsPPn",
                    "nPPPPnnPPPPn",
                    ".nnnnnnnnnn.",
                ],
                19,
                12,
                false,
            );
            let ly = 13 + 2 * (f % 3);
            for x in [21, 22, 26, 27] {
                c.set(x, ly, Some('T'), false);
            }
            for (i, (x, y)) in [(24, 9), (25, 6), (23, 3)].into_iter().enumerate() {
                if i as i32 <= f % 3 {
                    c.set(x, y, Some('C'), false);
                }
            }
        }
        Pose::Keys => {
            base(&mut c, ox, oy, Face::Open);
            c.stamp(&["..yyy..", ".y...y.", ".y...y.", "..yyy.."], 19, 11, false);
            c.stamp(
                &[
                    ".TTT.", "T...T", ".TTT.", "..T..", "..TT.", "..T..", "..TT.",
                ],
                21 + (f % 2),
                14,
                false,
            );
            c.stamp(
                &[".bbb.", "b...b", ".bbb.", "..b..", "..bb.", "..b.."],
                26 - (f % 2),
                14,
                false,
            );
            if f % 2 == 1 {
                c.set(24, 9, Some('h'), false);
                c.set(25, 8, Some('C'), false);
            }
        }
        Pose::Rope => {
            base(&mut c, ox, oy, Face::Right);
            let mid = format!("dETT{}EEEEEd", if f % 2 == 1 { "TT" } else { "EE" });
            c.stamp(
                &[
                    s("dddddddddddd"),
                    s("dEEEEEEEEEEd"),
                    s("dETTEEEEEEEd"),
                    s("dEEEEEEEEEEd"),
                    s("dETTTTTEEEEd"),
                    s("dEEEEEEEEEEd"),
                    mid,
                    s("dEEEEEEEEEEd"),
                    s("dddddddddddd"),
                    s("....dddd...."),
                ],
                20,
                4,
                false,
            );
            for (x, y) in [(18, 15), (19, 16), (20, 16), (21, 15), (22, 14)] {
                c.set(x, y, Some('y'), false);
            }
            let (px, py) = [(19, 16), (21, 15), (22, 14)][(f % 3) as usize];
            c.set(px, py, Some('C'), false);
        }
        Pose::Lantern => {
            base(&mut c, ox, oy, Face::Up);
            arm_up(&mut c, ox, oy);
            let g = if f % 2 == 1 { 'C' } else { 'T' };
            let gs: String = std::iter::repeat_n(g, 4).collect();
            c.stamp(
                &[
                    s("...yy..."),
                    s("..yYYy.."),
                    format!(".y{gs}y."),
                    format!(".y{g}hh{g}y."),
                    format!(".y{gs}y."),
                    s("..yyyy.."),
                ],
                19,
                2,
                false,
            );
            let pts = if f % 2 == 1 {
                [(18, 4), (27, 3), (26, 9)]
            } else {
                [(18, 7), (27, 6), (21, 0)]
            };
            for (x, y) in pts {
                c.set(x, y, Some('C'), false);
            }
        }
        Pose::Caravan => {
            base(&mut c, ox, oy, Face::Happy);
            for (i, x) in [20, 25].into_iter().enumerate() {
                let pk = ['T', 'b', 'C'][i];
                let legs = if (f + i as i32) % 2 == 1 {
                    ".Y.Y."
                } else {
                    "Y...Y"
                };
                let pks: String = std::iter::repeat_n(pk, 3).collect();
                c.stamp(
                    &[
                        s("w...w"),
                        s(".YYY."),
                        format!("Y{pks}Y"),
                        s("YYYYY"),
                        s(legs),
                    ],
                    x,
                    16,
                    false,
                );
            }
            c.stamp(&["ggggggggggggg"], 19, 21, false);
        }
        Pose::Hearth => {
            base(&mut c, ox, oy, Face::Open);
            let led = |on: bool| if on { 'T' } else { 'd' };
            let (a, b) = (led(f % 2 == 0), led(f % 2 == 1));
            c.stamp(
                &[
                    s("dddddddddddd"),
                    s("dSSSSSSSSSSd"),
                    format!("dS{a}S{b}SSSSSSd"),
                    s("dSSSSSSSSSSd"),
                    format!("dS{b}S{a}SnnnnSd"),
                    s("dSSSSSSSSSSd"),
                    format!("dS{}SbSSnnnnSd", led(true)),
                    s("dSSSSSSSSSSd"),
                    s("dddddddddddd"),
                ],
                20,
                12,
                false,
            );
            let fl: [&str; 3] = if f % 2 == 1 {
                ["..f..", ".fbf.", "fbCbf"]
            } else {
                [".f...", ".fbf.", "fbCbf"]
            };
            c.stamp(&fl, 23, 9, false);
        }
        Pose::Denied => {
            base(&mut c, ox, oy, Face::Worry);
            c.stamp(&SIGN, 19, 2, false);
            c.label(20, 4, "Ask admin", NAVY, pal('P').unwrap());
            c.set(18, 14, Some('y'), false);
            c.set(19, 14, Some('y'), false);
        }
    }
    c
}

/// Draw `pose` at animation `frame` with its top-left cell at (x, y).
pub fn draw(term: &mut Term, x: i32, y: i32, pose: Pose, frame: u32) {
    pose_canvas(pose, frame).blit(term, x, y);
}

const MINI: [&str; 8] = [
    "..O..O..", ".OWOOWO.", "OWFFFFWO", "OFEFFEFO", "OFpmmpFO", ".OBBBBO.", "OWWTTWWO", ".OO..OO.",
];

/// The 8 × 8 px mini sherpa (8 × 4 cells), one per subagent.
pub fn mini(term: &mut Term, x: i32, y: i32) {
    let mut c = Canvas::new(8, 8);
    c.stamp(&MINI, 0, 0, false);
    c.blit(term, x, y);
}

pub fn mini_canvas() -> Canvas {
    let mut c = Canvas::new(8, 8);
    c.stamp(&MINI, 0, 0, false);
    c
}
