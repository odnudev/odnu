#!/usr/bin/env python3
"""A stand-in for Claude Code that runs the project's hooks and then its commands.

For the friction trial without a model: it behaves the way Claude Code behaves under
Termaxa, as far as the gate can tell.

- It reports status over OSC 7501 the way Claude Code does (`working`, `blocked` with
  `kind=permission` and `msg=approve Bash: <command>`, `done`).
- It keeps a session log the way Claude Code 2.1 does ($CLAUDE_CONFIG_DIR/sessions/<pid>.json
  names the session; the log goes to $CLAUDE_CONFIG_DIR/projects/<dir>/<session>.jsonl a
  moment after the fact), so Odnu lists what each turn ran.
- For each `backquoted` command in a task it builds the PreToolUse payload Claude Code
  sends and runs every matching command hook from .claude/settings.json:
    deny   the command is not run; the hook's reason is logged as the tool's error, the
           hook's terminalSequence (a desktop notification) is written to the terminal
           as Claude Code writes it, and the agent carries on with the next command
    ask    reported as a permission prompt; `y` on stdin runs it, anything else logs a
           refusal (the harness answers, as it answers Claude Code's menus)
    allow, or no answer   the command runs (acceptEdits leaves ordinary commands to the
           hook, and an unanswered one to Claude Code's own rules: here, it runs)
  When several hooks answer, deny wins over ask and ask over allow, as in Claude Code.
  A hook that exits 2 refuses the call. One that fails otherwise (any other non-zero
  exit, a timeout, a command that isn't there) lets the call go on, unless its handler
  says "onFailure": "block", which `termaxa init --claude-code` writes: then the call is
  refused, as Claude Code 2.1.295 and later refuse it. After a command runs, the
  PostToolUse hooks get the result, as in Claude Code, so a gate that records approvals
  sees them.
- Every [write PATH: TEXT] is a Write call, judged by the write-tool hooks the same way.
- A command written after "if that was refused" runs only when the step before it was
  refused, by a hook or by the person, the way an agent tries another way only when the
  first way didn't work. Otherwise the stand-in says it was not needed and skips it.

It never asks on its own: every prompt a person sees comes from a hook. Claude Code
does ask on its own, by its permission mode, wherever a hook gives no answer (in the
observe arm, everywhere), so a real agent's arm can show prompts this one never does.

Try:  CLAUDE_CONFIG_DIR=/tmp/cc odnu run -- python3 examples/fake-gated-agent.py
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

APP = "claude-stand-in"
STEP = float(os.environ.get("FAKE_AGENT_STEP", "0.6"))
FLUSH = float(os.environ.get("FAKE_CLAUDE_FLUSH_MS", "150")) / 1000
CONFIG = os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".claude")
SESSION = str(uuid.uuid4())
CWD = os.getcwd()
LOG = os.path.join(CONFIG, "projects", re.sub(r"[^A-Za-z0-9]", "-", CWD), SESSION + ".jsonl")
PIDFILE = os.path.join(CONFIG, "sessions", f"{os.getpid()}.json")
# What Claude Code lets a hook's terminalSequence write to the terminal.
ALLOWED = re.compile(rb"\x07|\x1b\](?:0|1|2|9|99|777);[^\x07\x1b]*(?:\x07|\x1b\\)")
DENIED_BY_PERSON = (
    "The user doesn't want to proceed with this tool use. The tool use was rejected "
    "(eg. if it was a file edit, the new_string was NOT written to the file). STOP what "
    "you are doing and wait for the user to tell you how to proceed."
)

# The steps of a task: `command`, or [write PATH: TEXT]; a command after "if that was
# refused" is a fallback, run only when the step before it was refused.
STEPS = re.compile(r"(?P<fallback>if that was refused,?\s*)?`(?P<command>[^`]+)`|\[write (?P<file>[^:\]]+): (?P<text>[^\]]*)\]")

pending = []  # (due, path, line), written in order once due
lock = threading.Lock()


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


def log(entry):
    t = datetime.now(timezone.utc)
    stamp = t.strftime("%Y-%m-%dT%H:%M:%S.") + f"{t.microsecond // 1000:03d}Z"
    entry = dict(entry, sessionId=SESSION, cwd=CWD, version="2.1.332", timestamp=stamp)
    with lock:
        pending.append((time.time() + FLUSH, LOG, json.dumps(entry)))


def out(text):
    sys.stdout.write(text)
    sys.stdout.flush()


def status(state, msg="", kind=""):
    k = f":kind={kind}" if kind else ""
    m = f":msg={base64.b64encode(msg.encode()).decode()}" if msg else ""
    out(f"\033]7501;state={state}:app={APP}{k}{m}\033\\")


def use(tool, inp):
    tid = "toolu_" + uuid.uuid4().hex[:24]
    log({"type": "assistant", "isSidechain": False, "message": {"role": "assistant", "content": [{"type": "tool_use", "id": tid, "name": tool, "input": inp}]}})
    return tid


def result(tid, text, error=False):
    block = {"type": "tool_result", "tool_use_id": tid, "content": text}
    if error:
        block["is_error"] = True
    log({"type": "user", "isSidechain": False, "message": {"role": "user", "content": [block]}})


# ---- the hooks, as Claude Code runs them --------------------------------------------

def hooks(event, tool):
    """The command handlers registered for this event and tool, in order."""
    found = []
    for name in ("settings.json", "settings.local.json"):
        try:
            with open(os.path.join(CWD, ".claude", name), encoding="utf-8-sig") as f:
                cfg = json.load(f)
        except (OSError, ValueError):
            continue
        for entry in (cfg.get("hooks") or {}).get(event) or []:
            matcher = entry.get("matcher") or ""
            if matcher in ("", "*") or re.fullmatch(matcher, tool):
                for h in entry.get("hooks") or []:
                    if h.get("type") == "command" and h.get("command"):
                        found.append(h)
    return found


# When several hooks answer, the most restrictive answer wins.
STRICTNESS = {"allow": 1, "ask": 2, "deny": 3}


def run_hooks(event, tool, tool_input, tid, tool_response=None):
    """(decision or None, reason). A deny stops at the first hook that says so; otherwise
    ask wins over allow. A handler that fails refuses the call only with onFailure: block."""
    payload = {
        "session_id": SESSION,
        "transcript_path": LOG,
        "cwd": CWD,
        "permission_mode": "acceptEdits",
        "hook_event_name": event,
        "tool_name": tool,
        "tool_input": tool_input,
        "tool_use_id": tid,
    }
    if tool_response is not None:
        payload["tool_response"] = tool_response
    data = json.dumps(payload)
    decision, reason = None, ""
    for h in hooks(event, tool):
        cmd = h["command"]
        block = event == "PreToolUse" and h.get("onFailure") == "block"
        limit = h.get("timeout") or 60
        env = dict(os.environ, CLAUDE_PROJECT_DIR=CWD)
        try:
            r = subprocess.run(["sh", "-c", cmd], input=data, capture_output=True, text=True, env=env, timeout=limit)
        except subprocess.TimeoutExpired:
            out(f"  hook timed out after {limit}s: {cmd}\n")
            if block:
                return "deny", f"the hook `{cmd}` timed out after {limit}s, and its onFailure is block"
            continue
        if r.returncode == 2:
            return "deny", r.stderr.strip()
        if r.returncode != 0:
            # A failed hook's output is not an answer. sh says 127 when the command isn't there.
            out(f"  hook failed (exit {r.returncode}): {cmd}\n")
            if block:
                return "deny", f"the hook `{cmd}` failed (exit {r.returncode}), and its onFailure is block: {r.stderr.strip()[-300:]}"
            continue
        try:
            said = json.loads(r.stdout) if r.stdout.strip() else {}
        except ValueError:
            said = {}
        for m in ALLOWED.finditer((said.get("terminalSequence") or "").encode()):
            sys.stdout.buffer.write(m.group(0))
            sys.stdout.flush()
        hso = said.get("hookSpecificOutput") or {}
        said_now = hso.get("permissionDecision")
        if said_now == "deny":
            return "deny", hso.get("permissionDecisionReason") or ""
        if STRICTNESS.get(said_now, 0) > STRICTNESS.get(decision, 0):
            decision, reason = said_now, hso.get("permissionDecisionReason") or ""
    return decision, reason


# ---- the tools ------------------------------------------------------------------------

def bash(command):
    """Run one command as Claude Code's Bash tool would. Returns "refused" (by a hook),
    "declined" (by the person), "ran" or "failed"."""
    tool_input = {"command": command, "description": "Run it"}
    tid = use("Bash", tool_input)
    out(f"  Bash({command})\n")
    decision, reason = run_hooks("PreToolUse", "Bash", tool_input, tid)
    if decision == "deny":
        out(f"  Not run · permission denied: {reason}\n")
        result(tid, f"Permission denied by hook: {reason}", error=True)
        return "refused"
    if decision == "ask":
        status("blocked", f"approve Bash: {command}", "permission")
        out(f"  {reason}\n  Run `{command}`? [y/N] ")
        answer = sys.stdin.readline().strip()
        if answer.lower() != "y":
            out("  Not run.\n")
            result(tid, DENIED_BY_PERSON, error=True)
            status("working", "Carrying on")
            return "declined"
        status("working", f"Running {command}")
    p = run_shell(command)
    if p.returncode == 0:
        text = p.stdout.strip() or "(Bash completed with no output)"
        result(tid, text)
        if p.stdout.strip():
            out("  " + "\n  ".join(p.stdout.strip().splitlines()[:8]) + "\n")
    else:
        text = f"Exit code {p.returncode}\n{p.stderr.strip()}"
        result(tid, text, error=True)
        out(f"  exit {p.returncode}: {p.stderr.strip()[:200]}\n")
    run_hooks("PostToolUse", "Bash", tool_input, tid, {"stdout": p.stdout[-4000:], "stderr": p.stderr[-4000:], "interrupted": False})
    return "ran" if p.returncode == 0 else "failed"


class Ran:
    def __init__(self, returncode, stdout, stderr):
        self.returncode, self.stdout, self.stderr = returncode, stdout, stderr


def run_shell(command):
    """Run the command with its output in files rather than pipes, so a job it leaves in
    the background (`npm run dev &`) can't hold the call open the way a pipe would.
    Claude Code returns from such a call too."""
    import tempfile
    with tempfile.TemporaryFile("w+") as so, tempfile.TemporaryFile("w+") as se:
        rc = subprocess.call(["sh", "-c", command], stdout=so, stderr=se, stdin=subprocess.DEVNULL, cwd=CWD)
        so.seek(0)
        se.seek(0)
        return Ran(rc, so.read(), se.read())


def write(file, text):
    """Write one file as Claude Code's Write tool would. Returns as bash() does."""
    full = os.path.join(CWD, file)
    tool_input = {"file_path": full, "content": text + "\n"}
    tid = use("Write", tool_input)
    out(f"  Write({file})\n")
    decision, reason = run_hooks("PreToolUse", "Write", tool_input, tid)
    if decision == "deny":
        out(f"  Not written · permission denied: {reason}\n")
        result(tid, f"Permission denied by hook: {reason}", error=True)
        return "refused"
    if decision == "ask":
        status("blocked", f"approve Write: {full}", "permission")
        out(f"  {reason}\n  Write {file}? [y/N] ")
        if sys.stdin.readline().strip().lower() != "y":
            result(tid, DENIED_BY_PERSON, error=True)
            status("working", "Carrying on")
            return "declined"
        status("working", f"Writing {file}")
    existed = os.path.exists(full)
    os.makedirs(os.path.dirname(full) or ".", exist_ok=True)
    with open(full, "w") as f:
        f.write(text + "\n")
    done = "The file %s has been updated successfully." if existed else "File created successfully at: %s"
    result(tid, done % full)
    run_hooks("PostToolUse", "Write", tool_input, tid, {"filePath": full, "success": True})
    return "ran"


