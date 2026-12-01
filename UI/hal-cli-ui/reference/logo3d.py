"""Extrude the HAL mark into 3D and rasterise it to ASCII with a z-buffer + lighting."""
import numpy as np
from PIL import Image
from engine import TURQ, BLUE, CYAN, WHITE, BG, mix

RAMP = " .,:;=+*#%@"


def load_mask(path, MW=230):
    a = np.array(Image.open(path).convert('RGBA'))
    filled = (a[..., 3] > 128) & (a[..., :3].mean(-1) < 128)
    ys, xs = np.nonzero(filled)
    filled = filled[ys.min():ys.max() + 1, xs.min():xs.max() + 1]
    h, w = filled.shape
    MH = round(MW * h / w)
    im = Image.fromarray((filled * 255).astype(np.uint8)).resize((MW, MH), Image.BOX)
    return np.array(im) > 110


def _blur(a, n=2):
    for _ in range(n):
        p = np.pad(a, 1, mode='edge')
        a = sum(p[1 + dy:1 + dy + a.shape[0], 1 + dx:1 + dx + a.shape[1]]
                for dy in (-1, 0, 1) for dx in (-1, 0, 1)) / 9
    return a


class Logo3D:
    def __init__(self, mask, zsteps=11):
        MH, MW = mask.shape
        self.asp = MW / MH
        k = MH / 2
        ys, xs = np.nonzero(mask)
        X = (xs + .5 - MW / 2) / k
        Y = -(ys + .5 - MH / 2) / k
        n = len(X)
        P = [np.stack([X, Y, np.ones(n)], 1), np.stack([X, Y, -np.ones(n)], 1)]
        N = [np.tile([0, 0, 1.], (n, 1)), np.tile([0, 0, -1.], (n, 1))]
        kind = [np.zeros(n), np.ones(n)]
        # side walls with smoothed outward normals
        B = _blur(mask.astype(float), 2)
        pad = np.pad(mask, 1)
        nb_empty = ~(pad[:-2, 1:-1] & pad[2:, 1:-1] & pad[1:-1, :-2] & pad[1:-1, 2:])
        ey, ex = np.nonzero(mask & nb_empty)
        Bp = np.pad(B, 1, mode='edge')
        gx = Bp[ey + 1, ex + 2] - Bp[ey + 1, ex]
        gy = Bp[ey + 2, ex + 1] - Bp[ey, ex + 1]
        nx, ny = -gx, gy
        ln = np.hypot(nx, ny) + 1e-9
        nx, ny = nx / ln, ny / ln
        EX = (ex + .5 - MW / 2) / k; EY = -(ey + .5 - MH / 2) / k
        for z in np.linspace(-1, 1, zsteps):
            P.append(np.stack([EX, EY, np.full(len(EX), z)], 1))
            N.append(np.stack([nx, ny, np.zeros(len(EX))], 1))
            kind.append(np.full(len(EX), 2))
        self.P = np.concatenate(P); self.N = np.concatenate(N); self.kind = np.concatenate(kind)
        # origin of the "recursive diamond" reveal = centre of the inner diamond
        self.origin = (-0.0, 0.43)

    def render(self, cols, rows, ay=0., ax=0., depth=0.12, reveal=None, band=0.18,
               cx=None, cy=None, width=None, cell_aspect=0.46, light=(-0.38, 0.42, 0.82)):
        P, N, kind = self.P, self.N, self.kind
        sel = np.ones(len(P), bool)
        if depth < 0.015:
            sel &= kind == 0
        r = np.abs(P[:, 0] - self.origin[0]) + np.abs(P[:, 1] - self.origin[1]) * 1.15
        if reveal is not None:
            sel &= r <= reveal
        P, N, kind, r = P[sel], N[sel], kind[sel], r[sel]
        X0, Y0 = P[:, 0].copy(), P[:, 1].copy()
        P = P.copy(); P[:, 2] *= depth
        ca, sa, cb, sb = np.cos(ay), np.sin(ay), np.cos(ax), np.sin(ax)

        def rot(V):
            x = V[:, 0] * ca + V[:, 2] * sa
            z = -V[:, 0] * sa + V[:, 2] * ca
            y = V[:, 1] * cb - z * sb
            z2 = V[:, 1] * sb + z * cb
            return x, y, z2
        x, y, z = rot(P)
        nx, ny, nz = rot(N)
        width = width or cols * 0.9
        scale = width / (2 * self.asp)
        cx = cols / 2 if cx is None else cx
        cy = rows / 2 if cy is None else cy
        D = 10.0
        s = D / (D - z)
        sx = np.floor(cx + x * s * scale).astype(int)
        sy = np.floor(cy - y * s * scale * cell_aspect).astype(int)
        ok = (sx >= 0) & (sx < cols) & (sy >= 0) & (sy < rows)
        idx = np.where(ok)[0]
        if len(idx) == 0:
            return []
        cell = sy[idx] * cols + sx[idx]
        order = idx[np.argsort(-z[idx], kind='stable')]
        cell_o = sy[order] * cols + sx[order]
        _, first = np.unique(cell_o, return_index=True)
        win = order[first]
        L = np.array(light); L = L / np.linalg.norm(L)
        lum = np.clip(nx * L[0] + ny * L[1] + nz * L[2], 0, 1)
        lum = 0.18 + 0.82 * lum
        out = []
        asp = self.asp
        for i in win:
            l = float(np.clip(lum[i], 0, 1))
            t = np.clip(0.5 + 0.42 * X0[i] / asp - 0.22 * Y0[i], 0, 1)
            base = mix(TURQ, BLUE, t)
            if kind[i] == 2:
                base = mix(base, BLUE, 0.35)
            col = mix(BG, base, 0.30 + 0.70 * l)
            if l > 0.86:
                col = mix(col, WHITE, (l - 0.86) * 2.2)
            chi = RAMP[min(len(RAMP) - 1, 1 + int(l * (len(RAMP) - 2)))]
            if reveal is not None and reveal - r[i] < band:
                f = 1 - (reveal - r[i]) / band
                col = mix(col, mix(CYAN, WHITE, 0.6), f)
                chi = '@' if f > 0.5 else chi
            out.append((int(sx[i]), int(sy[i]), chi, col))
        return out


