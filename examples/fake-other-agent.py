#!/usr/bin/env python3
"""A stand-in for Codex or Gemini CLI, by the name it runs under (`codex` or
`gemini`, a link to this file). It keeps its log the way Codex 0.175 or Gemini CLI
0.73 does, so Odnu's tests can check what each turn ran without them.

As Codex it reports OSC 7501 (`app=codex`) and writes its rollout to
$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<time>-<thread>.jsonl. As Gemini CLI it
reports nothing, as Gemini CLI doesn't, and writes its chat to
$GEMINI_CLI_HOME/.gemini/tmp/<project>/chats/session-<time>-<id>.jsonl, with
<project>/.project_root naming the folder it works in.

Each line typed at it is a prompt. Every `backquoted` command in it is run with sh in
the working directory, and every [write PATH: TEXT] writes TEXT to PATH: with an
apply_patch call as Codex, with write_file as Gemini CLI.

Try:  ln -s $PWD/examples/fake-other-agent.py /tmp/codex && odnu run -- /tmp/codex
"""

import json
import os
import re
import subprocess
import sys
import time
import uuid
from datetime import datetime, timezone

KIND = os.path.basename(sys.argv[0])
STEP = float(os.environ.get("FAKE_AGENT_STEP", "0.3"))
CWD = os.getcwd()


def stamp():
    t = datetime.now(timezone.utc)
    return t.strftime("%Y-%m-%dT%H:%M:%S.") + f"{t.microsecond // 1000:03d}Z"


def append(path, entry):
    with open(path, "a") as f:
        f.write(json.dumps(entry, separators=(",", ":")) + "\n")


def run(cmd):
    p = subprocess.run(["sh", "-c", cmd], capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


class Codex:
    def __init__(self):
        home = os.environ.get("CODEX_HOME") or os.path.join(os.path.expanduser("~"), ".codex")
        now = datetime.now(timezone.utc)
        thread = str(uuid.uuid4())
        day = os.path.join(home, "sessions", now.strftime("%Y"), now.strftime("%m"), now.strftime("%d"))
        os.makedirs(day, exist_ok=True)
        self.path = os.path.join(day, f"rollout-{now.strftime('%Y-%m-%dT%H-%M-%S')}-{thread}.jsonl")
        self.line("session_meta", {"id": thread, "timestamp": stamp(), "cwd": CWD})

    def line(self, kind, payload):
        append(self.path, {"timestamp": stamp(), "type": kind, "payload": payload})

    def status(self, state):
        sys.stdout.write(f"\033]7501;state={state}:app=codex\033\\")
        sys.stdout.flush()

    def prompt(self, text):
        item = {"type": "UserMessage", "id": str(uuid.uuid4()),
                "content": [{"type": "text", "text": text}]}
        self.line("event_msg", {"type": "item_completed", "item": item})

    def command(self, cmd):
        cid = "call_" + uuid.uuid4().hex[:20]
        self.line("response_item", {"type": "function_call", "name": "exec_command",
                                    "arguments": json.dumps({"cmd": cmd}), "call_id": cid})
        code, out = run(cmd)
        item = {"type": "CommandExecution", "id": cid, "command": ["/bin/bash", "-lc", cmd],
                "status": "completed" if code == 0 else "failed",
                "aggregated_output": out, "exit_code": code}
        self.line("event_msg", {"type": "item_completed", "item": item})
        self.line("response_item", {"type": "function_call_output", "call_id": cid,
                                    "output": f"Process exited with code {code}\nOutput:\n{out}"})

    def write(self, path, text):
        cid = "call_" + uuid.uuid4().hex[:20]
        patch = f"*** Begin Patch\n*** Add File: {path}\n+{text}\n*** End Patch\n"
        self.line("response_item", {"type": "custom_tool_call", "name": "apply_patch",
                                    "input": patch, "call_id": cid})
        full = os.path.join(CWD, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(text + "\n")
        self.line("response_item", {"type": "custom_tool_call_output", "call_id": cid,
                                    "output": f"Success. Updated the following files:\nA {path}\n"})


class Gemini:
    def __init__(self):
        home = os.environ.get("GEMINI_CLI_HOME") or os.path.expanduser("~")
        project = os.path.join(home, ".gemini", "tmp", os.path.basename(CWD) or "root")
        os.makedirs(os.path.join(project, "chats"), exist_ok=True)
        with open(os.path.join(project, ".project_root"), "w") as f:
            f.write(CWD)
        session = str(uuid.uuid4())
        now = datetime.now(timezone.utc)
        self.path = os.path.join(project, "chats",
                                 f"session-{now.strftime('%Y-%m-%dT%H-%M')}-{session[:8]}.jsonl")
        append(self.path, {"sessionId": session, "projectHash": "stand-in",
                           "startTime": stamp(), "lastUpdated": stamp(), "kind": "main"})
        self.message("user", content=[{"text": "<session_context>\nThe stand-in.\n</session_context>"}])

    def message(self, kind, **fields):
        entry = dict({"id": str(uuid.uuid4()), "timestamp": stamp(), "type": kind}, **fields)
        append(self.path, entry)
        return entry

    def status(self, state):
        pass

    def prompt(self, text):
        self.message("user", content=[{"text": text}])

    def call(self, name, args, act):
        cid = f"{name}__{name}_{int(time.time() * 1000)}_0"
        call = {"id": cid, "name": name, "args": args, "status": "scheduled", "timestamp": stamp()}
        msg = self.message("gemini", content="", toolCalls=[call])
        output = act()
        response = [{"functionResponse": {"id": cid, "name": name, "response": {"output": output}}}]
        call.update(status="success", timestamp=stamp(), result=response)
        append(self.path, msg)
        append(self.path, {"$set": {"lastUpdated": stamp()}})

    def command(self, cmd):
        def act():
            code, out = run(cmd)
            text = f"Output: {out.strip() or '(empty)'}"
            if code:
                text += f"\nExit Code: {code}"
            return f"<untrusted_context>\n{text}\nProcess Group PGID: {os.getpid()}\n</untrusted_context>"
        self.call("run_shell_command", {"command": cmd, "description": "Run it"}, act)

    def write(self, path, text):
        full = os.path.join(CWD, path)

        def act():
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w") as f:
                f.write(text + "\n")
            return f"Successfully created and wrote to new file: {full}."
        self.call("write_file", {"file_path": full, "content": text + "\n"}, act)


def main():
    agent = Codex() if KIND == "codex" else Gemini()
    print(f"{KIND} stand-in ready. Type a task.")
    agent.status("idle")
    while True:
        sys.stdout.write("> ")
        sys.stdout.flush()
        line = sys.stdin.readline()
        if not line:
            break
        task = line.strip()
        if not task:
            continue
        agent.prompt(task)
        agent.status("working")
        time.sleep(STEP)
        for command, file, text in re.findall(r"`([^`]+)`|\[write ([^:\]]+): ([^\]]*)\]", task):
            if command:
                agent.command(command)
                print(f"ran {command}")
            else:
                agent.write(file.strip(), text)
                print(f"wrote {file.strip()}")
            time.sleep(STEP / 2)
        print(f"Done: {task}")
        agent.status("done")


if __name__ == "__main__":
    main()
