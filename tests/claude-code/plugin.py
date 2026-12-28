"""Odnu's plugin in the real Claude Code, with a stand-in for the model: no sign-in.

Claude Code takes the plugin from this repository (--plugin-dir) and does one turn in a
folder of its own, in print mode: it writes a file, and asks the plugin's MCP server which
agents Odnu knows. The plugin's hooks have Odnu record that turn. On Windows, Claude Code
runs the hooks in Git Bash and finds mcp.cmd for the MCP server. A test waits for what it
expects to see, never for a time.

    npm install --global @anthropic-ai/claude-code@2.1.358
    python3 tests/claude-code/plugin.py

It tests target/release/odnu (odnu.exe on Windows), or the program that ODNU names, with
the claude on the PATH, or the one that CLAUDE names.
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
WINDOWS = os.name == "nt"
ODNU = os.environ.get("ODNU") or str(
    REPO / "target/release" / ("odnu.exe" if WINDOWS else "odnu")
)
CLAUDE = os.environ.get("CLAUDE") or shutil.which("claude") or "claude"
SECONDS = 60  # as long as a test waits for what it expects
AGENTS = "mcp__plugin_odnu_odnu__agents"


class Model(BaseHTTPRequestHandler):
    """Enough of the Messages API for Claude Code: a file to write, then a question for
    Odnu's MCP server, then "Done.". What came back from each tool is kept."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.send_response(404)
        self.send_header("content-length", "0")
        self.end_headers()

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if self.path.split("?")[0].endswith("/count_tokens"):
            return self.json({"input_tokens": 1})
        blocks = self.answer(asked)
        message = {
            "id": "m1",
            "type": "message",
            "role": "assistant",
            "model": asked.get("model"),
            "content": blocks,
            "stop_reason": "tool_use" if len(blocks) > 1 else "end_turn",
            "stop_sequence": None,
            "usage": {"input_tokens": 1, "output_tokens": 1},
        }
        if not asked.get("stream"):
            return self.json(message)
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("connection", "close")
        self.end_headers()
        self.event(
            "message_start", message=message | {"content": [], "stop_reason": None}
        )
        for i, block in enumerate(blocks):
            if block["type"] == "text":
                self.event(
                    "content_block_start",
                    index=i,
                    content_block={"type": "text", "text": ""},
                )
                delta = {"type": "text_delta", "text": block["text"]}
            else:
                self.event(
                    "content_block_start", index=i, content_block=block | {"input": {}}
                )
                delta = {
                    "type": "input_json_delta",
                    "partial_json": json.dumps(block["input"]),
                }
            self.event("content_block_delta", index=i, delta=delta)
            self.event("content_block_stop", index=i)
        stop = {"stop_reason": message["stop_reason"], "stop_sequence": None}
        self.event("message_delta", delta=stop, usage={"output_tokens": 1})
        self.event("message_stop")
        self.close_connection = True

    def json(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def event(self, kind, **data):
        self.wfile.write(
            f"event: {kind}\ndata: {json.dumps(data | {'type': kind})}\n\n".encode()
        )
        self.wfile.flush()

    def answer(self, asked):
        if not asked.get("tools"):  # a title, a summary
            return [{"type": "text", "text": "A turn"}]
        # Claude Code may send one tool's use and result after another, or all of them in
        # one message each: what was done is what was used, and what came back.
        blocks = [
            b
            for m in asked["messages"]
            if isinstance(m["content"], list)
            for b in m["content"]
        ]
        results = []
        for block in blocks:
            if block.get("type") == "tool_result":
                content = block.get("content")
                if isinstance(content, list):
                    content = "".join(part.get("text", "") for part in content)
                results.append(str(content))
        self.server.results = results
        steps = [
            (
                "Write",
                {"file_path": str(self.server.app / "notes.txt"), "content": "hello\n"},
            ),
            (AGENTS, {}),
        ]
        done = sum(1 for b in blocks if b.get("type") == "tool_use")
        if done >= len(steps):
            return [{"type": "text", "text": "Done."}]
        name, args = steps[done]
        return [
            {"type": "text", "text": f"Step {done + 1}"},
            {
                "type": "tool_use",
                "id": f"toolu_{time.time_ns()}",
                "name": name,
                "input": args,
            },
        ]


class Plugin(unittest.TestCase):
    def setUp(self):
        # By its whole name: on Windows the folder for temporary files may be given by its
        # short one (RUNNER~1), and Claude Code takes a file there for one outside its folder.
        self.dir = Path(tempfile.mkdtemp(prefix="cc-")).resolve()
        self.addCleanup(shutil.rmtree, self.dir, ignore_errors=True)
        self.model = ThreadingHTTPServer(("127.0.0.1", 0), Model)
        self.model.results = []
        self.model.app = self.app = self.dir / "app"
        threading.Thread(target=self.model.serve_forever, daemon=True).start()
        self.addCleanup(self.model.server_close)
        self.addCleanup(self.model.shutdown)
        self.app.mkdir()
        (self.dir / "run").mkdir(mode=0o700)
        for args in (["init", "-q"], ["config", "core.autocrlf", "false"]):
            subprocess.run(["git", *args], cwd=self.app, check=True)
        (self.app / "README.md").write_text("hello\n")
        subprocess.run(["git", "add", "-A"], cwd=self.app, check=True)
        commit = ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]
        subprocess.run(["git", *commit], cwd=self.app, check=True)
        # Nothing of the session this may run in: none of its Claude Code, nor its Odnu.
        mine = ("CLAUDE", "ANTHROPIC", "ODNU_", "MCP_", "OTEL_")
        self.env = {
            k: v for k, v in os.environ.items() if not k.upper().startswith(mine)
        }
        self.env |= {
            "PATH": os.pathsep.join([str(Path(ODNU).parent), self.env.get("PATH", "")]),
            "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{self.model.server_address[1]}",
            "ANTHROPIC_API_KEY": "sk-ant-stand-in-0000000000000000",
            "CLAUDE_CONFIG_DIR": str(self.dir / "claude"),
            "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
            "DISABLE_AUTOUPDATER": "1",
            "NO_PROXY": "127.0.0.1",
            "ODNU_RUNTIME_DIR": str(self.dir / "run"),
            "ODNU_STATE_DIR": str(self.dir / "state"),
            "ODNU_CONFIG": str(self.dir / "config.toml"),
        }
        self.addCleanup(self.odnu, "server", "stop", "--kill")

    def odnu(self, *args):
        ran = subprocess.run(
            [ODNU, *args], env=self.env, capture_output=True, text=True, check=False
        )
        return ran.stdout

    def test_its_hooks_record_the_turn_and_its_mcp_server_answers(self):
        ran = subprocess.run(
            [
                CLAUDE,
                "-p",
                "Write notes, then see who else works here.",
                "--plugin-dir",
                str(REPO / "plugin"),
                "--permission-mode",
                "acceptEdits",
                "--allowedTools",
                f"Write,{AGENTS}",
            ],
            cwd=self.app,
            env=self.env,
            capture_output=True,
            text=True,
            timeout=SECONDS * 2,
            check=False,
        )
        said = f"{ran.stdout}\n{ran.stderr}\nWhat came back: {self.model.results}"
        self.assertEqual(ran.returncode, 0, said)
        self.assertIn("Done.", ran.stdout, said)
        notes = self.app / "notes.txt"
        self.assertTrue(notes.exists(), said)
        self.assertEqual(notes.read_text(), "hello\n")
        # Odnu's MCP server answered, and knew this Claude Code, which the hooks told it of.
        self.assertEqual(len(self.model.results), 2, said)
        self.assertIn("claude", self.model.results[1], said)
        # The hooks had Odnu record the turn, and what it changed.
        until = time.time() + SECONDS
        while True:
            turns = json.loads(self.odnu("turns", "--json") or "[]")
            done = [
                t for t in turns if t["state"] == "finished" and t["review"] != "open"
            ]
            if done:
                break
            if time.time() > until:
                log = self.dir / "run" / "default.log"
                log = log.read_text(errors="replace") if log.exists() else ""
                self.fail(
                    f"no turn recorded: {turns}\n{self.odnu('ls')}\n{log}\n{said}"
                )
            time.sleep(0.2)
        self.assertEqual(done[0]["name"], "claude", done)
        self.assertEqual([f["path"] for f in done[0]["files"]], ["notes.txt"], done)


if __name__ == "__main__":
    unittest.main()
