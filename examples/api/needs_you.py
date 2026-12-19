#!/usr/bin/env python3
"""Say when an agent in Odnu needs you, or has a turn for you to review.

    python3 needs_you.py [-- COMMAND ...]

It prints a line each time, until you stop it. With a COMMAND it also runs that,
with the line as its last argument: `-- notify-send Odnu` puts each one on your
desktop, and a command that posts to a chat could send it to your phone.
"""

import subprocess
import sys

from odnu_client import Odnu


def main(args):
    command = args[args.index("--") + 1 :] if "--" in args else []
    odnu = Odnu()
    # Every terminal as it is now; after this, each change comes as an event.
    known = {t["id"]: t for t in odnu.call("events.subscribe")["terminals"]}
    print(f"watching {len(known)} terminal(s); Ctrl-C stops", flush=True)
    for method, params in odnu.notifications():
        if method == "events.resync":  # this client fell behind: start again from here
            known = {t["id"]: t for t in params["terminals"]}
            continue
        if method != "event":
            continue
        t = params["terminal"]
        before = known.get(t["id"], {})
        known[t["id"]] = t
        lines = []
        needs = t.get("attention")
        if needs and needs != before.get("attention"):
            why = needs["reason"] + (f": {needs['msg']}" if needs.get("msg") else "")
            lines.append(f"{t['name']} ({t['id']}) needs you, {why}")
        if t.get("turns_unreviewed", 0) > before.get("turns_unreviewed", 0):
            lines.append(f"{t['name']} ({t['id']}) has a turn to review")
        for line in lines:
            print(line, flush=True)
            if command:
                subprocess.run(command + [line])


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except KeyboardInterrupt:
        pass
