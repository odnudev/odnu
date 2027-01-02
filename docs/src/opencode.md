# OpenCode, in any window

OpenCode, `opencode`, is an open-source coding agent for the terminal. With Odnu's plugin,
its turns are recorded wherever you run it, with nothing to start it through: a plain
terminal, a tmux or Herdr pane. Pick `/odnu:undo` in its menu, and the latest turn that
changed files is undone, also one you stopped midway. Every other turn stays.

1. [Install Odnu](install.md), 0.35 or later. The plugin only talks to it.
2. Add the plugin to OpenCode, in a shell:

   ```sh
   opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
   ```

   It says where it added it: OpenCode's settings in `~/.config/opencode`, once for its
   server and once for its window (`tui.json`).
3. Start `opencode`. It says once that your turns are recorded, and they are from the next
   prompt on.

That needs a git repository, as everywhere in Odnu, and changes nothing in it. In a folder
without one nothing is recorded, and `git init` is enough.

## In OpenCode's window

Type `/odnu` and pick one of three commands in OpenCode's menu:

- `/odnu:undo` takes back the latest turn that changed files. OpenCode's own `/undo` rewinds
  its conversation to your last message, so Odnu's has the longer name.
- `/odnu:redo` brings back the turn undone last.
- `/odnu:turns` lists the turns here, the latest first, with what each changed. Pick one to
  undo it, or to bring it back if it was undone.

Odnu answers at the top right of the window.

- **Its model doesn't get them.** A command costs no turn and no tokens.
- **OpenCode hears of it.** With your next message, Odnu tells its model which of its turns
  you undid, or brought back, so it doesn't count on work that's gone, or do it again. The
  window doesn't show you that note.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which, and the `odnu undo` line
  with `--force` that does it all the same in a shell, keeping a backup of what was there.
- **A command in the menu takes no number.** `/odnu:turns` is the way to any turn but the
  latest. `/odnu:undo 3`, typed and sent as a message, undoes turn 3 too, but OpenCode sends
  it on to its model, which is told to answer with Odnu's words and nothing else.

No line at the end of a turn says how to take it back: `/odnu:turns` has them.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, has its turns in the
[review queue](review.md), with [what each ran](what-each-turn-ran.md), your project's flags
and checks, and the [reviewer agent](reviewer-agent.md) if you have one. So does the page
[on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked. To type to it,
go to its window.

- **A permission OpenCode asks for** needs you in Odnu, with what it wants to run, until you
  answer it in OpenCode.
- **Notifications** on the computer are left to OpenCode, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the session up again (`opencode --continue` or `--session`), in any
  window, and it goes on where it was, turn numbers included.
- **`opencode run`** is recorded like any other.
- **A turn you stop with Esc** ends there, and `/odnu:undo` takes it back.
- **A subagent** works in the turn that started it. What it changed is that turn's.

In a terminal of Odnu's own (`odnu run opencode`, or a new terminal in `odnu ui`), OpenCode
tells the terminal nothing of what it does, and Odnu doesn't take its turns from the plugin
there yet. Start it with `odnu run --infer-turns opencode` to have them
[inferred](inferred-turns.md) from what you type and when it goes quiet, and marked so.

## What it runs, and what it sends

- The plugin runs `odnu hook opencode` as OpenCode starts and closes, when you send a
  message, when OpenCode asks for a permission and when you answer, when a turn ends, and for
  each command, with `odnu` from your `PATH`. It waits 10 seconds for an answer at most. If
  anything goes wrong, OpenCode goes on without it.
- `odnu hook` starts Odnu's server if it isn't running.
- OpenCode keeps its sessions in a database of its own, so the plugin writes down what each
  turn ran, for Odnu to read: what you asked, and each tool OpenCode called and how that
  ended, long output cut short. It is in `~/.local/share/opencode/odnu/`
  (`$XDG_DATA_HOME/opencode/odnu/` if you set that), a file for each session. One that
  nothing was written to for 30 days goes.
- **Your turns stay on your computer.** The plugin reaches no network. It is in
  [`opencode-plugin/`](https://github.com/odnudev/odnu/tree/main/opencode-plugin), three
  small files, and each release has it as `opencode-odnu.tgz`, with its checksum in the
  release's `SHA256SUMS`. As it starts, OpenCode looks at the address above again, and takes
  a newer release's plugin by itself; when it can't reach it, it runs the one it has.
  OpenCode's model is told which turns you undid. [Privacy](privacy.md) has the rest.

## If nothing is recorded

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, is older than 0.35, or isn't on your `PATH`.**
  [Install it](install.md). The commands then answer that Odnu didn't, and where to get it.
- **The plugin isn't there.** Its address is under `plugin` in OpenCode's settings in
  `~/.config/opencode`, `tui.json` and `opencode.json` (or `.jsonc`). If it isn't, install it
  as above.
- **OpenCode started with `--pure`,** which runs it without plugins.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

## What it doesn't do

- **A line or a button at the end of a turn.** OpenCode has no place for one.
- **`opencode attach`, `opencode serve`, `opencode web` and OpenCode's desktop app:** nobody
  has tried them with Odnu yet. [Tell us](https://github.com/odnudev/odnu/issues) how it goes.
- It is tested with OpenCode 1.19.6 in its window and with `opencode run`, against a stand-in
  for the model, on Linux and macOS, and `odnu hook opencode` as the plugin runs it on
  Windows. Nobody has used it with a real model yet.

## Update it, or remove it

It updates itself, as above. To have a newer release's at once, run the same
`opencode plugin` line again.

To remove it, take its address out of the `plugin` lists in `~/.config/opencode`, in
`tui.json` and in `opencode.json` (or `.jsonc`). The turns recorded so far stay in Odnu.
