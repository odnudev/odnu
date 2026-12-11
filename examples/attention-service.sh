#!/bin/sh
# A supervised service built on the public API: follow every event, this
# machine's and every other machine's in the config, and announce when a
# terminal starts needing you. Run it from config.toml:
#
#   [[service]]
#   name = "attention"
#   argv = ["sh", "/path/to/examples/attention-service.sh"]
#
# Odnu restarts it if it dies and ends it when the server stops. Odnu sends
# desktop notifications itself ([notify] in the config); a service like this
# one is for anything else, say a Slack webhook. Swap the print for it.
odnu events --all | python3 -u -c '
import json, sys
last = {}
for line in sys.stdin:
    ev = json.loads(line)
    t = ev.get("terminal")
    if not t:
        continue
    a = t.get("attention")
    key = (a["reason"], a.get("msg")) if a else None
    if key and last.get(t["id"]) != key:
        what = a.get("msg") or a["reason"]
        print("[needs you] %s (%s): %s" % (t["name"], t["id"], what))
    last[t["id"]] = key
'
