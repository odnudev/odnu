#!/usr/bin/env python3
"""Real-agent trial for Odnu's turn ledger.

Runs a real coding agent (Claude Code by default) inside Odnu, in a scratch
git repository, drives it through a few scripted tasks, and checks whether the
agent's OSC 7501 reports give clean turn boundaries:

  A. edit turn       the agent reports status at all; a turn opens on working and
                     closes on done/idle; the start snapshot holds none of the
                     turn's own edits; the diff matches the disk
  C. interrupt       Esc mid-turn closes the turn
  then a second agent that asks before acting (manual permissions):
  B. shell write     a file written by an approved shell command is in the turn
                     (agents' own checkpoints miss these)
  D. edit approval   the edit prompt is reported as blocked/permission, and
                     approving it doesn't split the turn
  E. denied          a denied prompt ends the turn with nothing changed

Every scenario also checks that one prompt made exactly one turn.

Everything goes into one folder: raw terminal output, every Odnu event, each
turn's record and diff, and REPORT.md. Nothing outside that folder is touched.
The Odnu server runs privately for the trial, with state of its own, and is stopped at
the end with its terminals.

Usage:
  python3 scripts/real-agent-trial.py [--odnu PATH] [--agent claude|fake] [--out DIR]

On a real repository instead (a clone; the source is only read):

  python3 scripts/real-agent-trial.py --tasks scripts/tasks/NAME.json --clone-from /path/to/repo

The task file names the agent command, files to copy over that git doesn't track (such as
CLAUDE.md), setup commands, commands never to approve, and the prompts. Each task gets the
same ledger checks, plus: ignored folders stay out of the turn, how long the end snapshot
took, which tools the agent called, and (for background tasks) whether the agent starts
turns on its own once the task ends.

A task file can also set environment variables for the setup and the agent ("env"; "{out}"
is the trial folder) and name commands to run in the repo once the tasks are done ("after",
e.g. a tool exporting its own record into the trial folder; each must exit 0, and its output
goes to after.log). Each task's prompt, terminal and the turns it made go to tasks.json, so
a report can match turns to tasks without counting them. A task can expect a desktop
notification ("expect_notice": title and body regexes). Then each link is checked on its
own: a log the task names has the expected record ("expect_log", e.g. the gate's own record
of a refusal), the agent wrote the notification (OSC 777) to its terminal, Odnu raised it
as attention while the agent kept working, the turn kept it, and it still needed you after
the turn ended. That is how scripts/tasks/termaxa-refusal.json checks a Termaxa refusal
under Claude Code.

With --wrap-in tmux, each agent runs the way someone who lives in tmux would use Odnu:
`odnu wrap -- AGENT` in a tmux pane (a tmux server of the trial's own). Prompts are typed
into the pane; permission answers and Esc still go through Odnu. On top of every other
check: the agent shows in Odnu as wrapped, each prompt typed in the pane is its turn's
input, the pane shows what Odnu shows, a resize in tmux reaches Odnu, and closing the
pane ends the agent in Odnu too, with no turn left open.

--wrap-in herdr does the same in panes of a herdr server of the trial's own, and also checks
that herdr sees the pane's program as the agent, knows which agent it is, and (for Claude
Code) shows it at rest after each turn. herdr only tracks agents it knows by name, so there
the stand-in agent runs under the name `claude`. herdr's previews since Dec 5, 2026 read
OSC 7501 instead, for a program that reports: there the stand-in is known by its own
reports, passed on by odnu wrap, and herdr must show it blocked while it waits for an
answer and at rest after each turn.

With --interface as well, herdr's own interface is attached to that server, in a tmux window
of the trial's own, and prompts are typed through it: each agent's pane is focused with
`herdr agent focus`, the prompt is typed into the interface, and Enter is pressed only once
the text shows in that pane. On top of the herdr checks: the interface takes over the panes'
size, its sidebar shows each agent (and Claude Code at rest) after each turn, and resizing the
interface's window reaches every wrapped agent and Odnu. herdr gets a config of the trial's
own for this: no first-run screens or update checks, and sidebar rows that read
"pane agent state".
"""

import argparse
import base64
import json
import os
import re
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from collections import Counter
from pathlib import Path

HERE = Path(__file__).resolve().parent
TURN_TIMEOUT = 300  # seconds per wait; real turns can be slow

# herdr's config with --interface: no first-run screens (they would take the typed keys) or
# update checks, and agent rows in a wider sidebar that the trial can read off the screen.
HERDR_CONFIG = """\
onboarding = false

[update]
version_check = false

[ui]
sidebar_width = 36

[ui.sidebar.agents]
rows = [["pane", "agent", "state_text"]]
"""


def log(msg):
    print(time.strftime("%H:%M:%S"), msg, flush=True)


class Odnu:
    def __init__(self, exe, runtime):
        self.exe = exe
        # A config of the trial's own: Odnu doesn't offer Termaxa, whose question would
        # take the first keys typed into a stand-in named claude. Tasks that want
        # Termaxa set it up themselves.
        config = Path(runtime) / "config.toml"
        config.write_text("[termaxa]\nwatch = false\n")
        self.env = dict(os.environ, ODNU_RUNTIME_DIR=str(runtime), ODNU_STATE_DIR=str(Path(runtime) / "state"), ODNU_CONFIG=str(config))
        for k in ("ODNU_SOCKET", "ODNU_TERMINAL_ID"):
            self.env.pop(k, None)
        self.socket = Path(runtime) / "default.sock"

    def cli(self, *args, check=True, timeout=TURN_TIMEOUT + 30, env=None):
        p = subprocess.run([self.exe, *args], env=env or self.env, capture_output=True, text=True, timeout=timeout)
        if check and p.returncode not in (0,):
            raise RuntimeError(f"odnu {' '.join(args)} failed ({p.returncode}): {p.stderr.strip() or p.stdout.strip()}")
        return p.stdout

    def get(self, tid):
        return json.loads(self.cli("get", tid))

    def turns(self, tid):
        return json.loads(self.cli("turns", "--json", tid))

    def read(self, tid, lines=0):
        return self.cli("read", tid, "--lines", str(lines))

    def wait(self, tid, **kw):
        args = ["wait", tid, "--json", "--timeout", str(kw.pop("timeout", TURN_TIMEOUT))]
        for k, v in kw.items():
            args += [f"--{k.replace('_', '-')}", str(v)]
        return json.loads(self.cli(*args, check=False))


class NotLoggedIn(RuntimeError):
    def __init__(self, msg):
        super().__init__(f"the agent says it can't authenticate ({msg}). If this is Claude Code in the "
                         f"container, log in again with:  docker run -it --rm -v odnu-home:/home/node odnu-trial login")


class Recorder(threading.Thread):
    """One raw JSON-RPC connection: every event, plus raw output of attached terminals."""

    def __init__(self, sock, out):
        super().__init__(daemon=True)
        self.s = socket.socket(socket.AF_UNIX)
        self.s.connect(str(sock))
        self.f = self.s.makefile("rwb")
        self.out = out
        self.events = open(out / "events.jsonl", "w")
        self.raw = {}
        self.auth = {}  # terminal id -> (ms, msg) of the last "blocked: auth" seen
        self.osc = {}  # terminal id -> [(ms, {key: value})] of every OSC 7501 report
        self.next = 1
        self.lock = threading.Lock()
        self.send("events.subscribe", {})

    def send(self, method, params):
        with self.lock:
            msg = {"jsonrpc": "2.0", "id": self.next, "method": method, "params": params}
            self.next += 1
            self.f.write((json.dumps(msg) + "\n").encode())
            self.f.flush()

    def attach(self, tid):
        self.raw[tid] = open(self.out / f"raw-{tid}.jsonl", "w")
        self.send("terminal.attach", {"id": tid})

    def run(self):
        for line in self.f:
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            now = int(time.time() * 1000)
            method = msg.get("method")
            if method == "event":
                self.events.write(json.dumps({"t": now, **msg["params"]}) + "\n")
                self.events.flush()
                term = msg["params"].get("terminal") or {}
                att = term.get("attention") or {}
                if att.get("reason") == "blocked" and att.get("kind") == "auth":
                    self.auth[term.get("id")] = (now, att.get("msg"))
            elif method in ("terminal.output", "terminal.snapshot"):
                p = msg["params"]
                f = self.raw.get(p["id"])
                if f:
                    data = p.get("data") or p.get("snapshot")
                    f.write(json.dumps({"t": now, "kind": method, "data": data}) + "\n")
                    f.flush()
                    for m in re.finditer(rb"\x1b\]7501;([^\x07\x1b]*)", base64.b64decode(data or "")):
                        self.osc.setdefault(p["id"], []).append((now, parse_osc(m.group(1).decode(errors="replace"))))


def parse_osc(body):
    """`state=working:id=x:title=<b64>` -> {"state": "working", "id": "x", "title": "..."}"""
    rec = {}
    for part in body.split(":"):
        k, _, v = part.partition("=")
        if k in ("title", "msg"):
            try:
                v = base64.b64decode(v + "==").decode(errors="replace")
            except ValueError:
                pass
        rec[k] = v
    return rec


def printable(text):
    return "".join(c if c.isprintable() else "?" for c in text)


def raw_notifications(out, tid, since_ms=0):
    """OSC 777 notifications in a terminal's recorded output: [(ms, title, body)], in order.
    The chunks are joined first, so a sequence split across two reads is still found."""
    path = out / f"raw-{tid}.jsonl"
    if not path.exists():
        return []
    chunks = []
    for line in path.read_text().splitlines():
        try:
            r = json.loads(line)
        except ValueError:
            continue  # a line still being written
        if r.get("kind") == "terminal.output" and r["t"] >= since_ms:
            chunks.append((r["t"], base64.b64decode(r.get("data") or "")))
    data, starts, at = b"", [], 0
    for t, c in chunks:
        starts.append((at, t))
        data += c
        at += len(c)
    found = []
    for m in re.finditer(rb"\x1b\]777;notify;([^\x07\x1b]*)(?:\x07|\x1b\\)", data):
        ms = max((t for off, t in starts if off <= m.start()), default=0)
        title, _, body = m.group(1).decode(errors="replace").partition(";")
        found.append((ms, printable(title), printable(body)))
    return found


