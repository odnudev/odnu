"""Odnu's plugin in the real Grok Build, with a stand-in for the model: no sign-in.

Grok Build takes the plugin from this repository's marketplace file, as it does from GitHub,
and works with it in folders of its own. One test runs Grok in a terminal of Odnu's own,
with no plugin at all. A test waits for what it expects to see, never for a time.

    npm install --global @xai-official/grok@1.0.122
    python3 tests/grok/plugin.py              it needs tmux too

It tests target/release/odnu, or the program that ODNU names, with the grok on the PATH, or
the one that GROK names.
"""

import json
import os
import re
import shutil
import subprocess
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
ODNU = os.environ.get("ODNU") or str(REPO / "target/release/odnu")
GROK = os.environ.get("GROK") or shutil.which("grok") or "grok"
SECONDS = 60  # as long as a test waits for what it expects

# What the model is asked, and the commands it has Grok run for it, one after another.
WORK = {
    "Add a header": ["echo '<h1>Tea</h1>' > header.html"],
    "Add a footer": ["echo '<p>Open every day</p>' > footer.html"],
    "Add a menu": ["echo '<ul>Tea</ul>' > menu.html"],
    "Put up a sign": ["echo open > sign.txt", "cat old.txt"],
    "Write slowly": ["echo '<p>Soon</p>' > soon.html && sleep 60"],
}

CONFIG = """[models]
default = "stand-in"

[model.stand-in]
base_url = "http://127.0.0.1:{port}/v1"
env_key = "STAND_IN_KEY"
api_backend = "chat_completions"

[cli]
auto_update = false
"""


class Model(BaseHTTPRequestHandler):
    """Enough of OpenAI's Chat Completions for Grok Build: its commands, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        body = json.dumps({"object": "list", "data": [{"id": "stand-in"}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        said = [text(m.get("content")) for m in asked["messages"]]
        self.server.asked.append("\n".join(said))
        delta = self.answer(asked["messages"], asked.get("tools") or [])
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("connection", "close")
        self.end_headers()
        ends = "tool_calls" if "tool_calls" in delta else "stop"
        used = {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
        for choices in (
            {"choices": [{"index": 0, "delta": delta, "finish_reason": None}]},
            {"choices": [{"index": 0, "delta": {}, "finish_reason": ends}]},
            {"choices": [], "usage": used},
        ):
            chunk = {"id": "c1", "object": "chat.completion.chunk", "model": "stand-in"}
            self.wfile.write(f"data: {json.dumps(chunk | choices)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()
        self.close_connection = True

    def answer(self, messages, tools):
        """The next of the commands for the latest prompt typed, or "Done." once they ran.
        Grok puts what was typed in `<user_query>`, and adds messages of its own. A test can
        hold the first command back at a gate."""
        typed = [
            i
            for i, m in enumerate(messages)
            if m["role"] == "user" and "<user_query>" in text(m["content"])
        ]
        prompt = text(messages[typed[-1]]["content"]) if typed else ""
        ran = (
            sum(1 for m in messages[typed[-1] :] if m["role"] == "tool") if typed else 0
        )
        commands = next((c for k, c in WORK.items() if k in prompt), [])
        names = [(t.get("function") or {}).get("name") for t in tools]
        if ran < len(commands) and "run_terminal_command" in names:
            if ran == 0 and self.server.gate:
                self.server.gate.wait(SECONDS)
            args = {"command": commands[ran], "description": "Run it"}
            call = {
                "index": 0,
                "id": f"c{time.time_ns()}",
                "type": "function",
                "function": {
                    "name": "run_terminal_command",
                    "arguments": json.dumps(args),
                },
            }
            return {"role": "assistant", "content": None, "tool_calls": [call]}
        return {"role": "assistant", "content": "Done."}


def text(content):
    if isinstance(content, list):
        return "\n".join(p.get("text", "") for p in content if isinstance(p, dict))
    return content or ""


class Window:
    """Grok Build's own window, in a tmux of its own."""

    def __init__(self, folder, cwd, env, *args):
        self.tmux = ["tmux", "-S", str(folder / "tmux")]
        self.env = env
        size = ["-x", "120", "-y", "40"]
        self.does(
            "-f", "/dev/null", "new-session", "-d", *size, "-c", str(cwd), GROK, *args
        )

    def does(self, *command):
        ran = subprocess.run(
            [*self.tmux, *command],
            env=self.env,
            check=True,
            capture_output=True,
            text=True,
        )
        return ran.stdout

    def shows(self, text, seconds=SECONDS):
        until = time.time() + seconds
        while time.time() < until:
            # Without its spaces, as a line may be wrapped anywhere.
            screen = self.does("capture-pane", "-p")
            if re.sub(r"\s", "", text) in re.sub(r"\s", "", screen):
                return
            time.sleep(0.1)
        raise AssertionError(f"no {text!r} in\n{screen}")

    def press(self, key):
        self.does("send-keys", key)

    def send(self, text):
        self.does("send-keys", "-l", text)
        self.shows(f"❯ {text}")
        self.press("Enter")

    def close(self):
        self.does("kill-server")


