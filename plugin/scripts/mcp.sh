#!/bin/sh
# Starts Odnu's own MCP server, `odnu mcp`: the turns Odnu recorded on this computer, as
# tools Claude can use. It reaches nothing but the Odnu on this computer.
if command -v odnu >/dev/null 2>&1; then
  exec odnu mcp
elif [ -x ~/.local/bin/odnu ]; then
  exec ~/.local/bin/odnu mcp
elif [ -x ~/.cargo/bin/odnu ]; then
  exec ~/.cargo/bin/odnu mcp
elif [ -x /opt/homebrew/bin/odnu ]; then
  exec /opt/homebrew/bin/odnu mcp
elif [ -x /usr/local/bin/odnu ]; then
  exec /usr/local/bin/odnu mcp
elif [ -x /home/linuxbrew/.linuxbrew/bin/odnu ]; then
  exec /home/linuxbrew/.linuxbrew/bin/odnu mcp
fi
echo "Odnu isn't installed: https://odnu.dev/docs/install.html" >&2
exit 1
