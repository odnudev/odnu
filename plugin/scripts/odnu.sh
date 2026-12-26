#!/bin/sh
# Runs the odnu on this computer with the arguments it gets, for the pane and the commands
# in hooks/register.js. Nothing leaves the computer. It ends with 127 where there is none.
if command -v odnu >/dev/null 2>&1; then
  exec odnu "$@"
fi
for odnu in ~/.local/bin/odnu ~/.cargo/bin/odnu /opt/homebrew/bin/odnu /usr/local/bin/odnu /home/linuxbrew/.linuxbrew/bin/odnu; do
  [ -x "$odnu" ] && exec "$odnu" "$@"
done
exit 127
