"""Odnu's plugin in the real OpenCode, with a stand-in for the model: no sign-in.

OpenCode takes the plugin from this repository's folder, as it does from a release, and works
with it in folders of its own. A test waits for what it expects to see, never for a time.

    npm install --global opencode-ai@1.19.6
    python3 tests/opencode/plugin.py              it needs tmux too

It tests target/release/odnu, or the program that ODNU names, with the opencode on the PATH,
or the one that OPENCODE names.

OpenCode installs a package of its own into each folder it reads its settings from, the first
time it starts with that folder. The tests do that once, with the plugin installed from this
repository's folder, and give each test a copy.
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
OPENCODE = os.environ.get("OPENCODE") or shutil.which("opencode") or "opencode"
SECONDS = 60  # as long as a test waits for what it expects
# The first start in a new home installs OpenCode's package there, from npm.
FIRST_SECONDS = 300

# What the model is asked, and the calls it has OpenCode make for it, one after another: a
# command is a string.
WORK = {
    "Add a header": ["echo '<h1>Tea</h1>' > header.html"],
    "Add a footer": ["echo '<p>Open every day</p>' > footer.html"],
    "Add a menu": ["echo '<ul>Tea</ul>' > menu.html"],
    "Put up a sign": ["echo open > sign.txt", "cat old.txt"],
    "Write slowly": ["echo '<p>Soon</p>' > soon.html && sleep 60"],
    "Ask a helper": [
        (
            "task",
            {
                "description": "Look around",
                "prompt": "Say hello",
                "subagent_type": "general",
            },
        )
    ],
}


class Model(BaseHTTPRequestHandler):
    """Enough of OpenAI's Chat Completions for OpenCode: its calls, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        body = json.dumps({"object": "list", "data": [{"id": "m"}]}).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        messages = asked.get("messages", [])
        said = [text(m.get("content")) for m in messages]
        # Its other calls give a session its title; only the agent's count.
        if any(s.startswith("Generate a title") for s in said):
            delta = {"role": "assistant", "content": "Tea"}
        else:
            self.server.asked.append("\n".join(said))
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
        what a part of the latest user message says exactly: Odnu's word of an undo comes in
        a part of its own."""
        users = [i for i, m in enumerate(messages) if m["role"] == "user"]
        if not users:
            return {"role": "assistant", "content": "Done."}
        parts = [p.strip().strip('"') for p in parts_of(messages[users[-1]]["content"])]
        calls = next((c for k, c in WORK.items() if k in parts), [])
        made = sum(1 for m in messages[users[-1] :] if m["role"] == "tool")
        if made < len(calls):
            tool, args = calls[made], None
            if isinstance(tool, str):
                tool, args = "bash", {"command": tool, "description": "Run it"}
            else:
                tool, args = tool
            call = {
                "index": 0,
                "id": f"c{time.time_ns()}",
                "type": "function",
                "function": {"name": tool, "arguments": json.dumps(args)},
            }
            return {"role": "assistant", "content": None, "tool_calls": [call]}
        return {"role": "assistant", "content": "Done."}


def parts_of(content):
    if isinstance(content, list):
        return [p.get("text", "") for p in content if isinstance(p, dict)]
    return [content or ""]


def text(content):
    return "\n".join(parts_of(content))


class Window:
    """OpenCode's own window, in a tmux of its own."""

    def __init__(self, folder, cwd, env, *args):
        self.tmux = ["tmux", "-S", str(folder / "tmux")]
        self.env = env
        size = ["-x", "120", "-y", "40"]
        self.does(
            "-f",
            "/dev/null",
            "new-session",
            "-d",
            *size,
            "-c",
            str(cwd),
            OPENCODE,
            *args,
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
        self.shows(text)
        self.press("Enter")

    def picks(self, command, title):
        """One of the commands in OpenCode's menu: typed, then picked there once it shows."""
        self.does("send-keys", "-l", command)
        self.shows(title)
        self.press("Enter")

    def close(self):
        self.does("kill-server")


class Plugin(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        """The folder of OpenCode's settings as after its first turn, for each test to copy."""
        (REPO / "target").mkdir(exist_ok=True)
        cls.seed = Path(tempfile.mkdtemp(prefix="oc-seed-", dir=REPO / "target"))
        model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        model.asked = []
        threading.Thread(target=model.serve_forever, daemon=True).start()
        settings = cls.seed / ".config/opencode"
        settings.mkdir(parents=True)
        (settings / "opencode.json").write_text(json.dumps(config(model.server_port)))
        (cls.seed / "app").mkdir()
        # The plugin's events go to an odnu that answers nothing: no server of Odnu's.
        (cls.seed / "bin").mkdir()
        (cls.seed / "bin/odnu").write_text("#!/bin/sh\ncat >/dev/null\n")
        (cls.seed / "bin/odnu").chmod(0o755)
        path = f"{cls.seed / 'bin'}:{Path(OPENCODE).parent}:{os.environ['PATH']}"
        # OpenCode keeps its settings in XDG_CONFIG_HOME where that is set, as it is on
        # GitHub's Linux machines, and not in the home given here.
        inherited = {k: v for k, v in os.environ.items() if not k.startswith("XDG_")}
        env = {**inherited, "HOME": str(cls.seed), "PATH": path, **QUIET}

        def opencode(*args):
            subprocess.run(
                [OPENCODE, *args],
                env=env,
                cwd=cls.seed / "app",
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=FIRST_SECONDS,
                check=True,
            )

        try:
            # With a plugin to load, its first turn waits for the package to be installed.
            opencode("plugin", str(REPO / "opencode-plugin"), "--global")
            opencode("run", "Hello", "--auto")
        finally:
            model.shutdown()
            model.server_close()
        assert (settings / "node_modules").is_dir(), sorted(settings.iterdir())

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.seed, ignore_errors=True)

    def setUp(self):
        self.dir = Path(tempfile.mkdtemp(prefix="oc-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        self.home = self.dir / "h"
        for folder in [self.app, self.home / "bin", self.dir / "run"]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (self.home / "bin/odnu").symlink_to(ODNU)
        self.settings = self.home / ".config/opencode"
        shutil.copytree(self.seed / ".config/opencode", self.settings)
        self.configure()
        path = f"{self.home / 'bin'}:{Path(OPENCODE).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(self.home),
            "PATH": path,
            "SHELL": "/bin/sh",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1,localhost",
            "no_proxy": "127.0.0.1,localhost",
            **QUIET,
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)

    def configure(self, **more):
        """OpenCode's settings: the stand-in for its model, and what a test adds."""
        settings = json.loads((self.settings / "opencode.json").read_text())
        settings.update(config(self.model.server_port), **more)
        (self.settings / "opencode.json").write_text(json.dumps(settings))

    def run_in_app(self, *argv, ends=0, env=None, seconds=SECONDS):
        """What a program printed, where it ended with `ends`: its errors too, if not 0."""
        ran = subprocess.run(
            argv,
            cwd=self.app,
            env=env or self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            text=True,
            timeout=seconds * 3,
            check=False,
        )
        self.assertEqual(ran.returncode, ends, f"{argv}\n{ran.stdout}\n{ran.stderr}")
        return (ran.stdout + (ran.stderr if ends else "")).strip()

    def opencode(self, *args):
        return self.run_in_app(OPENCODE, *args)

    def asks(self, prompt, *more):
        # Each word apart, as a person types them: one with spaces in it OpenCode quotes.
        return self.opencode("run", *prompt.split(), "--auto", *more)

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        turns = json.loads(self.odnu("turns", "--all", "--json"))
        return {t["input"]: [f["path"] for f in t["files"]] for t in turns}

    def recorded(self, turns):
        """Waits for these turns: OpenCode shows a turn's end before its plugin is done."""
        until = time.time() + SECONDS
        while (now := self.turns()) != turns:
            self.assertLess(time.time(), until, now)
            time.sleep(0.1)

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def window(self):
        window = Window(self.dir, self.app, self.env)
        self.addCleanup(window.close)
        window.shows("Ask anything")
        return window

    def test_a_turn_of_opencode_run_is_recorded_undone_and_heard_of(self):
        self.assertIn("Done.", self.asks("Add a header"))
        self.assertIn("Done.", self.asks("Add a footer", "--continue"))
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.recorded(both)
        # A command typed with its number goes on to the model as a message: Odnu answers
        # it first, and tells the model so. It is no turn of Odnu's.
        self.asks("/odnu:undo 1", "--continue")
        self.assertEqual(self.files(), ["footer.html"])
        told = "The user typed `/odnu:undo 1`, one of Odnu's commands"
        self.assertIn(told, self.model.asked[-1])
        self.assertEqual(len(self.turns()), 2)
        # The model hears of the undo with the next prompt.
        asked = len(self.model.asked)
        self.assertIn("Done.", self.asks("Add a menu", "--continue"))
        told = 'The user undid your turn 1 ("Add a header", which changed header.html)'
        heard = [a for a in self.model.asked[asked:] if told in a]
        self.assertTrue(heard, self.model.asked[-1][-1500:])
        # The session went on in other processes, and each turn kept what it ran.
        turns = json.loads(self.odnu("turns", "--all", "--json"))
        self.assertEqual([t["input"] for t in turns], [*both, "Add a menu"])
        for turn in turns:
            ran = [r["what"] for r in turn.get("ran", [])]
            self.assertEqual(ran, WORK[turn["input"]], turn)

    def test_what_a_turn_ran_is_read_from_what_the_plugin_keeps(self):
        self.assertIn("Done.", self.asks("Put up a sign"))
        self.recorded({"Put up a sign": ["sign.txt"]})
        [turn] = json.loads(self.odnu("turns", "--all", "--json"))
        ran = [(call["tool"], call["what"], call["ok"]) for call in turn["ran"]]
        expected = [
            ("bash", "echo open > sign.txt", True),
            ("bash", "cat old.txt", False),
        ]
        self.assertEqual(ran, expected)
        self.assertTrue(turn["ran"][1]["error"].startswith("exit code 1 · cat:"), turn)

    def test_a_subagent_works_in_the_turn_that_started_it(self):
        self.assertIn("Done.", self.asks("Ask a helper"))
        # The subagent's own prompt came to the model, and is no turn.
        self.assertTrue(any("Say hello" in a for a in self.model.asked))
        self.recorded({"Ask a helper": []})
        [turn] = json.loads(self.odnu("turns", "--all", "--json"))
        ran = [(call["tool"], call["what"]) for call in turn["ran"]]
        self.assertEqual(ran, [("task", "Look around")])

    def test_in_opencodes_window_odnus_commands_are_answered_there(self):
        window = self.window()
        # Once on each computer, what Odnu does here.
        window.shows("Odnu records your turns here from now on")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        asked = len(self.model.asked)
        window.picks("/odnu:turns", "The turns here: undo one, or bring one back")
        window.shows("Odnu: pick a turn to undo, or one to bring back")
        window.shows('1  "Add a header"')
        window.press("Enter")
        window.shows('Undone: turn 1, "Add a header".')
        self.assertEqual(self.files(), [])
        window.picks("/odnu:redo", "Bring back the turn undone last")
        window.shows('Brought back: turn 1, "Add a header".')
        self.assertEqual(self.files(), ["header.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got a command")

    def test_a_command_sent_as_a_message_is_answered_in_the_window(self):
        window = self.window()
        window.shows("Odnu records your turns here from now on")
        # With words after it, which OpenCode's menu has no room for: OpenCode sends it on
        # to the model as a message, and Odnu has answered it before that. Its answer shows
        # in the session that message opens, though the greeting was still up.
        window.send("/odnu:undo x")
        window.shows('"x" is no turn\'s number.')

    def test_a_turn_stopped_with_esc_is_the_one_undone(self):
        window = self.window()
        window.send("Write slowly")
        until = time.time() + SECONDS
        while not (self.app / "soon.html").exists():
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        window.press("Escape")
        window.shows("esc again to interrupt")
        window.press("Escape")
        window.shows("interrupted")
        until = time.time() + SECONDS
        while (
            not (turns := json.loads(self.odnu("turns", "--all", "--json")))
            or turns[0]["state"] != "finished"
        ):
            self.assertLess(time.time(), until, turns)
            time.sleep(0.1)
        self.assertEqual(turns[0]["end_state"], "idle", turns)
        window.picks("/odnu:undo", "Undo the latest turn that changed files")
        window.shows('Undone: turn 1, "Write slowly".')
        self.assertEqual(self.files(), [])

    def test_a_permission_opencode_asks_for_needs_you(self):
        self.configure(permission={"bash": "ask"})
        window = self.window()
        window.send("Add a header")
        until = time.time() + SECONDS
        asked = "bash: echo '<h1>Tea</h1>' > header.html"
        while asked not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        self.assertIn("blocked", listed)
        # Enter takes its first answer: once.
        window.shows("Allow once")
        window.press("Enter")
        self.recorded({"Add a header": ["header.html"]})


# What keeps OpenCode to itself: no updates, no list of models, no servers for languages, and
# nothing of Claude Code's.
QUIET = {
    "OPENCODE_DISABLE_AUTOUPDATE": "1",
    "OPENCODE_DISABLE_MODELS_FETCH": "1",
    "OPENCODE_DISABLE_LSP_DOWNLOAD": "1",
    "OPENCODE_DISABLE_CLAUDE_CODE": "1",
}


def config(port):
    """OpenCode's settings with the stand-in for its model, at `port`."""
    return {
        "$schema": "https://opencode.ai/config.json",
        "model": "stand-in/m",
        "small_model": "stand-in/m",
        "autoupdate": False,
        "share": "disabled",
        "provider": {
            "stand-in": {
                "npm": "@ai-sdk/openai-compatible",
                "name": "Stand-in",
                "options": {
                    "baseURL": f"http://127.0.0.1:{port}/v1",
                    "apiKey": "stand-in",
                },
                "models": {"m": {"name": "M", "tool_call": True}},
            }
        },
    }


if __name__ == "__main__":
    unittest.main()