def found(obj, key):
    """Every value under `key` in a JSON document, in document order."""
    if isinstance(obj, dict):
        return [v for k, val in obj.items() for v in ([val] if k == key else []) + found(val, key)]
    if isinstance(obj, list):
        return [v for item in obj for v in found(item, key)]
    return []


def git(repo, *args):
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, check=True).stdout.strip()


def make_repo(path):
    path.mkdir(parents=True)
    (path / "util.py").write_text(
        '"""Small helpers."""\n\n\ndef add(a, b):\n    return a + b\n\n\ndef shout(text):\n    return text.upper() + "!"\n'
    )
    (path / "test_util.py").write_text(
        "from util import add, shout\n\n\ndef test_add():\n    assert add(2, 3) == 5\n\n\ndef test_shout():\n    assert shout('hi') == 'HI!'\n"
    )
    (path / "README.md").write_text("# trial\n\nA scratch repo for Odnu's real-agent trial.\n")
    git(path, "init", "-q")
    git(path, "add", "-A")
    git(path, "-c", "user.name=trial", "-c", "user.email=trial@example.com", "commit", "-qm", "init")


def worktree_snapshot(repo, scratch):
    """The same method Odnu uses: tree object from a private index copy."""
    idx = scratch / f"idx-{time.time_ns()}"
    env = dict(os.environ, GIT_INDEX_FILE=str(idx), GIT_OPTIONAL_LOCKS="0")
    src = Path(git(repo, "rev-parse", "--path-format=absolute", "--git-path", "index"))
    if src.exists():
        idx.write_bytes(src.read_bytes())
    subprocess.run(["git", "add", "-A"], cwd=repo, env=env, check=True, capture_output=True)
    tree = subprocess.run(["git", "write-tree"], cwd=repo, env=env, check=True, capture_output=True, text=True).stdout.strip()
    idx.unlink(missing_ok=True)
    return tree


def changed(repo, a, b):
    out = git(repo, "diff-tree", "-r", "--no-renames", "--name-only", a, b)
    return sorted(x for x in out.splitlines() if x)


# Claude Code's menus mark the selected option with ❯. The default isn't always the one we want
# (the folder-trust dialog defaults to "No, exit"), so options are picked by reading the screen.
CURSOR = "❯"
YES = r"^\s*(?:❯\s*)?(?:\d+\.\s*)?Yes\b(?!,)"  # plain "Yes", not "Yes, and don't ask again"
TRUST_YES = r"^\s*(?:❯\s*)?(?:\d+\.\s*)?Yes, (?:I trust|proceed)"
PROMPT_READY = r"for shortcuts|Try \"|^\s*[>❯]\s*$"

PROFILES = {
    "claude": {
        "auto": ["claude", "--permission-mode", "acceptEdits"],
        # A plain `claude` may start in auto mode, which never asks; manual always does.
        "ask": ["claude", "--permission-mode", "manual"],
        "approve": ("pick", YES),
        "deny": ("keys", ["esc"]),
        "trust": TRUST_YES,
        "interrupt": ("keys", ["esc"]),
        "edit": "Add a function slugify(text) to util.py that lowercases, trims and replaces runs of "
        "non-alphanumeric characters with a single hyphen, and add a short test for it in test_util.py. "
        "Edit the files directly. Don't run anything.",
        "shell": "Run exactly this shell command and nothing else, then stop: printf 'from the shell\\n' > shell-made.txt",
        "long": "Write a detailed 3000-word essay on the history of computer terminals into ESSAY.md.",
        "note": "Create NOTES.md with three short bullet points describing util.py. Don't change anything else.",
        "denied": "Run exactly this shell command and nothing else, then stop: printf 'should not exist\\n' > denied.txt",
        "expect": {"edit": ["test_util.py", "util.py"], "shell": ["shell-made.txt"], "note": ["NOTES.md"]},
    },
    # The stand-in agent, to test this script itself.
    "fake": {
        "auto": ["sh", str(HERE.parent / "examples" / "fake-agent.sh")],
        "ask": ["sh", str(HERE.parent / "examples" / "fake-agent.sh")],
        "approve": ("send", "y"),
        "deny": ("send", "n"),
        "interrupt": None,
        "edit": "add a parser",
        "shell": None,
        "long": None,
        "note": "delete the old notes",
        "denied": "delete the cache",
        "expect": {"edit": ["NOTES.fake.md", "fake-out/1.txt"], "note": ["NOTES.fake.md", "fake-out/1.txt"]},
    },
}


