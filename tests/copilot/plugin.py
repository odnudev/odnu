"""Odnu's plugin in the real Copilot CLI, with a stand-in for the model: no sign-in.

Copilot CLI takes the plugin from this repository's marketplace file, as it does from GitHub,
and works with it in folders of its own. A test waits for what it expects to see, never for
a time.

    npm install --global @github/copilot@1.0.129
    python3 tests/copilot/plugin.py              it needs tmux too

It tests target/release/odnu, or the program that ODNU names, with the copilot on the PATH,
or the one that COPILOT names.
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
COPILOT = os.environ.get("COPILOT") or shutil.which("copilot") or "copilot"
SECONDS = 60  # as long as a test waits for what it expects

# What the model is asked, and the commands it has Copilot run for it, one after another.
WORK = {
    "Add a header": ["echo '<h1>Tea</h1>' > header.html"],
    "Add a footer": ["echo '<p>Open every day</p>' > footer.html"],
    "Put up a sign": ["echo open > sign.txt", "cat old.txt"],
    "Write slowly": ["echo '<p>Soon</p>' > soon.html && sleep 60"],
}


class Model(BaseHTTPRequestHandler):
    """Enough of OpenAI's Chat Completions for Copilot CLI: its commands, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.send_response(404)
        self.send_header("content-length", "0")
        self.end_headers()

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

    @staticmethod
    def answer(messages, tools):
        """The next of the commands for the latest prompt, or "Done." once they ran."""
        users = [i for i, m in enumerate(messages) if m["role"] == "user"]
        prompt = text(messages[users[-1]]["content"]) if users else ""
        ran = (
            sum(1 for m in messages[users[-1] :] if m["role"] == "tool") if users else 0
        )
        commands = next((c for k, c in WORK.items() if k in prompt), [])
        names = [(t.get("function") or {}).get("name") for t in tools]
        if ran < len(commands) and "bash" in names:
            args = {"command": commands[ran], "description": "Run it"}
            call = {
                "index": 0,
                "id": f"c{time.time_ns()}",
                "type": "function",
                "function": {"name": "bash", "arguments": json.dumps(args)},
            }
            return {"role": "assistant", "content": None, "tool_calls": [call]}
        return {"role": "assistant", "content": "Done."}


def text(content):
    if isinstance(content, list):
        return "\n".join(p.get("text", "") for p in content if isinstance(p, dict))
    return content or ""