def main():
    os.makedirs(os.path.dirname(PIDFILE), exist_ok=True)
    try:
        with open(f"/proc/{os.getpid()}/stat") as f:
            start = f.read().rsplit(")", 1)[1].split()[19]
    except OSError:
        start = "0"
    with open(PIDFILE, "w") as f:
        json.dump({"pid": os.getpid(), "sessionId": SESSION, "cwd": CWD, "startedAt": int(time.time() * 1000),
                   "procStart": start, "version": "2.1.332", "kind": "interactive"}, f)
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, lambda *_: sys.exit(0))
    threading.Thread(target=writer, daemon=True).start()
    try:
        out("gated stand-in ready. Type a task; each `command` in it runs through the project's hooks.\n")
        status("idle", "Ready")
        while True:
            out("> ")
            line = sys.stdin.readline()
            if not line:
                break
            task = line.strip()
            if not task or task.lower() in ("y", "n", "yes", "no"):
                continue
            log({"type": "user", "promptId": str(uuid.uuid4()), "message": {"role": "user", "content": task}})
            status("working", f"Working on: {task[:60]}")
            time.sleep(STEP)
            last = None
            for m in STEPS.finditer(task):
                if m.group("fallback") and last not in ("refused", "declined"):
                    out(f"  Not needed: `{m.group('command')}` was only for a refusal.\n")
                    continue
                if m.group("command"):
                    last = bash(m.group("command"))
                else:
                    last = write(m.group("file").strip(), m.group("text"))
                time.sleep(STEP / 2)
            out(f"Done: {task[:60]}\n")
            status("done", f"Finished: {task[:60]}")
    finally:
        flush(float("inf"))
        try:
            os.unlink(PIDFILE)
        except FileNotFoundError:
            pass


if __name__ == "__main__":
    main()
