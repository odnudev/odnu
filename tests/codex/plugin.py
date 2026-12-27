"""Odnu's plugin in the real Codex, with a stand-in for the model: no sign-in.

Codex takes the plugin from this repository's marketplace file, as it does from GitHub, and
works with it in folders of its own. A test waits for what it expects to see, never for a
time.

    npm install --global @openai/codex@0.180.0
    python3 tests/codex/plugin.py                it needs tmux too

It tests target/release/odnu, or the program that ODNU names, with the codex on the PATH, or
the one that CODEX names.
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
CODEX = os.environ.get("CODEX") or shutil.which("codex") or "codex"
SECONDS = 60  # as long as a test waits for what it expects

# What the model is asked, and the command it has Codex run for it.
WORK = {
    "Add a header": "echo '<h1>Tea</h1>' > header.html",
    "Add a footer": "echo '<p>Open every day</p>' > footer.html",
}


class Model(BaseHTTPRequestHandler):
    """Enough of the Responses API for Codex: a command for what it knows, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.send_response(404)
        self.send_header("content-length", "0")
        self.end_headers()

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        parts = [part for item in asked["input"] for part in item.get("content") or []]
        self.server.asked.append("\n".join(part.get("text", "") for part in parts))
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("connection", "close")
        self.end_headers()
        response = {
            "id": "r1",
            "object": "response",
            "status": "in_progress",
            "output": [],
        }
        self.event("response.created", response=response)
        item = self.answer(asked["input"])
        self.event("response.output_item.done", output_index=0, item=item)
        used = {"input_tokens": 1, "output_tokens": 1, "total_tokens": 2}
        done = response | {"status": "completed", "output": [item], "usage": used}
        self.event("response.completed", response=done)
        self.close_connection = True

    def event(self, kind, **data):
        self.wfile.write(
            f"event: {kind}\ndata: {json.dumps(data | {'type': kind})}\n\n".encode()
        )
        self.wfile.flush()

    @staticmethod
    def answer(conversation):
        for item in reversed(conversation):
            if item.get("type") == "function_call_output":
                break
            for part in item.get("content") or []:
                command = WORK.get(part.get("text", "").strip())
                if command and item.get("role") == "user":
                    arguments = json.dumps({"cmd": command})
                    call = {"type": "function_call", "name": "exec_command", "id": "f1"}
                    return call | {
                        "call_id": f"c{time.time_ns()}",
                        "arguments": arguments,
                    }
        said = [{"type": "output_text", "text": "Done.", "annotations": []}]
        return {"type": "message", "role": "assistant", "id": "m1", "content": said}


class Window:
    """Codex's own window, in a tmux of its own."""

    def __init__(self, folder, cwd, env):
        self.tmux = ["tmux", "-S", str(folder / "tmux")]
        self.env = env
        size = ["-x", "120", "-y", "40"]
        self.does("-f", "/dev/null", "new-session", "-d", *size, "-c", str(cwd), CODEX)

    def does(self, *command):
        ran = subprocess.run(
            [*self.tmux, *command],
            env=self.env,
            check=True,
            capture_output=True,
            text=True,
        )
        return ran.stdout

    def shows(self, text):
        until = time.time() + SECONDS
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
        self.shows(f"› {text}")
        # Codex takes an Enter right behind fast typing for a line of a paste.
        time.sleep(0.5)
        self.press("Enter")

    def close(self):
        self.does("kill-server")


class Plugin(unittest.TestCase):
    def setUp(self):
        # Codex doesn't care for a home in the system's folder for temporary files. The names
        # are short, as Codex has a socket deep in there, and a Mac allows 103 characters.
        (REPO / "target").mkdir(exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="cx-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        home = self.dir / "h"
        for folder in [self.app, home / ".codex", home / "bin", self.dir / "run"]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (home / "bin/odnu").symlink_to(ODNU)
        path = f"{home / 'bin'}:{Path(CODEX).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(home),
            "PATH": path,
            "SHELL": "/bin/sh",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        (home / ".codex/config.toml").write_text(
            f"""\
model = "gpt-5.5"
model_provider = "stand-in"
approval_policy = "never"
sandbox_mode = "danger-full-access"
check_for_update_on_startup = false

[model_providers.stand-in]
name = "Stand-in"
base_url = "http://127.0.0.1:{self.model.server_port}/v1"
wire_api = "responses"

[projects."{self.app}"]
trust_level = "trusted"

[analytics]
enabled = false

[notice.model_migrations]
"gpt-5.5" = "gpt-6-sol"
"""
        )
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)
        self.codex("plugin", "marketplace", "add", str(REPO))
        self.codex("plugin", "add", "odnu@odnu")

    def run_in_app(self, *argv):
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
        self.assertEqual(ran.returncode, 0, f"{argv}\n{ran.stdout}\n{ran.stderr}")
        return ran.stdout.strip()

    def codex(self, *args):
        return self.run_in_app(CODEX, *args)

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        turns = json.loads(self.odnu("turns", "--json"))
        return {t["input"]: [f["path"] for f in t["files"]] for t in turns}

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def test_a_turn_of_codex_exec_is_recorded_and_undone_and_codex_hears_of_it(self):
        run = ["exec", "--dangerously-bypass-hook-trust"]
        again = ["exec", "resume", "--last", "--dangerously-bypass-hook-trust"]
        self.assertEqual(self.codex(*run, "Add a header"), "Done.")
        self.assertEqual(self.codex(*again, "Add a footer"), "Done.")
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.assertEqual(self.turns(), both)
        asked = len(self.model.asked)
        self.codex(*again, "odnu undo 1")
        self.assertEqual(self.files(), ["footer.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got the command")
        self.codex(*again, "What is left?")
        told = 'The user undid your turn 1 ("Add a header", which changed header.html)'
        self.assertTrue(told in self.model.asked[-1], self.model.asked[-1][-1500:])

    def test_a_turn_in_codexs_window_ends_with_how_to_take_it_back(self):
        window = Window(self.dir, self.app, self.env)
        # Codex's background processes: what runs from the folder of this test's home.
        ends = ["pkill", "-f", str(self.dir / "h/.codex")]
        self.addCleanup(subprocess.run, ends, check=False)
        self.addCleanup(window.close)
        window.shows("Hooks need review")
        window.press("Down")
        window.shows("› 2. Trust all and continue")
        window.press("Enter")
        window.shows("Ask Codex to do anything")
        window.send("Add a header")
        window.shows("header.html +1 · odnu undo 1 takes this back")
        # Said once on a computer, where the first turn is recorded.
        window.shows("Odnu records your turns here from now on")
        self.assertEqual(self.files(), ["header.html"])
        window.send("odnu undo")
        window.shows('Undone: turn 1, "Add a header".')
        self.assertEqual(self.files(), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
