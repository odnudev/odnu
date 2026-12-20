#!/bin/sh
# A stand-in reviewer agent that speaks OSC 7501 (the Program Status Protocol). Each
# task Odnu types in names the turns to review as `odnu show tN M`: it reads each
# with that command and answers with `odnu note`, as a real agent would.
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
printf 'fake-reviewer ready. Type a task.\n'
status idle "Ready"
while printf '> ' && IFS= read -r task; do
  [ -z "$task" ] && continue
  [ -n "${FAKE_REVIEWER_TASKS:-}" ] && printf '%s\n' "$task" >> "$FAKE_REVIEWER_TASKS"
  status working "Reviewing"
  sleep "${FAKE_AGENT_STEP:-0.6}"
  while [ -n "${FAKE_REVIEWER_HOLD:-}" ] && [ ! -e "$FAKE_REVIEWER_HOLD" ]; do sleep 0.1; done
  printf '%s\n' "$task" | grep -o 'odnu show t[0-9]* [0-9]*' | while read -r _ _ id n; do
    changed=$("$odnu" show "$id" "$n" | sed -n 's|^+++ b/||p' | head -n 1)
    case "${FAKE_REVIEWER_MODE:-}" in
      silent) printf 'read %s turn %s, and said nothing\n' "$id" "$n" ;;
      check)
        notes=$(wc -l < NOTES.fake.md 2>/dev/null | tr -d ' ')
        outs=$(ls fake-out 2>/dev/null | tr '\n' ' ')
        log=gone; [ -f check.log ] && log=there
        built=gone; [ -f target/built ] && built=there
        "$odnu" note "$id" "$n" --verdict ok \
          "checked in my folder: ${notes:-0} notes, fake-out: ${outs% }, check.log $log, target/built $built"
        printf 'checked\n' > check.log
        mkdir -p target && printf 'built\n' > target/built ;;
      *) case "${FAKE_REVIEWER_VERDICT:-ok}" in
           look) "$odnu" note "$id" "$n" --verdict look "read it: $changed needs a second look" ;;
           *) "$odnu" note "$id" "$n" --verdict ok "read it: $changed looks right" ;;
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
