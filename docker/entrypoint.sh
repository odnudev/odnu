#!/bin/sh
# odnu-trial: run the real-agent trial inside the container.
#   login        start Claude Code once to log in (then type /exit)
#   trial        run the trial against Claude Code in a scratch repo (default)
#   repo TASKS   run scripts/tasks/TASKS.json against Claude Code on a clone of the repo
#                mounted read-only at /src (the source is only read, never changed)
#   fake         run the scratch-repo trial against the stand-in agent (no login needed)
#   wrap         the scratch-repo trial with Claude Code run by `odnu wrap` in tmux panes
#   fake-wrap    the same with the stand-in agent (no login needed)
#   herdr        the same in herdr panes (in the odnu-trial-herdr image)
#   fake-herdr   that with the stand-in agent (no login needed)
#   herdr-interface       herdr with its interface attached, prompts typed through it
#   fake-herdr-interface  that with the stand-in agent (no login needed)
#   shell        a shell, to poke around
set -u
out_root="${ODNU_TRIAL_OUT:-/out}"
mkdir -p "$out_root" 2>/dev/null
if [ ! -w "$out_root" ]; then
  # Results written anywhere else would go with the container.
  echo "The output folder $out_root isn't writable by this container's user (uid $(id -u))," >&2
  echo "so the results would be lost. On a Linux host, open the folder up before mounting it:" >&2
  echo >&2
  echo "  mkdir -p trial-out && chmod a+rwx trial-out" >&2
  exit 2
fi
opt="${ODNU_TRIAL_OPT:-/opt/odnu}"
src="${ODNU_TRIAL_SRC:-/src}"
script="$opt/scripts/real-agent-trial.py"

need_login() {
  if [ ! -s "$HOME/.claude/.credentials.json" ] && ! grep -qs primaryApiKey "$HOME/.claude.json" && [ -z "${ANTHROPIC_API_KEY:-}" ]; then
    echo "Claude Code isn't logged in inside this container yet. Run this once, log in, then /exit:"
    echo
    echo "  docker run -it --rm -v odnu-home:/home/node odnu-trial login"
    echo
    echo "Then run the trial again."
    exit 2
  fi
  seed_api_key
}

# With ANTHROPIC_API_KEY in a fresh home, Claude Code starts on its first-run screens (a
# theme, then whether to use the key, which defaults to no), and the trial answers only
# the folder-trust prompt. Record those answers in its settings as answering the screens
# would: onboarding done, and the key approved, by its last 20 characters as Claude Code
# keeps it. The settings stay in the container's home, never in the output folder.
seed_api_key() {
  [ -n "${ANTHROPIC_API_KEY:-}" ] || return 0
  python3 - <<'PY' || exit 2
import json, os
path = os.path.join(os.environ.get("CLAUDE_CONFIG_DIR") or os.environ["HOME"], ".claude.json")
try:
    with open(path) as f:
        cfg = json.load(f)
except (OSError, ValueError):
    cfg = {}
tail = os.environ["ANTHROPIC_API_KEY"][-20:]
answers = cfg.setdefault("customApiKeyResponses", {})
answers["approved"] = [k for k in answers.get("approved", []) if k != tail] + [tail]
answers["rejected"] = [k for k in answers.get("rejected", []) if k != tail]
cfg["hasCompletedOnboarding"] = True
os.makedirs(os.path.dirname(path), exist_ok=True)
fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w") as f:
    json.dump(cfg, f, indent=2)
os.chmod(path, 0o600)
PY
}

# The experiment runs on the container's own filesystem (git and file modes behave
# normally there); a live log goes to the output folder, and the results are copied
# there at the end, without dependency and build folders.
run_trial() {
  agent="$1"
  label="$2"
  shift 2
  stamp="$(date +%Y%m%d-%H%M%S)"
  name="trial-$label-$stamp"
  work="/tmp/$name"
  log="$out_root/$name.log"
  { python3 "$script" --odnu odnu --agent "$agent" --out "$work" "$@"; echo "$?" > /tmp/trial.rc; } 2>&1 | tee "$log"
  rc="$(cat /tmp/trial.rc 2>/dev/null || echo 1)"
  (cd /tmp && tar --exclude=node_modules --exclude=.astro --exclude=.vercel --exclude=dist --exclude=target -cf - "$name") | (cd "$out_root" && tar -xf -)
  # Some tools keep their logs private (Termaxa writes its audit log 0600): the copy is
  # for whoever reads the folder on the host, under another uid.
  chmod -R a+rX "$out_root/$name"
  echo
  cat "$out_root/$name/REPORT.md" 2>/dev/null || echo "(no report was written)"
  echo
  echo "Everything (report, raw terminal output, events, diffs, the repo the agent worked in) is in: $out_root/$name"
  exit "$rc"
}

case "${1:-trial}" in
  login)
    echo "Log in to Claude Code here, then type /exit. The login is kept in the volume."
    exec claude
    ;;
  shell)
    exec bash
    ;;
  fake)
    FAKE_AGENT_STEP=0.3 run_trial fake fake
    ;;
  trial)
    need_login
    run_trial claude claude
    ;;
  wrap)
    need_login
    run_trial claude claude-wrap --wrap-in tmux
    ;;
  fake-wrap)
    FAKE_AGENT_STEP=0.3 run_trial fake fake-wrap --wrap-in tmux
    ;;
  herdr)
    need_login
    run_trial claude claude-herdr --wrap-in herdr
    ;;
  fake-herdr)
    FAKE_AGENT_STEP=0.3 run_trial fake fake-herdr --wrap-in herdr
    ;;
  herdr-interface)
    need_login
    run_trial claude claude-herdr-interface --wrap-in herdr --interface
    ;;
  fake-herdr-interface)
    FAKE_AGENT_STEP=0.3 run_trial fake fake-herdr-interface --wrap-in herdr --interface
    ;;
  repo)
    tasks="${2:-}"
    spec="$opt/scripts/tasks/$tasks.json"
    if [ -z "$tasks" ] || [ ! -f "$spec" ]; then
      echo "usage: odnu-trial repo TASKS, where TASKS is one of:" >&2
      ls "$opt/scripts/tasks" | sed -n 's/\.json$//p' | sed 's/^/  /' >&2
      exit 64
    fi
    if [ ! -d "$src/.git" ]; then
      echo "No git repo at $src. Mount yours there read-only, e.g. -v C:\\path\\to\\repo:/src:ro" >&2
      exit 2
    fi
    if grep -q '"profile": "fake"' "$spec"; then
      export FAKE_AGENT_STEP=0.3
    else
      need_login
    fi
    run_trial claude "repo-$tasks" --tasks "$spec" --clone-from "$src"
    ;;
  *)
    echo "usage: odnu-trial [trial|wrap|herdr|herdr-interface|login|repo TASKS|fake|fake-wrap|fake-herdr|fake-herdr-interface|shell]" >&2
    exit 64
    ;;
esac
