"""The HAL Yeti — truecolor pixel-art sprites rendered with Unicode half-blocks (▀ ▄ █).

Each terminal cell = 2 vertical pixels, so a 32×24 px pose is 32 cols × 12 rows.
Original design: white/grey fur, icy face, brand-blue scarf, HAL diamond pendant.
"""
from engine import hx, TURQ, BLUE, BLUE_L, CYAN, WHITE, NAVY, FG, DIM, BLACK, TEAL, mix

PAL = {
    'W': hx('#F6F9FD'), 'w': hx('#DCE5EF'), 'g': hx('#A9B7C9'), 'F': hx('#AEDDF2'),
    'E': hx('#0B1D3A'), 'h': hx('#FFFFFF'), 'm': hx('#3A5778'), 'p': hx('#F4B6C9'),
    'K': hx('#050608'), 'k': hx('#1A1D24'), 'T': TURQ, 'B': BLUE, 'b': BLUE_L, 'C': CYAN,
    'Y': hx('#7E5F45'), 'y': hx('#A9845E'), 'P': hx('#F3EAD3'), 's': hx('#33507A'),
    'S': hx('#8E9CAE'), 'd': hx('#62728A'), 'R': hx('#B47D4B'), 'f': hx('#5C9DFF'),
    'D': DIM, 'n': hx('#1E3B66'), 'G': hx('#93CB90'), 'v': hx('#B08AF0'), 'O': hx('#04080F'),
}

_HALF = [  # left half of the yeti (outlined, fluffy), mirrored to 20 px wide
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
]


def _yeti():
    g = [list(r + r[::-1]) for r in _HALF]
    for y in range(5, 14):           # face sits straight in the fur, no helmet outline
        for x in range(3, 17):
            if g[y][x] == 'O':
                g[y][x] = 'W'
    # round the face into an oval
    for y, xs in {6: (5, 6, 13, 14), 7: (5, 14), 11: (5, 14), 12: (5, 6, 13, 14)}.items():
        for x in xs:
            g[y][x] = 'W'
    g[11][6], g[11][13] = 'p', 'p'
    g[15][9], g[15][10], g[16][11], g[17][11] = 'T', 'T', 'T', 'C'   # scarf knot + tail
    return g


