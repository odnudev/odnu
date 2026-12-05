#!/bin/sh
# A stand-in reviewer agent that speaks OSC 7501 (the Program Status Protocol). Each
# task Odnu types in names the turns to review as `odnu show tN M`: it reads each
# with that command and answers with `odnu note`, as a real agent would.
# FAKE_REVIEWER_MODE=silent answers nothing; =edit also writes a file, which a
# reviewer shouldn't. FAKE_REVIEWER_VERDICT=look answers ⚑ instead of ✓.
# Try:  odnu run -- sh examples/fake-reviewer-agent.sh   then  odnu reviewer <its id>
odnu=${ODNU_BIN:-odnu}
status() { # status STATE [MSG]
  msg=""
  [ -n "${2:-}" ] && msg=":msg=$(printf '%s' "$2" | base64 | tr -d '\n')"
  printf '\033]7501;state=%s:app=fake-reviewer%s\033\\' "$1" "$msg"
}
printf 'fake-reviewer ready. Type a task.\n'
status idle "Ready"
while printf '> ' && IFS= read -r task; do
  [ -z "$task" ] && continue
  status working "Reviewing"
  sleep "${FAKE_AGENT_STEP:-0.6}"
  printf '%s\n' "$task" | grep -o 'odnu show t[0-9]* [0-9]*' | while read -r _ _ id n; do
    changed=$("$odnu" show "$id" "$n" | sed -n 's|^+++ b/||p' | head -n 1)
    case "${FAKE_REVIEWER_MODE:-}" in
      silent) printf 'read %s turn %s, and said nothing\n' "$id" "$n" ;;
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
