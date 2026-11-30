#!/usr/bin/env python3
"""A stand-in for a coding agent that reports no status, the way Gemini CLI 0.71 sends
no OSC 7501, so corral's tests can check turns inferred from typing and quiet.

Like a TUI agent it reads keys in raw mode, echoes them, and takes pastes whole. An
Enter on typed text starts a task: a spinner runs while it works (FAKE_AGENT_STEP
seconds a step), and each [write PATH: TEXT] in it is written to its file. A task that
mentions "ask" first shows a menu and waits, printing nothing, for a key: 1 goes ahead
(working FAKE_AGENT_AFTER seconds before its writes), anything else cancels. Then it
prints "Done" and goes quiet.

Try:  corral run --infer-turns -- python3 examples/fake-quiet-agent.py
"""

import os
import re
import sys
import termios
import time
import tty

STEP = float(os.environ.get("FAKE_AGENT_STEP", "0.6"))
AFTER = float(os.environ.get("FAKE_AGENT_AFTER", "1.5"))
FRAMES = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏"


def say(text):
    os.write(1, text.encode())


def spin(seconds):
    end = time.time() + seconds
    i = 0
    while time.time() < end:
        say(f"\r{FRAMES[i % len(FRAMES)]} Working")
        i += 1
        time.sleep(0.08)
    say("\r\x1b[K")


def run(task):
    spin(STEP)
    if "ask" in task:
        say("Allow it?\r\n  1. Yes\r\n  2. No\r\n")
        answer = os.read(0, 64).replace(b"\x1b[200~", b"").replace(b"\x1b[201~", b"")
        if not answer.startswith(b"1"):
            say("Cancelled.\r\n")
            return
        spin(AFTER)
    for path, text in re.findall(r"\[write ([^:\]]+): ([^\]]*)\]", task):
        with open(path.strip(), "w") as f:
            f.write(text + "\n")
        say(f"Wrote {path.strip()}\r\n")
        spin(STEP)
    say(f"Done: {task}\r\n")


def main():
    old = termios.tcgetattr(0)
    tty.setraw(0)
    say("\x1b[?2004h")
    say("fake-quiet-agent ready. Type a task.\r\n> ")
    line, paste = "", False
    try:
        while True:
            data = os.read(0, 1024).decode(errors="replace")
            if not data:
                break
            i = 0
            while i < len(data):
                if data.startswith("\x1b[200~", i) or data.startswith("\x1b[201~", i):
                    paste = data[i + 4] == "0"
                    i += 6
                    continue
                c = data[i]
                i += 1
                if c == "\x03":
                    return
                if c == "\r" and not paste:
                    say("\r\n")
                    task, line = line.strip(), ""
                    if task:
                        run(task)
                    say("> ")
                elif c in "\x7f\x08":
                    line = line[:-1]
                    say("\b \b")
                elif c == "\x1b":
                    # A key's escape sequence (CSI up to its final byte, or SS3): skipped.
                    if data[i : i + 1] == "[":
                        i += 1
                        while i < len(data) and not "@" <= data[i] <= "~":
                            i += 1
                        i += 1
                    elif data[i : i + 1] == "O":
                        i += 2
                elif c >= " " or c in "\r\n":
                    line += c
                    say(c)
    finally:
        say("\x1b[?2004l")
        termios.tcsetattr(0, termios.TCSADRAIN, old)


if __name__ == "__main__":
    main()