class Canvas:
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.px = [[None] * w for _ in range(h)]
        self.text = []  # (px_x, cell_row_offset_px_y, text, fg, bg)
        self.dx = 0

    def stamp(self, rows, ox, oy, raw=False):
        if not raw:
            ox += self.dx
        for y, r in enumerate(rows):
            for x, c in enumerate(r):
                if c not in '. ' and 0 <= ox + x < self.w and 0 <= oy + y < self.h:
                    self.px[oy + y][ox + x] = PAL[c]

    def set(self, x, y, c, raw=False):
        if not raw:
            x += self.dx
        if 0 <= x < self.w and 0 <= y < self.h:
            self.px[y][x] = PAL[c] if c else None

    def label(self, px_x, px_y, text, fg, bg):
        self.text.append((px_x + self.dx, px_y, text, fg, bg))

    def blit(self, term, cx, cy):
        for row in range(0, self.h, 2):
            for x in range(self.w):
                t = self.px[row][x]
                b = self.px[row + 1][x] if row + 1 < self.h else None
                if t is None and b is None:
                    continue
                X, Yy = cx + x, cy + row // 2
                if t is not None and b is not None:
                    if t == b:
                        term.put(X, Yy, '█', t)
                    else:
                        term.put(X, Yy, '▀', t, b)
                elif t is not None:
                    term.put(X, Yy, '▀', t)
                else:
                    term.put(X, Yy, '▄', b)
        for px_x, px_y, text, fg, bg in self.text:
            term.put(cx + px_x, cy + px_y // 2, text, fg, bg, True)


def _base(c, ox, oy, face='open'):
    g = _yeti()
    L, R = (6, 7), (12, 13)
    def clear_eyes():
        for y in (7, 8, 9, 10):
            for x in L + R:
                g[y][x] = 'F'
    g[8][12], g[8][13] = 'h', 'E'          # highlight top-left on both eyes
    if face == 'blink':
        clear_eyes()
        for x in L + R:
            g[10][x] = 'E'
    elif face == 'happy':
        clear_eyes()
        for x in L + R:
            g[8][x] = 'E'
        for x in (5, 8, 11, 14):
            g[9][x] = 'E'
    elif face == 'up':
        clear_eyes()
        for y in (7, 8, 9):
            for x in L + R:
                g[y][x] = 'E'
        g[7][6], g[7][12] = 'h', 'h'
    elif face == 'right':
        clear_eyes()
        for y in (8, 9, 10):
            for x in (7, 8, 13, 14):
                g[y][x] = 'E'
        g[8][7], g[8][13] = 'h', 'h'
    elif face == 'worry':
        g[11][8], g[11][11] = 'F', 'F'
        g[12][9], g[12][10] = 'F', 'F'
        g[11][9], g[11][10] = 'm', 'm'
        g[7][6], g[7][13] = 'm', 'm'
    c.stamp([''.join(r) for r in g], ox, oy, raw=True)


def _arm_up(c, ox, oy):
    """raise the right arm beside the head"""
    for y in range(16, 20):
        for x in range(17, 20):
            c.set(ox + x, oy + y, None, raw=True)
    c.stamp(["..OOO", ".OWWO", ".OWWO", "OWWO.", "OWO..", "OWO..", "OWO.."], ox + 17, oy + 9, raw=True)


# ------------------------------------------------------------- props
SCROLL = ["YyyyyyyyyY", ".PPPPPPPP.", ".PssssssP.", ".PPPPPPPP.", ".PsssssPP.", ".PPPPPPPP.",
          ".PssssssP.", ".PPPPPPPP.", "YyyyyyyyyY"]
BINOC = [".KKKK....KKKK.", "KCCCCKkkKCCCCK", "KChCCK..KChCCK", ".KKKK....KKKK."]
WHEEL = ["..YyyyY..", ".TTTTTTT.", ".TBTBTBT.", ".TTTTTTT.", ".TBTBTBT.", ".TTTTTTT.", "..YyyyY..",
         "....y....", "....y....", "....y....", "....y...."]
STONE = ["...SSSSSS...", ".SSSSSSSSSS.", "SSSSSSSSSSSS", "SSSSSSSSSSSd", "SSSSSSSSSSSd", "SSSSSSSSSSSd",
         "SSSSSSSSSSdd", "SSSSSSSSSSdd", ".dSSSSSSSdd.", "..dddddddd.."]
CUP = ["WWWWWWWW.", "WRRRRRRW.", "WTTTTTTWWW", "WWWWWWWW.W", "WWWWWWWWWW", ".WWWWWW...", "..wwww...."]
PACK = ["..nnnnnn..", ".nbbbbbbn.", "nbbbbbbbbn", "nbBBBBBBbn", "nbBTTTTBbn", "nbBBBBBBbn", "nbbbbbbbbn",
        "nbbbbbbbbn", ".nnnnnnnn."]
SIGN = ["yyyyyyyyyyyy", "yPPPPPPPPPPy", "yPPPPPPPPPPy", "yPPPPPPPPPPy", "yyyyyyyyyyyy", ".....yy.....",
        ".....yy.....", ".....yy.....", ".....yy....."]
FLAG = ["yTTTT", "yTTT.", "yTT..", "y....", "y....", "y....", "y....", "y....", "y...."]
FLAGB = ["yTTTT", "y.TTT", "yTT..", "y....", "y....", "y....", "y....", "y....", "y...."]


def pose_canvas(pose, frame):
    c = Canvas(34, 24)
    bob = 1 if frame % 2 else 0
    ox, oy = 0, 1 - bob
    c.dx = 2
    f = frame
    if pose == 'idle':
        _base(c, ox, oy, 'blink' if f % 3 == 2 else 'open')
    elif pose == 'think':
        _base(c, ox, oy, 'up')
        dots = f % 3 + 1
        c.stamp(["..WWWWWWW..", ".WWWWWWWWW.", "WWWWWWWWWWW", ".WWWWWWWWW.", "..WWWWWWW.."], 20, 0)
        c.set(20, 7, 'W'); c.set(19, 9, 'w')
        c.label(22, 2, ('•' * dots).ljust(3), NAVY, PAL['W'])
    elif pose == 'read':
        _base(c, ox, oy, 'right' if f % 2 else 'open')
        c.stamp(SCROLL, 20, 9 - bob)
        line = 2 + 2 * (f % 3)
        for x in range(2, 8):
            c.set(20 + x, 9 - bob + line, 'T')
    elif pose == 'scout':
        _base(c, ox, oy)
        c.stamp(BINOC, 3 + (f % 2), oy + 7, raw=True)
        _arm_up(c, ox, oy)
        sx = 24 + 3 * (f % 3)
        c.stamp(["..T..", ".TTT.", "TThTT", ".TTT.", "..T.."], sx, 4)
    elif pose == 'web':
        _base(c, ox, oy)
        w = [r for r in WHEEL]
        if f % 2:
            w[2], w[4] = ".TTBTBTT.", ".TTBTBTT."
        c.stamp(w, 21, 3)
        c.set(21 + (8 if f % 2 else 0), 5, 'C'); c.set(21 + (8 if f % 2 else 0), 6, 'C')
        c.stamp(["yy"], 19, 14)
    elif pose == 'carve':
        _base(c, ox, oy, 'right')
        c.stamp(STONE, 20, 11)
        lines = [(3, 8), (5, 7), (7, 5 + (f % 3))]
        for yy, n in lines:
            for x in range(2, 2 + n):
                c.set(20 + x, 11 + yy, 'T')
        cx = 18 + (f % 2)
        c.stamp(["yyyS"], cx, 15)
        if f % 2:
            c.set(23, 12, 'h'); c.set(24, 11, 'C')
    elif pose == 'chiya':
        _base(c, ox, oy, 'happy')
        c.stamp(CUP, 21, 13)
        off = f % 2
        for i, (x, y) in enumerate([(23, 11), (24, 10), (23, 9), (24, 8), (26, 11), (27, 10), (26, 9), (27, 8)]):
            c.set(x + (off if i < 4 else -off), y, 'w')
        c.stamp(["f.f.f.f" if off else ".f.f.f."], 21, 21)
    elif pose == 'flags':
        _base(c, ox, oy)
        _arm_up(c, ox, oy)
        done = 3 + (f % 2)
        for i in range(5):
            x = 19 + i * 3
            y = 6 + i // 2
            c.set(x, y - 1, 'g'); c.set(x + 1, y - 1, 'g'); c.set(x + 2, y - 1, 'g')
            col = 'TbWCT'[i] if i < done else 'D'
            c.stamp([col * 2, col], x, y)
    elif pose == 'pack':
        _base(c, ox, oy)
        c.stamp(PACK, 21, 10)
        it = [(23, 4), (28, 6)] if f % 2 == 0 else [(24, 7), (27, 3)]
        c.stamp(["TT", "TT"], *it[0]); c.stamp(["CC", "CC"], *it[1])
    elif pose == 'ask':
        _base(c, ox, oy, 'blink' if f % 3 == 2 else 'open')
        c.stamp(SIGN, 19, 2)
        c.label(20, 4, 'May I?'[:10], NAVY, PAL['P'])
        c.set(18, 14, 'y'); c.set(19, 14, 'y')
    elif pose == 'whiteout':
        _base(c, ox, oy, 'worry')
        import random
        rnd = random.Random(f)
        for _ in range(26):
            c.set(rnd.randrange(32), rnd.randrange(24), rnd.choice('WWw'))
    elif pose == 'summit':
        _base(c, ox, oy, 'happy')
        _arm_up(c, ox, oy)
        c.stamp(FLAG if f % 2 == 0 else FLAGB, 19, 0)
        c.stamp(["....SSS.....", "...SSSSS....", "..SSSSSSdd..", ".SSSSSSSSdd.", "SSSSSSSSSSdd"], 20, 19)
        c.stamp(["WW", "W"], 24, 19)
    elif pose == 'commons':
        _base(c, ox, oy, 'right')
        c.stamp([".nnnn..nnnn.", "nPPPPnnPPPPn", "nPssPnnPssPn", "nPPPPnnPPPPn", "nPssPnnPsPPn", "nPPPPnnPPPPn", ".nnnnnnnnnn."], 19, 12)
        ly = 13 + 2 * (f % 3)
        for x in (21, 22, 26, 27):
            c.set(x, ly, 'T')
        for i, (x, y) in enumerate([(24, 9), (25, 6), (23, 3)]):
            if i <= f % 3:
                c.set(x, y, 'C')
    elif pose == 'keys':
        _base(c, ox, oy)
        c.stamp(["..yyy..", ".y...y.", ".y...y.", "..yyy.."], 19, 11)
        c.stamp([".TTT.", "T...T", ".TTT.", "..T..", "..TT.", "..T..", "..TT."], 21 + (f % 2), 14)
        c.stamp([".bbb.", "b...b", ".bbb.", "..b..", "..bb.", "..b.."], 26 - (f % 2), 14)
        if f % 2:
            c.set(24, 9, 'h'); c.set(25, 8, 'C')
    elif pose == 'rope':
        _base(c, ox, oy, 'right')
        c.stamp(["dddddddddddd", "dEEEEEEEEEEd", "dETTEEEEEEEd", "dEEEEEEEEEEd", "dETTTTTEEEEd", "dEEEEEEEEEEd",
                 "dETT" + ("TT" if f % 2 else "EE") + "EEEEEd", "dEEEEEEEEEEd", "dddddddddddd", "....dddd...."], 20, 4)
        for x, y in [(18, 15), (19, 16), (20, 16), (21, 15), (22, 14)]:
            c.set(x, y, 'y')
        px = [(19, 16), (21, 15), (22, 14)][f % 3]
        c.set(*px, 'C')
    elif pose == 'lantern':
        _base(c, ox, oy, 'up')
        _arm_up(c, ox, oy)
        glow = 'C' if f % 2 else 'T'
        c.stamp(["...yy...", "..yYYy..", ".y" + glow * 4 + "y.", ".y" + glow + "hh" + glow + "y.", ".y" + glow * 4 + "y.", "..yyyy.."], 19, 2)
        for x, y in ([(18, 4), (27, 3), (26, 9)] if f % 2 else [(18, 7), (27, 6), (21, 0)]):
            c.set(x, y, 'C')
    elif pose == 'caravan':
        _base(c, ox, oy, 'happy')
        for i, x in enumerate((19, 24, 29)):
            if x + 2 > 31: x = 28
        for i, x in enumerate((20, 25)):
            pk = 'TbC'[i]
            legs = ".Y.Y." if (f + i) % 2 else "Y...Y"
            c.stamp(["w...w", ".YYY.", "Y" + pk * 3 + "Y", "YYYYY", legs], x, 16)
        c.stamp(["ggggggggggggg"], 19, 21)
    elif pose == 'hearth':
        _base(c, ox, oy)
        led = lambda on: 'T' if on else 'd'
        c.stamp(["dddddddddddd", "dSSSSSSSSSSd", "dS" + led(f % 2 == 0) + "S" + led(f % 2) + "SSSSSSd", "dSSSSSSSSSSd",
                 "dS" + led(f % 2) + "S" + led(f % 2 == 0) + "SnnnnSd", "dSSSSSSSSSSd", "dS" + led(True) + "SbSSnnnnSd",
                 "dSSSSSSSSSSd", "dddddddddddd"], 20, 12)
        fl = ["..f..", ".fbf.", "fbCbf"] if f % 2 else [".f...", ".fbf.", "fbCbf"]
        c.stamp(fl, 23, 9)
    elif pose == 'denied':
        _base(c, ox, oy, 'worry')
        c.stamp(SIGN, 19, 2)
        c.label(20, 4, 'Ask admin', NAVY, PAL['P'])
        c.set(18, 14, 'y'); c.set(19, 14, 'y')
    return c


POSES = {
    'idle': dict(verb='Ready', fn='idle', blurb='breathes and blinks as you type', n=3),
    'think': dict(verb='Thinking', fn='think', blurb='eyes up, thought cloud fills', n=3),
    'read': dict(verb='Reading scrolls', fn='read', blurb='scans the scroll line by line', n=3),
    'scout': dict(verb='Scouting', fn='grep · glob', blurb='binoculars sweep; sparks = hits', n=3),
    'web': dict(verb='Spinning the prayer wheel', fn='web.search · fetch', blurb='wheel turns as pages arrive', n=2),
    'carve': dict(verb='Carving', fn='write · edit', blurb='chisels lines into a mani stone', n=3),
    'chiya': dict(verb='Brewing chiya', fn='bash · run', blurb='steam curls while it runs', n=2),
    'flags': dict(verb='Hanging prayer flags', fn='plan · todo', blurb='a flag lights up per done task', n=2),
    'pack': dict(verb='Packing the rucksack', fn='compact', blurb='folds old context into the pack', n=2),
    'ask': dict(verb='Asking first', fn='permission', blurb='holds up a sign, waits for yes', n=3),
    'whiteout': dict(verb='Whiteout', fn='error · retry', blurb='snowed in; regroups and retries', n=3),
    'summit': dict(verb='Summit reached', fn='done', blurb='plants the flag on the peak', n=2),
}
POSES.update({
    'commons': dict(verb='Checking the village notebook', fn='commons', blurb='looks up what teammates found', n=3),
    'keys': dict(verb='Handing out keys', fn='iam', blurb='issues and revokes member keys', n=2),
    'rope': dict(verb='Roping in Claude Code', fn='claude bridge', blurb='passes the task along the rope', n=3),
    'lantern': dict(verb='Consulting the advisor', fn='advisor', blurb='lifts a lantern to a wiser model', n=2),
    'caravan': dict(verb='Leading the yak caravan', fn='batch · schedule', blurb='many requests, half the price', n=2),
    'hearth': dict(verb='Running on the home hearth', fn='local model', blurb='your own GPU, no tokens billed', n=2),
    'denied': dict(verb='Needs admin approval', fn='role limit', blurb='this role cannot do that yet', n=1),
})
ORDER2 = ['commons', 'keys', 'rope', 'lantern', 'caravan', 'hearth', 'denied']
ORDER = ['idle', 'think', 'read', 'scout', 'web', 'carve', 'chiya', 'flags', 'pack', 'ask', 'whiteout', 'summit']


def draw(term, x, y, pose, frame=0):
    pose_canvas(pose, frame).blit(term, x, y)


MINI = ["..O..O..", ".OWOOWO.", "OWFFFFWO", "OFEFFEFO", "OFpmmpFO", ".OBBBBO.", "OWWTTWWO", ".OO..OO."]


def mini(term, x, y, label=None):
    c = Canvas(8, 8); c.stamp(MINI, 0, 0); c.blit(term, x, y)
