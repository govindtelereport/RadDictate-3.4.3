"""Generate RadDictate tray icons (microphone + ECG trace).

Run from the repo root:  python3 scripts/gen_tray_icons.py
Requires Pillow. Writes 64x64 PNGs into src-tauri/resources/.
"""
from pathlib import Path
from PIL import Image, ImageDraw

S = 512          # supersampled canvas (downscaled to 64)
OUT = Path(__file__).resolve().parent.parent / "src-tauri" / "resources"
W = 30           # stroke width on the 512 canvas


def line(d, pts, color, w=W):
    d.line(pts, fill=color, width=w, joint="curve")
    for x, y in (pts[0], pts[-1]):
        d.ellipse((x - w / 2, y - w / 2, x + w / 2, y + w / 2), fill=color)


def mic(d, color):
    # capsule
    d.rounded_rectangle((192, 20, 320, 212), radius=64, outline=color, width=W)
    # holder arc (lower half of a circle under the capsule)
    d.arc((124, 84, 388, 330), start=0, end=180, fill=color, width=W)
    for x in (124 + 0, 388 - 0):
        pass
    for x in (141, 371):
        d.ellipse((x - W / 2, 207 - W / 2, x + W / 2, 207 + W / 2), fill=color)


def ecg(d, color, y=448):
    pts = [(20, y), (150, y), (186, y - 56), (222, y + 50), (262, y - 62),
           (300, y), (492, y)]
    line(d, pts, color)


def ecg_wave(d, color):
    y = 256
    pts = [(24, y), (110, y), (140, y - 90), (178, y + 90), (216, y - 150),
           (252, y + 150), (284, y), (330, y), (350, y - 60), (380, y + 60),
           (404, y), (488, y)]
    line(d, pts, color)


def warning_badge(d, fg, bg):
    cx, cy, r = 400, 400, 100
    d.ellipse((cx - r, cy - r, cx + r, cy + r), fill=fg)
    d.rounded_rectangle((cx - 15, cy - 62, cx + 15, cy + 12), radius=14, fill=bg)
    d.ellipse((cx - 17, cy + 30, cx + 17, cy + 64), fill=bg)


def canvas():
    im = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    return im, ImageDraw.Draw(im)


def save(im, name):
    im.resize((64, 64), Image.LANCZOS).save(OUT / name)


def glyph_idle(color):
    im, d = canvas()
    mic(d, color)
    ecg(d, color)
    return im


def glyph_warning(color, bg_hole):
    # mic + ECG with a "cut-out" so the badge reads clearly
    im, d = canvas()
    mic(d, color)
    ecg(d, color)
    d.ellipse((400 - 122, 400 - 122, 400 + 122, 400 + 122), fill=(0, 0, 0, 0))
    warning_badge(d, color, bg_hole)
    # punch the "!" out of the badge
    return im


def disc(bg, kind, glyph_color):
    im, d = canvas()
    d.ellipse((8, 8, S - 8, S - 8), fill=bg)
    g = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    gd = ImageDraw.Draw(g)
    if kind == "rec":
        # scale the mic+ecg glyph into the disc
        mic(gd, glyph_color)
        ecg(gd, glyph_color)
    else:
        ecg_wave(gd, glyph_color)
    g = g.resize((int(S * 0.70), int(S * 0.70)), Image.LANCZOS)
    im.alpha_composite(g, ((S - g.width) // 2, (S - g.height) // 2))
    return im


WHITE = (255, 255, 255, 255)
BLACK = (0, 0, 0, 255)
TEAL = (14, 124, 143, 255)

# dark taskbar -> light icons; light taskbar -> dark icons
save(glyph_idle(WHITE), "tray_idle.png")
save(glyph_idle(BLACK), "tray_idle_dark.png")
save(glyph_warning(WHITE, (0, 0, 0, 0)), "tray_idle_warning.png")
save(glyph_warning(BLACK, (0, 0, 0, 0)), "tray_idle_warning_dark.png")
save(disc(WHITE, "rec", BLACK), "tray_recording.png")
save(disc(BLACK, "rec", WHITE), "tray_recording_dark.png")
save(disc(WHITE, "wave", BLACK), "tray_transcribing.png")
save(disc(BLACK, "wave", WHITE), "tray_transcribing_dark.png")
# coloured set (used by the "colored" theme)
save(glyph_idle(TEAL), "tray_colored.png")
save(disc(TEAL, "rec", WHITE), "recording.png")
save(disc(TEAL, "wave", WHITE), "transcribing.png")
print("tray icons written to", OUT)
