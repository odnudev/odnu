# Claude Code, in any window

With Odnu's plugin, Claude Code's turns are recorded wherever you run it, with nothing to
start it through: a plain terminal, a tmux or Herdr pane, an editor, [T3 Code](#in-t3-code).
Each turn that changed files ends with an Undo, right in the conversation. It takes back that
turn and keeps the rest.

![Claude Code in a terminal. Three turns each end with the files they changed and an Undo button. A pane beside the conversation shows the second turn: what was asked, what Claude said, and the diff, with an Undo of its own.](claude-code.png)

1. [Install Odnu](install.md), 0.28 or later. The plugin only talks to it.
2. In Claude Code (2.1.337 or later):

   ```text
   /plugin install odnu --marketplace odnudev/odnu
   ```

   It asks whether to add the marketplace (`y`), then where to install the plugin: **Install
   for you** has it in every project.
3. If your turns then end with a command instead of a button, send `/tui fullscreen`: Claude
   Code's classic renderer takes no clicks.

Your turns are recorded from the next prompt on. That needs a git repository, as everywhere
in Odnu, and changes nothing in it. In a folder without one the plugin says so, and `git init`
is enough.

## In the conversation

- **Undo**, at the end of a turn, puts the files that turn changed back as they were before it.
  Every other turn stays. A turn you stop midway has one too, for what it changed so far. The
  button says **Redo** from then on, and brings the turn back.
- **The files beside it** open the turn's diff, in a pane with all your turns here, the latest
  first. Each has its diff and its Undo there.
- **`/odnu:turns`** opens that pane too, and closes it.

An undo stops when a file has changed since that turn, when another agent wrote it too, or
while an agent is at work in the same folder. It says which, and **Undo anyway** does it and
keeps a backup of what was there.

The same as commands:

| | |
|---|---|
| `/odnu:undo` | takes back the latest turn that changed files; `/odnu:undo 3` takes back turn 3, and `/odnu:undo 3 --force` does it anyway |
| `/odnu:redo` | brings back the turn undone last, or the one you name |
| `/odnu:turns` | opens or closes the pane; with `claude -p` and in T3 Code, lists the turns |

The plugin answers all of this itself. Claude doesn't see it, so it costs no turn and no
tokens.

**Claude hears of it.** With your next message it is told which of its turns you undid, or
brought back, so it doesn't count on work that's gone, or do it again.

This isn't Claude Code's own `/undo`, which goes back to a point in the conversation:
everything after that point goes, and what
[its checkpoints don't track](https://code.claude.com/docs/en/checkpointing#limitations)
stays as it is, such as files that only shell commands changed, and most edits of subagents.
Odnu takes back one turn, whatever changed the files, and leaves the conversation alone.
Claude Code's own `/diff` doesn't hear of that: it shows the files as they were until Claude
next edits one or runs a command.

**Without a mouse:** `/odnu:turns` opens the pane, Tab goes to the next button and Enter
presses it. Without Claude Code's fullscreen rendering the pane sits above the prompt, and in
a terminal with fewer than 110 columns it takes the whole window: Esc closes it in both.

## In T3 Code

[T3 Code](https://t3.codes) is an app that runs the Claude Code on your computer, its plugins
included. Once Odnu's is installed as above, Claude's turns there are recorded too. T3 Code
needs no setting for it.

- **Send `/odnu:undo`, `/odnu:redo` or `/odnu:turns`** in the chat. A menu opens as you type:
  Enter picks the command there, and a second Enter sends it. T3 Code draws no button of a
  plugin's and no pane, so `/odnu:turns` answers with a list.
- **T3 Code's own *Edit from here*** goes back to before a message. Everything since then goes
  too, and it puts files back only in a thread with a worktree of its own. Odnu takes back one
  turn and keeps the rest, in the project's folder too.
- **Install Odnu where T3 Code runs the agent**: on that machine, or in that WSL.
- **If nothing is recorded**, `/odnu:turns` says why. T3 Code doesn't show what a plugin says
  when a session starts.

[Codex's turns](codex.md#in-t3-code) are recorded there too, with a plugin of their own. Odnu
doesn't record the other agents T3 Code runs.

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
- **[Grok Build](grok.md)** takes the plugins that Claude Code installed, this one included,
  and has its turns recorded as Grok's own.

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
- The buttons and the pane are drawn by a module in Claude Code (a "mod",
  [`hooks/register.js`](https://github.com/odnudev/odnu/blob/main/plugin/hooks/register.js)).
  It asks Odnu for your turns through `odnu connect`: when a turn starts and ends, when you
  click, and every four seconds while the pane is open. For when you take a conversation up
  again, it keeps which line of it ends which turn, in Claude Code's own folder.
- Between those, Odnu reads what Claude Code keeps on your disk: its session file, for
  whether it is at work, and its session log, for what a turn ran.
- **On Windows itself**, Claude Code runs the hooks' scripts in Git Bash, which comes with
  Git for Windows, as Odnu needs Git anyway. The MCP server starts from `scripts/mcp.cmd`,
  and the module runs `odnu.exe` by its path, from your `PATH` or where
  [install.ps1](install.md#on-windows) or cargo put it: never an `odnu` in the folder
  Claude works in, where Windows would look first.
- **Your turns stay on your computer.** The plugin reaches no network; it's that module, a few
  small scripts and Markdown files, in
  [`plugin/`](https://github.com/odnudev/odnu/tree/main/plugin). Claude is told which turns
  you undid, and what it looks up with the tools. [Privacy](privacy.md) has the rest.

## If nothing is recorded

The plugin says why when a session starts, or when you ask for `/odnu:turns`:

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, or is older than 0.28.** [Install it](install.md). The plugin
  looks for it on your `PATH`, in `~/.local/bin` and `~/.cargo/bin`, and where Homebrew puts
  it. On Windows, its hooks need Git Bash: without it, Claude Code runs them in PowerShell,
  which has no `sh`.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

If Claude answers `/odnu:undo` instead of the plugin, `odnu` is missing or too old, or hooks
are turned off: look for `disableAllHooks` in Claude Code's settings. If Claude Code doesn't
know the command, see in `/plugin` that Odnu is enabled, then run `/reload-plugins`.

If a turn has no Undo at its end, it changed no files, or it is from before the plugin drew
one: the pane has those. If none has one and the commands work, your organization may allow no
mods but its own.

## What it doesn't do

- Windows without Git Bash: the hooks are shell scripts. Git for Windows brings it.
- Claude Code in the cloud, or on another machine: install Odnu and the plugin where it
  runs.
- It is tested with Claude Code in a terminal, with `claude -p`, and in T3 Code 0.1.18, in its
  web page. The extensions for VS Code and JetBrains and the desktop app run the same hooks,
  and the pane is made for them too, but nobody has tried them with Odnu yet:
  [tell us](https://github.com/odnudev/odnu/issues) how it goes.

## Update it, or remove it

The plugin has a new version with each of Odnu's. In a shell:

```sh
claude plugin update odnu@odnu
```

Then `/reload-plugins` in each Claude Code that is open. Or let Claude Code do it: `/plugin`,
**Marketplaces**, `odnu`, and turn on auto-update.

`/plugin uninstall odnu@odnu` removes it. The turns recorded so far stay in Odnu.
