# Odnu for Claude Code

Undo one Claude Code turn and keep the rest. [Odnu](https://odnu.dev) records every turn as
a diff, edits made through shell commands included, wherever you run Claude Code: a
terminal, tmux, an editor.

1. Install the `odnu` program, 0.28 or later, on macOS, Linux or Windows with WSL:
   <https://odnu.dev/docs/install.html>. The plugin only talks to it, and says so when it
   isn't there.
2. In Claude Code (2.1.335 or later): `/plugin install odnu --marketplace odnudev/odnu`

| | |
|---|---|
| `/odnu:undo` | takes back the latest turn that changed files; `/odnu:undo 3` takes back turn 3 and keeps every other |
| `/odnu:redo` | brings it back |
| `/odnu:turns` | lists the turns, with what each changed |

The plugin answers these itself, so they cost no turn and no tokens. Claude hears with your
next message what you undid. And `odnu`, in any terminal, shows all your agents, what each
turn changed, and which of them need you.

## What it runs

- **Hooks.** When a session starts or ends, when you send a prompt, when Claude asks for a
  permission, and when a turn ends or is interrupted, `scripts/start.sh` or
  `scripts/event.sh` hands the event to `odnu hook claude-code`, a program on your computer.
  It starts Odnu's server if it isn't running. No hook runs with each tool call. A prompt
  waits until the files the turn starts from are recorded, usually under a tenth of a second
  and three at most.
- **An MCP server.** `scripts/mcp.sh` starts `odnu mcp`: tools to list agents and turns, show
  a turn, undo it, bring it back, and leave a note on it. Claude Code asks you before it uses
  one.
- **A skill** that tells Claude how to use the `odnu` command.

Odnu keeps the turns inside your repository's `.git` folder, as git objects under a ref of
its own; your files, index, branches and history stay as they are. It also reads the session file and
session log Claude Code keeps on your disk, for what a turn ran.

**Nothing leaves your computer.** The plugin reaches no network, collects nothing and needs
no account. Odnu itself reaches one only for what you set up in it, such as notifications
on your phone.

[How it works, and what it doesn't do yet](https://odnu.dev/docs/claude-code.html) ·
[Problems](https://github.com/odnudev/odnu/issues) · MIT or Apache-2.0, at your choice
