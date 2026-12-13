"""Films Odnu's 30-second demo video from a recording made by record.py.

Three scenes, each encoded on its own with the same settings, then joined: the title
(odnu turns to undo), the session (the recorded TUI, with captions and the keys
pressed), and the end (the install line). Colours and fonts are odnu.dev's: the fonts
are made from site/fonts for the run, and nothing is installed.

    python3 scripts/demo/film/film.py recording.json odnu-demo.mp4
    python3 scripts/demo/film/film.py recording.json --stills 12.5 18.4

--stills draws single frames, at seconds into the video, as PNGs in the working folder.
Needs ffmpeg, the DejaVu fonts, and pip install cairocffi fonttools brotli.
"""

import atexit
import bisect
import importlib
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

REPO = Path(__file__).resolve().parents[3]
WORK = Path(tempfile.mkdtemp(prefix="odnu-film-"))
atexit.register(shutil.rmtree, WORK, True)

# Static instances of odnu.dev's variable fonts, each a family of its own, so that
# cairo can ask fontconfig for them by name.
FACES = [
    ("martian-mono.woff2", "Film Mono", {"wght": 400, "wdth": 87.5}),
    ("martian-mono.woff2", "Film Mono Bold", {"wght": 700, "wdth": 87.5}),
    ("martian-mono.woff2", "Film Mark", {"wght": 800, "wdth": 112.5}),
    ("instrument-sans.woff2", "Film Sans", {"wght": 400, "wdth": 100}),
    ("instrument-sans.woff2", "Film Sans Semibold", {"wght": 600, "wdth": 84}),
]


def make_fonts():
    for source, family, axes in FACES:
        font = TTFont(REPO / "site/fonts" / source)
        font.flavor = None
        font = instancer.instantiateVariableFont(font, axes)
        names = font["name"]
        for rec in list(names.names):
            if rec.nameID in (1, 2, 3, 4, 6, 16, 17, 21, 22, 25):
                names.removeNames(nameID=rec.nameID)
        for name_id, value in (
            (1, family),
            (2, "Regular"),
            (3, family + ";film"),
            (4, family),
            (6, family.replace(" ", "")),
        ):
            names.setName(value, name_id, 3, 1, 0x409)
        font["OS/2"].usWeightClass = 400
        font["OS/2"].fsSelection = (font["OS/2"].fsSelection & ~0b1100001) | 0b1000000
        font["head"].macStyle = 0
        font.save(WORK / (family.replace(" ", "-") + ".ttf"))
    conf = WORK / "fonts.conf"
    conf.write_text(
        '<?xml version="1.0"?><!DOCTYPE fontconfig SYSTEM "fonts.dtd"><fontconfig>'
        '<include ignore_missing="yes">/etc/fonts/fonts.conf</include>'
        f"<dir>{WORK}</dir><cachedir>{WORK}/cache</cachedir></fontconfig>"
    )
    os.environ["FONTCONFIG_FILE"] = str(conf)


make_fonts()

# fontconfig has to know the fonts first, so cairo is loaded only now
cairo = importlib.import_module("cairocffi")

WIDTH, HEIGHT, FPS = 1920, 1080, 30

BG, TERM, PANEL, RULE, RULE2 = "#0A0C0F", "#0C0F13", "#0F1318", "#1E242C", "#2A313B"
TEXT, BRIGHT, DIM, UNDO = "#C9D1D9", "#E6EDF3", "#838D9A", "#FFB547"
GREEN, RED, YELLOW = "#7EE787", "#FF7B72", "#E3B341"
CYAN, BLUE, MAGENTA = "#56D4DD", "#79C0FF", "#D2A8FF"
# The xterm colours pyte reports, as odnu.dev's terminal theme shows them.
FG = {
    "default": TEXT,
    "7f7f7f": DIM,
    "00cd00": GREEN,
    "00cdcd": CYAN,
    "cd0000": RED,
    "cdcd00": YELLOW,
    "e5e5e5": BRIGHT,
    "0000ee": BLUE,
    "cd00cd": MAGENTA,
}
BGS = {"262626": "#161C24", "303030": "#19202A", "444444": "#232C38"}

