"""Odnu's plugin in the real Antigravity CLI, with a stand-in for the model: no sign-in.

Antigravity CLI takes the plugin from this repository's folder, as it does from GitHub, and
works with it in folders of its own. One test runs it in a terminal of Odnu's own, with no
plugin at all. A test waits for what it expects to see, never for a time.

    curl -fsSL https://antigravity.google/cli/install.sh | bash
    python3 tests/antigravity/plugin.py              it needs tmux too

It tests target/release/odnu, or the program that ODNU names, with the agy on the PATH, or
the one that AGY names.

Antigravity's transcript has whole seconds. A turn that begins in the second the one before
it began in can't be told from it there, so a test sends its next prompt in a later second,
as a person would.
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
AGY = os.environ.get("AGY") or shutil.which("agy") or "agy"
SECONDS = 60  # as long as a test waits for what it expects

# What the model is asked, and the commands it has Antigravity run for it, one after another.
WORK = {
    "Add a header": ["echo '<h1>Tea</h1>' > header.html"],
    "Add a footer": ["echo '<p>Open every day</p>' > footer.html"],
    "Add a menu": ["echo '<ul>Tea</ul>' > menu.html"],
    "Put up a sign": ["echo open > sign.txt", "cat old.txt"],
    "Write slowly": ["echo '<p>Soon</p>' > soon.html && sleep 60"],
}


class Model(BaseHTTPRequestHandler):
    """Enough of the Gemini API for Antigravity CLI: its commands, then "Done."."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def send(self, body, kind):
        self.send_response(200)
        self.send_header("content-type", kind)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        model = {
            "name": "models/stand-in",
            "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
            "inputTokenLimit": 1000000,
            "outputTokenLimit": 65536,
        }
        self.send(json.dumps({"models": [model]}).encode(), "application/json")

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        system = text((asked.get("systemInstruction") or {}).get("parts"))
        parts = [{"text": "Tea"}]
        # Its other calls name the conversation and the like; only the agent's count.
        if "title generator" not in system:
            said = [p.get("text", "") for c in asked["contents"] for p in c["parts"]]
            self.server.asked.append("\n".join(said))
            parts = self.answer(asked["contents"])
        answer = {
            "candidates": [
                {
                    "content": {"role": "model", "parts": parts},
                    "finishReason": "STOP",
                    "index": 0,
                }
            ],
            "usageMetadata": {"promptTokenCount": 1, "totalTokenCount": 2},
            "modelVersion": "stand-in",
        }
        if "alt=sse" in self.path:
            self.send(
                f"data: {json.dumps(answer)}\r\n\r\n".encode(), "text/event-stream"
            )
        else:
            self.send(json.dumps(answer).encode(), "application/json")

    def answer(self, contents):
        """The next of the commands for the latest prompt typed, or "Done." once they ran.
        Antigravity puts what was typed in `<USER_REQUEST>`, and adds parts of its own. A
        test can hold the first command back at a gate."""
        prompt, ran = "", 0
        for part in [p for c in contents for p in c.get("parts", [])]:
            if "<USER_REQUEST>" in part.get("text", ""):
                prompt, ran = part["text"], 0
            elif "functionResponse" in part:
                ran += 1
        commands = next((c for k, c in WORK.items() if k in prompt), [])
        if ran < len(commands):
            if ran == 0 and self.server.gate:
                self.server.gate.wait(SECONDS)
            args = {
                "CommandLine": commands[ran],
                "toolSummary": "Run it",
                "WaitMsBeforeAsync": 5000,
            }
            return [{"functionCall": {"name": "run_command", "args": args}}]
        return [{"text": "Done."}]


def text(parts):
    return "\n".join(p.get("text", "") for p in parts or [] if isinstance(p, dict))


