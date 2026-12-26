#!/bin/sh
# The same as event.sh, for the start of a session, where it also says what is missing:
# the plugin records nothing until Odnu itself is installed. Nothing leaves the computer.
old() {
  echo '{"systemMessage": "Odnu records nothing here: the one installed is older than this plugin, which needs 0.28 or later. Update it: https://odnu.dev/docs/install.html"}'
}
if command -v odnu >/dev/null 2>&1; then
  odnu hook claude-code 2>/dev/null || old
elif [ -x ~/.local/bin/odnu ]; then
  ~/.local/bin/odnu hook claude-code 2>/dev/null || old
elif [ -x ~/.cargo/bin/odnu ]; then
  ~/.cargo/bin/odnu hook claude-code 2>/dev/null || old
elif [ -x /opt/homebrew/bin/odnu ]; then
  /opt/homebrew/bin/odnu hook claude-code 2>/dev/null || old
elif [ -x /usr/local/bin/odnu ]; then
  /usr/local/bin/odnu hook claude-code 2>/dev/null || old
elif [ -x /home/linuxbrew/.linuxbrew/bin/odnu ]; then
  /home/linuxbrew/.linuxbrew/bin/odnu hook claude-code 2>/dev/null || old
else
  echo '{"systemMessage": "Odnu records nothing here yet: the plugin needs the odnu program, for macOS, Linux and Windows with WSL. Install it: https://odnu.dev/docs/install.html"}'
fi
exit 0
