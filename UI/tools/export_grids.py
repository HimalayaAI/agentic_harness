"""Export the reference renderer's character grids as test fixtures.

The reference code in UI/hal-cli-ui/reference stays untouched: this script
loads it with the font paths redirected (it hard-codes Ubuntu paths), runs
every screen function and frame, and writes what `Term` holds (characters,
colours, bold) instead of a PNG. The Rust snapshot tests compare against
these files.

  python UI/tools/export_grids.py --fonts DIR_WITH_POPPINS --out crates/hal-tui/tests/grids

Needs numpy, pillow and fonttools. DejaVu is looked up in the usual system
font directories; Poppins (Bold, Medium) in --fonts.
"""
import argparse
import glob
import gzip
import json
import os
import sys
import types

HERE = os.path.dirname(os.path.abspath(__file__))
REF = os.path.join(HERE, '..', 'hal-cli-ui', 'reference')


def find_font(name, extra):
    for d in [extra, '/usr/share/fonts/truetype/dejavu', '/usr/share/fonts/TTF', '/usr/share/fonts/dejavu',
              '/Library/Fonts', os.path.expanduser('~/.local/share/fonts')]:
        if d and os.path.exists(os.path.join(d, name)):
            return os.path.join(d, name)
    hits = glob.glob(f'/usr/share/fonts/**/{name}', recursive=True)
    if hits:
        return hits[0]
    sys.exit(f'font not found: {name} (pass --fonts DIR)')


def load_reference(fonts):
    """Import engine.py with redirected font paths, then the rest normally."""
    src = open(os.path.join(REF, 'engine.py'), encoding='utf-8').read()
    paths = {
        "'/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf'": find_font('DejaVuSansMono.ttf', fonts),
        "'/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf'": find_font('DejaVuSansMono-Bold.ttf', fonts),
        "'/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf'": find_font('DejaVuSans.ttf', fonts),
        "'/usr/share/fonts/truetype/google-fonts/Poppins-Medium.ttf'": find_font('Poppins-Medium.ttf', fonts),
        "'/usr/share/fonts/truetype/google-fonts/Poppins-Bold.ttf'": find_font('Poppins-Bold.ttf', fonts),
    }
    for old, new in paths.items():
        assert old in src, f'reference engine.py changed: {old}'
        src = src.replace(old, repr(new))
    mod = types.ModuleType('engine')
    mod.__file__ = os.path.join(REF, 'engine.py')
    exec(compile(src, mod.__file__, 'exec'), mod.__dict__)
    sys.modules['engine'] = mod
    sys.path.insert(0, REF)
    import screens  # noqa: E402
    import screens2  # noqa: E402
    import sprites  # noqa: E402
    return mod, screens, screens2, sprites


def hexc(c):
    return None if c is None else '#%02X%02X%02X' % tuple(c)


def grid(t):
    """Term -> {cols, rows, bg, rows: [[ch, fg, bg|null, bold], …] run-length per row, overlays}."""
    out = []
    for row in t.g:
        runs = []
        for ch, fg, bg, bold in row:
            key = (hexc(fg), hexc(bg), bool(bold))
            if runs and (runs[-1][1], runs[-1][2], runs[-1][3]) == key:
                runs[-1][0] += ch
            else:
                runs.append([ch, *key])
        out.append(runs)
    ov = [[c, r, text, hexc(fg)] for c, r, text, fg, _font, _sc in t.overlays]
    return {'cols': t.cols, 'rows': t.rows, 'bg': hexc(t.bg), 'grid': out, 'overlays': ov}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--fonts', default=None, help='directory with Poppins-Bold.ttf / Poppins-Medium.ttf')
    ap.add_argument('--out', required=True)
    a = ap.parse_args()
    engine, screens, screens2, Y = load_reference(a.fonts)
    os.makedirs(a.out, exist_ok=True)
    data = {}
    core = [('02_home', screens.home), ('03_working', screens.session), ('04_edit_permission', screens.edit_permission),
            ('05_summit_subagents', screens.summit), ('06_summit_done', screens.done)]
    for name, fn in core:
        for f in range(6):
            data[f'{name}.f{f}'] = grid(fn(f))
    for name, _title, _feats, fn in screens2.SCREENS:
        for f in (range(6) if name == '33_yeti_sheet' else range(1)):
            data[f'{name}.f{f}'] = grid(fn(f))
    for i in range(41):
        data[f'01_boot.t{i:02d}'] = grid(screens.boot_frame(i / 25))
    # Building blocks for the port: sprite pixels per pose/frame, the
    # wordmark, the logo mask.
    sprites = {}
    for k in Y.ORDER + Y.ORDER2:
        n = max(6, Y.POSES[k]['n'])
        sprites[k] = []
        for f in range(n):
            c = Y.pose_canvas(k, f)
            sprites[k].append({'px': [[hexc(p) for p in row] for row in c.px],
                               'labels': [[x, y, s, hexc(fg), hexc(bg)] for x, y, s, fg, bg in c.text]})
    mini = Y.Canvas(8, 8)
    mini.stamp(Y.MINI, 0, 0)
    sprites['_mini'] = [{'px': [[hexc(p) for p in row] for row in mini.px], 'labels': []}]
    mask = screens.LOGO
    extra = {'wordmark': screens.WORD,
             'poses': {k: {kk: vv for kk, vv in v.items()} for k, v in Y.POSES.items()},
             'order': Y.ORDER, 'order2': Y.ORDER2}
    with gzip.open(os.path.join(a.out, 'screens.json.gz'), 'wt', encoding='utf-8') as f:
        json.dump(data, f, ensure_ascii=False, separators=(',', ':'))
    with gzip.open(os.path.join(a.out, 'sprites.json.gz'), 'wt', encoding='utf-8') as f:
        json.dump(sprites, f, separators=(',', ':'))
    with open(os.path.join(a.out, 'extra.json'), 'w', encoding='utf-8') as f:
        json.dump(extra, f, ensure_ascii=False, indent=1)
    # Logo point cloud inputs: the boolean mask, row strings of 0/1.
    from logo3d import load_mask
    m = load_mask(os.path.join(REF, '..', 'assets', 'hal_logo.png'))
    with open(os.path.join(a.out, 'logo_mask.txt'), 'w') as f:
        f.write('\n'.join(''.join('1' if v else '0' for v in row) for row in m) + '\n')
    print(f'{len(data)} grids, {len(sprites)} sprite sets -> {a.out}')
    del mask


if __name__ == '__main__':
    main()