class Window:
    """Antigravity CLI's own window, in a tmux of its own."""

    def __init__(self, folder, cwd, env, *args):
        self.tmux = ["tmux", "-S", str(folder / "tmux")]
        self.env = env
        size = ["-x", "120", "-y", "40"]
        self.does(
            "-f", "/dev/null", "new-session", "-d", *size, "-c", str(cwd), AGY, *args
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

    def gone(self, text, seconds=SECONDS):
        until = time.time() + seconds
        while time.time() < until:
            screen = self.does("capture-pane", "-p")
            if re.sub(r"\s", "", text) not in re.sub(r"\s", "", screen):
                return
            time.sleep(0.1)
        raise AssertionError(f"still {text!r} in\n{screen}")

    def press(self, key):
        self.does("send-keys", key)

    def send(self, text):
        self.does("send-keys", "-l", text)
        self.shows(f"> {text}")
        # A slash command opens Antigravity's menu of them. Escape closes it, and keeps the
        # text; an Enter right after it would be read with it, as Alt and Enter.
        if text.startswith("/"):
            self.shows("enter select")
            self.press("Escape")
            self.gone("enter select")
        self.press("Enter")

    def close(self):
        self.does("kill-server")


class Plugin(unittest.TestCase):
    def setUp(self):
        (REPO / "target").mkdir(exist_ok=True)
        self.dir = Path(tempfile.mkdtemp(prefix="ag-", dir=REPO / "target"))
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.asked = []
        self.model.gate = None
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app = self.dir / "app"
        self.home = self.dir / "h"
        for folder in [self.app, self.home / "bin", self.dir / "run"]:
            folder.mkdir(parents=True)
        (self.dir / "run").chmod(0o700)
        (self.home / "bin/odnu").symlink_to(ODNU)
        self.settled(self.home)
        path = f"{self.home / 'bin'}:{Path(AGY).parent}:{os.environ['PATH']}"
        self.env = {
            "HOME": str(self.home),
            "PATH": path,
            "SHELL": "/bin/sh",
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "NO_PROXY": "127.0.0.1,localhost",
            "no_proxy": "127.0.0.1,localhost",
            "GEMINI_API_KEY": "stand-in",
            "GOOGLE_GEMINI_BASE_URL": f"http://127.0.0.1:{self.model.server_port}",
            "AGY_CLI_DISABLE_AUTO_UPDATE": "1",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")
        subprocess.run(["git", "init", "-q", str(self.app)], check=True)
        self.agy("plugin", "install", str(REPO / "antigravity-plugin"))

    def settled(self, home):
        """Antigravity's files in `home` as after its first start: the Gemini API with a
        key, its questions answered, and this test's folder trusted."""
        files = home / ".gemini/antigravity-cli"
        (files / "cache").mkdir(parents=True)
        settings = {"modelProvider": "gemini", "trustedWorkspaces": [str(self.app)]}
        (files / "settings.json").write_text(json.dumps(settings))
        done = {"consumerOnboardingComplete": True, "onboardingComplete": True}
        (files / "cache/onboarding.json").write_text(json.dumps(done))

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

    def agy(self, *args):
        return self.run_in_app(AGY, *args)

    def asks(self, prompt, *more):
        self.later_second()
        return self.agy("-p", prompt, "--dangerously-skip-permissions", *more)

    def odnu(self, *args):
        return self.run_in_app(ODNU, *args)

    def turns(self):
        """The files each recorded turn changed, by what it was asked."""
        turns = json.loads(self.odnu("turns", "--json"))
        return {t["input"]: [f["path"] for f in t["files"]] for t in turns}

    def recorded(self, turns):
        """Waits for these turns: Antigravity shows a turn's end before its hook is done."""
        until = time.time() + SECONDS
        while (now := self.turns()) != turns:
            self.assertLess(time.time(), until, now)
            time.sleep(0.1)

    def later_second(self):
        """Waits for a second later than the one the latest turn began in."""
        turns = json.loads(self.odnu("turns", "--json"))
        began = max((t["started_ms"] for t in turns), default=0) // 1000
        while int(time.time()) <= began:
            time.sleep(0.05)

    def files(self):
        return sorted(f.name for f in self.app.glob("*.html"))

    def window(self, *args):
        window = Window(self.dir, self.app, self.env, *args)
        self.addCleanup(window.close)
        window.shows("Antigravity CLI")
        window.shows("? for shortcuts")
        return window

    def test_a_turn_of_agy_p_is_recorded_and_undone_and_agy_hears_of_it(self):
        self.assertEqual(self.asks("Add a header"), "Done.")
        self.assertEqual(self.asks("Add a footer", "-c"), "Done.")
        both = {"Add a header": ["header.html"], "Add a footer": ["footer.html"]}
        self.assertEqual(self.turns(), both)
        asked = len(self.model.asked)
        # Odnu answers in the model's place, and ends the run there: it prints nothing.
        self.later_second()
        self.agy("-p", "/odnu:undo 1", "--dangerously-skip-permissions", "-c")
        self.assertEqual(self.files(), ["footer.html"])
        self.assertEqual(len(self.model.asked), asked, "the model got the command")
        # Its model hears of it with the next prompt, as a system message.
        self.assertEqual(self.asks("Add a menu", "-c"), "Done.")
        told = 'The user undid your turn 1 ("Add a header", which changed header.html)'
        heard = [a for a in self.model.asked[asked:] if told in a]
        self.assertTrue(heard, self.model.asked[-1][-1500:])
        # The conversation went on in other processes, and each turn kept what it ran.
        [first, second, third] = json.loads(self.odnu("turns", "--json"))
        self.assertEqual(first["input"], "Add a header")
        for turn in (first, second, third):
            ran = [r["what"] for r in turn.get("ran", [])]
            self.assertEqual(ran, WORK[turn["input"]], turn)

    def test_what_a_turn_ran_is_read_from_agys_own_transcript(self):
        self.assertEqual(self.asks("Put up a sign"), "Done.")
        [turn] = json.loads(self.odnu("turns", "--json"))
        ran = [(call["tool"], call["what"], call["ok"]) for call in turn["ran"]]
        expected = [
            ("run_command", "echo open > sign.txt", True),
            ("run_command", "cat old.txt", False),
        ]
        self.assertEqual(ran, expected)
        self.assertTrue(turn["ran"][1]["error"].startswith("exit code 1 · cat:"), turn)

    def test_in_agys_window_odnus_commands_are_answered_there(self):
        window = self.window("--dangerously-skip-permissions")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        window.send("/odnu:turns")
        window.shows('1 "Add a header": header.html, +1 -0')
        window.send("/odnu:undo")
        window.shows('Odnu: Undone: turn 1, "Add a header".')
        self.assertEqual(self.files(), [])

    def test_a_turn_stopped_with_esc_is_the_one_undone(self):
        window = self.window("--dangerously-skip-permissions")
        window.send("Add a header")
        window.shows("Done.")
        self.recorded({"Add a header": ["header.html"]})
        self.later_second()
        window.send("Write slowly")
        until = time.time() + SECONDS
        while not (self.app / "soon.html").exists():
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        window.press("Escape")
        window.shows("Interrupted")
        # It tells no hook of that: the command ends the turn first.
        window.send("/odnu:undo")
        window.shows('Odnu: Undone: turn 2, "Write slowly".')
        self.assertEqual(self.files(), ["header.html"])

    def test_a_permission_agy_asks_for_in_odnus_terminal_needs_you(self):
        # In a terminal of Odnu's own, it says itself that it waits for you.
        bare = self.dir / "bare"
        self.settled(bare)
        env = self.env | {"HOME": str(bare)}
        self.run_in_app(ODNU, "run", "--bg", "--name", "a", "--", AGY, env=env)
        until = time.time() + SECONDS
        while "idle" not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        self.odnu("send", "a", "Add a header")
        until = time.time() + SECONDS
        while "blocked" not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        # Enter takes its first answer: run the command.
        self.odnu("send", "a")
        self.recorded({"Add a header": ["header.html"]})

    def test_agy_in_a_terminal_of_odnus_needs_no_plugin(self):
        # An Antigravity of its own, with nothing of Odnu's: it reports what it does to the
        # terminal it runs in, and its own transcript says what a turn ran. Odnu was started
        # in VS Code's terminal, say: it runs in Odnu's all the same.
        bare = self.dir / "bare"
        self.settled(bare)
        env = self.env | {"HOME": str(bare), "TERM_PROGRAM": "vscode"}
        run = [
            "run",
            "--bg",
            "--name",
            "a",
            "--",
            AGY,
            "--dangerously-skip-permissions",
        ]
        self.run_in_app(ODNU, *run, env=env)
        until = time.time() + SECONDS
        while "idle" not in (listed := self.odnu("ls")):
            self.assertLess(time.time(), until, listed)
            time.sleep(0.1)
        # Its turn opens as it says it works, and its first command waits for the files
        # the turn starts from: a model that answers at once would beat them. The turn is
        # listed before they are, with no `base` yet.
        self.model.gate = threading.Event()
        self.odnu("send", "a", "Put up a sign")
        until = time.time() + SECONDS
        while not any(
            t.get("base") for t in json.loads(self.odnu("turns", "a", "--json"))
        ):
            self.assertLess(time.time(), until)
            time.sleep(0.1)
        self.model.gate.set()
        until = time.time() + SECONDS
        while not (turns := json.loads(self.odnu("turns", "a", "--json"))) or not turns[
            0
        ].get("ran"):
            self.assertLess(time.time(), until, turns)
            time.sleep(0.1)
        [turn] = turns
        self.assertEqual(turn["app"], "antigravity")
        self.assertEqual(turn["input"], "Put up a sign")
        self.assertEqual([f["path"] for f in turn["files"]], ["sign.txt"])
        ran = [(call["what"], call["ok"]) for call in turn["ran"]]
        self.assertEqual(ran, [("echo open > sign.txt", True), ("cat old.txt", False)])


if __name__ == "__main__":
    unittest.main(verbosity=2)
