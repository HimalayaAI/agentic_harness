"""Reusable HAL CLI widgets on top of engine.Term."""
from engine import *
import sprites as Y

COLS = 112
ROLE = {'Admin': VIOLET_L, 'Engineer': BLUE_L, 'Researcher': TURQ, 'Intern': LEAF_L, 'Guest': hx('#C9D6E3')}
OK, WARN, BAD = LEAF_L, hx('#F2C46D'), hx('#F28B9B')   # status tones (sparingly)
SBG = hx('#081631')


def badge(t, x, y, text, fg=NAVY, bg=TURQ):
    return t.put(x, y, f' {text} ', fg, bg, True)


def role(t, x, y, r):
    return badge(t, x, y, r, NAVY, ROLE[r])


def meter(t, x, y, w, p, col=TURQ, back=FAINT, ch='━', bch='─'):
    n = max(0, min(w, round(w * p)))
    t.put(x, y, ch * n, col); t.put(x + n, y, bch * (w - n), back)
    return x + w


def blocks(t, x, y, n, k, col=TURQ):
    t.put(x, y, '▰' * k, col); t.put(x + k, y, '▱' * (n - k), FAINT)


def kv(t, x, y, k, v, kw=12, vfg=TURQ, note=None):
    t.put(x, y, k, DIM)
    e = t.put(x + kw, y, v, vfg)
    if note:
        t.put(e + 2, y, note, FAINT)


def header(t, right='', model='claude-sonnet-5-5', who='anisha', r='Researcher'):
    t.segs(1, 0, [('◆ HAL', TURQ, True), ('  v0.1.0   ', DIM), (model, BLUE_L), ('   ~/code/nepali-tokenizer   ', DIM)])
    x = t.put(COLS - 3 - len(who) - len(r) - 3, 0, who + ' ', FG)
    role(t, x, 0, r)


def user(t, y, text):
    t.fill(0, y, COLS, 1, PANEL)
    t.segs(1, y, [(' ❯ ', TURQ, True), (text, WHITE)])


def tool(t, y, ic, fn, arg, res='', state='ok', x=2):
    mark = {'ok': ('✓ ', OK), 'run': ('◐ ', TURQ), 'fail': ('✗ ', BAD), 'wait': ('○ ', FAINT), 'cache': ('◆ ', VIOLET_L)}[state]
    t.segs(x, y, [mark, (ic + ' ', TURQ), (f'{fn:<7}', WHITE, True), (' ' + arg, FG)])
    if res:
        t.rput(COLS - 3, y, res, DIM if state != 'fail' else BAD)


def prompt(t, y, text='Ask HAL to build, fix or explain something…', ph=True):
    t.box(1, y, COLS - 2, 3, BORDER)
    t.put(3, y + 1, '❯', TURQ, bold=True)
    if ph:
        t.put(5, y + 1, text[:1], NAVY, TURQ); t.put(6, y + 1, text[1:], DIM)
    else:
        t.put(5, y + 1, text, FG); t.put(5 + len(text), y + 1, ' ', NAVY, TURQ)


def status(t, y, left, right=''):
    t.put(0, y, ' ' * COLS, FG, SBG)
    t.segs(1, y, [(s[0], s[1], s[2] if len(s) > 2 else False, SBG) for s in left])
    if right:
        t.rput(COLS - 1, y, right, DIM, SBG)


def opts(t, x, y, items, sel=0, w=60):
    for i, o in enumerate(items):
        if i == sel:
            t.fill(x, y + i, w, 1, mix(NAVY, TURQ, .16))
            t.segs(x, y + i, [(f'❯ {i + 1}. ', TURQ, True), (o, WHITE, True)])
        else:
            t.segs(x, y + i, [(f'  {i + 1}. ', DIM), (o, FG)])


def toast(t, x, y, w, kind, title, body=''):
    col = {'ok': OK, 'warn': WARN, 'bad': BAD, 'info': TURQ, 'hal': VIOLET_L}[kind]
    ic = {'ok': '✓', 'warn': '▲', 'bad': '✗', 'info': '◆', 'hal': '◆'}[kind]
    t.fill(x, y, w, 2 if body else 1, mix(NAVY, col, .12))
    t.put(x, y, '▌', col)
    t.segs(x + 2, y, [(ic + ' ', col, True), (title, WHITE, True)])
    if body:
        t.put(x + 4, y + 1, body, FG)


def table(t, x, y, cols, rows, hdr=True, zebra=True):
    """cols: [(title, width, align)], rows: list of lists of (text, fg[, bold]) or str"""
    cx = x
    if hdr:
        for title, w, al in cols:
            s = title.rjust(w) if al == 'r' else title.ljust(w)
            t.put(cx, y, s, DIM); cx += w + 2
        t.hline(x, y + 1, sum(c[1] + 2 for c in cols) - 2, FAINT)
        y += 2
    for ri, r in enumerate(rows):
        cx = x
        if zebra and ri % 2:
            t.fill(x - 1, y, sum(c[1] + 2 for c in cols), 1, mix(NAVY, PANEL, .6))
        for (title, w, al), cell in zip(cols, r):
            if isinstance(cell, str):
                cell = (cell, FG)
            s = cell[0][:w]
            s = s.rjust(w) if al == 'r' else s.ljust(w)
            if len(cell) > 3 and cell[3] == 'badge':
                badge(t, cx, y, cell[0], NAVY, cell[1])
            else:
                t.put(cx, y, s, cell[1], None, len(cell) > 2 and cell[2])
            cx += w + 2
        y += 1
    return y


def stage(t, y, h, pose, title, verb, lines, frame=0, rt='esc to interrupt', col=BORDER, tfg=TURQ):
    t.box(1, y, COLS - 2, h, col, title=title, tfg=tfg, rtitle=rt)
    Y.draw(t, 4, y + 1, pose, frame)
    t.segs(40, y + 2, verb)
    for i, ln in enumerate(lines):
        if isinstance(ln, list):
            t.segs(40, y + 3 + i, ln)
        else:
            t.put(40, y + 3 + i, ln, DIM)