MONO, MONO_B, MARK = "Film Mono", "Film Mono Bold", "Film Mark"
SANS, SANS_SB = "Film Sans", "Film Sans Semibold"
FALLBACK = "DejaVu Sans Mono"  # for the marks Martian Mono lacks, as on odnu.dev
COVERED = set(TTFont(WORK / "Film-Mono.ttf").getBestCmap())

TITLE_LEN, END_LEN, FADE = 3.6, 5.0, 0.3

# What the session says, and when: seconds into the recording.
CAPTIONS = [
    (0.0, 8.45, "An agent works in your repo."),
    (8.45, 10.85, "Its next turn breaks the tests."),
    (10.85, 14.25, "Odnu keeps every turn as a diff."),
    (14.25, 16.65, "One key undoes that turn."),
    (16.65, 99.0, "The tests pass again, and the first turn stays."),
]


def rgb(h, a=1.0):
    h = h.lstrip("#")
    return (int(h[0:2], 16) / 255, int(h[2:4], 16) / 255, int(h[4:6], 16) / 255, a)


def ease(x):
    x = min(1.0, max(0.0, x))
    return 1 - (1 - x) ** 3


def bezier(p1x, p1y, p2x, p2y):
    """CSS cubic-bezier timing: the progress at a point in time."""

    def at(t, a, b):
        return 3 * a * t * (1 - t) ** 2 + 3 * b * t * t * (1 - t) + t**3

    def f(x):
        if x <= 0 or x >= 1:
            return min(1.0, max(0.0, x))
        lo, hi = 0.0, 1.0
        for _ in range(40):
            mid = (lo + hi) / 2
            if at(mid, p1x, p2x) < x:
                lo = mid
            else:
                hi = mid
        return at((lo + hi) / 2, p1y, p2y)

    return f


FLIP = bezier(0.2, 0.8, 0.2, 1)  # the flip on odnu.dev


def round_rect(ctx, x, y, w, h, r):
    ctx.new_sub_path()
    ctx.arc(x + w - r, y + r, r, -math.pi / 2, 0)
    ctx.arc(x + w - r, y + h - r, r, 0, math.pi / 2)
    ctx.arc(x + r, y + h - r, r, math.pi / 2, math.pi)
    ctx.arc(x + r, y + r, r, math.pi, 3 * math.pi / 2)
    ctx.close_path()


def font(ctx, family, size, bold=False):
    weight = cairo.FONT_WEIGHT_BOLD if bold else cairo.FONT_WEIGHT_NORMAL
    ctx.select_font_face(family, cairo.FONT_SLANT_NORMAL, weight)
    ctx.set_font_size(size)


def width(ctx, s):
    return ctx.text_extents(s)[4]


def word_width(ctx, word, size):
    font(ctx, MARK, size)
    return sum(width(ctx, ch) for ch in word) - (len(word) - 1) * 0.045 * size


def wordmark(ctx, word, size, cx, base, sx=1.0):
    """The wordmark, set as odnu.dev sets it: Martian Mono 800, tracked in, centred on
    `cx` and squeezed to `sx` of its width for the flip."""
    w = word_width(ctx, word, size)
    ctx.save()
    ctx.translate(cx, base)
    ctx.scale(max(sx, 0.001), 1)
    x = -w / 2
    for ch in word:
        ctx.move_to(x, 0)
        ctx.show_text(ch)
        x += width(ctx, ch) - 0.045 * size
    ctx.restore()


# The Odnu mark: a block cursor that has jumped back four places, leaving a trail that
# is dimmer the older it is. These are its colours, cursor first.
TRAIL = ["#ffb000", "#a77404", "#6b4c07", "#46320a"]


def rewind_mark(ctx, x, base, h, jumps, cursor=True):
    """The mark, `h` tall and sitting on `base`, drawn as the logo directions draw it
    (four bars in 48 by 24). The cursor starts at the right end and has made `jumps` of
    its three jumps back; each place it left dims a step at every jump after. At three
    it is the logo. `cursor` False hides the cursor, for a blink."""
    unit = 2 * h / 48
    at = 3 - jumps
    for place in range(4):
        if place < at or place == at and not cursor:
            continue
        ctx.rectangle(x + place * 12.5 * unit, base - h, 10.5 * unit, h)
        ctx.set_source_rgba(*rgb(TRAIL[place - at]))
        ctx.fill()


