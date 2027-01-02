"""Odnu's plugin in the real Droid, with a stand-in for the model: no sign-in.

Droid takes the plugin from this repository, as a marketplace of plugins, and works with it in
folders of its own. The tests run `droid exec`, which takes a model of your own with no Factory
account; Droid's own window asks for one. A test waits for what it expects, never for a time.

    npm install --global droid@1.44.1
    python3 tests/droid/plugin.py

It tests target/release/odnu, or the program that ODNU names, with the droid on the PATH, or
the one that DROID names.
"""

import json
import os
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
DROID = os.environ.get("DROID") or shutil.which("droid") or "droid"
SECONDS = 60  # as long as a test waits for what it expects

# What the model is asked, and the calls it has Droid make for it, one after another: a
# command is a string.
WORK = {
    "Add a header": ["echo '<h1>Tea</h1>' > header.html"],
    "Add a footer": ["echo '<p>Open every day</p>' > footer.html"],
    "Put up a sign": ["echo open > sign.txt", "cat old.txt"],
    "Write the menu": [
        ("Create", {"file_path": "menu.html", "content": "<ul>Tea</ul>\n"}),
        ("Edit", {"file_path": "menu.html", "old_str": "Tea", "new_str": "Coffee"}),
    ],
}


class Model(BaseHTTPRequestHandler):
    """Enough of OpenAI's Chat Completions for Droid: its calls, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = asked.get("messages", [])
        self.server.asked.append("\n".join(text(m.get("content")) for m in messages))
        delta = self.answer(messages)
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
            chunk = {"id": "c1", "object": "chat.completion.chunk", "model": "m"}
            self.wfile.write(f"data: {json.dumps(chunk | choices)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()
        self.close_connection = True

    @staticmethod
    def answer(messages):
        """The next call for the latest prompt, or "Done." once they were made. The prompt is
        the latest user message, word for word: Odnu's word of an undo comes in one of its
        own."""
        users = [i for i, m in enumerate(messages) if m["role"] == "user"]
        if not users:
            return {"role": "assistant", "content": "Done."}
        said = text(messages[users[-1]]["content"]).strip()
        calls = WORK.get(said, [])
        made = sum(1 for m in messages[users[-1] :] if m["role"] == "tool")
        if made >= len(calls):
            return {"role": "assistant", "content": "Done."}
        tool, args = calls[made], None
        if isinstance(tool, str):
            args = {"summary": "Run the command", "command": tool, "riskLevel": "low"}
            tool = "Execute"
        else:
            tool, args = tool
        call = {
            "index": 0,
            "id": f"call_{time.time_ns()}",
            "type": "function",
            "function": {"name": tool, "arguments": json.dumps(args)},
        }
        return {"role": "assistant", "content": None, "tool_calls": [call]}


def text(content):
    if isinstance(content, list):
        return "\n".join(p.get("text", "") for p in content if isinstance(p, dict))
    return content or ""


def settings(port):
    """Droid's settings: the stand-in, a model of the user's own, and nothing sent to Factory,
    by its plugin commands either."""
    model = {
        "model": "m",
        "displayName": "Stand-in",
        "baseUrl": f"http://127.0.0.1:{port}/v1",
        "apiKey": "stand-in",
        "provider": "generic-chat-completion-api",
        "maxOutputTokens": 1000,
    }
    return {
        "customModels": [model],
        "telemetry": {"enabled": False},
        "cloudSessionSync": False,
    }


class Plugin(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        """The marketplace Droid takes the plugin from: this repository's files for it, in a
        folder that has its name, as Droid names one from GitHub by its repository."""
        (REPO / "target").mkdir(exist_ok=True)
        cls.market = Path(tempfile.mkdtemp(prefix="drd-market-", dir=REPO / "target"))
        for name in [".factory-plugin", "droid-plugin", ".claude-plugin", "plugin"]:
            shutil.copytree(REPO / name, cls.market / "odnu" / name, symlinks=True)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.market, ignore_errors=True)

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="drd-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        self.home = self.dir / "h"
        for folder in [
            self.app,
            self.home / "bin",
            self.home / ".factory",
            self.dir / "run",
        ]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (self.home / "bin/odnu").symlink_to(ODNU)
        settings_file = self.home / ".factory/settings.json"
        settings_file.write_text(json.dumps(settings(self.model.server_port)))
        path = f"{self.home / 'bin'}:{Path(DROID).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(self.home),
            "PATH": path,
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1,localhost",
            "no_proxy": "127.0.0.1,localhost",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)

    def install(self, plugin="odnu@odnu"):
        """The plugin, as a person installs it: from the marketplace, for all their folders."""
        self.run_in_app(
            DROID, "plugin", "marketplace", "add", str(self.market / "odnu")
        )
        self.run_in_app(DROID, "plugin", "install", plugin, "--scope", "user")

    def run_in_app(self, *argv, ends=0, env=None):
        """What a program printed, its errors too."""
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
        said = (ran.stdout + ran.stderr).strip()
        self.assertEqual(ran.returncode, ends, f"{argv}\n{said}")
        return said

    def asks(self, prompt, session=None, ends=0, env=None):
        """A turn of `droid exec`, or one more in a session that has had some."""
        more = ["-s", session] if session else []
        exec_ = ["exec", "--no-telemetry", "--no-cloud-sync", "--auto", "high"]
        argv = [DROID, *exec_, "-m", "custom:m", *more, prompt]
        return self.run_in_app(*argv, ends=ends, env=env)

    def session(self):
        """The session Droid keeps of what was asked here, the latest."""
        logs = sorted(
            (self.home / ".factory/sessions").glob("*/*.jsonl"),
            key=lambda p: p.stat().st_mtime,
        )
        return logs[-1].stem

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def all_turns(self):
        return json.loads(self.odnu("turns", "--all", "--json"))

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        return {t["input"]: [f["path"] for f in t["files"]] for t in self.all_turns()}

    def recorded(self, turns):
        """Waits for these turns: Droid shows a turn's end before its hook is done."""
        until = time.time() + SECONDS
        while (now := self.turns()) != turns:
            self.assertLess(time.time(), until, now)
            time.sleep(0.1)

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def test_a_turn_of_droid_exec_is_recorded_undone_and_heard_of(self):
        self.install()
        said = self.asks("Add a header")
        self.assertIn("Done.", said)
        # Once on each computer, what Odnu does here; and Droid takes every hook it has.
        self.assertIn("Odnu records your turns here from now on", said)
        self.assertNotIn("Ignored hook", said)
        self.recorded({"Add a header": ["header.html"]})
        session = self.session()
        asked = len(self.model.asked)
        # Odnu answers it in the model's place: Droid says so, and fails the run.
        said = self.asks("/odnu-undo", session, ends=1)
        self.assertIn('Undone: turn 1, "Add a header".', said)
        self.assertIn("/odnu-redo 1 brings it back.", said)
        self.assertEqual(self.files(), [])
        self.assertEqual(len(self.model.asked), asked, "the model got the command")
        said = self.asks("Add a footer", session)
        self.assertNotIn("Odnu records your turns", said)
        # Its model hears of it with the next prompt, in a message of its own.
        self.assertIn("The user undid your turn 1", self.model.asked[asked])
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.recorded(both)
        # The session went on in another run: the same terminal, its turns numbered on.
        turns = self.all_turns()
        self.assertEqual({t["terminal"] for t in turns}, {turns[0]["terminal"]})
        self.assertEqual([t["turn"] for t in turns], [1, 2])
        self.assertEqual([t["app"] for t in turns], ["droid", "droid"])

    def test_what_a_turn_ran_is_read_from_droids_own_log(self):
        self.install()
        self.asks("Put up a sign")
        self.asks("Write the menu", self.session())
        self.recorded({"Put up a sign": ["sign.txt"], "Write the menu": ["menu.html"]})
        until = time.time() + SECONDS
        while not all((turns := self.all_turns())[i].get("ran") for i in range(2)):
            self.assertLess(time.time(), until, turns)
            time.sleep(0.1)
        ran = [[(c["tool"], c["what"], c["ok"]) for c in t["ran"]] for t in turns]
        self.assertEqual(
            ran,
            [
                [
                    ("Execute", "echo open > sign.txt", True),
                    ("Execute", "cat old.txt", False),
                ],
                [("Create", "menu.html", True), ("Edit", "menu.html", True)],
            ],
        )
        self.assertTrue(
            turns[0]["ran"][1]["error"].startswith("exit code 1 · cat: old.txt"),
            turns[0]["ran"][1],
        )

    def test_its_commands_are_answered_and_take_no_turn(self):
        self.install()
        self.asks("Add a header")
        session = self.session()
        self.recorded({"Add a header": ["header.html"]})
        asked = len(self.model.asked)
        said = self.asks("/odnu-turns", session, ends=1)
        self.assertIn('1  "Add a header": header.html, +1 -0', said)
        # As the other agents have it, typed: it goes to the hook as it is.
        said = self.asks("/odnu:undo 1", session, ends=1)
        self.assertIn('Undone: turn 1, "Add a header".', said)
        self.assertEqual(self.files(), [])
        said = self.asks("/odnu-redo", session, ends=1)
        self.assertIn('Brought back: turn 1, "Add a header".', said)
        self.assertEqual(self.files(), ["header.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got a command")
        self.assertEqual([t["turn"] for t in self.all_turns()], [1])

    def test_without_odnu_a_command_tells_the_model_what_to_say(self):
        self.install()
        env = self.env | {"PATH": f"{Path(DROID).parent}:/usr/bin:/bin"}
        self.asks("/odnu-undo", env=env)
        # The skill's words, which Droid gives its model once no hook has answered.
        self.assertIn("missing or older than 0.35", self.model.asked[-1])

    def test_the_plugin_made_for_claude_code_records_droid_as_itself(self):
        # Droid takes plugins made for Claude Code too, and the marketplace Droid reads
        # first lists its own: this one is a folder that has the other only.
        shutil.rmtree(self.market / "odnu" / ".factory-plugin")
        self.addCleanup(
            shutil.copytree,
            REPO / ".factory-plugin",
            self.market / "odnu" / ".factory-plugin",
        )
        self.install()
        self.asks("Add a header")
        self.recorded({"Add a header": ["header.html"]})
        self.assertEqual([t["app"] for t in self.all_turns()], ["droid"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
