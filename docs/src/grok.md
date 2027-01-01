# Grok Build, in any window

Grok Build's terminal app, `grok`, is where Cursor's command-line agent went when Cursor
became Grok Build. With Odnu's plugin, its turns are recorded wherever you run it, with
nothing to start it through: a plain terminal, a tmux or Herdr pane. Send `/odnu:undo`, and
the latest turn that changed files is undone, also one you stopped midway. Every other turn
stays.

1. [Install Odnu](install.md), 0.34 or later. The plugin only talks to it.
2. If Odnu's [plugin for Claude Code](claude-code.md) is installed, Grok takes it by itself:
   skip to 3. If not, add the plugin to Grok Build, 1.0.122 or later, in a shell:

   ```sh
   grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
   ```

   Grok asks you to trust a plugin before it runs its hooks. `--trust` says yes.
3. Start `grok`, and trust the folder when it asks: Grok runs no hooks in a folder you haven't
   trusted. Your turns are recorded from the next prompt on.

That needs a git repository, as everywhere in Odnu, and changes nothing in it. In a folder
without one nothing is recorded, and `git init` is enough.

In a terminal of Odnu's own (`odnu run grok`, or a new terminal in `odnu ui`), Grok needs no
plugin at all: it tells the terminal it runs in what it does, and Odnu reads its log for what
each turn ran. The plugin adds the commands below.

## In the conversation

Send one of these as a message, and nothing else in it:

- `/odnu:undo` takes back the latest turn that changed files, and `/odnu:undo 3` turn 3.
  Grok's own `/undo` rewinds its conversation, so Grok lists Odnu's by the longer name.
- `/redo` brings back the turn undone last, and `/redo 3` turn 3.
- `/turns` lists the turns here, and what each changed.

`/odnu:redo` and `/odnu:turns` work too. They are all in Grok's menu of commands: type `/`.

- **Grok doesn't get the message.** Odnu answers it, so it costs no turn and no tokens. Grok
  shows the answer as a prompt that a hook blocked, with a `⚠` in front. `grok -p` prints it
  on standard error, and ends with 1.
- **Grok hears of it.** It takes in nothing that a hook says with a message, so Odnu tells it
  with the result of its next tool call: which of its turns you undid, or brought back, so it
  doesn't count on work that's gone, or do it again.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which. `/odnu:undo 3 --force` does
  it all the same, and keeps a backup of what was there.

No line at the end of a turn says how to take it back: `/turns` has the numbers.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, says when it asks for a
permission and what for, and has its turns in the [review queue](review.md), with
[what each ran](what-each-turn-ran.md), your project's flags and checks, and the
[reviewer agent](reviewer-agent.md) if you have one. So does the page [on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked and what it
asks you. To type to it, go to its window. Run Grok [in Odnu](quick-start.md) to do that from
here.

- **Notifications** on the computer are left to Grok, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the session up again (`grok --continue` or `--resume`), in any window,
  and it goes on where it was, turn numbers included.
- **`grok -p`** is recorded like any other.
- **A turn you stop with Ctrl-C** ends there, and `/odnu:undo` takes it back.
- **A subagent** works in the turn that started it. What it changed is that turn's, and the
  turn's list of what it ran has the subagent, not each of its calls.

## What it runs, and what it sends

- Grok's hooks run `odnu hook grok` when a session starts and ends, when you send a message,
  when Grok asks you for a permission, when a turn ends or is stopped, and after each tool
  call, where it says nothing unless there is an undo to tell of. Grok runs `odnu` from your
  `PATH` as a program, with no shell, on every system: never an `odnu` in the folder Grok
  works in.
- `odnu hook` starts Odnu's server if it isn't running. If anything goes wrong, Grok goes on
  without it.
- Odnu reads the log that Grok keeps of the session on your disk, for what a turn ran and
  what it asks you for: `~/.grok/sessions/`, or under `GROK_HOME`.
- **Your turns stay on your computer.** The plugin reaches no network. It is the plugin for
  Claude Code, in [`plugin/`](https://github.com/odnudev/odnu/tree/main/plugin), with a
  manifest of Grok's own that gives Grok its hooks, in `plugin/grok/hooks.json`. Grok is told
  which turns you undid. [Privacy](privacy.md) has the rest.

Grok takes the plugin's [MCP server](mcp.md) too, so it can look turns up and undo them
itself when you ask it to.

## If nothing is recorded

- **The folder isn't in a git repository.** `git init` makes it one.
- **The folder isn't trusted.** Grok runs no hooks there, a plugin's included. `/hooks-trust`
  trusts it, or start Grok with `--trust`.
- **`odnu` isn't installed, is older than 0.34, or isn't on your `PATH`.**
  [Install it](install.md). Grok says so in its window after each message: a hook of
  `plugin/odnu/hooks` failed, `command not found … on PATH: odnu`. If it answers `/odnu:undo`
  itself, saying that Odnu is missing, the `odnu` it found is older.
- **The plugin is turned off.** `grok plugin list` says so, and `grok plugin enable odnu`
  turns it on.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

## What it doesn't do

- **A line or a button at the end of a turn.** Grok shows no words of a hook's there.
- **A question Grok asks you** doesn't show in Odnu as something that needs you. A permission
  does.
- **Cursor's old command-line agent** (`cursor-agent`, before it moved to Grok Build), and the
  **Grok Build desktop app**, whose hooks are Cursor's: nobody has tried them with Odnu yet.
  [Tell us](https://github.com/odnudev/odnu/issues) how it goes.
- It is tested with Grok Build 1.0.122 in a terminal, with `grok -p`, and in a terminal of
  Odnu's own, against a stand-in for the model, on Linux and macOS, and its hooks as
  programs on Windows. Nobody has used it with a real model yet.

## Update it, or remove it

The plugin has a new version with each of Odnu's. `grok plugin update odnu` updates it, and
one that Claude Code installed is updated there: `claude plugin update odnu@odnu`.

`grok plugin uninstall odnu` removes it. The turns recorded so far stay in Odnu.
