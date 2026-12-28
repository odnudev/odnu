# Codex, in any window

With Odnu's plugin, Codex's turns are recorded wherever you run it, with nothing to start it
through: a plain terminal, a tmux or Herdr pane, [T3 Code](#in-t3-code). Each turn that
changed files, also one you stopped midway, ends with a line that says what it changed and
how to take it back. Send that, and the turn is undone. Every other turn stays.

![Codex in a terminal. Three turns each end with a line that names the files they changed and the message that takes the turn back. Below them "odnu undo 2" was sent, and the answer says that turn 2 is undone, which files were put back, and how to bring it back.](codex.png)

1. [Install Odnu](install.md), 0.30 or later. The plugin only talks to it.
2. Add the plugin to Codex, 0.148 or later, in a shell:

   ```sh
   codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
   ```

3. Start Codex. It says that hooks need review: choose **Trust all and continue**. The plugin
   is made of hooks, so without that it records nothing.

Your turns are recorded from the next prompt on. That needs a git repository, as everywhere
in Odnu, and changes nothing in it. In a folder without one the plugin says so, and `git init`
is enough.

## In the conversation

Send one of these as a message, and nothing else in it:

- `odnu undo` takes back the latest turn that changed files, and `odnu undo 3` turn 3.
- `odnu redo` brings back the turn undone last, and `odnu redo 3` turn 3.
- `odnu turns` lists the turns here, and what each changed.

Typing `$odnu` finds them in Codex's own menu too.

- **Codex doesn't get the message.** Odnu answers it, so it costs no turn and no tokens. Codex
  shows the answer under *Blocked by hook*: that means Odnu held the message back.
- **Codex hears of it.** With your next message it is told which of its turns you undid, or
  brought back, so it doesn't count on work that's gone, or do it again.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which. `odnu undo 3 --force` does it
  all the same, and keeps a backup of what was there.

Codex has no undo of its own for files. Going back to an earlier message (Esc twice) changes the
conversation, and leaves the files as they are.

## In T3 Code

[T3 Code](https://t3.codes) runs the Codex on your computer, its plugins included. Its turns
are recorded there once the plugin's hooks are trusted. T3 Code doesn't ask for that, so start
`codex` in a terminal once, and choose **Trust all and continue** there.

The line at the end of a turn, and the answers, show as notices in the chat. One that is
longer than its line opens with a click.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, says when it needs you,
and has its turns in the [review queue](review.md), with [what each ran](what-each-turn-ran.md),
your project's flags and checks, and the [reviewer agent](reviewer-agent.md) if you have one.
So does the page [on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked, what it asks
you, and what it said last. To type to it, go to its window. Run Codex
[in Odnu](quick-start.md) to do that from here.

- **Notifications** on the computer are left to Codex, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list about a minute later, as soon as Codex lets go
  of the conversation. Its turns stay, to read and to undo: `odnu turns`. Take the
  conversation up again (`codex resume`), in any window, and it goes on where it was, turn
  numbers included.
- **In an Odnu terminal or under [`odnu wrap`](wrap.md)**, that terminal records the turns
  as it did before, once. The messages work there too. The line at the end of a turn is left
  out, as Odnu shows the turn itself.
- **`codex exec`** is recorded like any other. Its answer on standard output stays as it is.
- **What Codex goes on with by itself**, for a goal or after an update restarted it, is
  recorded too.
- **What Codex starts itself** works in its turn and is recorded as part of it: a subagent, or
  another agent that one of its commands runs. A side conversation (`/side`) has turns of its
  own, as if it were another window.

## What it runs, and what it sends

- Codex's hooks run `odnu hook codex` when a session starts and ends, when you send a message,
  when Codex asks for a permission, and when a turn ends or is interrupted. None runs with
  each tool call. On Windows itself, Codex runs the hooks' `.cmd` scripts with `cmd`, and
  they run `odnu.exe` by its path, from your `PATH` or where
  [install.ps1](install.md#on-windows) or cargo put it: never an `odnu` in the folder Codex
  works in, where Windows would look first.
- `odnu hook` starts Odnu's server if it isn't running. A message waits until the files the
  turn starts from are recorded: usually under a tenth of a second, and three at most. If
  anything goes wrong, Codex goes on without it.
- Between those, Odnu reads the log that Codex keeps of the conversation on your disk: for what a
  turn ran, and for what no hook tells, such as an error that ended a turn.
- **Your turns stay on your computer.** The plugin reaches no network. It's a few small
  scripts, two for Windows, and three entries for Codex's menu, in
  [`codex-plugin/`](https://github.com/odnudev/odnu/tree/main/codex-plugin). Codex is told
  which turns you undid. [Privacy](privacy.md) has the rest.

To have Codex look turns up and undo them itself, give it Odnu's [MCP server](mcp.md) too.

## If nothing is recorded

- **The hooks aren't trusted.** Start Codex again, and choose **Trust all and continue**. Codex
  asks again whenever a file of the plugin has changed. A window that was open then says
  *plugin contents changed; hook approval required*: start it again too.
- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, or is older than 0.30.** [Install it](install.md). The plugin
  looks for it on your `PATH`, in `~/.local/bin` and `~/.cargo/bin`, and where Homebrew puts
  it.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

If Codex answers `odnu undo` instead of Odnu, it is one of the first two, or hooks are turned
off: look for `hooks = false` under `[features]` in Codex's `config.toml`.

## What it doesn't do

- **A button.** Codex lets no plugin draw one in its window.
- **A question Codex asks you** in a window of its own doesn't show in Odnu as something that
  needs you. A permission does.
- **Codex in the cloud, or on another machine**: install Odnu and the plugin where it runs.
- It is tested with Codex 0.148.0 to 0.180.0 in a terminal and with `codex exec`, and in T3
  Code 0.1.18, in its web page, each with a stand-in for the model, and has been used with
  0.180.0 and a real model on WSL. The Codex app and its editor extension run the same hooks,
  but nobody has tried them with Odnu yet: [tell us](https://github.com/odnudev/odnu/issues)
  how it goes.

## Update it, or remove it

Codex updates the plugin by itself as it starts. `codex plugin marketplace upgrade odnu` does
it now.

`codex plugin remove odnu@odnu` removes it. The turns recorded so far stay in Odnu.
