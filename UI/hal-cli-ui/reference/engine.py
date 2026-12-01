"""Tiny terminal-screen renderer: a character grid -> PNG, with crisp box/block glyphs."""
from PIL import Image, ImageDraw, ImageFont, ImageFilter
from fontTools.ttLib import TTFont

MONO = '/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'
MONOB = '/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf'
SANS = '/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'
POP = '/usr/share/fonts/truetype/google-fonts/Poppins-Medium.ttf'
POPB = '/usr/share/fonts/truetype/google-fonts/Poppins-Bold.ttf'
_MONO_CMAP = set(TTFont(MONO).getBestCmap())


def hx(h):
    h = h.lstrip('#')
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4))


def mix(a, b, t):
    t = max(0.0, min(1.0, t))
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))


# ---- HAL brand palette (Brand Guidelines p.08–09) ----
TURQ = hx('#40CFDE'); BLUE = hx('#106EFD'); NAVY = hx('#0B1D3A')
WHITE = hx('#FFFFFF'); BLACK = hx('#000000'); INDIGO = hx('#010546')
VIOLET = hx('#640DB9'); CYAN = hx('#46B8CA'); LEAF = hx('#5E985D')
MOSS = hx('#2F5F1D'); TEAL = hx('#8BC2C8')
# derived UI tones
BG = NAVY
PANEL = hx('#10284D')
BORDER = hx('#28467A')
FAINT = hx('#22406C')
DIM = hx('#7088AE')
FG = hx('#DCE6F2')
BLUE_L = hx('#5C9DFF')     # brand blue lifted for legibility on navy
VIOLET_L = hx('#B08AF0')
LEAF_L = hx('#93CB90')
FUR = hx('#E9EFF6'); FUR_G = hx('#AEBBCC')
ADD_BG = mix(NAVY, LEAF, 0.30)
DEL_BG = mix(NAVY, VIOLET, 0.40)

# box-drawing segments: up, down, left, right
_SEG = {'─': (0, 0, 1, 1), '│': (1, 1, 0, 0), '┌': (0, 1, 0, 1), '┐': (0, 1, 1, 0),
        '└': (1, 0, 0, 1), '┘': (1, 0, 1, 0), '├': (1, 1, 0, 1), '┤': (1, 1, 1, 0),
        '┬': (0, 1, 1, 1), '┴': (1, 0, 1, 1), '┼': (1, 1, 1, 1),
        '━': (0, 0, 1, 1), '┃': (1, 1, 0, 0)}
_HEAVY = set('━┃')
# quadrant blocks: bit1 TL, 2 TR, 4 BL, 8 BR
QUAD = {'▘': 1, '▝': 2, '▀': 3, '▖': 4, '▌': 5, '▞': 6, '▛': 7, '▗': 8, '▚': 9, '▐': 10, '▜': 11,
        '▄': 12, '▙': 13, '▟': 14, '█': 15}
QUAD_INV = {v: k for k, v in QUAD.items()}
_ROUND = {'╭': 'dr', '╮': 'dl', '╰': 'ur', '╯': 'ul'}


