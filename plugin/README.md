# Odnu for Claude Code

Undo one Claude Code turn and keep the rest. [Odnu](https://odnu.dev) records every turn as
a diff, edits made through shell commands included, wherever you run Claude Code: a
terminal, tmux, an editor. It is free and open source, and your turns stay on your computer.

| | |
|---|---|
| `/odnu:undo` | takes back the latest turn that changed files; `/odnu:undo 3` takes back turn 3 and keeps every other |
| `/odnu:redo` | brings it back |
| `/odnu:turns` | lists the turns, with what each changed |

The plugin answers these itself, so they cost no turn and no tokens. Claude hears with your
next message what you undid. And `odnu`, in any terminal, shows all your agents, what each
turn changed, and which of them need you.

## Set it up

1. Install the `odnu` program, 0.28 or later, on macOS, Linux or Windows with WSL:
   <https://odnu.dev/docs/install.html>. The plugin only talks to it, and says so when it
   isn't there.
2. Add the plugin: from the directory, or in Claude Code (2.1.335 or later) with
   `/plugin install odnu --marketplace odnudev/odnu`.
3. Work in a git repository. Turns are recorded from your next prompt on.

It is made for Claude Code, and tested with it in a terminal; the editor extensions and the
desktop app's Code tab run the same hooks. In chat and Cowork there is nothing for it to
record.

## Try it

**Take back one turn of several.** Send these, one after the other:

```text
Make hello.html, a page that says hello
Make notes.txt with three ideas for that page
/odnu:undo 1
```

`hello.html` is gone and `notes.txt` stays. Ask Claude what is left: it knows which turn you
undid. `/odnu:redo 1` brings the page back.

**Take back what a shell command did.**

```text
Delete notes.txt with a shell command
/odnu:undo
```

`notes.txt` is back as it was.

**Ask Claude about its turns, or have it undo one.**

```text
Ask Odnu what your last two turns changed
Have Odnu undo the turn that made notes.txt
```

It uses Odnu's tools for that, and Claude Code asks you first.

## If something doesn't work

| What you see | What to do |
|---|---|
| "The plugin needs the odnu program", or "the one installed is older" | [Install or update Odnu](https://odnu.dev/docs/install.html). Turns are recorded from your next prompt on. |
| "This folder isn't in one" | Odnu records turns in git repositories. `git init` makes your project's folder one. |
| "Its server is still the one from before" | Run `odnu server stop` once. What runs in Odnu keeps running. |
| "Nothing changed", with a file's name | Something changed that file after the turn, so the undo stopped. `/odnu:undo 3 --force` does it anyway, and keeps a backup. |
| Claude answers `/odnu:undo` instead of the plugin | `odnu` is missing or older than 0.28, or `disableAllHooks` is on in Claude Code's settings. |
| Claude Code doesn't know `/odnu:undo` | See in `/plugin` that Odnu is enabled, then run `/reload-plugins`. |

Anything else: [open an issue](https://github.com/odnudev/odnu/issues) or write to
[support@odnu.dev](mailto:support@odnu.dev). A security problem goes to
[security@odnu.dev](mailto:security@odnu.dev).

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

## What it reads and keeps

- **It reads** what Claude Code hands its hooks, and two files Claude Code keeps on your
  disk: its session file, for whether it is at work, and its session log, for the commands a
  turn ran.
- **It keeps** each turn's prompt, Claude's last message, those commands, and snapshots of
  the repository's files, as git objects inside the repository's `.git` folder, under a ref of
  its own. Your files, index, branches and history stay as they are. A turn you kept or undid
  is dropped after 30 days; one that waits for your review stays.
- **It tells Claude** which turns you undid or brought back, and what Claude asks for with
  the tools.

**Nothing else leaves your computer.** The plugin reaches no network, collects nothing for
us and needs no account. Odnu itself reaches one only for what you set up in it, such as
notifications on your phone: [Privacy](https://odnu.dev/docs/privacy.html).

[How it works, and what it doesn't do yet](https://odnu.dev/docs/claude-code.html) ·
MIT or Apache-2.0, at your choice
