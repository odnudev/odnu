#!/usr/bin/env python3
"""Odnu's API in seven lines: give an agent a task, see what it changed, keep it.

    python3 seven_lines.py REPO "TASK" [AGENT ...]

run_and_review.py does the same with the care a real program needs: an agent that
stops to ask something, a turn that changed nothing, and undoing instead.
"""

import os
import sys

from odnu_client import Odnu

repo, task, agent = os.path.abspath(sys.argv[1]), sys.argv[2], sys.argv[3:] or ["claude"]

odnu = Odnu()  # this machine's server, started if need be
t = odnu.call("terminal.run", argv=agent, cwd=repo, env=dict(os.environ))
odnu.call("terminal.wait", id=t["id"])  # until it is ready for typing
sent = odnu.call("terminal.send", id=t["id"], text=task, enter=True)
odnu.call("terminal.wait", id=t["id"], after_turn=sent["turn"], since_ms=sent["at_ms"])
print(odnu.call("turns.diff", id=t["id"])["diff"])
odnu.call("turns.review", id=t["id"], action="keep")  # or "undo"
