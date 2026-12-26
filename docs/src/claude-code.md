# Claude Code, in any window

With Odnu's plugin, Claude Code's turns are recorded wherever you run it, with nothing to
start it through: a plain terminal, a tmux or Herdr pane, an editor. Take back one turn and
keep the rest, without leaving the conversation:

```text
/odnu:undo
```

1. [Install Odnu](install.md), 0.28 or later. The plugin only talks to it.
2. In Claude Code (2.1.335 or later):

   ```text
   /plugin install odnu --marketplace odnudev/odnu
   ```

   It asks whether to add the marketplace (`y`), then where to install the plugin: **Install
   for you** has it in every project.

Your turns are recorded from the next prompt on. That needs a git repository, as everywhere
in Odnu, and changes nothing in it. In a folder without one the plugin says so, and `git init`
is enough.

## In the conversation

| | |
|---|---|
| `/odnu:undo` | takes back the latest turn that changed files; `/odnu:undo 3` takes back turn 3 and keeps every other |
| `/odnu:redo` | brings back the turn undone last, or the one you name |
| `/odnu:turns` | lists the turns, with what each changed |

The plugin answers these itself. Claude doesn't see them, so they cost no turn and no
tokens. An undo refuses when a file has changed since that turn, and says which one;
`/odnu:undo 3 --force` does it anyway and keeps a backup.

**Claude hears of it.** With your next message it is told which of its turns you undid, or
brought back, so it doesn't count on work that's gone, or do it again.

This isn't Claude Code's own `/undo`, which goes back to a point in the conversation:
everything after that point goes, and files that shell commands changed stay as they are.
Odnu takes back one turn, whatever changed the files, and leaves the conversation alone.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, says when it needs you,
and has its turns in the [review queue](review.md), with [what each ran](what-each-turn-ran.md),
your project's flags and checks, and the [reviewer agent](reviewer-agent.md) if you have one.
So does the page [on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked, what it asks
you, and what it said last. To type to it, go to its window. Odnu doesn't end it, start it
again or have it review for you either. Run Claude Code [in Odnu](quick-start.md) for that.

- **Notifications** on the computer are left to Claude Code, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the conversation up again (`claude --resume`), in any window, and it
  goes on where it was, turn numbers included.
- **In an Odnu terminal or under [`odnu wrap`](wrap.md)**, that terminal records the turns
  as it did before, and the plugin adds the commands and tells Claude of an undo.
- **What Claude Code starts itself** (`claude -p` in one of its commands, say) works in its
  turn and is recorded as part of it.

## Tools for Claude

The plugin brings Odnu's [MCP server](mcp.md), so you can ask Claude about turns, its own
and other agents': "what did the agent in the api folder change last?", "undo your second
turn". Claude Code asks you before it uses a tool for the first time. The [agent
skill](agent-skill.md) comes with it too.

## What it runs, and what it sends

- Claude Code's hooks run `odnu hook claude-code` when a session starts and ends, when you
  send a prompt, when Claude asks for a permission, and when a turn ends or is interrupted.
  None runs with each tool call.
- `odnu hook` starts Odnu's server if it isn't running. A prompt waits until the files the
  turn starts from are recorded: usually under a tenth of a second, and three at most. If
  anything goes wrong, Claude Code goes on without it.
- Between those, Odnu reads what Claude Code keeps on your disk: its session file, for
  whether it is at work, and its session log, for what a turn ran.
- **Your turns stay on your computer.** The plugin reaches no network; it's a few small
  scripts and Markdown files, in
  [`plugin/`](https://github.com/odnudev/odnu/tree/main/plugin). Claude is told which turns
  you undid, and what it looks up with the tools. [Privacy](privacy.md) has the rest.

## If nothing is recorded

The plugin says why when a session starts, or when you ask for `/odnu:turns`:

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, or is older than 0.28.** [Install it](install.md). The plugin
  looks for it on your `PATH`, in `~/.local/bin` and `~/.cargo/bin`, and where Homebrew puts
  it.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

If Claude answers `/odnu:undo` instead of the plugin, `odnu` is missing or too old, or hooks
are turned off: look for `disableAllHooks` in Claude Code's settings. If Claude Code doesn't
know the command, see in `/plugin` that Odnu is enabled, then run `/reload-plugins`.

## What it doesn't do

- Windows without WSL: Odnu itself doesn't run there yet.
- Claude Code in the cloud, or on another machine: install Odnu and the plugin where it
  runs.
- It is tested with Claude Code in a terminal and with `claude -p`. The extensions for VS
  Code and JetBrains and the desktop app run the same hooks, but nobody has tried them with
  Odnu yet: [tell us](https://github.com/odnudev/odnu/issues) how it goes.

To remove it: `/plugin uninstall odnu@odnu`. The turns recorded so far stay in Odnu.
