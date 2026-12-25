"""A program that fills the screen and moves its lines for the wheel, as Claude Code does.

It has a story of a thousand lines and starts at its end. Below them it says the size it
draws at. q ends it.
"""

import os
import re
import select
import shutil
import signal
import sys
import termios
import tty

LINES = [f"line {i} of the story" for i in range(1, 1001)]
top = len(LINES)


def draw():
    global top
    cols, rows = shutil.get_terminal_size()
    top = max(0, min(top, len(LINES) - (rows - 1)))
    shown = "".join(f"{line[:cols]}\x1b[K\r\n" for line in LINES[top : top + rows - 1])
    sys.stdout.write(f"\x1b[H{shown}{cols}x{rows}\x1b[K")
    sys.stdout.flush()


def main():
    global top
    was = termios.tcgetattr(0)
    tty.setraw(0)
    sys.stdout.write("\x1b[?1049h\x1b[?1000h\x1b[?1006h")
    resized, wake = os.pipe()
    os.set_blocking(wake, False)
    signal.signal(signal.SIGWINCH, lambda *_: None)
    signal.set_wakeup_fd(wake)
    draw()
    typed = b""
    while b"q" not in typed:
        ready = select.select([0, resized], [], [])[0]
        if resized in ready:
            os.read(resized, 64)
        if 0 in ready:
            typed += os.read(0, 4096)
            end = 0
            for notch in re.finditer(rb"\x1b\[<(\d+);\d+;\d+[Mm]", typed):
                top += {b"64": -1, b"65": 1}.get(notch[1], 0)
                end = notch.end()
            typed = typed[end:]
        draw()
    sys.stdout.write("\x1b[?1000l\x1b[?1006l\x1b[?1049l")
    sys.stdout.flush()
    termios.tcsetattr(0, termios.TCSADRAIN, was)


main()
