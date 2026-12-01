from screens import *
from PIL import Image
def save(frames, path, durs):
    pal = frames[-1].convert('P', palette=Image.ADAPTIVE, colors=128)
    fr = [f.quantize(palette=pal, dither=Image.Dither.NONE) for f in frames]
    fr[0].save(path, save_all=True, append_images=fr[1:], duration=durs, loop=0, optimize=True)
# boot: 1.6s at 25fps, then hold, then cut to home
ts = [i / 25 for i in range(41)]
frames = [boot_frame(t).render(size=14, title='hal', margin=28) for t in ts]
home_im = home(0).render(size=14, title='hal — ' + CWD, margin=28)
home_im = home_im.resize(frames[0].size)
save(frames + [home_im], OUT + 'boot.gif', [40] * 40 + [900, 1800])
# yeti sheet animation
from screens2 import yeti_sheet
fr = [yeti_sheet(f).render(size=11, title='hal — the yeti', margin=24) for f in range(6)]
save(fr, OUT + 'yeti_animations.gif', [260] * 6)
# working screen stage loop
fr = [session(f).render(size=14, title='hal — ' + CWD, margin=28) for f in range(6)]
save(fr, OUT + 'working.gif', [260] * 6)