class Window:
    """Copilot CLI's own window, in a tmux of its own."""

    def __init__(self, folder, cwd, env):
        self.tmux = ["tmux", "-S", str(folder / "tmux")]
        self.env = env
        size = ["-x", "120", "-y", "40"]
        self.does(
            "-f", "/dev/null", "new-session", "-d", *size, "-c", str(cwd), COPILOT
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
        # Copilot takes an Enter right behind fast typing for a line of a paste.
        time.sleep(0.5)
        self.press("Enter")

    def close(self):
        self.does("kill-server")


class Plugin(unittest.TestCase):
    def setUp(self):
        (REPO / "target").mkdir(exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="cp-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        home = self.dir / "h"
        for folder in [self.app, home / "bin", self.dir / "run"]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (home / "bin/odnu").symlink_to(ODNU)
        path = f"{home / 'bin'}:{Path(COPILOT).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(home),
            "PATH": path,
            "SHELL": "/bin/sh",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1",
            "COPILOT_OFFLINE": "true",
            "COPILOT_PROVIDER_BASE_URL": f"http://127.0.0.1:{self.model.server_port}/v1",
            "COPILOT_PROVIDER_TYPE": "openai",
            "COPILOT_MODEL": "stand-in",
            "COPILOT_AUTO_UPDATE": "false",
            "COPILOT_DISABLE_LOGIN_SHELL_ENV": "1",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)
        self.copilot("plugin", "marketplace", "add", str(REPO))
        self.copilot("plugin", "install", "odnu@odnu")

    def run_in_app(self, *argv, ends=0):
        """What a program printed, where it ended with `ends`: its errors too, if not 0."""
        ran = subprocess.run(
            argv,
            cwd=self.app,
            env=self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=SECONDS * 3,
            check=False,
        )
        self.assertEqual(ran.returncode, ends, f"{argv}\n{ran.stdout}\n{ran.stderr}")
        return (ran.stdout + (ran.stderr if ends else "")).strip()

    def copilot(self, *args):
        return self.run_in_app(COPILOT, *args)

    def asks(self, prompt, *more):
        return self.copilot("-p", prompt, "--allow-all", "--silent", *more)

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        turns = json.loads(self.odnu("turns", "--json"))
        return {t["input"]: [f["path"] for f in t["files"]] for t in turns}

    def recorded(self, turns):
        """Waits for these turns: Copilot shows a turn's end before its hook is done."""
        until = time.time() + SECONDS
        while (now := self.turns()) != turns:
            self.assertLess(time.time(), until, now)
            time.sleep(0.1)

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def test_a_turn_of_copilot_p_is_recorded_and_undone_and_copilot_hears_of_it(self):
        self.assertEqual(self.asks("Add a header"), "Done.")
        self.assertEqual(self.asks("Add a footer", "--continue"), "Done.")
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.assertEqual(self.turns(), both)
        asked = len(self.model.asked)
        # Copilot ends with 1 where a hook held its prompt back, and says why on stderr.
        undo = [COPILOT, "-p", "/odnu:undo 1", "--allow-all", "--continue"]
        undone = self.run_in_app(*undo, ends=1)
        self.assertIn('Undone: turn 1, "Add a header".', undone)
        self.assertEqual(self.files(), ["footer.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got the command")
        self.asks("What is left?", "--continue")
        told = 'The user undid your turn 1 ("Add a header", which changed header.html)'
        self.assertIn(told, self.model.asked[-1], self.model.asked[-1][-1500:])

    def test_what_a_turn_ran_is_read_from_copilots_own_log(self):
        self.assertEqual(self.asks("Put up a sign"), "Done.")
        [turn] = json.loads(self.odnu("turns", "--json"))
        ran = [(call["tool"], call["what"], call["ok"]) for call in turn["ran"]]
        expected = [
            ("bash", "echo open > sign.txt", True),
            ("bash", "cat old.txt", False),
        ]
        self.assertEqual(ran, expected)

    def test_in_copilots_window_odnus_commands_are_answered_there(self):
        env = self.env | {"COPILOT_ALLOW_ALL": "true"}
        window = Window(self.dir, self.app, env)
        self.addCleanup(window.close)
        window.shows("/ commands")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        # Copilot hands a skill on to its model as the skill's text, which the hook knows.
        window.send("/odnu:undo")
        window.shows('Undone: turn 1, "Add a header".')
        self.assertEqual(self.files(), [])

    def test_a_turn_stopped_with_ctrl_c_is_the_one_undone(self):
        env = self.env | {"COPILOT_ALLOW_ALL": "true"}
        window = Window(self.dir, self.app, env)
        self.addCleanup(window.close)
        window.shows("/ commands")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        window.send("Write slowly")
        until = time.time() + SECONDS
        while not (self.app / "soon.html").exists():
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        # Copilot tells no hook of it, and the turn stays open until the next message.
        window.press("C-c")
        window.shows("Operation cancelled by user")
        window.send("/odnu:undo")
        window.shows('Undone: turn 2, "Write slowly".')
        self.assertEqual(self.files(), ["header.html"])

    def test_a_permission_copilot_asks_for_needs_you_in_odnu(self):
        window = Window(self.dir, self.app, self.env)
        self.addCleanup(window.close)
        window.shows("Do you trust the files in this folder?")
        window.press("Enter")
        window.shows("/ commands")
        window.send("Add a header")
        window.shows("Do you want to run this command?")
        until = time.time() + SECONDS
        while "Run command: echo" not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        self.assertIn("blocked", listed)
        window.press("Enter")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})


if __name__ == "__main__":
    unittest.main(verbosity=2)
