#!/usr/bin/env python3
"""A stand-in for Docker's sbx, so Odnu's tests can run an agent in a "sandbox"
without one.

    sbx run --name NAME AGENT PATH [HOST:TARGET ...] [-- ARGS]
    sbx run --name NAME [-- ARGS]
    sbx ls -q

The first makes the sandbox and runs the stand-in Claude Code (FAKE_CLAUDE, the path to
fake-claude.py) in PATH, as a sandbox runs its agent in the folder it mounts at the same
path. The second goes back to one made before; as sbx 0.57 does, the first refuses to.
The agent's config folder is inside the "sandbox": a folder of its own under
FAKE_SBX_HOME, where it keeps no session file Odnu could read. Each HOST:TARGET with
TARGET in that folder shares it with HOST, as sbx shares an extra workspace. Each run's
arguments are added to FAKE_SBX_RECORD, a JSON list a line.
"""

import json
import os
import sys

INSIDE = "/home/agent/.claude"
HOME = os.environ["FAKE_SBX_HOME"]

args = sys.argv[1:]
if args == ["ls", "-q"]:
    for name in sorted(os.listdir(HOME)) if os.path.isdir(HOME) else []:
        print(name)
    sys.exit()
with open(os.environ["FAKE_SBX_RECORD"], "a") as f:
    f.write(json.dumps(args) + "\n")
if args[:2] != ["run", "--name"] or len(args) < 3:
    sys.exit(f"fake sbx: expected run --name NAME [AGENT PATH ...], not {args}")
name = args[2]
rest = args[3 : args.index("--")] if "--" in args else args[3:]
box = os.path.join(HOME, name)
config = os.path.join(box, ".claude")
if os.path.isdir(box):
    if len(rest) > 1:
        sys.exit(
            f"error: sandbox '{name}' already exists and can't be given new workspaces\n"
            f"  try: sbx run --name {name}"
        )
    with open(os.path.join(box, "workspace")) as f:
        workspace = f.read()
else:
    if len(rest) < 2:
        sys.exit(f"error: no sandbox '{name}'")
    workspace = os.path.abspath(rest[1])
    os.makedirs(config)
    with open(os.path.join(box, "workspace"), "w") as f:
        f.write(workspace)
    for share in rest[2:]:
        host, target = share.split(":", 1)
        if not target.startswith(INSIDE + "/"):
            sys.exit(f"fake sbx: can't share {target}")
        os.symlink(host, os.path.join(config, target[len(INSIDE) + 1 :]))
os.chdir(workspace)
env = dict(os.environ, CLAUDE_CONFIG_DIR=config, FAKE_CLAUDE_SESSIONS="0")
os.execvpe("python3", ["python3", os.environ["FAKE_CLAUDE"]], env)