def text_bitmap(text, font_path, px_h, threshold=110):
    """Render text to a boolean bitmap ~px_h tall (for half-block wordmarks)."""
    from PIL import ImageFont, ImageDraw
    f = ImageFont.truetype(font_path, int(px_h * 1.25))
    bb = f.getbbox(text)
    im = Image.new('L', (bb[2] - bb[0] + 2, bb[3] - bb[1] + 2), 0)
    ImageDraw.Draw(im).text((1 - bb[0], 1 - bb[1]), text, font=f, fill=255)
    return np.array(im) > threshold


def halfblock_rows(bm):
    h, w = bm.shape
    if h % 2:
        bm = np.vstack([bm, np.zeros((1, w), bool)])
    rows = []
    for y in range(0, bm.shape[0], 2):
        line = []
        for x in range(w):
            t, b = bm[y, x], bm[y + 1, x]
            line.append('█' if t and b else '▀' if t else '▄' if b else ' ')
        rows.append(''.join(line))
    return rows


def quadrant_rows(bm):
    from engine import QUAD_INV
    h, w = bm.shape
    bm = np.pad(bm, ((0, h % 2), (0, w % 2)))
    rows = []
    for y in range(0, bm.shape[0], 2):
        line = []
        for x in range(0, bm.shape[1], 2):
            q = bm[y, x] * 1 + bm[y, x + 1] * 2 + bm[y + 1, x] * 4 + bm[y + 1, x + 1] * 8
            line.append(QUAD_INV.get(int(q), ' '))
        rows.append(''.join(line))
    return rows
