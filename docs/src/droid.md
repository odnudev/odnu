# Droid, in any window

Droid is Factory's coding agent for the terminal. With Odnu's plugin, its turns are recorded
wherever you run it, with nothing to start it through: a plain terminal, a tmux or Herdr pane,
or `droid exec` in a script. Send `/odnu-undo`, and the latest turn that changed files is
undone. Every other turn stays.

1. [Install Odnu](install.md), 0.35 or later. The plugin only talks to it.
2. Add the plugin to Droid, in a shell:

   ```sh
   droid plugin marketplace add odnudev/odnu
   droid plugin install odnu@odnu --scope user
   ```

   The first line gets Odnu's repository, where Droid finds the plugin; the second installs
   it for all your folders.
3. Start `droid`. It says once that your turns are recorded, and they are from the next prompt
   on.

That needs a git repository, as everywhere in Odnu, and changes nothing in it. In a folder
without one nothing is recorded, and `git init` is enough.

## In the conversation

Send one of these as a message, and nothing else in it:

- `/odnu-undo` takes back the latest turn that changed files, and `/odnu-undo 3` turn 3.
  Droid's own `/rewind` takes its conversation back instead.
- `/odnu-redo` brings back the turn undone last, and `/odnu-redo 3` turn 3.
- `/odnu-turns` lists the turns here, and what each changed.

They are in Droid's menu of commands: type `/odnu`. Typed as the other agents have them,
`/odnu:undo 3`, they work too.

- **Its model doesn't get the message.** Odnu answers it in the model's place, so it costs no
  turn and no tokens. Droid shows the answer after `Hook blocked submission:`, and gives you
  the message back unsent. `droid exec` prints the same and ends with 1.
- **Droid hears of it.** With your next message, Odnu tells its model which of its turns you
  undid, or brought back, so it doesn't count on work that's gone, or do it again.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which. `/odnu-undo 3 --force` does
  it all the same, and keeps a backup of what was there.

No line at the end of a turn says how to take it back: `/odnu-turns` has the numbers.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, has its turns in the
[review queue](review.md), with [what each ran](what-each-turn-ran.md), your project's flags
and checks, and the [reviewer agent](reviewer-agent.md) if you have one. So does the page
[on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked. To type to it,
go to its window.

- **A permission Droid asks for**, or a question, needs you in Odnu, with what it wants to
  run, until Droid goes on after it.
- **Notifications** on the computer are left to Droid, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the session up again (`droid --resume`, or `droid exec -s`), in any
  window, and it goes on where it was, turn numbers included.
- **`droid exec`** is recorded like any other.
- **A turn you stop with Esc** tells no hook: it ends with your next message, and
  `/odnu-undo` takes it back.
- **A subagent** works in the background, in a session of its own. What it changes while the
  turn that started it is open is that turn's. After that it is in no turn, and the turn Droid
  starts by itself with its report isn't recorded yet.

## What it runs, and what it sends

- Droid runs `odnu hook droid` when a session starts and ends, when you send a message, when
  it asks you something, when a tool call has run, and when a turn ends: the program alone,
  with no shell, from your `PATH`. Droid waits 10 seconds for it at most, and goes on without
  it if anything goes wrong.
- `odnu hook` starts Odnu's server if it isn't running.
- Odnu reads the session log that Droid keeps on your disk, for what a turn ran and its last
  words: `~/.factory/sessions/<folder>/<session>.jsonl`.
- **Your turns stay on your computer.** The plugin reaches no network. It is in
  [`droid-plugin/`](https://github.com/odnudev/odnu/tree/main/droid-plugin): a manifest, the
  hooks file and the three commands, which `.factory-plugin/marketplace.json` lists. Droid
  gets them with a copy of Odnu's repository. Droid's model is told which turns you undid.
  [Privacy](privacy.md) has the rest.

## If nothing is recorded

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, is older than 0.35, or isn't on your `PATH`.**
  [Install it](install.md). Droid's model then answers `/odnu-undo` itself, and says so.
- **The plugin isn't there, or is turned off.** `droid plugin list --scope user` says which.
- **Droid's hooks are turned off** (`hooksDisabled` in its settings).
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

## What it doesn't do

- **A line or a button at the end of a turn.** Droid shows no words of a hook's there.
- **Its turns in a terminal of Odnu's own** (`odnu run droid`): Odnu doesn't take them from
  the plugin there yet. Nobody has tried `odnu run --infer-turns droid`, which would have them
  [inferred](inferred-turns.md) from what you type and when it goes quiet.
- **The Factory app**, and Droid in an editor: nobody has tried them with Odnu yet.
  [Tell us](https://github.com/odnudev/odnu/issues) how it goes.
- It is tested with Droid 1.44.1's `droid exec`, against a stand-in for the model, on Linux
  and macOS, and `odnu hook droid` as the plugin runs it on Windows. Droid's own window needs
  a Factory account, so what it does there (a permission, Esc) is tested only through its
  hooks, as Factory documents them. Nobody has used it with a real model yet.

## Update it, or remove it

To update it, in a shell:

```sh
droid plugin marketplace update odnu
droid plugin update odnu@odnu --scope user
```

`droid plugin uninstall odnu@odnu --scope user` removes it. The turns recorded so far stay in
Odnu.