def lockup(ctx, word, colour, size, cx, base, jumps, sx=1.0, cursor=True):
    """The mark beside the wordmark, centred together on `cx`: the mark as tall as the
    lowercase letters, on their baseline, as in the site's header."""
    font(ctx, MARK, size)
    h = ctx.text_extents("x")[3]
    gap = 0.43 * size
    w = word_width(ctx, word, size)
    left = cx - (2 * h + gap + w) / 2
    rewind_mark(ctx, left, base, h, jumps, cursor)
    ctx.set_source_rgba(*rgb(colour))
    wordmark(ctx, word, size, left + 2 * h + gap + w / 2, base, sx)


class Window:
    """The terminal window, and the recorded screen inside it."""

    def __init__(self, cols, rows):
        self.cols, self.rows = cols, rows
        self.x, self.y, self.w = 60, 36, 1800
        self.bar, pad_x, pad_y = 60, 22, 14
        self.cw = (self.w - 2 * pad_x) / cols
        self.fs = self.cw / 0.65  # Martian Mono is 0.65em wide at this width
        self.lh = round(self.fs * 1.28, 2)
        self.h = self.bar + 2 * pad_y + rows * self.lh
        self.gx = self.x + pad_x
        self.gy = self.y + self.bar + pad_y
        self.glyphs = {}
        probe = cairo.Context(cairo.ImageSurface(cairo.FORMAT_RGB24, 8, 8))
        font(probe, MONO, self.fs)
        asc, desc = probe.font_extents()[:2]
        self.base = (self.lh - (asc + desc)) / 2 + asc

    @property
    def bottom(self):
        return self.y + self.h

    def glyph(self, ctx, family, bold, ch):
        key = (family, bold, ch)
        if key not in self.glyphs:
            font(ctx, family, self.fs, bold)
            sf = ctx.get_scaled_font()
            index = sf.text_to_glyphs(0, 0, ch, False)[0][0]
            self.glyphs[key] = (index, sf.glyph_extents([(index, 0, 0)])[4])
        return self.glyphs[key]

    def chrome(self, ctx):
        round_rect(ctx, self.x, self.y, self.w, self.h, 18)
        ctx.set_source_rgba(*rgb(TERM))
        ctx.fill_preserve()
        ctx.set_line_width(1.5)
        ctx.set_source_rgba(*rgb(RULE))
        ctx.stroke()
        ctx.rectangle(self.x + 1, self.y + self.bar, self.w - 2, 1.5)
        ctx.fill()
        base = self.y + self.bar / 2 + 24 * 0.36
        font(ctx, MONO_B, 24)
        ctx.set_source_rgba(*rgb(BRIGHT))
        ctx.move_to(self.x + 24, base)
        ctx.show_text("odnu")
        lead = width(ctx, "odnu")
        font(ctx, MONO, 24)
        ctx.set_source_rgba(*rgb(DIM))
        ctx.move_to(self.x + 24 + lead, base)
        ctx.show_text(" in ~/tasks")

    def screen(self, ctx, lines, cursor):
        cw, lh = self.cw, self.lh
        for y, row in enumerate(lines):
            x = 0
            while x < self.cols:
                b = row[x][2]
                end = x
                while end < self.cols and row[end][2] == b:
                    end += 1
                if b != "default":
                    ctx.set_source_rgba(*rgb(BGS.get(b, "#" + b)))
                    left, top = self.gx + x * cw, self.gy + y * lh
                    ctx.rectangle(left, top, (end - x) * cw + 0.5, lh + 0.5)
                    ctx.fill()
                x = end
        groups = {}
        for y, row in enumerate(lines):
            top = self.gy + y * lh
            for x, (ch, fg, _bg, bold, _it, _ul, _rev) in enumerate(row):
                if not ch or ch == " ":
                    continue
                colour = FG.get(fg, "#" + fg if len(fg) == 6 else TEXT)
                if bold and fg == "default":
                    colour = BRIGHT
                left = self.gx + x * cw
                if ch == "│":  # rules run the full height of the line, as in a terminal
                    plain = fg in ("default", "7f7f7f")
                    ctx.set_source_rgba(*rgb(RULE2 if plain else colour))
                    ctx.rectangle(left + cw / 2 - 0.75, top, 1.5, lh + 0.5)
                    ctx.fill()
                    continue
                if ch == "▌":
                    ctx.set_source_rgba(*rgb(colour))
                    ctx.rectangle(left, top, cw * 0.5, lh + 0.5)
                    ctx.fill()
                    continue
                if ord(ch[0]) in COVERED:
                    family, fb = (MONO_B if bold else MONO), False
                else:
                    family, fb = FALLBACK, bool(bold)
                index, adv = self.glyph(ctx, family, fb, ch[0])
                gx = left + (cw - adv) / 2 if family == FALLBACK else left
                groups.setdefault((family, fb, colour), []).append(
                    (index, gx, top + self.base)
                )
        for (family, fb, colour), glyphs in groups.items():
            font(ctx, family, self.fs, fb)
            ctx.set_source_rgba(*rgb(colour))
            ctx.show_glyphs(glyphs)
        cx, cy, hidden = cursor
        if not hidden and 0 <= cx < self.cols and 0 <= cy < self.rows:
            ctx.set_source_rgba(*rgb(TEXT, 0.85))
            ctx.rectangle(self.gx + cx * cw + 1, self.gy + cy * lh + 2, cw - 2, lh - 4)
            ctx.fill()

    def highlight(self, ctx, c0, c1, alpha):
        """An amber ring around the bottom line's message: the undo landing."""
        x0, x1 = self.gx + (c0 - 0.7) * self.cw, self.gx + (c1 + 1.7) * self.cw
        y0 = self.gy + (self.rows - 1) * self.lh - 3
        round_rect(ctx, x0, y0, x1 - x0, self.lh + 6, 9)
        ctx.set_source_rgba(*rgb(UNDO, 0.11 * alpha))
        ctx.fill_preserve()
        ctx.set_line_width(2)
        ctx.set_source_rgba(*rgb(UNDO, 0.6 * alpha))
        ctx.stroke()


