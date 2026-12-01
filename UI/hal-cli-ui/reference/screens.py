import os
import math, random, sys
from PIL import Image
from engine import *
from logo3d import Logo3D, load_mask, text_bitmap, halfblock_rows, quadrant_rows
import sprites as Y

LOGO = Logo3D(load_mask(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'assets', 'hal_logo.png')))
COLS = 112
CWD = '~/code/nepali-tokenizer'
MODEL = 'himalaya-gemma4-4b-it'
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'out') + '/'


def ease_out(t):
    t = max(0, min(1, t)); return 1 - (1 - t) ** 3


def stars(t, rows, seed=7, phase=0):
    rnd = random.Random(seed)
    for _ in range(70):
        x, y = rnd.randrange(COLS), rnd.randrange(rows)
        k = (rnd.random() + phase * 0.13) % 1
        ch = '·' if k < .6 else '.' if k < .85 else '✦'
        t.put(x, y, ch, FAINT if k < .6 else DIM)


def logo_into(t, ay, ax=0., depth=0.1, reveal=None, width=92, cy=None, x0=0, w=None, rows=None):
    w = w or t.cols; rows = rows or t.rows
    for x, y, c, col in LOGO.render(w, rows, ay=ay, ax=ax, depth=depth, reveal=reveal, width=width, cy=cy):
        t.put(x0 + x, y, c, col)


WORD = quadrant_rows(text_bitmap('HimalayaAI', POPB, 14, threshold=120))


def wordmark(t, y, upto=1.0):
    w = len(WORD[0]); x0 = (COLS - w) // 2
    n = int(w * upto)
    for r, line in enumerate(WORD):
        for c, ch in enumerate(line[:n]):
            if ch != ' ':
                t.put(x0 + c, y + r, ch, mix(TURQ, BLUE, c / w))
        if n < w:
            t.put(x0 + n, y + r, '▌', WHITE)


def status(t, y, left, right=''):
    t.put(0, y, ' ' * COLS, FG, hx('#081631'))
    t.segs(1, y, [(s[0], s[1], s[2] if len(s) > 2 else False, hx('#081631')) for s in left])
    if right:
        t.rput(COLS - 1, y, right, DIM, hx('#081631'))


def prompt_box(t, y, text, placeholder=True, cursor=True):
    t.box(1, y, COLS - 2, 3, BORDER)
    t.put(3, y + 1, '❯', TURQ, bold=True)
    t.put(5, y + 1, text, DIM if placeholder else FG)
    if cursor:
        t.put(5 + (0 if placeholder else len(text)), y + 1, '█' if not placeholder else text[:1], NAVY if placeholder else TURQ,
              TURQ if placeholder else None)


def header(t):
    t.segs(1, 0, [('◆ HAL', TURQ, True), ('  v0.1.0   ', DIM), (MODEL, BLUE_L), ('   ' + CWD, DIM)])


def user_msg(t, y, text):
    t.fill(0, y, COLS, 1, PANEL)
    t.segs(1, y, [(' ❯ ', TURQ, True), (text, WHITE)])


# ---------------------------------------------------------------- boot
BOOT_MSGS = ['verifying HAL membership', 'loading ' + MODEL, 'warming the chiya', 'ready']


