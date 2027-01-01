# Antigravity CLI, in any window

Antigravity CLI, `agy`, is Google's terminal agent, which took Gemini CLI's place. With Odnu's plugin,
its turns are recorded wherever you run it, with nothing to start it through: a plain
terminal, a tmux or Herdr pane. Send `/odnu:undo`, and the latest turn that changed files is
undone, also one you stopped midway. Every other turn stays.

1. [Install Odnu](install.md), 0.35 or later. The plugin only talks to it.
2. Add the plugin to Antigravity CLI, 1.6.7 or later, in a shell:

   ```sh
   agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
   ```

   It says what it installed, three skills and a hook, and the plugin is on from then.
3. Start `agy`. Your turns are recorded from the next prompt on.

That needs a git repository, as everywhere in Odnu, and changes nothing in it. In a folder
without one nothing is recorded, and `git init` is enough.

In a terminal of Odnu's own (`odnu run agy`, or a new terminal in `odnu ui`), Antigravity
needs no plugin at all: it tells the terminal it runs in what it does, and Odnu reads its
transcript for what each turn ran. The plugin adds the commands below.

## In the conversation

Send one of these as a message, and nothing else in it:

- `/odnu:undo` takes back the latest turn that changed files, and `/odnu:undo 3` turn 3.
  Antigravity's own `/undo` rewinds its conversation, so Odnu's has the longer name.
- `/odnu:redo` brings back the turn undone last, and `/odnu:redo 3` turn 3.
- `/odnu:turns` lists the turns here, and what each changed.

They are in Antigravity's menu of commands: type `/`.

- **Its model doesn't get the message.** Odnu answers it in the model's place, so it costs no
  turn and no tokens. Antigravity shows the answer as a line of its own, beginning `Odnu:`.
  `agy -p` prints nothing for it.
- **Antigravity hears of it.** With your next message, Odnu tells its model which of its turns
  you undid, or brought back, so it doesn't count on work that's gone, or do it again.
- **An undo stops** when a file has changed since that turn, when another agent wrote it too,
  or while an agent is at work in the same folder. It says which. `/odnu:undo 3 --force` does
  it all the same, and keeps a backup of what was there.

No line at the end of a turn says how to take it back: `/odnu:turns` has the numbers.

## Everywhere else

The window shows up in Odnu like any other agent. `odnu` lists it, has its turns in the
[review queue](review.md), with [what each ran](what-each-turn-ran.md), your project's flags
and checks, and the [reviewer agent](reviewer-agent.md) if you have one. So does the page
[on your phone](phone.md).

What isn't here is its screen and its keyboard. Odnu shows what it was asked. To type to it,
go to its window. Run Antigravity [in Odnu](quick-start.md) to do that from here.

- **Notifications** on the computer are left to Antigravity, as you sit at its window.
  `outside = true` under [`[notify]`](notifications.md) has Odnu send them too. A paired
  phone hears once nobody has typed for two minutes, as always.
- **When its window closes**, it leaves the list. Its turns stay, to read and to undo:
  `odnu turns`. Take the conversation up again (`agy --continue` or `--conversation`), in any
  window, and it goes on where it was, turn numbers included.
- **`agy -p`** is recorded like any other.
- **A turn you stop with Esc** tells no hook: it ends with your next message, and
  `/odnu:undo` takes it back.
- **A subagent** works in the turn that started it. What it changed is that turn's.
- **It goes on by itself** when something it started has finished, a subagent, say. That turn
  is its own, not one you typed, and says what it is about.

## What it runs, and what it sends

- Antigravity's hooks run `odnu hook antigravity` when a session starts, when its model is
  called, and when a turn ends. Only the first call for a message does anything: the others
  end at once. Antigravity runs the hook in `sh`, and on Windows in `cmd`, in the plugin's own
  folder, with `odnu` from your `PATH`.
- `odnu hook` starts Odnu's server if it isn't running. If anything goes wrong, Antigravity
  goes on without it.
- Odnu reads the transcript that Antigravity keeps of each conversation on your disk, for what
  a turn ran: `~/.gemini/antigravity-cli/brain/`.
- **Your turns stay on your computer.** The plugin reaches no network. It is in
  [`antigravity-plugin/`](https://github.com/odnudev/odnu/tree/main/antigravity-plugin): a
  manifest, the hooks file and the three commands. Antigravity's model is told which turns you
  undid. [Privacy](privacy.md) has the rest.

## If nothing is recorded

- **The folder isn't in a git repository.** `git init` makes it one.
- **`odnu` isn't installed, is older than 0.35, or isn't on your `PATH`.**
  [Install it](install.md). Antigravity's model then answers `/odnu:undo` itself, and says so.
- **The plugin isn't there, or is turned off.** `agy plugin list` says which, and
  `agy plugin enable odnu` turns it on.
- **Odnu was updated, and its server is still the one from before.** `odnu server stop`,
  once: what runs in Odnu keeps running.

## What it doesn't do

- **A line or a button at the end of a turn.** Antigravity shows no words of a hook's there.
- **A permission Antigravity asks you for** doesn't show in Odnu while it runs in a window of
  its own: no hook says so. In a terminal of Odnu's own it does, as Antigravity tells that
  terminal itself.
- **The Antigravity app** and its editor: nobody has tried them with Odnu yet.
  [Tell us](https://github.com/odnudev/odnu/issues) how it goes.
- Its transcript has whole seconds. Two turns begun within the same second, which takes a
  script, not a person, can't be told apart there: each one's list of what it ran may have
  the other's calls.
- It is tested with Antigravity CLI 1.6.7 in a terminal, with `agy -p`, and in a terminal of
  Odnu's own, against a stand-in for the model, on Linux and macOS, and its hooks in `cmd` on
  Windows. Nobody has used it with a real model yet.

## Update it, or remove it

Install it again to update it: the same `agy plugin install` as above.

`agy plugin uninstall odnu` removes it. The turns recorded so far stay in Odnu.
