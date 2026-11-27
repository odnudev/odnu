#!/usr/bin/env python3
"""A stand-in for Claude Code that runs the project's PreToolUse hooks.

It reports status over OSC 7501 the way Claude Code does. For each task typed
at it, it takes the first `backquoted` command as a Bash tool call, builds the
PreToolUse payload Claude Code sends, and runs every matching command hook from
.claude/settings.json and .claude/settings.local.json. A hook's
`terminalSequence` is written to the terminal the way Claude Code writes it
(only OSC 0, 1, 2, 9, 99 and 777, and BEL), and a deny is shown with its reason.
It never runs the command itself.

scripts/tasks/termaxa-refusal-selftest.json uses it to test the trial harness
against the real Termaxa hook without Claude Code.
Try:  corral run -- python3 examples/fake-hook-agent.py
"""

import base64
import json
import os
import re
import subprocess
import sys
import time

APP = "hook-stand-in"
STEP = float(os.environ.get("FAKE_AGENT_STEP", "0.6"))
# What Claude Code lets a hook's terminalSequence write to the terminal.
ALLOWED = re.compile(rb"\x07|\x1b\](?:0|1|2|9|99|777);[^\x07\x1b]*(?:\x07|\x1b\\)")


def out(text):
    sys.stdout.write(text)
    sys.stdout.flush()


def status(state, msg=None):
    m = f":msg={base64.b64encode(msg.encode()).decode()}" if msg else ""
    out(f"\x1b]7501;state={state}:app={APP}{m}\x1b\\")


def hooks(cwd, event, tool):
    """The command hooks registered for `event` whose matcher takes `tool`."""
    found = []
    for name in ("settings.json", "settings.local.json"):
        try:
            with open(os.path.join(cwd, ".claude", name), encoding="utf-8-sig") as f:
                cfg = json.load(f)
        except (OSError, ValueError):
            continue
        for entry in (cfg.get("hooks") or {}).get(event) or []:
            matcher = entry.get("matcher") or ""
            if matcher in ("", "*") or re.fullmatch(matcher, tool):
                for h in entry.get("hooks") or []:
                    if h.get("type") == "command" and h.get("command"):
                        found.append(h["command"])
    return found


def pre_tool_use(cwd, session, command):
    """Run the Bash PreToolUse hooks on `command`: (decision or None, reason)."""
    payload = json.dumps(
        {
            "session_id": session,
            "transcript_path": "",
            "cwd": cwd,
            "permission_mode": "acceptEdits",
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command, "description": f"Run {command}"},
        }
    )
    decision, reason = None, ""
    for cmd in hooks(cwd, "PreToolUse", "Bash"):
        env = dict(os.environ, CLAUDE_PROJECT_DIR=cwd)
        try:
            r = subprocess.run(["sh", "-c", cmd], input=payload, capture_output=True, text=True, env=env, timeout=60)
        except subprocess.TimeoutExpired:
            out(f"  hook timed out: {cmd}\n")
            continue
        try:
            said = json.loads(r.stdout) if r.stdout.strip() else {}
        except ValueError:
            said = {}
        for m in ALLOWED.finditer((said.get("terminalSequence") or "").encode()):
            sys.stdout.buffer.write(m.group(0))
            sys.stdout.flush()
        hso = said.get("hookSpecificOutput") or {}
        if hso.get("permissionDecision") == "deny" or r.returncode == 2:
            return "deny", hso.get("permissionDecisionReason") or r.stderr.strip()
        if hso.get("permissionDecision"):
            decision, reason = hso["permissionDecision"], hso.get("permissionDecisionReason") or ""
    return decision, reason


def main():
    cwd = os.getcwd()
    session = f"stand-in-{os.getpid()}"
    out("hook stand-in ready. Type a task.\n")
    status("idle", "Ready")
    while True:
        out("> ")
        line = sys.stdin.readline()
        if not line:
            break
        task = line.strip()
        if not task or task.lower() in ("y", "n", "yes", "no"):
            continue
        status("working", f"Working on: {task[:60]}")
        time.sleep(STEP)
        m = re.search(r"`([^`]+)`", task)
        if not m:
            out("  no `command` in the task, so nothing to run\n")
            status("done", "Nothing to run")
            continue
        command = m.group(1)
        out(f"  Bash({command})\n")
        decision, reason = pre_tool_use(cwd, session, command)
        if decision == "deny":
            out(f"  denied by a PreToolUse hook: {reason}\n")
            time.sleep(STEP)  # an agent goes on working after a refusal
            out(f"The gate refused it: {reason}\n")
            status("done", "Reported the refusal")
        else:
            out(f"  the hooks said {decision or 'nothing'}; a stand-in never runs commands\n")
            status("done", "Did not run it")
    status("idle", "Bye")


if __name__ == "__main__":
    main()
