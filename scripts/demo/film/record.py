"""Records the demo session in Odnu's own TUI, for the demo video. Linux only.

A server of its own runs two terminals in a copy of scripts/demo/project: `agent`, the
scripted agent in scripts/demo/agent.sh, and `tests`, which runs pytest whenever a file
changes. The TUI runs in a pty, read by pyte. After a split, the timeline below types
two tasks to the agent, opens review, where the newest kept turn comes first, undoes it
and goes back. Every screen the TUI drew is written with its time, and every key pressed
with a label.

    python3 scripts/demo/film/record.py recording.json

Needs git, pytest, pyte (pip install pyte), and odnu: target/release/odnu, or ODNU.
film.py turns the recording into the video.
"""

import fcntl
import json
import os
import pty
import random
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

import pyte

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
ODNU = os.environ.get("ODNU") or str(REPO / "target/release/odnu")
COLS, ROWS = 100, 22

# Seconds after the recording starts: what happens, in order.
TIMELINE = [
    (0.8, "type", "add a --json flag to the list"),
    (5.0, "type", "clean up the old config code"),
    (11.0, "key", ("\x02v", "ctrl-b v")),
    (14.4, "key", ("u", "u")),
    (16.8, "key", ("q", "q")),
    (21.2, "end", None),
]


class Session:
    """The server, its two terminals, and the project they work in."""

    def __init__(self):
        self.base = Path(tempfile.mkdtemp(prefix="odnu-film-"))
        self.project = self.base / "tasks"
        self.env = dict(
            os.environ,
            ODNU_RUNTIME_DIR=str(self.base / "run"),
            ODNU_STATE_DIR=str(self.base / "state"),
            ODNU_CONFIG=str(self.base / "config.toml"),
            TERM="xterm-256color",
            COLORTERM="truecolor",
            DEMO_STEP="0.6",
        )
        for k in ("ODNU_SOCKET", "ODNU_TERMINAL_ID", "TMUX"):
            self.env.pop(k, None)

    def odnu(self, *args):
        r = subprocess.run(
            [ODNU, *args],
            env=self.env,
            capture_output=True,
            text=True,
            timeout=60,
            check=False,
        )
        if r.returncode:
            sys.exit(f"odnu {' '.join(args)}: {r.stderr.strip()}")
        return r.stdout

    def start(self):
        (self.base / "config.toml").write_text("")
        shutil.copytree(REPO / "scripts/demo/project", self.project)
        git = ["git", "-C", str(self.project), "-c", "user.name=demo"]
        git += ["-c", "user.email=demo@example.com", "-c", "commit.gpgsign=false"]
        subprocess.run(["git", "init", "-q", str(self.project)], check=True)
        subprocess.run([*git, "add", "-A"], check=True)
        subprocess.run([*git, "commit", "-qm", "tasks: list and add"], check=True)
        cwd = ["--cwd", str(self.project), "--"]
        agent = str(REPO / "scripts/demo/agent.sh")
        self.odnu("run", "--bg", "--name", "agent", *cwd, "sh", agent)
        self.odnu(
            "run", "--bg", "--name", "tests", *cwd, "sh", str(HERE / "watch-tests.sh")
        )

    def stop(self):
        subprocess.run(
            [ODNU, "server", "stop", "--kill"],
            env=self.env,
            capture_output=True,
            check=False,
        )
        shutil.rmtree(self.base, ignore_errors=True)


class Tui:
    """Odnu's TUI in a pty, with every screen it draws kept."""

    def __init__(self, env):
        self.screen = pyte.Screen(COLS, ROWS)
        self.stream = pyte.ByteStream(self.screen)
        pid, fd = pty.fork()
        if pid == 0:
            os.execve(ODNU, [ODNU], env)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLS, 0, 0))
        self.pid, self.fd = pid, fd
        self.t0 = None
        self.rows, self.row_ids, self.frames, self.events = [], {}, [], []
        self.last = None

    def now(self):
        return round(time.monotonic() - self.t0, 4)

    def keep(self):
        if self.t0 is None:
            return
        ids = []
        for y in range(ROWS):
            line = self.screen.buffer[y]
            row = tuple(
                (c.data, c.fg, c.bg, c.bold, c.italics, c.underscore, c.reverse)
                for c in (line[x] for x in range(COLS))
            )
            if row not in self.row_ids:
                self.row_ids[row] = len(self.rows)
                self.rows.append(row)
            ids.append(self.row_ids[row])
        cur = self.screen.cursor
        state = (ids, [cur.x, cur.y, cur.hidden])
        if state != self.last:
            self.frames.append([self.now(), *state])
            self.last = state

    def pump_until(self, deadline):
        while time.monotonic() < deadline:
            ready, _, _ = select.select([self.fd], [], [], 0.005)
            if not ready:
                continue
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                return
            self.stream.feed(data)
            if b"\x1b[6n" in data:
                c = self.screen.cursor
                os.write(self.fd, f"\x1b[{c.y + 1};{c.x + 1}R".encode())
            if b"\x1b[c" in data or b"\x1b[0c" in data:
                os.write(self.fd, b"\x1b[?62;22c")
            self.keep()

    def pump(self, secs):
        self.pump_until(time.monotonic() + secs)

    def press(self, keys, label=None):
        if label and self.t0 is not None:
            self.events.append([self.now(), "key", label])
        os.write(self.fd, keys.encode())

    def type(self, text):
        """Types at about 25 keys a second, a little unevenly, then Enter."""
        self.events.append([self.now(), "type", text])
        rng = random.Random(len(text))
        for ch in text:
            self.press(ch)
            self.pump(0.032 + rng.uniform(-0.012, 0.02))
        self.pump(0.15)
        self.press("\r")

    def close(self):
        try:
            os.kill(self.pid, 9)
            os.waitpid(self.pid, 0)
        except (ProcessLookupError, ChildProcessError):
            pass


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    session = Session()
    try:
        session.start()
        time.sleep(1.5)
        tui = Tui(session.env)
        tui.pump(2.5)
        tui.press("\x02%")  # split: agent on the left, tests on the right
        tui.pump(1.2)
        tui.press("\x02o")  # back to the agent's pane
        tui.pump(1.5)
        tui.t0 = time.monotonic()
        tui.keep()
        for at, kind, arg in TIMELINE:
            tui.pump_until(tui.t0 + at)
            if kind == "type":
                tui.type(arg)
            elif kind == "key":
                tui.press(*arg)
        tui.events.append([tui.now(), "end", None])
        tui.close()
        turns = session.odnu("turns", "agent")
    finally:
        session.stop()
    if "undone" not in turns:
        sys.exit(f"the second turn wasn't undone:\n{turns}")
    recording = {
        "cols": COLS,
        "rows": ROWS,
        "lines": tui.rows,
        "frames": tui.frames,
        "events": tui.events,
    }
    Path(sys.argv[1]).write_text(json.dumps(recording, separators=(",", ":")))
    print(f"{len(tui.frames)} screens over {tui.now():.1f}s -> {sys.argv[1]}")
    print(turns, end="")


if __name__ == "__main__":
    main()
