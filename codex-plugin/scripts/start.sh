#!/bin/sh
# The same as event.sh, for the start of a session, where it also says what is missing:
# the plugin records nothing until Odnu itself is installed. Nothing leaves the computer.
#
# Odnu always answers here. One from before 0.30 doesn't, as it knows nothing of Codex.
if command -v odnu >/dev/null 2>&1; then
  said=$(odnu hook codex 2>/dev/null)
elif [ -x ~/.local/bin/odnu ]; then
  said=$(~/.local/bin/odnu hook codex 2>/dev/null)
elif [ -x ~/.cargo/bin/odnu ]; then
  said=$(~/.cargo/bin/odnu hook codex 2>/dev/null)
elif [ -x /opt/homebrew/bin/odnu ]; then
  said=$(/opt/homebrew/bin/odnu hook codex 2>/dev/null)
elif [ -x /usr/local/bin/odnu ]; then
  said=$(/usr/local/bin/odnu hook codex 2>/dev/null)
elif [ -x /home/linuxbrew/.linuxbrew/bin/odnu ]; then
  said=$(/home/linuxbrew/.linuxbrew/bin/odnu hook codex 2>/dev/null)
else
  said='{"systemMessage": "Odnu records nothing here yet: the plugin needs the odnu program, for macOS, Linux and Windows with WSL. Install it: https://odnu.dev/docs/install.html"}'
fi
[ -n "$said" ] || said='{"systemMessage": "Odnu records nothing here: the one installed is older than this plugin, which needs 0.30 or later. Update it: https://odnu.dev/docs/install.html"}'
printf '%s\n' "$said"
exit 0
