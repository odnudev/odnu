# Odnu for Claude Code

[Odnu](https://odnu.dev) is execution infrastructure for AI coding agents: one integration
to run, observe, review, and recover agent executions. This plugin brings it into Claude
Code, wherever you run it: a terminal, tmux, an editor, T3 Code. It records every turn as a
diff, edits made through shell commands included, and each turn that changed files ends with
an Undo. It is free and open source, and your turns stay on your computer.

![Claude Code in a terminal. Three turns each end with the files they changed and an Undo button, and a pane beside the conversation shows the diff of the second.](https://odnu.dev/docs/claude-code.png)

- **Undo** puts the files that turn changed back as they were before it, and keeps every
  other turn. A turn you stop midway has one too. It says **Redo** from then on.
- **The files beside it** open the turn's diff, in a pane with all your turns here.

| The same as commands | |
|---|---|
| `/odnu:undo` | takes back the latest turn that changed files; `/odnu:undo 3` takes back turn 3 |
| `/odnu:redo` | brings it back |
| `/odnu:turns` | opens the pane, or closes it |

The plugin does all of this itself, so it costs no turn and no tokens. Claude hears with your
next message what you undid. And `odnu`, in any terminal, shows all your agents, what each
turn changed, and which of them need you.

Clicking needs Claude Code's fullscreen rendering (`/tui fullscreen`). Without it each turn
ends with its command instead. In [T3 Code](https://t3.codes) you send the commands, and
`/odnu:turns` answers with a list.

## Set it up

1. Install the `odnu` program, 0.28 or later, on macOS, Linux or Windows:
   <https://odnu.dev/docs/install.html>. The plugin only talks to it, and says so when it
   isn't there. On Windows itself its hooks run in Git Bash, which comes with Git for
   Windows.
2. Add the plugin: from the directory, or in Claude Code (2.1.337 or later) with
   `/plugin install odnu --marketplace odnudev/odnu`.
3. Work in a git repository. Turns are recorded from your next prompt on.

It is made for Claude Code, and tested with it in a terminal and in T3 Code; the editor
extensions and the desktop app's Code tab run the same hooks. In chat and Cowork there is
nothing for it to record.

Grok Build's terminal app takes this plugin too, from here or from Claude Code's plugins, and
a manifest of its own (`.grok-plugin/plugin.json`) gives it hooks of its own
(`grok/hooks.json`): <https://odnu.dev/docs/grok.html>.

## Try it

**Take back one turn of several.** Send these, one after the other:

```text
Make hello.html, a page that says hello
Make notes.txt with three ideas for that page
```

Then click **Undo** at the end of the first turn, or send `/odnu:undo 1`. `hello.html` is gone
and `notes.txt` stays. Ask Claude what is left: it knows which turn you undid. **Redo**, or
`/odnu:redo 1`, brings the page back.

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
| "Not undone", or "Nothing changed", with a file's name | Something changed that file after the turn, so the undo stopped. **Undo anyway**, or `/odnu:undo 3 --force`, does it and keeps a backup. |
| Claude answers `/odnu:undo` instead of the plugin | `odnu` is missing or older than 0.28, or `disableAllHooks` is on in Claude Code's settings. |
| Claude Code doesn't know `/odnu:undo` | See in `/plugin` that Odnu is enabled, then run `/reload-plugins`. |
| No Undo at the end of a turn | The turn changed no files, or it is from before the plugin drew one: `/odnu:turns` has those. |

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
- **A module in Claude Code** (a "mod", `hooks/register.js`) draws the Undo at the end of a
  turn and the pane, and answers the commands. It runs `odnu connect` to read your turns when
  a turn starts and ends, when you click, and every four seconds while the pane is open. It
  keeps which line of a conversation ends which turn in Claude Code's own folder, for when you
  take the conversation up again.
- **An MCP server.** `scripts/mcp` starts `odnu mcp`, and on Windows `scripts/mcp.cmd`: tools
  to list agents and turns, show a turn, undo it, bring it back, and leave a note on it. Claude
  Code asks you before it uses one.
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
