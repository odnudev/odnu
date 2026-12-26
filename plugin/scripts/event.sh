#!/bin/sh
# Hands one of Claude Code's events, which comes on standard input, to Odnu on this
# computer. Odnu records the turn. Nothing leaves the computer.
#
# Whatever happens, this ends with 0 and never holds Claude Code up: an exit code of 2
# would block a prompt. An Odnu from before 0.28 has no `hook` command, and says so on
# standard error only.
if command -v odnu >/dev/null 2>&1; then
  odnu hook claude-code 2>/dev/null
elif [ -x ~/.local/bin/odnu ]; then
  ~/.local/bin/odnu hook claude-code 2>/dev/null
elif [ -x ~/.cargo/bin/odnu ]; then
  ~/.cargo/bin/odnu hook claude-code 2>/dev/null
elif [ -x /opt/homebrew/bin/odnu ]; then
  /opt/homebrew/bin/odnu hook claude-code 2>/dev/null
elif [ -x /usr/local/bin/odnu ]; then
  /usr/local/bin/odnu hook claude-code 2>/dev/null
elif [ -x /home/linuxbrew/.linuxbrew/bin/odnu ]; then
  /home/linuxbrew/.linuxbrew/bin/odnu hook claude-code 2>/dev/null
fi
exit 0
