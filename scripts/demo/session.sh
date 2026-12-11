#!/bin/sh
# The scripted session behind the transcript on odnu.dev. It copies project/ into a new
# folder, starts an Odnu server of its own, and has agent.sh take two turns there: one adds
# a --json flag, one removes a module the code still needs. The tests fail, the second turn
# is undone, they pass, and the first turn is kept. It prints each command and its output.
# Needs git, pytest, and odnu on PATH (or ODNU=path/to/odnu).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
odnu=${ODNU:-odnu}
work=$(mktemp -d)
export ODNU_RUNTIME_DIR="$work/run" ODNU_STATE_DIR="$work/state" ODNU_CONFIG="$work/config.toml"
unset ODNU_SOCKET ODNU_TERMINAL_ID
trap '"$odnu" server stop --kill >/dev/null 2>&1 || true; rm -rf "$work"' EXIT
: > "$ODNU_CONFIG"

cp -R "$here/project" "$work/tasks"
cd "$work/tasks"
git init -q
git add -A
git -c user.name=demo -c user.email=demo@example.com -c commit.gpgsign=false commit -qm "tasks: list and add"

"$odnu" run --bg --name agent -- sh "$here/agent.sh" >/dev/null
sleep 1
"$odnu" send agent "add a --json flag to the list" --wait --timeout 30 >/dev/null
"$odnu" send agent "clean up the old config code" --wait --timeout 30 >/dev/null

show() { # show WHAT-TO-PRINT COMMAND...
  printf '$ %s\n' "$1"
  shift
  "$@" || true
}
show "pytest" python3 -m pytest
show "odnu turns" "$odnu" turns
show "odnu undo agent 2" "$odnu" undo agent 2
show "pytest" python3 -m pytest
show "odnu keep agent 1" "$odnu" keep agent 1
