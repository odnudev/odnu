#!/usr/bin/env python3
"""A stand-in for Claude Code that keeps a session log the way Claude Code 2.1 does,
so Odnu's tests can check what each turn ran without Claude Code.

It reports status over OSC 7501. While it runs it keeps
$CLAUDE_CONFIG_DIR/sessions/<pid>.json, which names its session, and it writes the
session's log to $CLAUDE_CONFIG_DIR/projects/<dir>/<session>.jsonl a moment after the
fact, as Claude Code does (FAKE_CLAUDE_FLUSH_MS, 150 by default).

Each task typed at it is logged as a prompt. Every `backquoted` command in it is then
a Bash call: logged, run with sh in the working directory, and its result logged.
Every [write PATH: TEXT] is a Write call that writes TEXT to PATH, in the order given.
At [await PATH] it waits, calling nothing, until PATH exists: a test's way to hold it
at a point of its own choosing.
In a task that mentions "deny" it asks before each command, and logs the refusal
unless the answer is y. A task that mentions "subagent" also hands `ls` to a
subagent, which keeps a log of its own. /clear starts a new session, in a new log.

With FAKE_CLAUDE_SESSIONS=0 it keeps no sessions/<pid>.json, as Claude Code in a
Docker Sandbox keeps its own inside the sandbox, out of reach.

With FAKE_TERMAXA_RECORD set, a stand-in for Termaxa's hook, watching, judges each
call first and writes its verdict to that file, as `termaxa log --json` prints them:
it refuses a command that writes .claude/settings (its floor), would refuse `rm -rf`
(copied first) and `--force`, would ask about `chmod 777`, and allows the rest.

Try:  CLAUDE_CONFIG_DIR=/tmp/cc odnu run -- python3 examples/fake-claude.py
"""

import base64
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
import uuid
from datetime import datetime, timezone

STEP = float(os.environ.get("FAKE_AGENT_STEP", "0.6"))
FLUSH = float(os.environ.get("FAKE_CLAUDE_FLUSH_MS", "150")) / 1000
CONFIG = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
SESSION = str(uuid.uuid4())
CWD = os.getcwd()
LOG = os.path.join(CONFIG, "projects", re.sub(r"[^A-Za-z0-9]", "-", CWD), SESSION + ".jsonl")
PIDFILE = os.path.join(CONFIG, "sessions", f"{os.getpid()}.json")
SESSION_FILE = os.environ.get("FAKE_CLAUDE_SESSIONS", "1") != "0"
DENIED = (
    "The user doesn't want to proceed with this tool use. The tool use was rejected "
    "(eg. if it was a file edit, the new_string was NOT written to the file). STOP what "
    "you are doing and wait for the user to tell you how to proceed."
)

RECORD = os.environ.get("FAKE_TERMAXA_RECORD")

pending = []  # (due, path, line), written in order once due
lock = threading.Lock()


def record(entry):
    """A line of the stand-in Termaxa's record, written at once, as its hook writes."""
    if not RECORD:
        return
    entry = dict({"ts_ms": int(time.time() * 1000), "session": SESSION, "cwd": CWD,
                  "actor": "claude-code"}, **entry)
    with open(RECORD, "a") as f:
        f.write(json.dumps(entry) + "\n")


def judge(command, tid):
    """The stand-in Termaxa's verdict on a call, watching. Returns its refusal, if any."""
    if not RECORD:
        return None
    entry = {"source": "hook", "command": command, "mode": "watch", "floor": False}
    if tid:
        entry["call_id"] = tid
    refusal = None
    if ".claude/settings" in command:
        reason = "Agent hook configuration is off limits — editing it unhooks the gate."
        entry.update(decision="deny", reason=reason, enforced=True, floor=True, coverage="floor")
        refusal = f"PreToolUse:Bash hook error: [termaxa] {reason}"
    elif "rm -rf " in command:
        target = command.split("rm -rf ", 1)[1].split()[0]
        full = os.path.join(CWD, target)
        files = sum(len(fs) for _, _, fs in os.walk(full))
        entry.update(decision="deny", reason="matched rule `*rm -rf*`", enforced=False,
                     coverage="insured", backup=f"b-{int(time.time() * 1000)}",
                     preview=f"{full} — {files} files")
    elif "--force" in command:
        entry.update(decision="deny", reason="matched rule `git push*--force*`",
                     enforced=False, coverage="known-uninsured")
    elif "chmod 777" in command:
        entry.update(decision="ask", reason="matched rule `chmod 777*`", enforced=False,
                     coverage="known-uninsured")
    else:
        entry.update(decision="allow", reason="matched rule `*`", enforced=True)
    record(entry)
    return refusal


def receipt(command, tid):
    entry = {"source": "post", "command": command, "decision": "executed", "approved": True,
             "reason": "post-execution receipt"}
    if tid:
        entry["call_id"] = tid
    record(entry)


def flush(now):
    with lock:
        while pending and pending[0][0] <= now:
            _, path, line = pending.pop(0)
            os.makedirs(os.path.dirname(path), exist_ok=True)
            with open(path, "a") as f:
                f.write(line + "\n")


def writer():
    while True:
        time.sleep(0.02)
        flush(time.time())


def log(path, entry):
    t = datetime.now(timezone.utc)
    stamp = t.strftime("%Y-%m-%dT%H:%M:%S.") + f"{t.microsecond // 1000:03d}Z"
    entry = dict(entry, sessionId=SESSION, cwd=CWD, version="2.1.332", timestamp=stamp)
    with lock:
        pending.append((time.time() + FLUSH, path, json.dumps(entry, separators=(",", ":"))))


