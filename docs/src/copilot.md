# Copilot CLI, in any window

With Odnu's plugin, the turns of GitHub's Copilot CLI are recorded wherever you run it, with
nothing to start it through: a plain terminal, a tmux or Herdr pane. Send `/odnu:undo`, and
the latest turn that changed files is undone, also one you stopped midway. Every other turn
stays.

1. [Install Odnu](install.md), 0.34 or later. The plugin only talks to it.
2. Add the plugin to Copilot CLI, 1.0.129 or later, in a shell:

   ```sh
   copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
   ```

3. Start Copilot CLI. Your turns are recorded from the next prompt on.

That needs a git repository, as everywhere in Odnu, and changes nothing in it. In a folder
without one nothing is recorded, and `git init` is enough.

## In the conversation

Send one of these as a message, and nothing else in it:

- `/odnu:undo` takes back the latest turn that changed files, and `/odnu:undo 3` turn 3.
- `/odnu:redo` brings back the turn undone last, and `/odnu:redo 3` turn 3.
- `/odnu:turns` lists the turns here, and what each changed.

They are in Copilot's menu of commands too: type `/odnu`.

- **Copilot doesn't get the message.** Odnu answers it, so it costs no turn and no tokens.
  Copilot shows the answer with a `!` in front: a hook held the message back. `copilot -p`
  prints it on standard error, and ends with 1.
- **Copilot hears of it.** With your next message it is told which of its turns you undid,
  or brought back, so it doesn't count on work that's gone, or do it again.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which. `/odnu:undo 3 --force` does
  it all the same, and keeps a backup of what was there.

Copilot shows nothing else a hook says, so no line at the end of a turn says how to take it
back: `/odnu:turns` has the numbers.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, says when it asks for a
permission, and has its turns in the [review queue](review.md), with
[what each ran](what-each-turn-ran.md), your project's flags and checks, and the
[reviewer agent](reviewer-agent.md) if you have one. So does the page [on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked and what it
asks you. To type to it, go to its window. Run Copilot CLI [in Odnu](quick-start.md) to do
that from here.

- **Notifications** on the computer are left to Copilot, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the session up again (`copilot --continue` or `--resume`), in any window,
  and it goes on where it was, turn numbers included.
- **`copilot -p`** is recorded like any other.
- **A turn you stop with Ctrl-C**, or that an error ends after Copilot has tried again, says
  nothing of its end to a hook: it shows as under way until your next message, which ends
  it. What it changed is recorded then, and `/odnu:undo` as that message takes it back.

## What it runs, and what it sends

- Copilot's hooks run `odnu hook copilot` when a session starts and ends, when you send a
  message, when Copilot asks you for a permission, and when a turn ends. None runs with each
  tool call. They are its hooks by Claude Code's names, which Copilot CLI takes too. On
  Windows itself, Copilot runs them in PowerShell, which runs `odnu.exe` from your `PATH`:
  never an `odnu` in the folder Copilot works in.
- `odnu hook` starts Odnu's server if it isn't running. A message waits until the files the
  turn starts from are recorded: usually under a tenth of a second, and three at most. If
  anything goes wrong, Copilot goes on without it.
- Odnu reads the log that Copilot keeps of the session on your disk, for what a turn ran:
  `~/.copilot/session-state/`, or under `COPILOT_HOME`.
- **Your turns stay on your computer.** The plugin reaches no network. It's one small script,
  and three commands for Copilot's menu, in
  [`copilot-plugin/`](https://github.com/odnudev/odnu/tree/main/copilot-plugin). Copilot is
  told which turns you undid. [Privacy](privacy.md) has the rest.

To have Copilot look turns up and undo them itself, give it Odnu's [MCP server](mcp.md) too.

## If nothing is recorded

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, or is older than 0.34.** [Install it](install.md). The plugin
  looks for it on your `PATH`, in `~/.local/bin` and `~/.cargo/bin`, and where Homebrew puts
  it. If Copilot answers `/odnu:undo` itself, saying that Odnu is missing, that is why.
- **The plugin is turned off.** `copilot plugin list` says so, and
  `copilot plugin enable odnu` turns it on.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

## What it doesn't do

- **A line or a button at the end of a turn.** Copilot shows no words of a hook's there.
- **A question Copilot asks you** doesn't show in Odnu as something that needs you. A
  permission does.
- **Copilot in the cloud, or the GitHub Copilot app**: the app runs a plugin's hooks too, but
  nobody has tried it with Odnu yet. [Tell us](https://github.com/odnudev/odnu/issues) how it
  goes.
- It is tested with Copilot CLI 1.0.129 in a terminal and with `copilot -p`, against a
  stand-in for the model, on Linux and macOS, and its hooks as PowerShell runs them on Windows.
  Nobody has used it with a real model yet.

## Update it, or remove it

`copilot plugin update odnu` updates it.

`copilot plugin uninstall odnu` removes it. The turns recorded so far stay in Odnu.
