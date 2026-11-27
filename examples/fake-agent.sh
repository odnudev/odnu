#!/bin/sh
# A stand-in coding agent that speaks OSC 7501 (the Program Status Protocol).
# It "works" on whatever you type, asks permission before anything mentioning
# delete, and reports done. Like a real agent it edits files in its working
# directory: each task appends to NOTES.fake.md and writes fake-out/<n>.txt.
# Try:  corral run -- sh examples/fake-agent.sh
status() { # status STATE [MSG] [KIND]
  msg=""
  [ -n "${2:-}" ] && msg=":msg=$(printf '%s' "$2" | base64 | tr -d '\n')"
  kind=""
  [ -n "${3:-}" ] && kind=":kind=$3"
  printf '\033]7501;state=%s:app=fake-agent%s%s\033\\' "$1" "$kind" "$msg"
}
trap 'status idle "Interrupted"; printf "\n"; exit 130' INT
printf 'fake-agent ready. Type a task.\n'
status idle "Ready"
n=0
while printf '> ' && IFS= read -r task; do
  [ -z "$task" ] && continue
  status working "Working on: $task"
  for step in reading planning editing; do
    printf '  %s...\n' "$step"
    sleep "${FAKE_AGENT_STEP:-0.6}"
  done
  case "$task" in
    *delete*)
      status blocked "Allow deleting build/?" permission
      printf 'Allow deleting build/? [y/N] '
      IFS= read -r answer
      if [ "$answer" != "y" ]; then
        printf 'Skipped the delete.\n'
        status done "Skipped the delete: $task"
        continue
      fi
      # FAKE_AGENT_AFTER_PROMPT: what to report once a prompt is answered (default: working).
      # "clear" and "clear+working" mimic agents that clear the blocked record first.
      case "${FAKE_AGENT_AFTER_PROMPT:-working}" in
        clear) printf '\033]7501;state=clear\033\\' ;;
        clear+working) printf '\033]7501;state=clear\033\\'; status working "Deleting build/ (pretend)" ;;
        *) status working "Deleting build/ (pretend)" ;;
      esac
      sleep "${FAKE_AGENT_STEP:-0.6}"
      ;;
  esac
  n=$((n + 1))
  mkdir -p fake-out
  printf '%s\n' "$task" > "fake-out/$n.txt"
  printf -- '- %s\n' "$task" >> NOTES.fake.md
  printf 'Done: %s\n' "$task"
  status done "Finished: $task"
done
status idle "Bye"