class Plugin(unittest.TestCase):
    def setUp(self):
        (REPO / "target").mkdir(exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="gk-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        self.model.gate = None
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        home = self.dir / "h"
        self.grok_home = self.dir / "grok"
        for folder in [self.app, home / "bin", self.dir / "run", self.grok_home]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (home / "bin/odnu").symlink_to(ODNU)
        config = CONFIG.format(port=self.model.server_port)
        (self.grok_home / "config.toml").write_text(config)
        path = f"{home / 'bin'}:{Path(GROK).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(home),
            "PATH": path,
            "SHELL": "/bin/sh",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1",
            "GROK_HOME": str(self.grok_home),
            "STAND_IN_KEY": "stand-in",
            "GROK_DISABLE_AUTOUPDATER": "1",
            "GROK_TELEMETRY_ENABLED": "0",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)
        self.grok("plugin", "marketplace", "add", str(REPO))
        self.grok("plugin", "install", "odnu", "--trust")

    def run_in_app(self, *argv, ends=0, env=None):
        """What a program printed, where it ended with `ends`: its errors too, if not 0."""
        ran = subprocess.run(
            argv,
            cwd=self.app,
            env=env or self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=SECONDS * 3,
            check=False,
        )
        self.assertEqual(ran.returncode, ends, f"{argv}\n{ran.stdout}\n{ran.stderr}")
        return (ran.stdout + (ran.stderr if ends else "")).strip()

    def grok(self, *args):
        return self.run_in_app(GROK, *args)

    def asks(self, prompt, *more):
        return self.grok("-p", prompt, "--always-approve", *more)

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        turns = json.loads(self.odnu("turns", "--json"))
        return {t["input"]: [f["path"] for f in t["files"]] for t in turns}

    def recorded(self, turns):
        """Waits for these turns: Grok shows a turn's end before its hook is done."""
        until = time.time() + SECONDS
        while (now := self.turns()) != turns:
            self.assertLess(time.time(), until, now)
            time.sleep(0.1)

    def ended(self, n):
        """Waits for turn n to end in Odnu: Grok shows that it stopped a turn before the hook
        that tells Odnu is done, and a command sent then would find the turn still open."""
        until = time.time() + SECONDS
        while True:
            turns = json.loads(self.odnu("turns", "--json"))
            if any(t["turn"] == n and t["state"] == "finished" for t in turns):
                return
            self.assertLess(time.time(), until, turns)
            time.sleep(0.1)

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def window(self, *args):
        window = Window(self.dir, self.app, self.env, *args)
        self.addCleanup(window.close)
        window.shows("Do you trust the contents of this directory?")
        window.press("y")
        window.shows("Signed in with API key")
        return window

    def test_a_turn_of_grok_p_is_recorded_and_undone_and_grok_hears_of_it(self):
        self.assertEqual(self.asks("Add a header"), "Done.")
        self.assertEqual(self.asks("Add a footer", "--continue"), "Done.")
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.assertEqual(self.turns(), both)
        asked = len(self.model.asked)
        # Grok ends with 1 where a hook held its prompt back, and says why on stderr.
        undo = [GROK, "-p", "/odnu:undo 1", "--always-approve", "--continue"]
        undone = self.run_in_app(*undo, ends=1)
        self.assertIn('Undone: turn 1, "Add a header".', undone)
        self.assertEqual(self.files(), ["footer.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got the command")
        # Grok gives its model what a hook says with what a tool gave back.
        self.assertEqual(self.asks("Add a menu", "--continue"), "Done.")
        told = 'The user undid your turn 1 ("Add a header", which changed header.html)'
        heard = [a for a in self.model.asked if told in a]
        self.assertTrue(heard, self.model.asked[-1][-1500:])
        menu = heard[0].index("Add a menu")
        self.assertLess(heard[0].index("exit: 0", menu), heard[0].index(told))
        # The session went on in other processes, and the first turn kept what it ran.
        [first, *_] = json.loads(self.odnu("turns", "--json"))
        self.assertEqual(first["input"], "Add a header")
        self.assertEqual(
            [r["what"] for r in first.get("ran", [])], [WORK["Add a header"][0]]
        )

    def test_what_a_turn_ran_is_read_from_groks_own_log(self):
        self.assertEqual(self.asks("Put up a sign"), "Done.")
        [turn] = json.loads(self.odnu("turns", "--json"))
        ran = [(call["tool"], call["what"], call["ok"]) for call in turn["ran"]]
        expected = [
            ("run_terminal_command", "echo open > sign.txt", True),
            ("run_terminal_command", "cat old.txt", False),
        ]
        self.assertEqual(ran, expected)

    def test_in_groks_window_odnus_commands_are_answered_there(self):
        window = self.window("--always-approve")
        window.send("Add a header")
        window.shows("Odnu records your turns here from now on")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        window.send("/turns")
        window.shows('1 "Add a header": header.html, +1 -0')
        # Grok's own `/undo` has that name, so it lists Odnu's as `/odnu:undo`.
        window.send("/odnu:undo")
        window.shows('Undone: turn 1, "Add a header".')
        self.assertEqual(self.files(), [])

    def test_a_turn_stopped_with_ctrl_c_is_the_one_undone(self):
        window = self.window("--always-approve")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        window.send("Write slowly")
        until = time.time() + SECONDS
        while not (self.app / "soon.html").exists():
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        window.press("C-c")
        window.shows("Turn cancelled by user")
        self.ended(2)
        window.send("/odnu:undo")
        window.shows('Undone: turn 2, "Write slowly".')
        self.assertEqual(self.files(), ["header.html"])

    def test_a_permission_grok_asks_for_needs_you_in_odnu(self):
        window = self.window()
        window.send("Add a header")
        window.shows("Yes, proceed")
        until = time.time() + SECONDS
        asks = "run_terminal_command: echo"
        while asks not in (listed := self.odnu("ls")) or "blocked" not in listed:
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        window.press("Enter")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})

    def test_grok_in_a_terminal_of_odnus_needs_no_plugin(self):
        # A Grok of its own, with nothing of Odnu's: it reports what it does to the terminal
        # it runs in, and its own log says what a turn ran. Odnu was started in VS Code's
        # terminal, say, where Grok would ask nothing: it runs in Odnu's all the same.
        bare = self.dir / "bare"
        bare.mkdir()
        shutil.copy(self.grok_home / "config.toml", bare / "config.toml")
        env = self.env | {"GROK_HOME": str(bare), "TERM_PROGRAM": "vscode"}
        run = ["run", "--bg", "--name", "g", "--", GROK, "--always-approve", "--trust"]
        self.run_in_app(ODNU, *run, env=env)
        until = time.time() + SECONDS
        while "idle" not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        # Its turn opens as it says it works, and its first command waits for the files
        # the turn starts from: a model that answers at once would beat them. The turn is
        # listed before they are, with no `base` yet.
        self.model.gate = threading.Event()
        self.odnu("send", "g", "Put up a sign")
        until = time.time() + SECONDS
        while not any(
            t.get("base") for t in json.loads(self.odnu("turns", "g", "--json"))
        ):
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        self.model.gate.set()
        until = time.time() + SECONDS
        while not (turns := json.loads(self.odnu("turns", "g", "--json"))) or not turns[
            0
        ].get("ran"):
            self.assertLess(time.time(), until, turns)
            time.sleep(0.1)
        [turn] = turns
        self.assertEqual(turn["input"], "Put up a sign")
        self.assertEqual([f["path"] for f in turn["files"]], ["sign.txt"])
        ran = [(call["what"], call["ok"]) for call in turn["ran"]]
        self.assertEqual(ran, [("echo open > sign.txt", True), ("cat old.txt", False)])


if __name__ == "__main__":
    unittest.main(verbosity=2)