class Term:
    def __init__(self, cols, rows, bg=BG):
        self.cols, self.rows, self.bg = cols, rows, bg
        self.g = [[[' ', FG, None, False] for _ in range(cols)] for _ in range(rows)]
        self.overlays = []

    # ---------- drawing primitives ----------
    def put(self, x, y, s, fg=FG, bg=None, bold=False):
        for i, ch in enumerate(s):
            xx = x + i
            if 0 <= xx < self.cols and 0 <= y < self.rows:
                cell = self.g[y][xx]
                cell[0], cell[1], cell[3] = ch, fg, bold
                if bg is not None:
                    cell[2] = bg
        return x + len(s)

    def segs(self, x, y, parts):
        """parts: list of (text, fg[, bold[, bg]])"""
        for p in parts:
            t, fg = p[0], p[1]
            b = p[2] if len(p) > 2 else False
            bg = p[3] if len(p) > 3 else None
            x = self.put(x, y, t, fg, bg, b)
        return x

    def fill(self, x, y, w, h, bg):
        for yy in range(y, y + h):
            for xx in range(x, x + w):
                if 0 <= xx < self.cols and 0 <= yy < self.rows:
                    self.g[yy][xx][2] = bg

    def rput(self, xr, y, s, fg=FG, bg=None, bold=False):
        """right-aligned so text ends at column xr (exclusive)."""
        self.put(xr - len(s), y, s, fg, bg, bold)

    def box(self, x, y, w, h, fg=BORDER, title=None, tfg=TURQ, rtitle=None, rfg=DIM, bg=None):
        if bg is not None:
            self.fill(x, y, w, h, bg)
        self.put(x, y, '╭' + '─' * (w - 2) + '╮', fg)
        for yy in range(y + 1, y + h - 1):
            self.put(x, yy, '│', fg); self.put(x + w - 1, yy, '│', fg)
        self.put(x, y + h - 1, '╰' + '─' * (w - 2) + '╯', fg)
        if title:
            self.put(x + 2, y, ' ' + title + ' ', tfg, bold=True)
        if rtitle:
            self.put(x + w - 3 - len(rtitle), y, ' ' + rtitle + ' ', rfg)

    def hline(self, x, y, w, fg=BORDER, ch='─'):
        self.put(x, y, ch * w, fg)

    def overlay(self, col, row, text, fg, font=POP, scale=0.95, bold=False):
        self.overlays.append((col, row, text, fg, POPB if bold else font, scale))

    # ---------- rasterise ----------
    def render(self, size=26, title='hal', chrome=True, margin=64, line=1.34):
        font = ImageFont.truetype(MONO, size)
        fontb = ImageFont.truetype(MONOB, size)
        fonts = ImageFont.truetype(SANS, int(size * 0.92))
        cw = round(font.getlength('M'))
        ch = round(size * line)
        asc, desc = font.getmetrics()
        base = (ch - (asc + desc)) / 2 + asc
        W, H = self.cols * cw, self.rows * ch
        img = Image.new('RGB', (W, H), self.bg)
        d = ImageDraw.Draw(img)
        lw = max(1, round(size / 13))
        for y, row in enumerate(self.g):
            for x, (c, fg, bg, b) in enumerate(row):
                x0, y0 = x * cw, y * ch
                x1, y1 = x0 + cw, y0 + ch
                if bg is not None:
                    d.rectangle([x0, y0, x1 - 1, y1 - 1], fill=bg)
                if c == ' ':
                    continue
                cx, cy = x0 + cw // 2, y0 + ch // 2
                if c == '█':
                    d.rectangle([x0, y0, x1 - 1, y1 - 1], fill=fg); continue
                if c in QUAD:
                    q = QUAD[c]; hw, hh = cw // 2, ch // 2
                    for bit, (qx, qy) in zip((1, 2, 4, 8), ((0, 0), (1, 0), (0, 1), (1, 1))):
                        if q & bit:
                            d.rectangle([x0 + qx * hw, y0 + qy * hh, (x0 + hw - 1) if qx == 0 else x1 - 1,
                                         (y0 + hh - 1) if qy == 0 else y1 - 1], fill=fg)
                    continue
                if c == '▀':
                    d.rectangle([x0, y0, x1 - 1, cy - 1], fill=fg); continue
                if c == '▄':
                    d.rectangle([x0, cy, x1 - 1, y1 - 1], fill=fg); continue
                if c == '▌':
                    d.rectangle([x0, y0, cx - 1, y1 - 1], fill=fg); continue
                if c == '▐':
                    d.rectangle([cx, y0, x1 - 1, y1 - 1], fill=fg); continue
                if c in _SEG:
                    u, dn, l, r = _SEG[c]
                    w = lw * 2 if c in _HEAVY else lw
                    if u: d.rectangle([cx - w // 2, y0, cx - w // 2 + w - 1, cy], fill=fg)
                    if dn: d.rectangle([cx - w // 2, cy, cx - w // 2 + w - 1, y1 - 1], fill=fg)
                    if l: d.rectangle([x0, cy - w // 2, cx, cy - w // 2 + w - 1], fill=fg)
                    if r: d.rectangle([cx, cy - w // 2, x1 - 1, cy - w // 2 + w - 1], fill=fg)
                    continue
                if c in _ROUND:
                    k = _ROUND[c]; rr = max(2, min(cw, ch) // 2 - 2)
                    hx0, hx1 = (cx + rr, x1 - 1) if 'r' in k else (x0, cx - rr)
                    vy0, vy1 = (cy + rr, y1 - 1) if 'd' in k else (y0, cy - rr)
                    if hx1 >= hx0: d.rectangle([hx0, cy - lw // 2, hx1, cy - lw // 2 + lw - 1], fill=fg)
                    if vy1 >= vy0: d.rectangle([cx - lw // 2, vy0, cx - lw // 2 + lw - 1, vy1], fill=fg)
                    bx = cx if 'r' in k else cx - 2 * rr
                    by = cy if 'd' in k else cy - 2 * rr
                    start = {'dr': 180, 'dl': 270, 'ur': 90, 'ul': 0}[k]
                    d.arc([bx, by, bx + 2 * rr, by + 2 * rr], start, start + 90, fill=fg, width=lw)
                    continue
                if c == '╱':
                    d.line([(x0, y1), (x1, y0)], fill=fg, width=lw + 1); continue
                if c == '╲':
                    d.line([(x0, y0), (x1, y1)], fill=fg, width=lw + 1); continue
                f = fontb if b else font
                if ord(c) not in _MONO_CMAP:
                    f = fonts
                gw = f.getlength(c)
                d.text((x0 + (cw - gw) / 2, y0 + base), c, font=f, fill=fg, anchor='ls')
        for col, row, text, fg, fp, sc in self.overlays:
            of = ImageFont.truetype(fp, int(size * sc), layout_engine=ImageFont.Layout.RAQM)
            d.text((col * cw, row * ch + ch / 2), text, font=of, fill=fg, anchor='lm')
        if not chrome:
            return img
        return frame_window(img, title, size, margin)


def frame_window(img, title, size, margin):
    W, H = img.size
    tb = int(size * 1.7)
    pad = int(size * 0.7)
    ww, wh = W + pad * 2, H + tb + pad
    CW, CH = ww + margin * 2, wh + margin * 2
    # airy turquoise -> brand-blue field (brand p.08)
    import numpy as np
    yy, xx = np.mgrid[0:CH, 0:CW]
    t = np.clip((xx / CW) * 0.65 + (yy / CH) * 0.35, 0, 1)
    arr = (np.array(TURQ)[None, None] * (1 - t[..., None]) + np.array(BLUE)[None, None] * t[..., None])
    canvas = Image.fromarray(arr.astype('uint8'), 'RGB')
    # shadow
    sh = Image.new('L', (CW, CH), 0)
    ImageDraw.Draw(sh).rounded_rectangle([margin, margin + 14, margin + ww, margin + wh + 14], 22, fill=120)
    sh = sh.filter(ImageFilter.GaussianBlur(26))
    canvas = Image.composite(Image.new('RGB', (CW, CH), INDIGO), canvas, sh)
    win = Image.new('RGB', (ww, wh), BG)
    dw = ImageDraw.Draw(win)
    dw.rectangle([0, 0, ww, tb], fill=hx('#081631'))
    r = int(size * 0.27)
    for i, c in enumerate([hx('#FF5F57'), hx('#FEBC2E'), hx('#28C840')]):
        cx = pad + r + i * r * 3.2
        dw.ellipse([cx - r, tb / 2 - r, cx + r, tb / 2 + r], fill=c)
    tf = ImageFont.truetype(POP, int(size * 0.62))
    dw.text((ww / 2, tb / 2), title, font=tf, fill=DIM, anchor='mm')
    win.paste(img, (pad, tb))
    m = Image.new('L', (ww, wh), 0)
    ImageDraw.Draw(m).rounded_rectangle([0, 0, ww - 1, wh - 1], 18, fill=255)
    canvas.paste(win, (margin, margin), m)
    return canvas