def keycap(ctx, x, mid, label, alpha, size=34):
    """A key, drawn as odnu.dev draws one: amber on dark, with a deeper bottom edge."""
    font(ctx, MONO_B, size)
    w = max(width(ctx, label) + 34, size * 1.55)
    h = size * 1.62
    y = mid - h / 2
    round_rect(ctx, x, y, w, h, 10)
    ctx.set_source_rgba(*rgb("#161C24", alpha))
    ctx.fill_preserve()
    ctx.set_line_width(2)
    ctx.set_source_rgba(*rgb("#6B4F1F", alpha))
    ctx.stroke()
    ctx.rectangle(x + 8, y + h - 2, w - 16, 3)
    ctx.fill()
    ctx.set_source_rgba(*rgb(UNDO, alpha))
    ctx.move_to(x + (w - width(ctx, label)) / 2, mid + size * 0.36)
    ctx.show_text(label)
    return w


class Film:
    def __init__(self, recording):
        self.lines = [[tuple(c) for c in line] for line in recording["lines"]]
        self.frames = recording["frames"]  # [time, line ids, cursor]
        self.times = [f[0] for f in self.frames]
        self.window = Window(recording["cols"], recording["rows"])
        events = recording["events"]
        self.session_len = next(t for t, kind, _ in events if kind == "end")
        # Keys shown beside the captions; q only goes back, so it isn't.
        self.keys = [(t, v) for t, kind, v in events if kind == "key" and v != "q"]
        self.flashes = self.find_flashes()
        self.scenes = [
            ("title", TITLE_LEN),
            ("session", self.session_len),
            ("end", END_LEN),
        ]

    def find_flashes(self):
        """When the bottom line says a turn was undone: start, end, columns."""
        spans, on = [], None
        for t, ids, _ in self.frames:
            line = "".join(c[0] for c in self.lines[ids[-1]])
            if line.strip().startswith("undid"):
                if on is None:
                    cols = [x for x, ch in enumerate(line) if ch != " "]
                    on = [t, 1e9, cols[0], cols[-1]]
            elif on is not None:
                on[1] = t
                spans.append(on)
                on = None
        return spans + ([on] if on else [])

    # Each scene gives what it draws at a time: a key, which is the same for frames
    # that look the same, a function that draws it, and how far it has faded in.

    def title(self, t):
        # The cursor beside the name jumps back three places, leaving the mark; then
        # odnu turns to undo, and the line comes in.
        jumps = sum(t >= at for at in (0.45, 0.62, 0.79))
        flip = FLIP((t - 0.95) / 0.7)
        line = ease((t - 1.55) / 0.45)
        fade = 1 - ease((t - (TITLE_LEN - FADE)) / FADE)
        key = ("title", jumps, round(flip, 4), round(line, 3), round(fade, 3))

        def draw(ctx):
            angle = flip * math.pi
            word, colour = ("odnu", BRIGHT) if angle < math.pi / 2 else ("undo", UNDO)
            sx = abs(math.cos(angle))
            lockup(ctx, word, colour, 230, WIDTH / 2, 540, jumps, sx)
            font(ctx, SANS_SB, 66)
            s = "Every agent turn, a diff you can keep or undo."
            ctx.set_source_rgba(*rgb(BRIGHT, line))
            ctx.move_to(WIDTH / 2 - width(ctx, s) / 2, 720 + (1 - line) * 10)
            ctx.show_text(s)

        return key, draw, fade

    def session(self, t):
        i = max(0, bisect.bisect_right(self.times, t) - 1)
        _, ids, cursor = self.frames[i]
        end = self.session_len - FADE
        fade = min(ease(t / FADE), 1 - ease((t - end) / FADE))
        caps = []
        for a, b, s in CAPTIONS:
            alpha = 1 - ease((t - (b - 0.22)) / 0.22)
            if a > 0:
                alpha = min(alpha, ease((t - a) / 0.22))
            if alpha > 0.001:
                keys = tuple(
                    (label, round(ease((t - kt) / 0.2), 3))
                    for kt, label in self.keys
                    if a <= kt < b and kt <= t
                )
                caps.append((s, round(alpha, 3), keys))
        flash = None
        for a, b, c0, c1 in self.flashes:
            if a <= t < b + 0.2:
                flash = (
                    c0,
                    c1,
                    round(min(ease((t - a) / 0.25), 1 - ease((t - b) / 0.2)), 3),
                )
        key = ("session", i, tuple(caps), round(fade, 3), flash)

        def draw(ctx):
            w = self.window
            w.chrome(ctx)
            w.screen(ctx, [self.lines[n] for n in ids], cursor)
            if flash:
                w.highlight(ctx, *flash)
            mid = w.bottom + (HEIGHT - w.bottom) / 2 + 2
            for s, alpha, keys in caps:
                font(ctx, SANS_SB, 60)
                ctx.set_source_rgba(*rgb(BRIGHT, alpha))
                ctx.move_to(w.gx, mid + 21)
                ctx.show_text(s)
                x = w.gx + width(ctx, s) + 34
                for label, k in keys:
                    for part in label.split(" "):
                        x += keycap(ctx, x, mid + 6 * (1 - k), part, min(alpha, k)) + 12

        return key, draw, fade

    def end(self, t):
        fade = ease(t / FADE)
        # The mark builds as the card comes in, and then its cursor blinks twice.
        jumps = sum(t >= at for at in (0.4, 0.57, 0.74))
        cursor = not any(a <= t < a + 0.25 for a in (1.35, 1.9))

        def draw(ctx):
            cx = WIDTH / 2
            lockup(ctx, "odnu", BRIGHT, 120, cx, 400, jumps, cursor=cursor)
            cmd = "curl -fsSL https://odnu.dev/install.sh | sh"
            font(ctx, MONO, 40)
            w, h = width(ctx, "$ " + cmd) + 80, 100
            x, y = cx - w / 2, 474
            round_rect(ctx, x, y, w, h, 16)
            ctx.set_source_rgba(*rgb(PANEL))
            ctx.fill_preserve()
            ctx.set_line_width(1.5)
            ctx.set_source_rgba(*rgb(RULE2))
            ctx.stroke()
            ctx.move_to(x + 40, y + h / 2 + 14)
            ctx.set_source_rgba(*rgb(DIM))
            ctx.show_text("$ ")
            ctx.set_source_rgba(*rgb(BRIGHT))
            ctx.show_text(cmd)
            font(ctx, SANS_SB, 56)
            ctx.move_to(cx - width(ctx, "odnu.dev") / 2, 690)
            ctx.show_text("odnu.dev")
            font(ctx, SANS, 30)
            s = (
                "The agent in this video is a script. "
                "Odnu runs Claude Code, Codex and Gemini CLI."
            )
            ctx.set_source_rgba(*rgb(DIM))
            ctx.move_to(cx - width(ctx, s) / 2, 800)
            ctx.show_text(s)

        return ("end", round(fade, 3), jumps, cursor), draw, fade

    def draw(self, surface, scene, t):
        _, draw, fade = getattr(self, scene)(t)
        ctx = cairo.Context(surface)
        ctx.set_source_rgba(*rgb(BG))
        ctx.paint()
        draw(ctx)
        if fade < 1:
            ctx.set_source_rgba(*rgb(BG, 1 - fade))
            ctx.paint()
        surface.flush()

    def encode(self, scene, length, out):
        """One scene to its own file, drawing only frames that differ from the last."""
        frames = round(length * FPS)
        part = out.with_name(out.stem + ".part.mp4")
        enc = subprocess.Popen(
            [
                "ffmpeg", "-loglevel", "error", "-y",
                "-f", "rawvideo", "-pix_fmt", "bgr0", "-s", f"{WIDTH}x{HEIGHT}",
                "-r", str(FPS), "-i", "-",
                "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p",
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-g", "60",
                "-colorspace", "bt709", "-color_primaries", "bt709",
                "-color_trc", "bt709", "-r", str(FPS), str(part),
            ],
            stdin=subprocess.PIPE,
        )  # fmt: skip
        surface = cairo.ImageSurface(cairo.FORMAT_RGB24, WIDTH, HEIGHT)
        last, data = None, None
        for i in range(frames):
            t = i / FPS
            key = getattr(self, scene)(t)[0]
            if key != last:
                self.draw(surface, scene, t)
                data, last = bytes(surface.get_data()), key
            enc.stdin.write(data)
        enc.stdin.close()
        if enc.wait() != 0:
            sys.exit(f"ffmpeg failed on the {scene} scene")
        part.replace(out)

    def render(self, out):
        parts = []
        for scene, length in self.scenes:
            parts.append(WORK / f"{scene}.mp4")
            self.encode(scene, length, parts[-1])
        listing = WORK / "scenes.txt"
        listing.write_text("".join(f"file '{p}'\n" for p in parts))
        part = out.with_name(out.stem + ".part.mp4")
        subprocess.run(
            ["ffmpeg", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0",
             "-i", str(listing), "-c", "copy", "-movflags", "+faststart", str(part)],
            check=True,
        )  # fmt: skip
        part.replace(out)
        length = sum(n for _, n in self.scenes)
        print(f"{out}: {length:.1f}s, {out.stat().st_size / 1e6:.1f} MB")

    def still(self, at, out):
        surface = cairo.ImageSurface(cairo.FORMAT_RGB24, WIDTH, HEIGHT)
        for scene, length in self.scenes:
            if at < length:
                self.draw(surface, scene, at)
                surface.write_to_png(str(out))
                return
            at -= length
        sys.exit("the video ends before that")


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    film = Film(json.loads(Path(sys.argv[1]).read_text()))
    if sys.argv[2] == "--stills":
        for at in sys.argv[3:]:
            out = Path(f"still-{float(at):05.2f}.png")
            film.still(float(at), out)
            print(out)
    else:
        film.render(Path(sys.argv[2]).resolve())


if __name__ == "__main__":
    main()
