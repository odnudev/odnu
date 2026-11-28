#!/bin/sh
# corral-trial: run the real-agent trial inside the container.
#   login        start Claude Code once to log in (then type /exit)
#   trial        run the trial against Claude Code in a scratch repo (default)
#   repo TASKS   run scripts/tasks/TASKS.json against Claude Code on a clone of the repo
#                mounted read-only at /src (the source is only read, never changed)
#   fake         run the scratch-repo trial against the stand-in agent (no login needed)
#   wrap         the scratch-repo trial with Claude Code run by `corral wrap` in tmux panes
#   fake-wrap    the same with the stand-in agent (no login needed)
#   herdr        the same in herdr panes (in the corral-trial-herdr image)
#   fake-herdr   that with the stand-in agent (no login needed)
#   herdr-interface       herdr with its interface attached, prompts typed through it
#   fake-herdr-interface  that with the stand-in agent (no login needed)
#   shell        a shell, to poke around
set -u
out_root="${CORRAL_TRIAL_OUT:-/out}"
mkdir -p "$out_root" 2>/dev/null
[ -w "$out_root" ] || out_root="$HOME/trial-out"
mkdir -p "$out_root"
opt="${CORRAL_TRIAL_OPT:-/opt/corral}"
src="${CORRAL_TRIAL_SRC:-/src}"
script="$opt/scripts/real-agent-trial.py"

need_login() {
  if [ ! -s "$HOME/.claude/.credentials.json" ] && ! grep -qs primaryApiKey "$HOME/.claude.json" && [ -z "${ANTHROPIC_API_KEY:-}" ]; then
    echo "Claude Code isn't logged in inside this container yet. Run this once, log in, then /exit:"
    echo
    echo "  docker run -it --rm -v corral-home:/home/node corral-trial login"
    echo
    echo "Then run the trial again."
    exit 2
  fi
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
  { python3 "$script" --corral corral --agent "$agent" --out "$work" "$@"; echo "$?" > /tmp/trial.rc; } 2>&1 | tee "$log"
  rc="$(cat /tmp/trial.rc 2>/dev/null || echo 1)"
  (cd /tmp && tar --exclude=node_modules --exclude=.astro --exclude=.vercel --exclude=dist --exclude=target -cf - "$name") | (cd "$out_root" && tar -xf -)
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
      echo "usage: corral-trial repo TASKS, where TASKS is one of:" >&2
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
    echo "usage: corral-trial [trial|wrap|herdr|herdr-interface|login|repo TASKS|fake|fake-wrap|fake-herdr|fake-herdr-interface|shell]" >&2
    exit 64
    ;;
esac
