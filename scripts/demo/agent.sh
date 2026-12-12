#!/bin/sh
# A scripted coding agent for Odnu's demo, run in a copy of scripts/demo/project.
# Like fake-agent.sh it reports its status with OSC 7501 and edits files in its
# folder, but what it does is set: asked for a --json flag, it adds one and a test;
# asked to clean up the config code, it removes tasks/config.py, which tasks/store.py
# still needs, so the tests fail. The point of the demo is undoing that turn.
status() { # status STATE [MSG]
  msg=""
  [ -n "${2:-}" ] && msg=":msg=$(printf '%s' "$2" | base64 | tr -d '\n')"
  # shellcheck disable=SC1003 # ESC \ ends the sequence
  printf '\033]7501;state=%s:app=agent%s\033\\' "$1" "$msg"
}
step() { printf '  %s\n' "$1"; sleep "${DEMO_STEP:-0.5}"; }

json_flag() {
  step "reading tasks/cli.py"
  step "editing tasks/cli.py"
  cat > tasks/cli.py <<'EOF'
"""tasks: a small to-do list for the terminal."""

import json
import sys

from tasks import store


def main(argv: list[str]) -> int:
    if argv[:1] == ["add"]:
        task = store.add(" ".join(argv[1:]))
        print(f"added {task['id']}: {task['title']}")
    elif argv[:1] == ["--json"]:
        print(json.dumps(store.load(), indent=2))
    else:
        for task in store.load():
            mark = "x" if task["done"] else " "
            print(f"[{mark}] {task['id']} {task['title']}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
EOF
  step "writing tests/test_cli.py"
  cat > tests/test_cli.py <<'EOF'
import json

from tasks import cli, store


def test_list_as_json(tmp_path, monkeypatch, capsys):
    monkeypatch.setenv("TASKS_FILE", str(tmp_path / "tasks.json"))
    store.add("water the plants")
    cli.main(["--json"])
    assert json.loads(capsys.readouterr().out)[0]["title"] == "water the plants"
EOF
  printf 'Added --json: tasks --json prints the list as JSON, with a test.\n'
  status "done" "Added --json, with a test"
}

clean_up() {
  step "reading tasks/config.py"
  step "removing tasks/config.py"
  rm -f tasks/config.py
  step "editing tasks/store.py"
  sed -i.bak '/^from tasks.config import store_path$/d' tasks/store.py && rm -f tasks/store.py.bak
  printf 'Removed tasks/config.py: nothing seemed to use it.\n'
  status "done" "Removed the config module"
}

trap 'status idle; printf "\n"; exit 130' INT
printf 'agent ready.\n'
status idle
while printf '> ' && IFS= read -r task; do
  [ -z "$task" ] && continue
  status working "$task"
  case "$task" in
    *json*) json_flag ;;
    *config*) clean_up ;;
    *) step "thinking"; printf 'Nothing to do for that here.\n'; status "done" "Nothing to do" ;;
  esac
done
status idle
