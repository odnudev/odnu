#!/bin/sh
# A stand-in reviewer agent that speaks OSC 7501 (the Program Status Protocol). Each
# task Odnu types in names the turns to review as `odnu show tN M`: it reads each
# with that command and answers with `odnu note`, as a real agent would. Started with
# `--allowedTools mcp__odnu__show_turn mcp__odnu__note_turn`, as `odnu reviewer --start`
# starts Claude Code, it is told of those tools instead, and uses `odnu mcp --review`.
# FAKE_REVIEWER_MODE=silent answers nothing; =edit also writes a file, which a
# reviewer shouldn't; =check "reruns the checks" in its own folder (a copy, when it
# was started with --worktree): its note says what it found there, and it leaves a
# log and some build output behind. FAKE_REVIEWER_VERDICT=look answers ⚑ instead of ✓.
# FAKE_REVIEWER_TASKS=FILE keeps each task it is given there. FAKE_REVIEWER_HOLD=FILE
# waits for FILE to be there before it answers, so a test can say when a review ends.
# Try:  odnu run -- sh examples/fake-reviewer-agent.sh   then  odnu reviewer <its id>
odnu=${ODNU_BIN:-odnu}
# A task is one line, often past the 1024 bytes a macOS terminal holds of a line it
# edits itself: past that it drops the rest, Enter too. Taken as it comes, a line of
# any length arrives whole.
stty -icanon min 1 time 0 2>/dev/null
status() { # status STATE [MSG]
  msg=""
  [ -n "${2:-}" ] && msg=":msg=$(printf '%s' "$2" | base64 | tr -d '\n')"
  printf '\033]7501;state=%s:app=fake-reviewer%s\033\\' "$1" "$msg"
}
tool() { # tool NAME ARGUMENTS, as JSON: Odnu's answer, a line of JSON
  printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"%s","arguments":%s}}\n' \
    "$1" "$2" | "$odnu" mcp --review
}
turns() { # turns TASK: the turns it names, a line for each, as `tN M`
  case "$1" in
    *'`show_turn` tool (terminal '*)
      where=${1#*'`show_turn` tool (terminal '}
      where=${where%%)*}
      printf '%s\n' "${where#*turn }" | grep -o '[0-9][0-9]*' | sed "s/^/${where%%,*} /" ;;
    *) printf '%s\n' "$1" | grep -o 'odnu show t[0-9]* [0-9]*' | sed 's/^odnu show //' ;;
  esac
}
changed_in() { # changed_in tN M: the first file that turn changed
  case "$task" in
    *'`show_turn` tool'*)
      tool show_turn "{\"terminal\":\"$1\",\"turn\":$2}" | sed 's/\\n/\
/g' ;;
    *) "$odnu" show "$1" "$2" ;;
  esac | sed -n 's|^+++ b/||p' | head -n 1
}
note() { # note tN M VERDICT WORDS
  case "$task" in
    *'`note_turn` tool'*)
      tool note_turn "{\"terminal\":\"$1\",\"turn\":$2,\"verdict\":\"$3\",\"text\":\"$4\"}" ;;
    *) "$odnu" note "$1" "$2" --verdict "$3" "$4" ;;
  esac
}
printf 'fake-reviewer ready. Type a task.\n'
status idle "Ready"
while printf '> ' && IFS= read -r task; do
  [ -z "$task" ] && continue
  [ -n "${FAKE_REVIEWER_TASKS:-}" ] && printf '%s\n' "$task" >> "$FAKE_REVIEWER_TASKS"
  status working "Reviewing"
  sleep "${FAKE_AGENT_STEP:-0.6}"
  while [ -n "${FAKE_REVIEWER_HOLD:-}" ] && [ ! -e "$FAKE_REVIEWER_HOLD" ]; do sleep 0.1; done
  turns "$task" | while read -r id n; do
    changed=$(changed_in "$id" "$n")
    case "${FAKE_REVIEWER_MODE:-}" in
      silent) printf 'read %s turn %s, and said nothing\n' "$id" "$n" ;;
      check)
        notes=$(wc -l < NOTES.fake.md 2>/dev/null | tr -d ' ')
        outs=$(ls fake-out 2>/dev/null | tr '\n' ' ')
        log=gone; [ -f check.log ] && log=there
        built=gone; [ -f target/built ] && built=there
        note "$id" "$n" ok \
          "checked in my folder: ${notes:-0} notes, fake-out: ${outs% }, check.log $log, target/built $built"
        printf 'checked\n' > check.log
        mkdir -p target && printf 'built\n' > target/built ;;
      *) case "${FAKE_REVIEWER_VERDICT:-ok}" in
           look) note "$id" "$n" look "read it: $changed needs a second look" ;;
           *) note "$id" "$n" ok "read it: $changed looks right" ;;
         esac ;;
    esac
  done
  if [ "${FAKE_REVIEWER_MODE:-}" = edit ]; then
    printf -- '- %s\n' "$task" >> REVIEWED.fake.md
  fi
  printf 'Done reviewing.\n'
  status done "Reviewed"
done
status idle "Bye"
