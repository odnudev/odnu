#!/bin/sh
# The demo's test pane: runs the project's tests again once its files have changed and
# settled, and shows the result in place.
files() { find tasks tests -name '*.py' -exec stat -c '%n %y' {} + 2>/dev/null | sort | cksum; }
last=
while :; do
  sig=$(files)
  if [ "$sig" != "$last" ]; then
    sleep 0.7
    [ "$(files)" != "$sig" ] && continue
    last=$sig
    out=$(python3 -m pytest --color=yes -p no:cacheprovider 2>&1 | grep -v '^$')
    printf '\033[H\033[2J$ pytest\n%s\n' "$out"
  fi
  sleep 0.2
done
