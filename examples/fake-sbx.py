#!/usr/bin/env python3
"""A stand-in for Docker's sbx, so Odnu's tests can run an agent in a "sandbox"
without one.

    sbx run --name NAME AGENT PATH [HOST:TARGET ...] [-- ARGS]

runs the stand-in Claude Code (FAKE_CLAUDE, the path to fake-claude.py) in PATH, as a
sandbox runs its agent in the folder it mounts at the same path. The agent's config
folder is inside the "sandbox": a folder of its own under FAKE_SBX_HOME, where it keeps
no session file Odnu could read. Each HOST:TARGET with TARGET in that folder shares
it with HOST, as sbx shares an extra workspace. Each call's arguments are added to
FAKE_SBX_RECORD, a JSON list a line.
"""

import json
import os
import sys

INSIDE = "/home/agent/.claude"

args = sys.argv[1:]
with open(os.environ["FAKE_SBX_RECORD"], "a") as f:
    f.write(json.dumps(args) + "\n")
if args[:2] != ["run", "--name"] or len(args) < 5:
    sys.exit(f"fake sbx: expected run --name NAME AGENT PATH, not {args}")
name, workspace = args[2], args[4]
rest = args[5:]
shares = []
while rest and rest[0] != "--":
    shares.append(rest.pop(0))
config = os.path.join(os.environ["FAKE_SBX_HOME"], name, ".claude")
os.makedirs(config, exist_ok=True)
for share in shares:
    host, target = share.split(":", 1)
    if not target.startswith(INSIDE + "/"):
        sys.exit(f"fake sbx: can't share {target}")
    link = os.path.join(config, target[len(INSIDE) + 1 :])
    if not os.path.islink(link):
        os.symlink(host, link)
os.chdir(workspace)
env = dict(os.environ, CLAUDE_CONFIG_DIR=config, FAKE_CLAUDE_SESSIONS="0")
os.execvpe("python3", ["python3", os.environ["FAKE_CLAUDE"]], env)