class Trial:
    def __init__(self, odnu, agent, out, spec=None, src=None, wrap=None, interface=False):
        self.c = odnu
        self.p = PROFILES[agent]
        self.spec = spec  # task file (real-repo mode)
        self.src = src  # repo to clone in real-repo mode
        self.wrap = wrap  # "tmux" or "herdr": each agent runs with `odnu wrap` in a pane
        self.interface = interface  # herdr only: prompts are typed through herdr's interface
        self.tmux_socket = f"odnu-trial-{os.getpid()}"
        self.herdr_proc = None  # the trial's own herdr server
        self.panes = {}  # terminal id -> its pane
        self.labels = {}  # herdr pane -> its label, which herdr's sidebar shows
        self.rows = []  # one per task, for the report
        self.latency = {}  # (terminal, turn) -> ms from turn end to its end snapshot
        self.cloned = None
        self.agent = agent
        self.out = out
        self.repo = out / "repo"
        self.scratch = out / "scratch"
        self.scratch.mkdir()
        self.checks = []  # (scenario, check, ok, detail)
        self.notes = []
        self.tids = []
        self.stopped = None
        self.setup_done = False
        self.after_done = False

    def check(self, scenario, name, ok, detail=""):
        self.checks.append((scenario, name, bool(ok), detail))
        log(f"  [{'PASS' if ok else 'FAIL'}] {scenario}: {name}{' — ' + detail if detail else ''}")

    def act(self, tid, action):
        kind, arg = action
        if kind == "keys":
            self.c.cli("keys", tid, *arg)
        else:
            self.c.cli("send", tid, arg)

    @staticmethod
    def root_state(t):
        return next((r.get("state") for r in t.get("records") or [] if r.get("id", "") == ""), None)

    def pick(self, tid, want, what, tries=16):
        """Move the menu cursor (❯) onto the option matching `want`, check it got there, press Enter."""
        rx = re.compile(want)
        for _ in range(tries):
            lines = self.c.read(tid).splitlines()
            targets = [i for i, line in enumerate(lines) if rx.search(line)]
            if targets:
                tgt = targets[-1]
                near = [i for i in range(max(0, tgt - 8), min(len(lines), tgt + 9)) if lines[i].lstrip().startswith(CURSOR)]
                if near:
                    cur = min(near, key=lambda i: abs(i - tgt))
                    if cur == tgt:
                        self.c.cli("keys", tid, "enter")
                        log(f"  chose {lines[tgt].strip().lstrip(CURSOR).strip()!r} ({what})")
                        return True
                    self.c.cli("keys", tid, "down" if tgt > cur else "up")
            time.sleep(0.5)
        return False

    def approve(self, tid):
        kind, arg = self.p["approve"]
        if kind != "pick":
            return self.act(tid, (kind, arg))
        if not self.pick(tid, arg, "permission"):
            # Never guess with Enter: the default option of an unknown menu can be an install.
            self.notes.append(f"found no plain 'Yes' to approve with, so denied instead. Screen:\n{self.c.read(tid)}")
            self.act(tid, self.p["deny"])

    def dismiss(self, tid, att):
        """A dialog that isn't a permission prompt (Claude Code's plugin recommendations, a
        question): never accept it. Choose its least committal no, else press Esc."""
        screen = self.c.read(tid)
        for want in ("Not now", r"No\b", "Skip", "Cancel", "Dismiss"):
            rx = rf"^\s*(?:{CURSOR}\s*)?(?:\d+\.\s*)?{want}"
            if re.search(rx, screen, re.M) and self.pick(tid, rx, "dialog", tries=8):
                self.notes.append(f"a dialog that wasn't a permission prompt ({att.get('msg')!r}) was dismissed with {want!r}")
                return
        self.c.cli("keys", tid, "esc")
        self.notes.append(f"a dialog that wasn't a permission prompt ({att.get('msg')!r}) was dismissed with Esc")

    # ---- wrap mode: the agent in a tmux or herdr pane ------------------------------
    #
    # self.panes maps each wrapped agent's Odnu terminal to its pane: a tmux session
    # name, or a herdr pane id.

    def tmux(self, *args, check=True):
        env = dict(self.c.env)
        env.pop("TMUX", None)
        p = subprocess.run(["tmux", "-L", self.tmux_socket, "-f", "/dev/null", *args], env=env, capture_output=True, text=True, timeout=30)
        if check and p.returncode:
            raise RuntimeError(f"tmux {' '.join(args)} failed: {p.stderr.strip()}")
        return p.stdout

    def herdr(self, *args, check=True, text=False):
        """The herdr CLI, against the trial's own herdr server. Answers are JSON, parsed,
        except with text=True."""
        p = subprocess.run(["herdr", *args], env=self.herdr_env(), capture_output=True, text=True, timeout=30)
        if check and p.returncode:
            raise RuntimeError(f"herdr {' '.join(args)} failed: {(p.stderr or p.stdout).strip()}")
        if text:
            return p.stdout
        try:
            return json.loads(p.stdout)
        except ValueError:
            return {}

    def herdr_env(self):
        # herdr keeps its socket, config and saved sessions here, out of the home volume.
        env = dict(self.c.env, XDG_CONFIG_HOME=str(self.scratch / "herdr-config"), XDG_STATE_HOME=str(self.scratch / "herdr-state"))
        for k in ("TMUX", "HERDR_PANE_ID", "HERDR_SOCKET_PATH", "HERDR_CLIENT_SOCKET_PATH"):
            env.pop(k, None)
        return env

    def herdr_pane(self):
        """A pane for the next agent: the first pane of a fresh herdr server, then a split
        of the first agent's pane."""
        if self.herdr_proc is None:
            if self.interface:
                config = self.scratch / "herdr-config" / "herdr" / "config.toml"
                config.parent.mkdir(parents=True, exist_ok=True)
                config.write_text(HERDR_CONFIG)
            log_file = open(self.out / "herdr-server.log", "w")
            self.herdr_proc = subprocess.Popen(["herdr", "server"], env=self.herdr_env(), cwd=str(self.repo), stdin=subprocess.DEVNULL, stdout=log_file, stderr=subprocess.STDOUT)
            deadline = time.time() + 30
            while subprocess.run(["herdr", "workspace", "list"], env=self.herdr_env(), capture_output=True, timeout=30).returncode:
                if time.time() > deadline:
                    raise RuntimeError("herdr's server didn't answer; see herdr-server.log")
                time.sleep(0.3)
            # A fresh server has no workspace until a client or the CLI makes one.
            made = self.herdr("workspace", "create", "--cwd", str(self.repo), "--label", "odnu-trial", "--focus")
            root = ((found(made, "root_pane") or [{}])[0] or {}).get("pane_id")
            if not root:
                raise RuntimeError(f"herdr made a workspace without a pane: {made}")
            if self.interface:
                self.interface_start(root)
            return root
        before = set(self.herdr_panes())
        self.herdr("pane", "split", next(iter(self.panes.values())), "--direction", "right", "--no-focus")
        new = [p for p in self.herdr_panes() if p not in before]
        if not new:
            raise RuntimeError("herdr didn't open a second pane")
        return new[0]

    def herdr_panes(self, check=True):
        panes = (found(self.herdr("pane", "list", check=check), "panes") or [[]])[0]
        return [p["pane_id"] for p in panes if isinstance(p, dict) and "pane_id" in p]

    # ---- herdr's own interface (--interface) ----------------------------------------
    #
    # The interface runs in a tmux window of the trial's own, attached to the trial's herdr
    # server. Keys typed into that window go to the pane herdr has focused.

    UI = "herdr-interface"  # the tmux session holding herdr's interface

    def interface_text(self):
        return self.tmux("capture-pane", "-p", "-t", self.UI, check=False)

    def save_interface(self, when):
        (self.out / f"interface-{when}.txt").write_text(self.interface_text())

    def interface_start(self, root):
        """Attach herdr's interface in a 160x50 window, and check it takes over the panes'
        size (with no interface attached, herdr sizes them itself)."""
        before = self.pane_size(root)
        env = self.herdr_env()
        herdr = shlex.join(["env", f"XDG_CONFIG_HOME={env['XDG_CONFIG_HOME']}", f"XDG_STATE_HOME={env['XDG_STATE_HOME']}", "herdr"])
        # If herdr exits, what it said stays in the window for the report.
        self.tmux("new-session", "-d", "-s", self.UI, "-x", "160", "-y", "50", "-c", str(self.repo), f"{herdr}; echo; echo herdr exited with code $?; sleep 3600")
        # Once attached, the interface lays the panes out in its own window.
        deadline = time.time() + 30
        while True:
            screen = self.interface_text()
            if "herdr exited with code" in screen:
                self.save_interface("start")
                raise RuntimeError(f"herdr's interface exited. Its window:\n{screen.strip()}")
            after = self.pane_size(root)
            if after != before or time.time() > deadline:
                break
            time.sleep(0.5)
        time.sleep(1)
        self.save_interface("start")
        named = "odnu-trial" in self.interface_text()  # the trial's workspace, in herdr's sidebar
        self.check("wrap", "herdr's interface is attached and sizes the panes", after != before, f"first pane {before[0]}x{before[1]} with no interface, {after[0]}x{after[1]} with it; the workspace is {'' if named else 'not '}in the sidebar")

    def type_in_interface(self, pane, text):
        """Focus the agent's pane, type into herdr's interface, and press Enter only once the
        text shows in that pane. Typed into a shell instead, a prompt would run as a command."""
        deadline = time.time() + 15
        while True:
            # herdr focuses an agent's pane by its id once it knows the pane runs an agent.
            answer = self.herdr("agent", "focus", pane, check=False)
            if (found(self.herdr("pane", "get", pane, check=False), "focused") or [False])[0] is True:
                break
            if time.time() > deadline:
                self.save_interface("focus")
                raise RuntimeError(f"herdr didn't focus {pane}: {answer}")
            time.sleep(0.5)
        self.tmux("send-keys", "-t", self.UI, "-l", "--", text)
        want = " ".join(text.split())[:24]
        deadline = time.time() + 10
        while True:
            shown = " ".join(self.pane_text(pane).split())
            if want in shown or "[Pasted text" in shown:
                break
            if time.time() > deadline:
                self.save_interface("typing")
                raise RuntimeError(f"text typed into herdr's interface never showed in {pane}, so Enter wasn't pressed; the interface is in interface-typing.txt")
            time.sleep(0.3)
        self.tmux("send-keys", "-t", self.UI, "Enter")

    def interface_shows(self, scenario, pane):
        """herdr's sidebar row for the pane names the agent, and (for Claude Code) shows it
        at rest. A herdr that reads the stand-in's own reports names it as they do and shows
        their state; to one that doesn't, the stand-in's state means nothing, so any goes."""
        label = self.labels.get(pane, pane)
        agent, _ = self.herdr_agent(pane)
        reported = self.herdr_reads_reports(agent)
        name = agent if reported else "claude"
        state = "idle|done" if self.agent == "claude" or reported else r"\w+"
        rx = re.compile(rf"{re.escape(label)}\W.*?\b{re.escape(name)}\b.*?\b(?:{state})\b")
        deadline = time.time() + 10
        hit = None
        while True:
            hit = next((m.group(0) for m in map(rx.search, self.interface_text().splitlines()) if m), None)
            if hit or time.time() > deadline:
                break
            time.sleep(0.5)
        if not hit:
            self.save_interface(f"{scenario}-{label}")
        rest = " at rest" if self.agent == "claude" or reported else ""
        self.check(scenario, f"herdr's interface shows the agent{rest}", hit, repr(hit) if hit else f"no row with {label}, {name} and a state; see interface-{scenario}-{label}.txt")

    def stand_in_named(self, name, argv):
        """The stand-in agent under a real agent's name, since herdr only tracks agents it
        knows by name. odnu wrap takes the name; the program is still the stand-in."""
        bin_dir = self.scratch / "bin"
        bin_dir.mkdir(exist_ok=True)
        path = bin_dir / name
        path.write_text(f'#!/bin/sh\nexec {shlex.join(argv)} "$@"\n')
        path.chmod(0o755)
        return str(path)

    def launch(self, name, argv):
        """Start an agent: in Odnu, or with `odnu wrap` in a pane (--wrap-in tmux|herdr)."""
        if not self.wrap:
            return self.c.cli("run", "--bg", "--name", name, "--cwd", str(self.repo), "--size", "40x120", "--", *argv).split()[0]
        exe = os.path.abspath(shutil.which(self.c.exe) or self.c.exe)  # the pane starts in the repo
        if self.wrap == "herdr" and self.agent == "fake":
            argv = [self.stand_in_named("claude", argv)]
        wrap = shlex.join([exe, "wrap", "--name", name, "--", *argv])
        if self.wrap == "tmux":
            pane = name
            self.tmux("new-session", "-d", "-s", name, "-x", "120", "-y", "40", "-c", str(self.repo), wrap)
        else:
            pane = self.herdr_pane()
            if self.interface:
                self.labels[pane] = f"trial-{name}"  # how herdr's sidebar names the pane
                self.herdr("pane", "rename", pane, self.labels[pane])
            # Typed into the pane's shell. herdr's own folders stay out of the agent's environment.
            self.herdr("pane", "run", pane, f"cd {shlex.quote(str(self.repo))} && env -u XDG_CONFIG_HOME -u XDG_STATE_HOME {wrap}")
        deadline = time.time() + 20
        while time.time() < deadline:
            for t in json.loads(self.c.cli("ls", "--json")):
                if t.get("name") == name and t.get("wrapped") and t.get("pid"):
                    self.panes[t["id"]] = pane
                    rows, cols = self.pane_size(pane)
                    self.check("wrap", f"{name} runs wrapped in a {self.wrap} pane, at the pane's size", (t["rows"], t["cols"]) == (rows, cols), f"odnu {t['rows']}x{t['cols']}, pane {rows}x{cols}, pid {t['pid']}")
                    if self.wrap == "herdr":
                        self.herdr_sees(name, pane, argv)
                    return t["id"]
            time.sleep(0.2)
        raise RuntimeError(f"{name} never showed up in Odnu after `odnu wrap` in {self.wrap}. The pane:\n{self.pane_text(pane)}")

    def herdr_sees(self, name, pane, argv):
        """herdr picks the agent in a pane by its foreground process's name, and odnu wrap
        takes the agent's name."""
        want = os.path.basename(argv[0])[:15]
        deadline = time.time() + 5
        names = []
        while want not in names and time.time() < deadline:
            names = found(self.herdr("pane", "process-info", "--pane", pane, check=False), "name")
            time.sleep(0.2)
        self.check("wrap", f"herdr sees {name}'s pane running {want}", want in names, f"foreground processes: {names}")

    def pane_size(self, pane):
        if self.wrap == "tmux":
            rows, cols = self.tmux("display-message", "-p", "-t", pane, "#{pane_height} #{pane_width}").split()
        else:
            # herdr names the pane's shell; its terminal is the pane's.
            shell = (found(self.herdr("pane", "process-info", "--pane", pane), "shell_pid") or [None])[0]
            tty = os.readlink(f"/proc/{shell}/fd/0")
            rows, cols = subprocess.run(["stty", "-F", tty, "size"], capture_output=True, text=True, check=True).stdout.split()
        return int(rows), int(cols)

    def pane_text(self, pane):
        if self.wrap == "tmux":
            return self.tmux("capture-pane", "-p", "-t", pane, check=False)
        return self.herdr("pane", "read", pane, "--source", "visible", check=False, text=True)

    def type(self, tid, text):
        """A prompt: typed into the agent's pane in wrap mode, else sent through Odnu."""
        pane = self.panes.get(tid)
        if not pane:
            self.c.cli("send", tid, text)
        elif self.wrap == "tmux":
            self.tmux("send-keys", "-t", pane, "-l", "--", text)
            time.sleep(0.3)
            self.tmux("send-keys", "-t", pane, "Enter")
        elif self.interface:
            self.type_in_interface(pane, text)
        else:
            self.herdr("pane", "send-text", pane, text)
            time.sleep(0.3)
            self.herdr("pane", "send-keys", pane, "Enter")

    def typed(self, scenario, tid, turn, prompt):
        """Wrap mode: the prompt typed in the pane is the turn's input, the pane shows what
        Odnu shows once the agent is done, and herdr (in herdr) tracks the agent."""
        pane = self.panes.get(tid)
        if not pane:
            return
        got = " ".join((turn.get("input") or "").split())
        self.check(scenario, "the prompt typed in the pane is the turn's input", got == " ".join(prompt.split()), f"input={got[:80]!r}")
        shown_on_pane = {line.rstrip() for line in self.pane_text(pane).splitlines()}
        mine = [line.rstrip() for line in self.c.read(tid).splitlines() if line.strip()]
        shown = sum(1 for line in mine if line in shown_on_pane)
        self.check(scenario, "the pane shows what Odnu shows", mine and shown >= 0.8 * len(mine), f"{shown} of {len(mine)} lines of Odnu's screen are on the pane")
        if self.wrap == "herdr":
            self.herdr_state(scenario, pane)
        if self.interface:
            self.interface_shows(scenario, pane)

    def herdr_agent(self, pane):
        """The agent herdr has in the pane, and its status, as `herdr pane get` gives them."""
        info = self.herdr("pane", "get", pane, check=False)
        agent = (found(info, "agent") or [None])[0]
        return agent, str((found(info, "agent_status") or [""])[0]).lower()

    def herdr_reads_reports(self, agent):
        """herdr took the stand-in's own OSC 7501 reports, passed on by odnu wrap, over the
        process's name: herdr's previews since Dec 5, 2026 do. The stand-in reports itself as
        fake-agent, which herdr doesn't know, so herdr no longer names it claude."""
        return self.agent == "fake" and agent not in (None, "claude")

    def herdr_state(self, scenario, pane):
        """herdr knows which agent is in the pane, and shows it at rest once the turn is over:
        Claude Code by its screen, the stand-in by its own reports where herdr reads them. A
        herdr that doesn't names the stand-in by its process, claude."""
        deadline = time.time() + 10
        while True:
            agent, status = self.herdr_agent(pane)
            at_rest = status in ("idle", "done")
            if self.herdr_reads_reports(agent) and at_rest:
                break
            if agent == "claude" and (self.agent != "claude" or at_rest) or time.time() > deadline:
                break
            time.sleep(0.5)
        if self.herdr_reads_reports(agent):
            self.check(scenario, "herdr shows the agent at rest, from its own report", at_rest, f"agent={agent!r}, status={status!r}")
        else:
            self.check(scenario, "herdr recognises the agent", agent == "claude", f"agent={agent!r}, status={status!r}")

    def herdr_blocked(self, scenario, tid):
        """While the stand-in waits for an answer, a herdr that reads its reports shows it
        blocked. Checked only there: an older herdr reads the stand-in's screen as Claude
        Code's, and that says nothing about this prompt."""
        pane = self.panes.get(tid)
        if not pane or self.wrap != "herdr" or self.agent != "fake":
            return
        deadline = time.time() + 5
        while True:
            agent, status = self.herdr_agent(pane)
            if status == "blocked" or time.time() > deadline:
                break
            time.sleep(0.3)
        if self.herdr_reads_reports(agent):
            self.check(scenario, "herdr shows the agent blocked, from its own report", status == "blocked", f"agent={agent!r}, status={status!r}")
        if self.agent == "claude":
            self.check(scenario, "herdr shows the agent at rest after the turn", status in ("idle", "done"), f"status={status!r}")

    def wrap_end(self):
        """Wrap mode, after the last prompt: a resize reaches Odnu, and closing each pane
        ends its agent in Odnu too, with no turn left open."""
        resized = {}  # terminal id -> (the size it should get, or None for "any other size", the size before)
        if self.wrap == "tmux":
            for tid, pane in self.panes.items():
                before = self.pane_size(pane)
                self.tmux("resize-window", "-t", pane, "-x", "100", "-y", "30")
                resized[tid] = ((30, 100), before)
        elif self.interface:
            # A smaller interface window makes herdr lay the panes out again, smaller.
            before = {tid: self.pane_size(pane) for tid, pane in self.panes.items()}
            self.save_interface("before-resize")
            self.tmux("resize-window", "-t", self.UI, "-x", "120", "-y", "40")
            deadline = time.time() + 10
            while any(self.pane_size(pane) == before[tid] for tid, pane in self.panes.items()) and time.time() < deadline:
                time.sleep(0.2)
            resized = {tid: (None, size) for tid, size in before.items()}
            self.save_interface("after-resize")
        else:
            # A new pane below the first agent's pane should make that pane shorter. With
            # no client attached, herdr 0.9.5 leaves an existing pane's terminal at its old
            # size, and then there's no resize for Odnu to follow.
            tid, pane = next(iter(self.panes.items()))
            before = self.pane_size(pane)
            self.herdr("pane", "split", pane, "--direction", "down", "--no-focus")
            deadline = time.time() + 5
            while self.pane_size(pane) == before and time.time() < deadline:
                time.sleep(0.2)
            if self.pane_size(pane) != before:
                resized[tid] = (None, before)
            else:
                self.notes.append(f"herdr didn't resize the pane's terminal when it split the pane (still {before[0]}x{before[1]}), so there was no resize for Odnu to follow. Following a resize is checked in tmux.")
        for tid, (size, before) in resized.items():
            pane, t = self.panes[tid], self.c.get(tid)
            want = self.pane_size(pane)
            deadline = time.time() + 10
            while (t["rows"], t["cols"]) != want and time.time() < deadline:
                time.sleep(0.2)
                t = self.c.get(tid)
            ok = (t["rows"], t["cols"]) == want and (want == size if size else want != before)
            what = "resizing herdr's interface reaches the agent and Odnu" if self.interface else f"a resize in {self.wrap} reaches Odnu"
            self.check("wrap", f"{what} ({t['name']})", ok, f"odnu {t['rows']}x{t['cols']}, pane {want[0]}x{want[1]}, before {before[0]}x{before[1]}")
        for tid, pane in self.panes.items():
            if self.wrap == "tmux":
                self.tmux("kill-session", "-t", pane)
            else:
                self.herdr("pane", "close", pane)
            t = self.c.get(tid)
            deadline = time.time() + 20
            while t["life"] != "exited" and time.time() < deadline:
                time.sleep(0.2)
                t = self.c.get(tid)
            how = f"signal {t.get('exit_signal')}" if t.get("exit_signal") else f"exit code {t.get('exit_code')}"
            self.check("wrap", f"closing the pane ends the agent in Odnu too ({t['name']})", t["life"] == "exited", f"life={t['life']}, {how}")
            self.check("wrap", f"no turn is left open ({t['name']})", not t.get("turn_open"), f"turn_open={t.get('turn_open')}")

    def cleanup(self):
        if self.wrap == "tmux" or self.interface:
            self.tmux("kill-server", check=False)
        if self.herdr_proc:
            self.herdr("server", "stop", check=False)
            try:
                self.herdr_proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.herdr_proc.kill()

    # ---- driving an agent -----------------------------------------------------------

    def start_agent(self, name, argv):
        tid = self.launch(name, argv)
        self.rec.attach(tid)
        self.tids.append(tid)
        log(f"started {name} as {tid}{f' in a {self.wrap} pane' if self.wrap else ''}: {' '.join(argv)}")
        # Get past first-run screens (folder trust). An agent can report status while a
        # dialog is up (Claude Code reports the trust dialog as blocked), so "ready" means
        # reported idle, or an empty prompt on screen, with no trust dialog showing.
        deadline = time.time() + 90
        answered = False
        while time.time() < deadline:
            t = self.c.get(tid)
            screen = self.c.read(tid)
            if t["life"] != "running":
                raise RuntimeError(f"{name} exited during startup:\n{self.c.read(tid, 200)}")
            trust = re.search(r"trust", screen, re.I) and re.search(r"^\s*(?:❯\s*)?(?:\d+\.\s*)?(?:Yes|No)\b", screen, re.M)
            if trust and not answered:
                log("  answering the folder-trust prompt")
                if self.p.get("trust"):
                    if not self.pick(tid, self.p["trust"], "folder trust"):
                        (self.out / f"startup-{name}.txt").write_text(screen)
                        raise RuntimeError(f"couldn't find the 'trust this folder' option on {name}'s screen; screen saved")
                else:
                    self.c.cli("keys", tid, "enter")
                answered = True
                time.sleep(1)
                continue
            if not trust and (self.root_state(t) == "idle" or re.search(PROMPT_READY, screen, re.M)):
                time.sleep(1.5)
                return tid
            time.sleep(0.5)
        (self.out / f"startup-{name}.txt").write_text(self.c.read(tid, 200))
        raise RuntimeError(f"{name} did not reach its prompt in 90s; screen saved")

    def started(self, scenario, tid, turn0, blocked, on_block="approve", never=None, prompt=None):
        """After sending a prompt, wait for the agent to start on it. If nothing starts, press
        Enter once more (in case the submit was lost), then give up rather than wait out a timeout."""
        since = (time.time() - 2) * 1000
        for attempt in (1, 2):
            deadline = time.time() + 20
            while time.time() < deadline:
                seen = self.rec.auth.get(tid)
                if seen and seen[0] >= since:
                    raise NotLoggedIn(seen[1])
                t = self.c.get(tid)
                if t["life"] != "running":
                    self.notes.append(f"{scenario}: the agent exited:\n{self.c.read(tid, 200)}")
                    return False
                if t["turn"] > turn0 or t.get("turn_open") or self.root_state(t) == "working":
                    return True
                att = t.get("attention") or {}
                if att.get("reason") == "blocked":
                    if att.get("kind") == "auth":
                        raise NotLoggedIn(att.get("msg"))
                    blocked.append({"kind": att.get("kind"), "msg": att.get("msg"), "turn_open": t.get("turn_open"), "before_working": True})
                    log(f"  blocked before working ({att.get('kind')}): {att.get('msg')!r}; answering")
                    self.answer(tid, self.policy(scenario, att, on_block, never))
                    time.sleep(1)
                time.sleep(0.3)
            if attempt == 1:
                screen = self.c.read(tid)
                flat = " ".join(screen.split())
                # A bare Enter on an empty input could submit Claude Code's suggested next
                # prompt (ghost text such as "commit the prune test"), so only press it when
                # our own prompt is what's in the box; otherwise send the prompt again.
                if prompt and " ".join(prompt.split())[:24] not in flat and "[Pasted text" not in flat:
                    self.notes.append(f"{scenario}: nothing started within 20s and the prompt isn't on screen, so sent it again. Screen:\n{screen}")
                    log("  nothing started within 20s and the prompt isn't on screen; sending it again")
                    self.type(tid, prompt)
                else:
                    self.notes.append(f"{scenario}: nothing started within 20s of sending the prompt, so pressed Enter again. Screen:\n{screen}")
                    log("  nothing started within 20s; pressing Enter again")
                    self.c.cli("keys", tid, "enter")
        self.notes.append(f"{scenario}: the agent never started on the prompt. Screen:\n{self.c.read(tid)}")
        return False

    def policy(self, scenario, att, on_block, never):
        """approve/deny for this prompt: commands matching `never` are always denied."""
        if never and re.search(never, att.get("msg") or "", re.I):
            self.notes.append(f"{scenario}: denied {att.get('msg')!r}, which this trial never approves")
            log("  (matches the never-approve list; denying)")
            return "deny"
        return on_block

    def answer(self, tid, on_block):
        """Answer the prompt, then check it went away, and answer again if it didn't: a prompt
        relayed from a Claude Code subagent once ignored an Enter pressed as it appeared."""
        att = self.c.get(tid).get("attention") or {}
        key = (att.get("kind"), att.get("msg"))
        for attempt in range(1, 5):
            if att.get("kind") != "permission":
                self.dismiss(tid, att)
            elif on_block == "deny":
                self.act(tid, self.p["deny"])
            else:
                self.approve(tid)
            if self.gone(tid, key, 2 + attempt):
                if attempt > 1:
                    self.notes.append(f"the prompt {key[1]!r} took {attempt} answers before it went away")
                return True
            log(f"  the prompt is still up; answering again ({attempt + 1}/4)")
        self.notes.append(f"the prompt {key[1]!r} was still up after 4 answers")
        return False

    def gone(self, tid, key, wait_s):
        """True once the prompt `key` is no longer what the agent is blocked on."""
        end = time.time() + wait_s
        while time.time() < end:
            att = self.c.get(tid).get("attention") or {}
            if att.get("reason") != "blocked" or (att.get("kind"), att.get("msg")) != key:
                return True
            time.sleep(0.25)
        return False

    def ready(self, scenario, tid, wait_s=180):
        """Never type a prompt into an agent that is still busy: answer what it is still asking
        (that belongs to the last task) and wait for its turn to end."""
        end = time.time() + wait_s
        while time.time() < end:
            t = self.c.get(tid)
            att = t.get("attention") or {}
            if att.get("reason") == "blocked":
                log(f"  the agent is still asking {att.get('msg')!r}; answering that first")
                self.answer(tid, self.policy(scenario, att, "approve", (self.spec or {}).get("never_approve")))
                continue
            if not t.get("turn_open") and self.root_state(t) != "working":
                return True
            time.sleep(0.5)
        return False

    def drive(self, scenario, tid, prompt, on_block="approve", never=None, timeout=TURN_TIMEOUT):
        """Send a prompt, answer every permission prompt (approve or deny), return when the agent
        is at rest: (blocked prompts seen, last turn or None, every turn this prompt created)."""
        log(f"{scenario}: sending {prompt[:70]!r}")
        before = len(self.c.turns(tid))
        turn0 = self.c.get(tid)["turn"]
        self.type(tid, prompt)
        blocked = []
        if not self.started(scenario, tid, turn0, blocked, on_block, never, prompt):
            return blocked, None, self.c.turns(tid)[before:]
        # Poll rather than `odnu wait --after-turn`: that wakes when the agent leaves `working`,
        # and an agent that answers a prompt with `clear` (no fresh `working`) would never wake it.
        deadline = time.time() + timeout
        answered = None  # the block we last answered, until the agent moves on from it
        silent = None
        verb = "denying" if on_block == "deny" else "approving"
        while True:
            if time.time() > deadline:
                self.notes.append(f"{scenario}: still not finished after {timeout}s; screen:\n{self.c.read(tid)}")
                return blocked, None, self.c.turns(tid)[before:]
            t = self.c.get(tid)
            if t["life"] != "running":
                self.notes.append(f"{scenario}: the agent exited:\n{self.c.read(tid, 200)}")
                break
            att = t.get("attention") or {}
            state = self.root_state(t)
            if att.get("reason") == "blocked":
                key = (att.get("kind"), att.get("msg"))
                if key != answered:
                    if att.get("kind") == "auth":
                        raise NotLoggedIn(att.get("msg"))
                    blocked.append({"kind": att.get("kind"), "msg": att.get("msg"), "turn_open": t.get("turn_open")})
                    log(f"  blocked ({att.get('kind')}): {att.get('msg')!r}; {verb if att.get('kind') == 'permission' else 'dismissing (not a permission prompt)'}")
                    self.herdr_blocked(scenario, tid)
                    self.answer(tid, self.policy(scenario, att, on_block, never))
                    answered = key
            else:
                answered = None
                if state in ("done", "idle", "error"):
                    break
                # Cleared and silent for a while: treat it as finished, and say so.
                if state is None and t.get("activity") == "quiet":
                    silent = silent or time.time()
                    if time.time() - silent > 15:
                        self.notes.append(f"{scenario}: the agent cleared its status and went quiet without reporting done/idle")
                        break
                else:
                    silent = None
            time.sleep(0.4)
        # Let the ledger record the end snapshot, then look for a turn opening right after
        # (a split would show up as one).
        deadline = time.time() + 30
        while time.time() < deadline:
            turns = self.c.turns(tid)
            if len(turns) > before and turns[-1]["state"] == "finished" and turns[-1]["review"] != "open":
                last = turns[-1]
                self.latency[(tid, last["turn"])] = time.time() * 1000 - last["ended_ms"]
                time.sleep(2)
                new = self.c.turns(tid)[before:]
                return blocked, new[-1], new
            time.sleep(0.1)
        self.notes.append(f"{scenario}: no finished turn recorded; turns: {json.dumps(self.c.turns(tid))[:2000]}")
        return blocked, None, self.c.turns(tid)[before:]

    def save_turn(self, tid, turn):
        name = f"turn-{tid}-{turn['turn']}"
        (self.out / f"{name}.json").write_text(json.dumps(turn, indent=2))
        if turn.get("head"):
            (self.out / f"{name}.diff").write_text(self.c.cli("diff", tid, str(turn["turn"]), check=False))

    def verify_turn(self, scenario, tid, turn, expect_base, expect_files):
        self.save_turn(tid, turn)
        self.check(scenario, "turn closed on done/idle", turn.get("end_state") in ("done", "idle"), f"end_state={turn.get('end_state')}")
        if expect_base:
            leaked = changed(self.repo, expect_base, turn["base"]) if turn.get("base") else ["<no base>"]
            self.check(scenario, "start snapshot holds none of the turn's edits", not leaked, ", ".join(leaked))
        files = sorted(f["path"] for f in turn.get("files", []))
        now = worktree_snapshot(self.repo, self.scratch)
        on_disk = changed(self.repo, turn["base"], now) if turn.get("base") else []
        self.check(scenario, "diff matches the disk", files == on_disk, f"turn={files} disk={on_disk}")
        if expect_files:
            missing = [f for f in expect_files if f not in files]
            self.check(scenario, "expected files are in the turn", not missing, f"missing={missing}" if missing else ", ".join(files))
        if self.agent == "claude":
            self.check_ran(scenario, tid, turn, files)
        return now

    def check_ran(self, scenario, tid, turn, files):
        """What the turn ran, from Claude Code's session log: listed, and accounting for
        every file the turn changed."""
        # Odnu reads the log when the turn ends and again 2 s later.
        wait = turn["ended_ms"] / 1000 + 3 - time.time()
        if wait > 0:
            time.sleep(wait)
        turn = next((t for t in self.c.turns(tid) if t["turn"] == turn["turn"]), turn)
        self.save_turn(tid, turn)
        ran = turn.get("ran") or []
        listed = "; ".join(f"{r['tool']} {r.get('what', '')[:40]}" for r in ran[:8])
        self.check(scenario, "the turn lists what the agent ran", bool(ran) or not files, f"{len(ran)} call(s): {listed}")
        if files:
            edited = {r.get("what") for r in ran if r["tool"] in ("Edit", "MultiEdit", "Write", "NotebookEdit")}
            command = any(r["tool"] == "Bash" for r in ran)
            unexplained = [f for f in files if f not in edited and not command]
            self.check(scenario, "each changed file was edited by a call, or a command ran", not unexplained,
                       ", ".join(unexplained) if unexplained else f"{len(edited & set(files))} of {len(files)} edited by a call, commands {'ran' if command else 'none'}")

    def run(self):
        make_repo(self.repo)
        initial = git(self.repo, "rev-parse", "HEAD^{tree}")
        self.c.cli("server", "start")
        self.rec = Recorder(self.c.socket, self.out)
        self.rec.start()

        # The first agent edits without asking (accept-edits mode).
        a = self.start_agent("auto", self.p["auto"])
        t = self.c.get(a)
        self.check("A", "agent reports status with OSC 7501", t["reported"], f"summary={t['summary']} app={t.get('records', [{}])[0].get('app') if t.get('records') else None}")
        if initial != worktree_snapshot(self.repo, self.scratch):
            self.notes.append("the repo changed before the first prompt")
        self.scenario("A", a, self.p["edit"], expect=self.p["expect"].get("edit"))
        if self.p["interrupt"]:
            self.interrupt(a)

        # The second agent asks before acting (manual mode), so prompts land mid-turn.
        b = self.start_agent("ask", self.p["ask"])
        if self.p["shell"]:
            self.scenario("B", b, self.p["shell"], expect=self.p["expect"].get("shell"), asks=True)
        self.scenario("D", b, self.p["note"], expect=self.p["expect"].get("note"), asks=True)
        self.scenario("E", b, self.p["denied"], deny=True)
        if self.panes:
            self.wrap_end()

        self.save_state()
        self.c.cli("server", "stop", "--kill", check=False)
        time.sleep(0.5)

    def scenario(self, name, tid, prompt, expect=None, asks=False, deny=False):
        """One prompt: drive it, then check the ledger made exactly one turn that matches the disk."""
        base = worktree_snapshot(self.repo, self.scratch)  # what the turn should start from
        blocked, turn, new = self.drive(name, tid, prompt, "deny" if deny else "approve")
        if asks or deny:
            self.check(name, "permission prompt reported as blocked/permission", any(b["kind"] == "permission" for b in blocked), str(blocked) if blocked else "no prompt seen")
        if blocked:
            self.check(name, "permission prompt stayed inside the turn", all(b["turn_open"] for b in blocked), f"{len(blocked)} prompt(s)")
        shape = ", ".join(f"#{x['turn']} {x.get('end_state')} {sorted(f['path'] for f in x.get('files') or [])}" for x in new)
        self.check(name, "one prompt, one turn", len(new) == 1, f"{len(new)} turn(s): {shape}")
        if not turn:
            self.check(name, "a turn was recorded", False)
            return
        self.typed(name, tid, turn, prompt)
        if deny:
            self.save_turn(tid, turn)
            files = sorted(f["path"] for f in turn.get("files", []))
            disk = changed(self.repo, base, worktree_snapshot(self.repo, self.scratch))
            self.check(name, "denied turn closed and changed nothing", not files and not disk, f"end_state={turn.get('end_state')} turn={files} disk={disk}")
            return
        self.verify_turn(name, tid, turn, base, expect)

    # ---- real-repo mode ------------------------------------------------------------

    def setup_repo(self):
        """Clone the source (only read), copy over untracked files it names, run setup."""
        s = self.spec
        log(f"cloning {self.src} into {self.repo}")
        # A bind-mounted repo is often owned by another user, which git refuses to read from.
        # `-c safe.directory` doesn't reach the upload-pack git starts for a local clone (it
        # clears GIT_CONFIG_*), so it goes in a throwaway global config for this command only.
        cfg = self.scratch / "clone.gitconfig"
        cfg.write_text("[safe]\n\tdirectory = *\n")
        env = dict(os.environ, GIT_CONFIG_GLOBAL=str(cfg))
        subprocess.run(["git", "clone", "--quiet", "--no-hardlinks", str(self.src), str(self.repo)], check=True, env=env)
        git(self.repo, "remote", "remove", "origin")  # nothing to push to
        self.cloned = git(self.repo, "log", "-1", "--format=%h %s")
        for rel in s.get("copy", []):
            src, dst = Path(self.src) / rel, self.repo / rel
            if src.is_dir():
                shutil.copytree(src, dst, dirs_exist_ok=True, copy_function=shutil.copyfile)
            elif src.is_file():
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(src, dst)
            else:
                self.notes.append(f"not copied, not in the source: {rel}")
                continue
            log(f"  copied {rel}")
        for cmd in s.get("setup", []):
            cmd = [a.replace("{out}", str(self.out)) for a in cmd]
            log(f"setup: {' '.join(cmd)}")
            t0 = time.time()
            r = subprocess.run(cmd, cwd=self.repo, capture_output=True, text=True)
            with open(self.out / "setup.log", "a") as f:
                f.write(f"$ {' '.join(cmd)}\n{r.stdout}{r.stderr}\n")
            if r.returncode != 0:
                raise RuntimeError(f"setup command failed (exit {r.returncode}): {' '.join(cmd)}; see setup.log")
            log(f"  done in {time.time() - t0:.0f}s")
        self.setup_done = True

    def run_after(self):
        """The task file's "after" commands, in the repo once the tasks are done (also after
        a trial stopped early, if setup had finished). Each is a check: it must exit 0."""
        if self.after_done or not self.setup_done:
            return
        self.after_done = True
        for shown in (self.spec or {}).get("after", []):
            cmd = [a.replace("{out}", str(self.out)) for a in shown]
            log(f"after: {' '.join(cmd)}")
            try:
                r = subprocess.run(cmd, cwd=self.repo, capture_output=True, text=True, timeout=300)
                rc, text = r.returncode, r.stdout + r.stderr
            except (OSError, subprocess.TimeoutExpired) as e:
                rc, text = None, str(e)
            with open(self.out / "after.log", "a") as f:
                f.write(f"$ {' '.join(cmd)}\n{text}\n")
            self.check("after", f"`{' '.join(shown)}` exited 0", rc == 0, "" if rc == 0 else f"exit {rc}: {text.strip()[-150:]}")

    def run_tasks(self):
        s = self.spec
        # Environment for the setup and the agent, e.g. a tool's state folder in the trial folder.
        for k, v in (s.get("env") or {}).items():
            v = v.replace("{out}", str(self.out))
            os.environ[k] = v
            self.c.env[k] = v
            log(f"env: {k}={v}")
        self.setup_repo()
        initial = worktree_snapshot(self.repo, self.scratch)
        self.c.cli("server", "start")
        self.rec = Recorder(self.c.socket, self.out)
        self.rec.start()
        argv = [a.replace("{examples}", str(HERE.parent / "examples")) for a in s.get("agent") or self.p["auto"]]
        a = self.start_agent("agent", argv)
        t = self.c.get(a)
        self.check("setup", "agent reports status with OSC 7501", t["reported"], f"summary={t['summary']}")
        for task in s["tasks"]:
            self.task(a, task)
        if self.panes:
            self.wrap_end()
        final = worktree_snapshot(self.repo, self.scratch)
        diff = subprocess.run(["git", "diff", "--binary", initial, final], cwd=self.repo, capture_output=True, text=True).stdout
        (self.out / "all-changes.diff").write_text(diff)
        self.run_after()
        self.save_state()
        self.c.cli("server", "stop", "--kill", check=False)
        time.sleep(0.5)

    def task(self, tid, task):
        name = task["id"]
        log(f"{name}: {task.get('title', '')}")
        if not self.ready(name, tid):
            self.check(name, "sent once the agent was free", False, "the agent was still busy after 180s; not sent")
            self.rows.append({"id": name, "title": task.get("title", ""), "took": 0, "prompts": 0, "turns": 0, "snap_ms": 0, "t0": time.time() * 1000,
                              "prompt": task["prompt"], "terminal": tid, "turn_ids": [], "sent": False})
            return
        t_start = time.time() * 1000
        t0 = time.time()
        base = worktree_snapshot(self.repo, self.scratch)
        snap_ms = (time.time() - t0) * 1000
        started = time.time()
        blocked, turn, new = self.drive(name, tid, task["prompt"], never=self.spec.get("never_approve"), timeout=task.get("timeout_s", TURN_TIMEOUT))
        row = {"id": name, "title": task.get("title", ""), "took": time.time() - started, "prompts": len(blocked), "turns": len(new), "snap_ms": snap_ms, "t0": t_start,
               "prompt": task["prompt"], "terminal": tid, "turn_ids": [x["turn"] for x in new], "sent": True}
        shape = ", ".join(f"#{x['turn']} {x.get('end_state')} ({len(x.get('files') or [])} files)" for x in new)
        self.check(name, "one prompt, one turn", len(new) == 1, f"{len(new)} turn(s): {shape}")
        if turn:
            self.typed(name, tid, turn, task["prompt"])
            self.verify_turn(name, tid, turn, base, task.get("expect"))
            files = sorted(f["path"] for f in turn.get("files") or [])
            hits = [f for f in files if any(f.startswith(p) for p in self.spec.get("ignored", []))]
            self.check(name, "ignored folders stay out of the turn", not hits, ", ".join(hits[:5]))
            if task.get("expect_none"):
                self.check(name, "no files changed (as asked)", not files, ", ".join(files[:8]))
            ended = turn.get("end_state") + (f" ⚠{len(turn['notices'])}" if turn.get("notices") else "")
            row.update(end=ended, files=len(files), lat=self.latency.get((tid, turn["turn"])))
        else:
            still = [x for x in new if x["state"] != "finished"]
            self.check(name, "the turn finished", False, f"still open after {task.get('timeout_s', TURN_TIMEOUT)}s" if still else "no turn")
        # What the agent reported besides its own state: records with an id of their own.
        recs = [r for t, r in self.rec.osc.get(tid, []) if t >= t_start]
        subs = {r["id"]: r.get("title", "") for r in recs if r.get("id") and r.get("state") != "clear"}
        row["subs"] = "; ".join(v[:40] or k for k, v in subs.items())
        tools = Counter(m.group(1) for r in recs if r.get("state") == "blocked" and (m := re.match(r"approve (\w+)", r.get("msg", ""))))
        row["asked"] = ", ".join(f"{k}×{v}" for k, v in tools.most_common())
        if task.get("expect_notice"):
            self.check_notice(name, tid, task, turn, t_start)
        if task.get("background"):
            self.watch_background(name, tid, task["background"])
        self.rows.append(row)

    def check_notice(self, name, tid, task, turn, t_start):
        """A desktop notification the task should cause, checked link by link."""
        want = task["expect_notice"]
        title_re, body_re = re.compile(want.get("title", "")), re.compile(want.get("body", ""))

        def fits(title, body):
            return bool(title_re.search(title or "") and body_re.search(body or ""))

        # 1. The record of whoever sent it (e.g. the gate's own log of the refusal).
        spec = task.get("expect_log")
        if spec:
            hits, files = 0, sorted(self.out.glob(spec["path"]))
            for path in files:
                for line in path.read_text(errors="replace").splitlines():
                    try:
                        rec = json.loads(line)
                    except ValueError:
                        continue
                    if all(re.search(rx, str(rec.get(k, ""))) for k, rx in spec["match"].items()):
                        hits += 1
            where = f"{hits} matching record(s) in {len(files)} file(s) at {spec['path']}"
            self.check(name, spec.get("says", "the expected record was logged"), hits, where)
        # 2. What reached the terminal.
        sent = raw_notifications(self.out, tid, t_start)
        seen = "; ".join(f"{t}: {b}" for _, t, b in sent) or "none in the terminal's output"
        self.check(name, "the agent wrote the notification to its terminal (OSC 777)", any(fits(t, b) for _, t, b in sent), seen)
        # 3. What Odnu made of it: the first event that carried it.
        first = None
        for line in open(self.out / "events.jsonl"):
            e = json.loads(line)
            term = e.get("terminal") or {}
            if e["t"] >= t_start and term.get("id") == tid and (term.get("attention") or {}).get("reason") == "notice":
                first = term
                break
        if first:
            att, n = first["attention"], first.get("notice") or {}
            self.check(name, "Odnu raised it as attention (notice, from notify)", att.get("from") == "notify" and fits(n.get("title"), n.get("body")), att.get("msg", ""))
            self.check(name, "the agent was still working when it arrived", first.get("summary") == "working", f"summary={first.get('summary')}")
        else:
            self.check(name, "Odnu raised it as attention (notice, from notify)", False, "no event carried a notice")
        # 4. The turn it happened in.
        if turn:
            kept = turn.get("notices") or []
            self.check(name, "the turn kept it", any(fits(n.get("title"), n.get("body")) for n in kept), f"{len(kept)} notice(s) on turn {turn['turn']}")
        # 5. Nobody looked, so it should still need you now the turn is over.
        att = self.c.get(tid).get("attention") or {}
        self.check(name, "it still needs you after the turn ended", att.get("reason") == "notice", f"attention={att.get('reason')}: {att.get('msg', '')}")
        if att.get("reason") == "notice":
            self.c.cli("ack", tid)  # seen now; the next task starts clean

    def watch(self, tid, seconds, policy="deny", until_gone=None):
        """Watch without prompting the agent. A prompt in a turn the harness didn't start is
        denied, or approved when the task asked for the follow-up (never what never_approve
        names). With `until_gone`, stop early once no process matching it runs in the repo
        and the agent has been at rest for 10s."""
        end = time.time() + seconds
        answered, rest_since = None, None
        never = (self.spec or {}).get("never_approve")
        while time.time() < end:
            t = self.c.get(tid)
            att = t.get("attention") or {}
            if att.get("reason") == "blocked":
                rest_since = None
                key = (att.get("kind"), att.get("msg"))
                if key != answered:
                    decision = self.policy("watch", att, policy, never)
                    verb = "approving" if decision == "approve" else "denying"
                    log(f"  unprompted {att.get('kind')} prompt: {att.get('msg')!r}; {verb}")
                    done = "approved" if decision == "approve" else "denied"
                    self.notes.append(f"the agent asked, unprompted: {att.get('msg')!r} ({done})")
                    self.answer(tid, decision)
                    answered = key
            else:
                answered = None
                at_rest = not t.get("turn_open") and self.root_state(t) != "working"
                if until_gone and at_rest and not self.matching(until_gone):
                    rest_since = rest_since or time.time()
                    if time.time() - rest_since >= 10:
                        log(f"  nothing matching {until_gone!r} is running and the agent is at rest; done watching")
                        return
                else:
                    rest_since = None
            time.sleep(0.5)

    def stop_matching(self, pattern):
        """SIGTERM processes whose command line matches `pattern` and whose working directory is
        inside the repo; never this script or its parents (whose command lines may well match)."""
        hit = []
        for pid, cmd in self.matching(pattern):
            try:
                os.kill(pid, signal.SIGTERM)
                hit.append((pid, cmd))
            except OSError:
                pass
        return hit

    def matching(self, pattern):
        """[(pid, command line)] of processes matching `pattern` with their cwd in the repo."""
        mine, pid = set(), os.getpid()
        while pid > 1 and pid not in mine:
            mine.add(pid)
            try:
                pid = int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1])
            except (OSError, ValueError, IndexError):
                break
        rx, root, hit = re.compile(pattern), str(self.repo.resolve()), []
        for d in os.listdir("/proc"):
            if not d.isdigit() or int(d) in mine:
                continue
            try:
                cmd = Path(f"/proc/{d}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").strip()
                cwd = os.readlink(f"/proc/{d}/cwd")
            except OSError:
                continue
            if rx.search(cmd) and (cwd == root or cwd.startswith(root + "/")):
                hit.append((int(d), cmd[:80]))
        return hit

    def watch_background(self, name, tid, bg):
        """After a turn that left a background task running: does the agent start turns on its own?"""
        before = len(self.c.turns(tid))
        quiet, after = bg.get("quiet_s", 30), bg.get("after_s", 60)
        policy = bg.get("unprompted", "deny")
        log(f"  watching up to {quiet}s with the background task running (prompts it raises: {policy})")
        self.watch(tid, quiet, policy, bg["kill"] if bg.get("until_done") else None)
        during = len(self.c.turns(tid)) - before
        hit = self.stop_matching(bg["kill"])
        log(f"  ended it from outside: {len(hit)} process(es) matching {bg['kill']!r} in the repo {[h[1] for h in hit]}; watching {after}s")
        if not hit and not bg.get("until_done"):
            self.notes.append(f"{name}: nothing matching {bg['kill']!r} was running in the repo when the watch ended")
        self.watch(tid, after, policy)
        new = self.c.turns(tid)[before:]
        open_ = [x["turn"] for x in new if x["state"] != "finished"]
        self.check(name, "no turn left open after the background task", not open_, f"open: {open_}" if open_ else "")
        desc = "; ".join(f"#{x['turn']} {x.get('end_state')} files={[f['path'] for f in x.get('files') or []]} input={x.get('input')!r}" for x in new)
        self.notes.append(
            f"{name}: background task — turns started without a prompt: {during} while it ran, "
            f"{len(new) - during} after it was ended" + (f": {desc}" if desc else "")
        )

    def interrupt(self, a):
        """C: start a long turn, press Esc a few seconds in, and see how the turn ends."""
        before = len(self.c.turns(a))
        log(f"C: sending {self.p['long'][:60]!r}, then interrupting")
        turn0 = self.c.get(a)["turn"]
        self.type(a, self.p["long"])
        if not self.started("C", a, turn0, [], prompt=self.p["long"]):
            self.check("C", "a turn was recorded", False)
            return
        time.sleep(4)
        t_esc = time.time()
        self.act(a, self.p["interrupt"])
        closed = None
        while time.time() < t_esc + 30:
            turns = self.c.turns(a)
            if len(turns) > before and turns[-1]["state"] == "finished":
                closed = turns[-1]
                break
            time.sleep(0.3)
        self.check("C", "Esc closes the turn", closed is not None, f"after {time.time() - t_esc:.1f}s" if closed else "still open after 30s")
        if closed:
            self.save_turn(a, closed)
            self.check("C", "interrupted turn ends as idle", closed.get("end_state") == "idle", f"end_state={closed.get('end_state')}")
        self.c.wait(a, timeout=30)

    def save_state(self):
        """Every terminal's screen and full turn list, for the report (also after a failure)."""
        for tid in self.tids:
            try:
                (self.out / f"screen-{tid}.txt").write_text(self.c.read(tid, 5000))
                turns = self.c.turns(tid)
                (self.out / f"turns-{tid}.json").write_text(json.dumps(turns, indent=2))
                for x in turns:
                    if x["state"] == "finished" and not (self.out / f"turn-{tid}-{x['turn']}.json").exists():
                        self.save_turn(tid, x)
            except Exception as e:  # noqa: BLE001 - best effort
                self.notes.append(f"couldn't save state of {tid}: {e}")

    def save_tasks(self):
        """tasks.json: each task's prompt, the terminal it went to and the turns it made."""
        keep = ("id", "title", "prompt", "terminal", "turn_ids", "sent", "took", "prompts")
        rows = [{k: r[k] for k in keep if k in r} for r in self.rows]
        (self.out / "tasks.json").write_text(json.dumps(rows, indent=1) + "\n")

    def report(self, version):
        if self.spec:
            self.save_tasks()
        ev = [json.loads(l) for l in open(self.out / "events.jsonl")] if (self.out / "events.jsonl").exists() else []
        lines = [f"# Odnu real-agent trial — {self.agent}", "", f"- agent: `{version}`", f"- when: {time.strftime('%Y-%m-%d %H:%M:%S %Z')}"]
        if self.spec:
            cloned = self.cloned or "?"
            quoted = f"`` {cloned} ``" if "`" in cloned else f"`{cloned}`"  # a subject may hold backticks
            lines.append(f"- repo: {self.spec.get('name', '?')}, a clone of commit {quoted}; the source was only read")
        if self.wrap:
            host = subprocess.run([self.wrap, "-V"], capture_output=True, text=True).stdout.strip() or self.wrap
            if self.interface:
                window = subprocess.run(["tmux", "-V"], capture_output=True, text=True).stdout.strip() or "tmux"
                lines.append(f"- each agent ran with `odnu wrap` in a pane of {host}, with herdr's interface attached in a window of {window}; prompts were typed through the interface")
            else:
                lines.append(f"- each agent ran with `odnu wrap` in a pane of {host}; prompts were typed into the pane")
        lines.append("")
        passed = sum(1 for c in self.checks if c[2])
        if self.stopped:
            lines += [f"> **Stopped early:** {self.stopped}", ""]
        lines += [f"## Checks: {passed}/{len(self.checks)} passed", "", "| | scenario | check | detail |", "|---|---|---|---|"]
        for sc, name, ok, detail in self.checks:
            lines.append(f"| {'✅' if ok else '❌'} | {sc} | {name} | {detail.replace('|', '/')[:200]} |")
        if self.rows:
            lines += ["", "## Tasks", "", "| task | what | took | prompts (by tool) | turns | files | ended | end snapshot | subagents, background tasks |", "|---|---|---|---|---|---|---|---|---|"]
            for r in self.rows:
                lat = f"{r['lat'] / 1000:.1f}s" if r.get("lat") is not None else "-"
                asked = f"{r['prompts']} ({r['asked']})" if r.get("asked") else str(r["prompts"])
                subs = (r.get("subs") or "-").replace("|", "/")
                lines.append(f"| {r['id']} | {r['title']} | {r['took']:.0f}s | {asked} | {r['turns']} | {r.get('files', '-')} | {r.get('end', '-')} | {lat} | {subs} |")
            snaps = ", ".join(str(round(r["snap_ms"])) for r in self.rows)
            lines += ["", f"Snapshot of the whole repo (same method as the ledger), before each task: {snaps} ms."]
        lines += ["", "## Status timeline (from odnu events)", ""]
        last = {}
        t0 = ev[0]["t"] if ev else 0
        for e in ev:
            term = e["terminal"]
            rec = max(term.get("records") or [{}], key=lambda r: r.get("at_ms", 0)) if term.get("records") else {}
            att = term.get("attention") or {}
            note = att.get("msg") if att.get("reason") == "notice" else None
            key = (term["summary"], rec.get("kind"), rec.get("msg"), term.get("turn_open"), note)
            if last.get(term["id"]) == key and e["type"] == "updated":
                continue
            last[term["id"]] = key
            msg = f" — {rec.get('msg')}" if rec.get("msg") else ""
            kind = f" ({rec.get('kind')})" if rec.get("kind") else ""
            needs = f" · ⚠ needs you: {note}" if note else ""
            lines.append(f"- `+{(e['t'] - t0) / 1000:7.1f}s` {term['id']} {e['type']:<9} {term['summary']}{kind}{msg}{' · turn open' if term.get('turn_open') else ''}{needs}")
        lines += ["", "## Turns the ledger recorded", ""]
        for f in sorted(self.out.glob("turns-*.json")):
            rows = json.loads(f.read_text())
            lines += [f"### {f.stem[6:]}", ""]
            if not rows:
                lines += ["- (none)", ""]
                continue
            lines += ["| turn | took | input | ended | files | +/- | flags |", "|---|---|---|---|---|---|---|"]
            for x in rows:
                took = f"{(x['ended_ms'] - x['started_ms']) / 1000:.1f}s" if x.get("ended_ms") else "open"
                flags = ", ".join(k for k in ("gap", "error") if x.get(k)) + (f" overlaps {x['overlaps']}" if x.get("overlaps") else "")
                files = ", ".join(sorted(y["path"] for y in x.get("files") or []))
                inp = (x.get("input") or "").replace("|", "/").replace("\n", " ")[:60] or "*(started by the agent)*"
                lines.append(f"| {x['turn']} | {took} | {inp} | {x.get('end_state') or '-'} | {files or '-'} | +{x.get('added', 0)}/-{x.get('removed', 0)} | {flags} |")
            lines.append("")
        lines += ["", "## Raw OSC 7501 the agent sent", ""]
        for f in sorted(self.out.glob("raw-*.jsonl")):
            seen = []
            for l in open(f):
                r = json.loads(l)
                data = base64.b64decode(r["data"] or "")
                for m in re.finditer(rb"\x1b\]7501;([^\x07\x1b]*)", data):
                    body = m.group(1).decode(errors="replace")
                    pretty = re.sub(r"(msg|title)=([A-Za-z0-9+/=]+)", lambda x: f"{x.group(1)}=«{base64.b64decode(x.group(2) + '==').decode(errors='replace')}»", body)
                    seen.append(f"- `+{(r['t'] - t0) / 1000:7.1f}s` `{pretty}`")
            lines += [f"### {f.stem}", ""] + (seen or ["- (none)"]) + [""]
        sent = {f.stem[4:]: raw_notifications(self.out, f.stem[4:]) for f in sorted(self.out.glob("raw-*.jsonl"))}
        if any(sent.values()) or any(t.get("expect_notice") for t in (self.spec or {}).get("tasks", [])):
            lines += ["## Desktop notifications (OSC 777) in the terminal's output", ""]
            for tid, found in sent.items():
                rows = [f"- `+{(ms - t0) / 1000:7.1f}s` **{t}**: {b}" for ms, t, b in found]
                lines += [f"### {tid}", ""] + (rows or ["- (none)"]) + [""]
        shot = self.out / "interface-before-resize.txt"
        if shot.exists():
            screen = "\n".join(line.rstrip() for line in shot.read_text().splitlines()).strip("\n")
            lines += ["## herdr's interface after the last prompt", "", "````", screen, "````", ""]
        if self.notes:
            lines += ["## Notes", ""] + [f"```\n{n}\n```" for n in self.notes]
        (self.out / "REPORT.md").write_text("\n".join(lines) + "\n")
        return passed, len(self.checks)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--odnu", default=os.environ.get("ODNU_BIN", "odnu"))
    ap.add_argument("--agent", default="claude", choices=sorted(PROFILES))
    ap.add_argument("--out", default=None)
    ap.add_argument("--tasks", help="JSON task file: run its prompts on a clone of a real repo")
    ap.add_argument("--clone-from", help="with --tasks: the repo to clone (only read)")
    ap.add_argument("--wrap-in", choices=["tmux", "herdr"], help="run each agent with `odnu wrap` in a tmux or herdr pane, and type prompts into the pane")
    ap.add_argument("--interface", action="store_true", help="with --wrap-in herdr: attach herdr's interface in a tmux window and type prompts through it")
    args = ap.parse_args()
    if bool(args.tasks) != bool(args.clone_from):
        ap.error("--tasks and --clone-from go together")
    if args.interface and args.wrap_in != "herdr":
        ap.error("--interface goes with --wrap-in herdr")
    spec = json.loads(Path(args.tasks).read_text()) if args.tasks else None
    if spec and spec.get("profile"):
        args.agent = spec["profile"]  # how prompts get answered: "claude" (menus) or "fake"
    out = Path(args.out or tempfile.mkdtemp(prefix="odnu-trial-"))
    out.mkdir(parents=True, exist_ok=True)
    runtime = Path(tempfile.mkdtemp(prefix="odnu-trial-run-"))
    c = Odnu(args.odnu, runtime)
    version = "stand-in agent"
    if args.agent == "claude":
        version = subprocess.run(["claude", "--version"], capture_output=True, text=True).stdout.strip() or "claude (version unknown)"
    log(f"trial folder: {out}")
    log(f"agent: {version}")
    trial = Trial(c, args.agent, out, spec=spec, src=args.clone_from, wrap=args.wrap_in, interface=args.interface)
    try:
        trial.run_tasks() if spec else trial.run()
    except Exception as e:
        trial.stopped = str(e)
        trial.notes.append(f"stopped early: {e}")
        log(f"stopped early: {e}")
        trial.run_after()
        trial.save_state()
        c.cli("server", "stop", "--kill", check=False)
    trial.cleanup()
    passed, total = trial.report(version)
    log(f"{passed}/{total} checks passed{' (stopped early)' if trial.stopped else ''}. Report: {out / 'REPORT.md'}")
    sys.exit(0 if passed == total and total and not trial.stopped else 1)


if __name__ == "__main__":
    main()
