#!/usr/bin/env python3
"""Give an agent one task in Odnu, look at what it changed, and keep it or undo it.

    python3 run_and_review.py REPO "TASK" [--keep | --undo] [-- AGENT ...]

It starts the agent (Claude Code, unless you name another after --) in REPO, types
TASK into it, and waits for the turn to end. Then it prints the turn's diff, and
keeps the turn or undoes it: as --keep or --undo says, else as you answer. The
terminal stays in Odnu afterwards: `odnu` shows it, to carry on with by hand.
"""

import os
import sys

from odnu_client import Odnu


def main(args):
    agent = ["claude"]
    if "--" in args:
        at = args.index("--")
        args, agent = args[:at], args[at + 1 :]
    choice = next((a[2:] for a in args if a in ("--keep", "--undo")), None)
    words = [a for a in args if a not in ("--keep", "--undo")]
    if len(words) != 2 or not agent:
        sys.exit(__doc__)
    repo, task = os.path.abspath(words[0]), words[1]

    odnu = Odnu()
    # Check for a feature before relying on it (the protocol's compatibility rules).
    if "wait.recorded" not in odnu.server["features"]:
        sys.exit("this needs an Odnu newer than 0.23.0, whose wait ends once a turn is recorded")
    # The agent runs in REPO with this script's environment, as `odnu run` would.
    t = odnu.call("terminal.run", argv=agent, cwd=repo, env=dict(os.environ))
    print(f"started {t['name']} ({t['id']}) in {repo}")
    # Let it start up before typing, as a person would wait for its prompt.
    odnu.call("terminal.wait", id=t["id"], timeout_ms=60_000)
    sent = odnu.call("terminal.send", id=t["id"], text=task, enter=True)
    # Until it stops working on the task: finished, or asking something.
    waited = odnu.call(
        "terminal.wait",
        id=t["id"],
        after_turn=sent["turn"],
        since_ms=sent["at_ms"],
        timeout_ms=30 * 60_000,
    )
    if waited["reason"] in ("exit", "timeout", "removed"):
        print(f"stopped waiting: {waited['reason']}")
        return 1
    turns = odnu.call("turns.list", id=t["id"])
    if not turns:
        print("no turn was recorded: the agent reports nothing (see inferred turns)")
        return 1
    turn = max(turns, key=lambda x: x["turn"])
    if turn["state"] == "open":  # it stopped to ask something, for a person to answer
        needs = waited["terminal"].get("attention") or {}
        print(f"{t['name']} ({t['id']}) needs you: {needs.get('msg', 'see it in odnu')}")
        return 1
    if turn["review"] == "empty":
        print(f"turn {turn['turn']} changed no files")
        return 0

    print(odnu.call("turns.diff", id=t["id"], turn=turn["turn"])["diff"])
    files = ", ".join(f["path"] for f in turn["files"])
    if turn.get("auto_kept"):
        # keep = "auto" (the default): with no review coming, Odnu keeps it itself.
        print(f"Odnu kept turn {turn['turn']} itself, as no review is coming; undo still takes it back")
    while choice not in ("keep", "undo"):
        choice = input(f"turn {turn['turn']}: keep or undo? ").strip().lower()
    if choice == "keep" and turn["review"] == "kept":
        print(f"kept: turn {turn['turn']}, {files}")
        return 0
    done = odnu.call("turns.review", id=t["id"], turn=turn["turn"], action=choice)
    if not done["applied"]:
        print(f"not {choice}: {', '.join(done['conflicts'])} changed since")
        return 1
    print(f"{'kept' if choice == 'keep' else 'undone'}: turn {turn['turn']}, {files}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
