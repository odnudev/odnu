#!/usr/bin/env python3
"""A stand-in for Docker's sbx, so Odnu's tests can run an agent in a "sandbox"
without one.

    sbx run --name NAME AGENT PATH [HOST:TARGET[:ro] ...] [-- ARGS]
    sbx create --name NAME AGENT PATH [HOST:TARGET[:ro] ...]
    sbx run --name NAME [-- ARGS]
    sbx exec NAME COMMAND...
    sbx ls -q | --json

The first makes the sandbox and runs the stand-in Claude Code (FAKE_CLAUDE, the path to
fake-claude.py) in PATH, as a sandbox runs its agent in the folder it mounts at the same
path; the second only makes it. The third goes back to one made before; as sbx 0.57
does, the first two refuse to. `exec` runs a command in it.

A "sandbox" is a folder of its own under FAKE_SBX_HOME: its home is /home/agent there,
and its bin /usr/local/bin, wherever a command or a share names them. The agent's config
folder is in that home, where it keeps no session file Odnu could read, and each
HOST:TARGET is a link there to HOST, as sbx shares an extra folder (`:ro` isn't held to).
What was on the screen goes as the agent starts, as with sbx and Claude Code.
Claude Code given `--settings` runs the hooks they hold: where those are Termaxa's, the
stand-in for it in fake-claude.py keeps its record in the sandbox's ~/.termaxa.

What each command but `ls` was given is added to FAKE_SBX_RECORD, a JSON list a line.
"""

import json
import os
import subprocess
import sys

HOME = os.environ["FAKE_SBX_HOME"]
AGENT_HOME = "/home/agent"

args = sys.argv[1:]
if args[:1] == ["ls"]:
    names = sorted(os.listdir(HOME)) if os.path.isdir(HOME) else []
    if args[1:] == ["-q"]:
        print("".join(name + "\n" for name in names), end="")
    else:
        boxes = []
        for name in names:
            with open(os.path.join(HOME, name, "mounts")) as f:
                boxes.append({"name": name, "mounts": f.read().splitlines()})
        print(json.dumps(boxes, indent=2))
    sys.exit()
with open(os.environ["FAKE_SBX_RECORD"], "a") as f:
    f.write(json.dumps(args) + "\n")


class Box:
    def __init__(self, name):
        self.name = name
        self.dir = os.path.join(HOME, name)
        self.bin = os.path.join(self.dir, "bin")

    def exists(self):
        return os.path.isdir(self.dir)

    def here(self, text):
        """What a path in the sandbox is on this machine."""
        return text.replace(AGENT_HOME, self.dir).replace("/usr/local/bin", self.bin)

    def env(self):
        # Nothing of this machine's own PATH but the system's.
        return dict(os.environ, HOME=self.dir, PATH=f"{self.bin}:/usr/bin:/bin")

    def make(self, rest):
        if self.exists():
            sys.exit(
                f"error: sandbox '{self.name}' already exists and can't be given new workspaces\n"
                f"  try: sbx run --name {self.name}"
            )
        os.makedirs(os.path.join(self.dir, ".claude"))
        os.makedirs(self.bin)
        with open(os.path.join(self.dir, "workspace"), "w") as f:
            f.write(os.path.abspath(rest[1]))
        with open(os.path.join(self.dir, "mounts"), "w") as f:
            f.write("".join(share + "\n" for share in rest[2:]))
        for share in rest[2:]:
            host, target = share.removesuffix(":ro").split(":", 1)
            if not target.startswith(AGENT_HOME + "/"):
                sys.exit(f"fake sbx: can't share {target}")
            os.symlink(host, self.here(target))
        sudo = os.path.join(self.bin, "sudo")
        with open(sudo, "w") as f:
            f.write('#!/bin/sh\n[ "$1" != -n ] || shift\nexec "$@"\n')
        os.chmod(sudo, 0o755)

    def workspace(self):
        with open(os.path.join(self.dir, "workspace")) as f:
            return f.read()

    def run(self, args):
        config = os.path.join(self.dir, ".claude")
        env = dict(os.environ, CLAUDE_CONFIG_DIR=config, FAKE_CLAUDE_SESSIONS="0")
        if "--settings" in args:
            settings = self.here(args[args.index("--settings") + 1])
            if not os.path.isfile(settings):
                sys.exit(f"Error: Settings file not found: {settings}")
            with open(settings) as f:
                hook = json.load(f)["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
            if subprocess.run(
                [self.here(hook.split()[0]), "--version"], check=False
            ).returncode:
                sys.exit(f"fake sbx: its hook can't run: {hook}")
            logs = self.here(f"{AGENT_HOME}/.termaxa/projects/app-1/logs")
            os.makedirs(logs, exist_ok=True)
            env["FAKE_TERMAXA_RECORD"] = os.path.join(logs, "audit.jsonl")
        os.chdir(self.workspace())
        print("\x1b[H\x1b[2J\x1b[3J", end="", flush=True)
        os.execvpe("python3", ["python3", os.environ["FAKE_CLAUDE"]], env)


if args[:1] == ["exec"] and len(args) > 2:
    box = Box(args[1])
    if not box.exists():
        sys.exit(f"error: no sandbox '{box.name}'")
    os.chdir(box.workspace())
    command = [box.here(a) for a in args[2:]]
    os.execvpe(command[0], command, box.env())
if args[:2] not in (["run", "--name"], ["create", "--name"]) or len(args) < 3:
    sys.exit(f"fake sbx: expected run --name NAME [AGENT PATH ...], not {args}")
box = Box(args[2])
end = args.index("--") if "--" in args else len(args)
rest = args[3:end]
if len(rest) > 1:
    box.make(rest)
if args[0] == "run":
    if not box.exists():
        sys.exit(f"error: no sandbox '{box.name}'")
    box.run(args[end + 1 :])
print(f"Created sandbox {box.name}")