def boot_frame(tt, rows=42):
    """tt: seconds since launch (0 → 1.6)"""
    t = Term(COLS, rows, bg=hx('#081631'))
    stars(t, rows, phase=int(tt * 20))
    spin = ease_out(tt / 1.0)
    ay = -2 * math.pi * (1 - spin)
    reveal = 0.05 + 3.6 * ease_out(tt / 0.8)
    depth = 0.16 * (1 - spin)
    logo_into(t, ay, 0, depth, reveal if reveal < 3.6 else None, width=88, cy=13.5, rows=28)
    if tt >= 0.95:
        wordmark(t, 26, min(1, (tt - 0.95) / 0.3))
    if tt >= 1.25:
        sub = 'A G E N T I C   H A R N E S S   ·   I N T E R N A L'
        t.put((COLS - len(sub)) // 2, 37, sub, DIM)
    # loader
    p = min(1, tt / 1.6)
    msg = BOOT_MSGS[min(3, int(p * 3.999))]
    bw = 40; x0 = (COLS - bw) // 2
    t.put(x0, 39, '━' * int(bw * p), TURQ)
    t.put(x0 + int(bw * p), 39, '━' * (bw - int(bw * p)), FAINT)
    m = ('◆ ' if p >= 1 else '◇ ') + msg + ('' if p >= 1 else '…')
    t.put((COLS - len(m)) // 2, 40, m, TURQ if p >= 1 else DIM)
    t.rput(COLS - 1, 40, f'{tt:0.2f}s', FAINT)
    return t


# ---------------------------------------------------------------- home
def home(frame=0):
    R = 38
    t = Term(COLS, R)
    t.box(1, 1, COLS - 2, 15, BORDER, title='HAL', rtitle='internal · v0.1.0')
    Y.draw(t, 4, 2, 'idle', frame)
    t.segs(40, 3, [('Namaste! I\'m HAL.', WHITE, True)])
    t.put(40, 4, "Himalaya AI Labs' internal agentic harness — for HAL members.", DIM)
    rows = [('member ', 'you@himalayaai.org', '  · HAL SSO · internal'), ('model  ', MODEL, '  · HAL cluster · 128k ctx'),
            ('cwd    ', CWD, ''), ('mode   ', 'ask before edits', '  (⇧tab to switch)'),
            ('yeti   ', 'on', '  (/yeti off for plain output)')]
    for i, (k, v, s) in enumerate(rows):
        t.segs(40, 6 + i, [(k, DIM), (v, TURQ), (s, FAINT)])
    t.put(3, 17, 'Try', DIM)
    x = 7
    for c, d in [('/plan', 'prayer flags'), ('/summit', 'parallel sherpas'), ('/chiya', 'background jobs'), ('/pack', 'compact context')]:
        x = t.segs(x, 17, [(c, TURQ, True), (' ' + d + '   ', DIM)])
    t.segs(3, 18, [('@', TURQ, True), (' attach a file   ', DIM), ('!', TURQ, True), (' run shell   ', DIM), ('?', TURQ, True), (' help', DIM)])
    t.put(3, 20, 'Small Today, Limitless Tomorrow.', FG)
    t.put(36, 20, '·', FAINT)
    t.overlay(38, 20, 'हाम्रो AI, राम्रो AI', TEAL, scale=0.9)
    t.put(3, 22, 'Your recent treks', WHITE, bold=True)
    rec = [('2h ago   ', 'benchmark tokenizer on FLORES-200', '✓ summit', LEAF_L),
           ('yesterday', 'fix NFC normalisation in the data loader', '✓ summit', LEAF_L),
           ('Nov 28   ', 'add Belebele eval harness', '◐ paused at 3/5 flags', TURQ)]
    for i, (a, b, c, col) in enumerate(rec):
        t.segs(3, 23 + i, [('◆ ', FAINT), (a + '  ', DIM), (b, FG)])
        t.rput(COLS - 3, 23 + i, c, col)
    t.put(3, 27, 'Team', WHITE, bold=True)
    t.segs(3, 28, [('◆ ', FAINT), ('shared skills  ', DIM), ('hf-release · eval-suite · nepali-normalise', TURQ)])
    t.segs(3, 29, [('◆ ', FAINT), ('connected      ', DIM), ('github.com/HimalayaAI · huggingface.co/himalaya-ai · HAL cluster', FG)])
    t.put(3, 31, 'Sessions are logged to your HAL workspace. Internal use only.', FAINT)
    prompt_box(t, 33, 'Ask HAL to build, fix or explain something…')
    t.put(3, 36, '⏎ send   ⇧⏎ newline   / commands   @ files   esc interrupt', FAINT)
    status(t, 37, [('◆ ', TURQ), ('ask mode', FG), ('  ·  ' + MODEL, DIM)], 'ctx ▱▱▱▱▱▱▱▱▱▱ 0%   ◆ HAL internal ')
    return t


# ---------------------------------------------------------------- working session
def session(frame=0):
    R = 40
    t = Term(COLS, R)
    header(t)
    user_msg(t, 2, 'add a Devanagari-aware pre-tokenizer and benchmark it against the current BPE baseline')
    t.segs(2, 4, [('◆ ', VIOLET_L), ('Thought for 4.2s', DIM)])
    t.put(4, 5, 'The current pre-tokenizer splits on whitespace and ASCII punctuation, so conjuncts', FAINT)
    t.put(4, 6, 'and vowel signs get separated from their base consonant. Start by mapping it.', FAINT)
    tools = [('⌕', 'grep', '-n "pre_tokenize" src/', '3 matches · 0.1s'),
             ('▤', 'read', 'src/tokenizer/pretok.py', '212 lines'),
             ('▤', 'read', 'tests/test_pretok.py', '88 lines'),
             ('◎', 'fetch', 'unicode.org/reports/tr29', '14.2 KB · 0.8s')]
    for i, (ic, fn, arg, res) in enumerate(tools):
        y = 8 + i
        t.segs(2, y, [('✓ ', LEAF_L), (ic + ' ', TURQ), (f'{fn:<6}', WHITE, True), (' ' + arg, FG)])
        t.rput(COLS - 3, y, res, DIM)
    t.segs(2, 13, [('☰ ', TURQ), ('plan', WHITE, True), ('  ', DIM), ('▰▰', TURQ), ('▱▱▱', FAINT), ('  2/5', DIM)])
    plan = [('✓', 'Map the current pre-tokenizer', DIM, LEAF_L),
            ('✓', 'Read UAX #29 grapheme-cluster rules', DIM, LEAF_L),
            ('◐', 'Write DevanagariPreTokenizer', WHITE, TURQ),
            ('○', 'Add tests for conjuncts, matras and the danda', FG, FAINT),
            ('○', 'Benchmark vs BPE baseline on FLORES-200 (npi)', FG, FAINT)]
    for i, (m, s, c, mc) in enumerate(plan):
        t.segs(4, 14 + i, [(m + ' ', mc, True), (s, c)])
    t.put(50, 16, '← carving now', TURQ)
    # stage
    t.box(1, 20, COLS - 2, 14, BORDER, title='◆ carving', rtitle='esc to interrupt')
    Y.draw(t, 4, 21, 'carve', frame)
    t.segs(40, 22, [('Carving ', TURQ, True), ('src/tokenizer/devanagari.py', WHITE)])
    t.put(40, 23, 'chiselling a new mani stone, line by line', DIM)
    p = 0.62 + 0.04 * (frame % 3)
    bw = 40
    t.put(40, 25, '━' * int(bw * p), TURQ); t.put(40 + int(bw * p), 25, '─' * (bw - int(bw * p)), FAINT)
    t.put(40 + bw + 2, 25, f'{int(140 * p)} / ~140 lines', DIM)
    t.segs(40, 29, [('+     ', LEAF_L), ('def split(self, text: str) -> list[str]:', FG)])
    t.segs(40, 30, [('+         ', LEAF_L), ('return GRAPHEME_RE.findall(text)', FG)])
    t.put(40, 26, f'00:1{2 + frame % 3} · 3.1k tokens', FAINT)
    t.segs(40, 28, [('+ ', LEAF_L), ('class DevanagariPreTokenizer:', FG)])
    prompt_box(t, 34, 'queue a follow-up…  (HAL is working — messages are queued)')
    t.put(3, 37, '⇧tab mode   esc stop   ctrl+o expand thoughts   ctrl+t toggle plan', FAINT)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  carving', DIM)], 'ctx ▰▰▱▱▱▱▱▱▱▱ 18%   01:04 ')
    return t


# ---------------------------------------------------------------- edit + permission
PYKW = {'def', 'return', 'if', 'self', 'import', 'from', 'class', 'for', 'in', 'not', 'None'}


def code(t, x, y, s, base=FG, bg=None):
    import re
    for tok in re.findall(r'"[^"]*"|\w+|\s+|[^\w\s]', s):
        if tok.startswith('"'):
            c = TEAL
        elif tok in PYKW:
            c = BLUE_L
        elif tok[0].isupper() and tok.isidentifier():
            c = TURQ
        else:
            c = base
        x = t.put(x, y, tok, c, bg)


def edit_permission(frame=0):
    R = 40
    t = Term(COLS, R)
    header(t)
    t.segs(2, 2, [('✓ ', LEAF_L), ('▱ ', TURQ), ('write ', WHITE, True), (' src/tokenizer/devanagari.py', FG)])
    t.rput(COLS - 3, 2, '+138 lines', LEAF_L)
    t.segs(2, 3, [('✓ ', LEAF_L), ('▱ ', TURQ), ('edit  ', WHITE, True), (' src/tokenizer/pretok.py', FG)])
    t.rput(COLS - 3, 3, '+4  −2', DIM)
    t.box(3, 4, COLS - 6, 12, BORDER)
    lines = [(' ', 40, '    def pre_tokenize(self, text: str) -> list[str]:'),
             ('-', 41, '        text = unicodedata.normalize("NFC", text)'),
             ('-', 42, '        return WHITESPACE_RE.split(text)'),
             ('+', 41, '        text = unicodedata.normalize("NFC", text)'),
             ('+', 42, '        if self.devanagari:'),
             ('+', 43, '            return DevanagariPreTokenizer().split(text)'),
             ('+', 44, '        return WHITESPACE_RE.split(text)'),
             (' ', 45, ''),
             (' ', 46, '    def __call__(self, text: str) -> list[str]:'),
             (' ', 47, '        return self.pre_tokenize(text)')]
    for i, (k, n, s) in enumerate(lines):
        y = 5 + i
        bg = ADD_BG if k == '+' else DEL_BG if k == '-' else None
        if bg:
            t.fill(4, y, COLS - 8, 1, bg)
        t.put(5, y, f'{n:>3}', DIM, bg)
        t.put(9, y, k if k != ' ' else ' ', LEAF_L if k == '+' else VIOLET_L, bg, True)
        code(t, 11, y, s, bg=bg)
    # permission
    t.box(1, 17, COLS - 2, 17, TURQ, title='◆ permission', tfg=TURQ)
    Y.draw(t, 4, 19, 'ask', frame)
    t.put(40, 19, 'HAL wants to run a shell command', WHITE, bold=True)
    cmd = '$ python scripts/bench.py --data flores200 --lang npi --tok bpe,deva'
    t.fill(40, 21, len(cmd) + 2, 1, PANEL)
    t.put(41, 21, cmd, FG, PANEL)
    t.put(40, 22, 'Runs locally. Reads data/flores200/, writes results/bench.json.', DIM)
    opts = ['Yes, run it', "Yes, and don't ask again for python scripts/bench.py", 'No — tell HAL what to do instead']
    for i, o in enumerate(opts):
        y = 24 + i
        if i == 0:
            t.fill(40, y, 60, 1, mix(NAVY, TURQ, .16))
            t.segs(40, y, [('❯ 1. ', TURQ, True), (o, WHITE, True)])
        else:
            t.segs(40, y, [(f'  {i + 1}. ', DIM), (o, FG)])
    t.put(40, 28, '↑↓ select   ⏎ confirm   esc cancel', FAINT)
    t.put(40, 30, 'sandbox: workspace-write · network: off', FAINT)
    prompt_box(t, 35, 'waiting for your answer above…', cursor=False)
    status(t, 39, [('◆ ', TURQ), ('ask mode', FG), ('  ·  waiting for permission', TURQ)], 'ctx ▰▰▰▱▱▱▱▱▱▱ 27%   02:31 ')
    return t


# ---------------------------------------------------------------- summit (subagents)
def summit(frame=0):
    R = 40
    t = Term(COLS, R)
    header(t)
    user_msg(t, 2, '/summit benchmark both tokenizers on FLORES-200, Belebele and the HAL news corpus')
    t.segs(2, 4, [('◆ ', TURQ), ('summit', WHITE, True), ('  sending 3 sherpas up in parallel — each gets its own context', DIM)])
    t.box(1, 6, COLS - 2, 26, BORDER, title='◆ summit', rtitle='▲ 8,848 m = done')
    # procedural mountain: solid half-block terrain with contour lines (brand: terrain textures)
    top, bot = 10, 29
    x0, x1, pk = 9, 73, 41

    def height(x):
        main = max(0.0, 1 - abs(x - pk) / 28) ** 1.25
        sub = 0.56 * max(0.0, 1 - abs(x - 61) / 12) ** 1.2
        sub2 = 0.40 * max(0.0, 1 - abs(x - 19) / 11) ** 1.2
        return min(1.0, max(main, sub, sub2))
    span = (bot - top) * 2  # half-rows
    surf = {}
    for x in range(x0 - 4, x1 + 6):
        h = height(x)
        if h <= 0.005:
            continue
        th = int(round((1 - h) * span))  # half-row index of surface from top
        ry, half = top + th // 2, th % 2
        surf[x] = ry + (1 if half else 0)
        for y in range(ry, bot + 1):
            lv = (bot - y) / (bot - top)
            col = mix(mix(NAVY, BLUE, 0.35), TEAL, lv * 0.9)
            if lv > 0.74:
                col = mix(col, WHITE, (lv - 0.74) * 2.6)
            if y == ry and half:
                t.put(x, y, '▄', col)
            else:
                t.fill(x, y, 1, 1, col)
                if (bot - y) % 4 == 2 and y > ry:
                    t.put(x, y, '─', mix(col, WHITE, 0.25), col)
    t.put(pk, surf[pk] - 1, '▲', WHITE, bold=True)
    t.put(pk + 1, surf[pk] - 2, '⚑', TURQ)
    for alt, lab in [(1.0, '8848'), (0.68, '6000'), (0.34, '3000'), (0.0, '   0')]:
        y = int(round(bot - alt * (bot - top)))
        t.put(2, y, lab + ' ┤', DIM)
    t.put(x0, bot + 1, '△ base camp', DIM)
    sher = [('s1', 'FLORES-200 · npi', 0.72 + frame * 0.03, 'reading flores.json', 'read'),
            ('s2', 'Belebele · npi', 0.46 + frame * 0.03, 'running bench.py (2/4)', 'chiya'),
            ('s3', 'HAL news corpus', 0.90 + frame * 0.03, 'writing summary', 'carve')]
    for (lab, ds, p, act, pose), side in zip(sher, (-1, 1, 1)):
        p = min(p, 0.97)
        xs = range(x0, pk + 1) if side < 0 else range(x1, pk - 1, -1)
        for x in xs:
            if height(x) >= p:
                break
        y = surf[x] - 4
        if side < 0:
            Y.mini(t, x - 8, y); t.put(x - 12, y + 1, lab, NAVY, TURQ, True)
        else:
            Y.mini(t, x + 1, y); t.put(x - 3, y + 1, lab, NAVY, TURQ, True)
    # legend
    lx = 82
    t.put(lx, 8, 'Sherpas', WHITE, bold=True)
    for i, (lab, ds, p, act, pose) in enumerate(sher):
        y = 10 + i * 6
        p = min(p, 0.99)
        Y.mini(t, lx - 3, y)
        t.put(lx + 6, y, lab, NAVY, TURQ, True)
        t.put(lx + 9, y, ds, FG)
        t.segs(lx + 6, y + 1, [('▲ ', TURQ), (f'{int(p * 8848):,} m', WHITE, True)])
        bw = 22
        t.put(lx + 6, y + 2, '━' * int(bw * p), TURQ); t.put(lx + 6 + int(bw * p), y + 2, '─' * (bw - int(bw * p)), FAINT)
        t.put(lx + 6, y + 3, Y.POSES[pose]['verb'].lower(), CYAN)
        t.put(lx + 6, y + 4, act[:23], DIM)
    prompt_box(t, 33, 'queue a follow-up…')
    t.put(3, 36, 'tab focus a sherpa   ctrl+k stop one   esc stop all', FAINT)
    status(t, 39, [('◆ ', TURQ), ('3 sherpas climbing', FG), ('  ·  01:47  ·  22.4k tokens', DIM)], 'ctx ▰▰▰▱▱▱▱▱▱▱ 31% ')
    return t


# ---------------------------------------------------------------- done
def done(frame=0):
    R = 38
    t = Term(COLS, R)
    header(t)
    t.segs(2, 2, [('✓ ', LEAF_L), ('▲ ', TURQ), ('summit', WHITE, True), ('  3 sherpas · 3m 12s', DIM)])
    t.segs(4, 3, [('✓ s1 ', LEAF_L), ('FLORES-200', DIM), ('    ✓ s2 ', LEAF_L), ('Belebele', DIM), ('    ✓ s3 ', LEAF_L), ('HAL news corpus', DIM)])
    t.box(1, 5, COLS - 2, 16, TURQ, title='▲ Summit reached', tfg=TURQ, rtitle='3m 12s · 48.3k tokens')
    Y.draw(t, 4, 7, 'summit', frame)
    tx = 40
    t.segs(tx, 7, [('Devanagari pre-tokenizer added and benchmarked.', WHITE, True)])
    t.segs(tx, 8, [('3 files changed  ', DIM), ('+214', LEAF_L), (' −12', VIOLET_L), ('   ·   41 tests passed', DIM)])
    hdr = f"{'tokenizer':<22}{'fertility ↓':>12}{'chars/tok ↑':>13}{'speed':>9}"
    t.put(tx, 10, hdr, DIM)
    t.hline(tx, 11, len(hdr), FAINT)
    t.put(tx, 12, f"{'bpe (baseline)':<22}{'2.41':>12}{'3.12':>13}{'1.00×':>9}", FG)
    t.segs(tx, 13, [(f"{'+ devanagari pretok':<22}", WHITE, True), (f"{'1.87':>12}", TURQ, True), (f"{'4.03':>13}", TURQ, True), (f"{'0.96×':>9}", FG)])
    t.put(tx, 15, 'FLORES-200 devtest · npi_Deva · 1,012 sentences', FAINT)
    t.put(tx, 17, 'sample numbers for the mockup', FAINT)
    msg = ['Keeping conjuncts and vowel signs attached to their base consonant cuts fertility',
           'from 2.41 to 1.87 tokens per word. It runs about 4% slower, mostly from the grapheme',
           'regex; compiling it once per instance should win most of that back. Want me to?']
    for i, m in enumerate(msg):
        t.put(2, 22 + i, m, FG)
    t.segs(2, 26, [('Files  ', DIM), ('src/tokenizer/devanagari.py', TURQ), ('  ·  ', FAINT), ('src/tokenizer/pretok.py', TURQ), ('  ·  ', FAINT), ('results/bench.json', TURQ)])
    prompt_box(t, 33, 'Ask HAL to build, fix or explain something…')
    status(t, 37, [('◆ ', TURQ), ('ask mode', FG), ('  ·  idle', DIM)], 'ctx ▰▰▰▰▱▱▱▱▱▱ 38%   ◆ yeti on ')
    return t


# ---------------------------------------------------------------- mascot sheet
def sheet(frame=0):
    cw, chh = 37, 17
    R = 4 * chh + 4
    t = Term(COLS, R)
    t.segs(2, 1, [('◆ The Yeti', WHITE, True), ('  — one animation per harness function · truecolor half-block pixels', DIM)])
    for i, k in enumerate(Y.ORDER):
        P = Y.POSES[k]
        cx, cy = 1 + (i % 3) * cw, 3 + (i // 3) * chh
        t.box(cx, cy, cw - 1, chh - 1, BORDER, title=P['fn'], tfg=TURQ)
        Y.draw(t, cx + 2, cy + 1, k, frame)
        sp = '◐◓◑◒'[frame % 4]
        t.segs(cx + 2, cy + 13, [(sp + ' ', TURQ), (P['verb'] + '…', WHITE, True)])
        t.put(cx + 2, cy + 14, P['blurb'][:cw - 5], DIM)
    return t


if __name__ == '__main__':
    import os
    os.makedirs(OUT, exist_ok=True)
    which = sys.argv[1:] or ['boot', 'home', 'session', 'edit', 'summit', 'done', 'sheet']
    if 'boot' in which:
        frames = [0.12, 0.35, 0.6, 1.6]
        imgs = [boot_frame(f).render(size=14, chrome=False) for f in frames]
        w, h = imgs[0].size
        strip = Term(1, 1)  # unused
        from PIL import ImageDraw, ImageFont
        gap = 24
        comp = Image.new('RGB', (w * 2 + gap * 3, h * 2 + gap * 3 + 60), NAVY)
        d = ImageDraw.Draw(comp)
        fnt = ImageFont.truetype(POP, 22)
        for i, (im, f) in enumerate(zip(imgs, frames)):
            x = gap + (i % 2) * (w + gap); y = gap + 40 + (i // 2) * (h + gap)
            comp.paste(im, (x, y))
            d.text((x, y - 32), f't = {f:.2f}s', font=fnt, fill=TURQ)
        boot_frame(1.6).render(title='hal').save(OUT + '01_boot_final.png')
        frame_window(comp, 'hal — boot sequence (1s spin)', 26, 64).save(OUT + '01_boot_sequence.png')
    for name, fn in [('home', home), ('session', session), ('edit', edit_permission), ('summit', summit), ('done', done), ('sheet', sheet)]:
        if name in which:
            fn(0).render(title='hal — ' + CWD).save(OUT + {'home': '02_home', 'session': '03_working', 'edit': '04_edit_permission',
                                                           'summit': '05_summit_subagents', 'done': '06_summit_done', 'sheet': '07_yeti_sheet'}[name] + '.png')
