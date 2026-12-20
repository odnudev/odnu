#!/bin/sh
# Points a fresh copy of this folder at your Rattle (default ~/code/rattle, with AnTT
# built as its antt/README.md says), and puts your antt's sha256 in Odnu's check. As
# they come, the files hold the paths and the antt of the run on 20 December 2026.
#
#   ./setup.sh [RATTLE]
set -eu
rattle=$(cd "${1:-$HOME/code/rattle}" && pwd)
antt=$rattle/antt/target/release/antt
if [ ! -x "$antt" ]; then
  echo "setup.sh: no antt at $antt: build it first (antt/README.md in Rattle)" >&2
  exit 1
fi
sum=$(sha256sum "$antt" | cut -c1-64)
was=/home/devdoc83/code/rattle
was_sum=af51a6be6a5a0c9ec8e7eeb0a214a242c36c589e45521d1a6db95b999b8b686c
for f in antt-project.json .odnu.toml .claude/settings.json drive.sh TASK.md; do
  # A copy and a move, not `sed -i`, which macOS's sed reads otherwise.
  sed -e "s|$was|$rattle|g" -e "s|~/code/rattle|$rattle|g" \
    -e 's|\$HOME/code/rattle|'"$rattle"'|g' -e "s|$was_sum|$sum|" "$f" > "$f.new"
  mv "$f.new" "$f"
done
chmod +x drive.sh
echo "set up for $rattle: antt $sum"