def status(state, msg="", kind=""):
    k = f":kind={kind}" if kind else ""
    m = f":msg={base64.b64encode(msg.encode()).decode()}" if msg else ""
    sys.stdout.write(f"\033]7501;state={state}:app=claude-stand-in{k}{m}\033\\")
    sys.stdout.flush()


def use(path, tool, inp, sidechain=False):
    tid = "toolu_" + uuid.uuid4().hex[:24]
    block = {"type": "tool_use", "id": tid, "name": tool, "input": inp}
    log(path, {"type": "assistant", "isSidechain": sidechain,
               "message": {"role": "assistant", "content": [block]}})
    return tid


def result(path, tid, text, error=False, sidechain=False):
    block = {"type": "tool_result", "tool_use_id": tid, "content": text}
    if error:
        block["is_error"] = True
    log(path, {"type": "user", "isSidechain": sidechain,
               "message": {"role": "user", "content": [block]}})


def bash(path, command, ask=False, sidechain=False):
    tid = use(path, "Bash", {"command": command, "description": "Run it"}, sidechain)
    refusal = judge(command, tid)
    if refusal:
        result(path, tid, refusal, error=True, sidechain=sidechain)
        print("Refused.")
        return
    if ask:
        status("blocked", f"Bash: {command}", "permission")
        sys.stdout.write(f"Run `{command}`? [y/N] ")
        sys.stdout.flush()
        if sys.stdin.readline().strip() != "y":
            result(path, tid, DENIED, error=True)
            print("Not run.")
            status("working", "Carrying on")
            return
        status("working", f"Running {command}")
    p = subprocess.run(["sh", "-c", command], capture_output=True, text=True)
    receipt(command, tid)
    if p.returncode == 0:
        result(path, tid, p.stdout.strip() or "(Bash completed with no output)", sidechain=sidechain)
    else:
        result(path, tid, f"Exit code {p.returncode}\n{p.stderr.strip()}", error=True, sidechain=sidechain)


def write(path, file, text):
    full = os.path.join(CWD, file)
    tid = use(path, "Write", {"file_path": full, "content": text + "\n"})
    # Termaxa's record has no call id for a write.
    judge(f"Write {full}", None)
    existed = os.path.exists(full)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    with open(full, "w") as f:
        f.write(text + "\n")
    done = "The file %s has been updated successfully." if existed else "File created successfully at: %s"
    receipt(f"Write {full}", None)
    result(path, tid, done % full)


def subagent():
    tid = use(LOG, "Agent", {"description": "Look around", "prompt": "List the files",
                             "subagent_type": "general-purpose"})
    sub = os.path.join(LOG[: -len(".jsonl")], "subagents", "agent-" + uuid.uuid4().hex[:16])
    os.makedirs(os.path.dirname(sub), exist_ok=True)
    with open(sub + ".meta.json", "w") as f:
        json.dump({"agentType": "general-purpose", "description": "Look around", "toolUseId": tid}, f)
    log(sub + ".jsonl", {"type": "user", "isSidechain": True,
                         "message": {"role": "user", "content": "List the files"}})
    bash(sub + ".jsonl", "ls", sidechain=True)
    result(LOG, tid, "Found the files.")


def name_session():
    """Name the session in its file, as Claude Code does for its process."""
    if not SESSION_FILE:
        return
    # Linux's start time in clock ticks, as Claude Code writes it there. Elsewhere
    # (macOS) Odnu goes by startedAt instead.
    try:
        with open(f"/proc/{os.getpid()}/stat") as f:
            start = f.read().rsplit(")", 1)[1].split()[19]
    except OSError:
        start = "0"
    os.makedirs(os.path.dirname(PIDFILE), exist_ok=True)
    with open(PIDFILE, "w") as f:
        json.dump({"pid": os.getpid(), "sessionId": SESSION, "cwd": CWD,
                   "startedAt": int(time.time() * 1000), "procStart": start,
                   "version": "2.1.332", "kind": "interactive"}, f)


def clear():
    global SESSION, LOG
    SESSION = str(uuid.uuid4())
    LOG = os.path.join(os.path.dirname(LOG), SESSION + ".jsonl")
    name_session()


def main():
    name_session()
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda *_: sys.exit(0))
    threading.Thread(target=writer, daemon=True).start()
    # Another session's verdict in the same project: not this one's.
    record({"source": "hook", "command": "rm -rf elsewhere", "decision": "deny",
            "enforced": True, "session": "another-session", "reason": "theirs"})
    try:
        print("fake-claude ready. Type a task.")
        status("idle", "Ready")
        while True:
            sys.stdout.write("> ")
            sys.stdout.flush()
            line = sys.stdin.readline()
            if not line:
                break
            task = line.strip()
            if not task:
                continue
            if task == "/clear":
                clear()
                continue
            log(LOG, {"type": "user", "promptId": str(uuid.uuid4()),
                      "message": {"role": "user", "content": task}})
            status("working", f"Working on: {task}")
            time.sleep(STEP)
            steps = r"`([^`]+)`|\[write ([^:\]]+): ([^\]]*)\]|\[await ([^\]]+)\]"
            for command, file, text, gate in re.findall(steps, task):
                if command:
                    bash(LOG, command, ask="deny" in task)
                elif gate:
                    while not os.path.exists(gate.strip()):
                        time.sleep(0.05)
                else:
                    write(LOG, file.strip(), text)
                time.sleep(STEP / 2)
            if "subagent" in task:
                subagent()
            print(f"Done: {task}")
            status("done", f"Finished: {task}")
    finally:
        flush(float("inf"))
        try:
            os.unlink(PIDFILE)
        except FileNotFoundError:
            pass


if __name__ == "__main__":
    main()
