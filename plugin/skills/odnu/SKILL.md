---
name: odnu
description: Use Odnu, which records every coding-agent turn as a diff that can be kept or undone, to check and undo your own turns and to start, watch and drive other agents in Odnu terminals. Use when the user mentions Odnu, asks what an agent turn changed or to undo one, or wants agents run side by side; also whenever ODNU_TERMINAL_ID is set.
---

# Odnu

Odnu runs coding agents in terminals that outlive its server. It records each agent
turn, from the moment the agent is asked something until it finishes, as a diff of the
files in its git repository, edits made through shell commands included. Each turn can
be kept, undone or redone, and reviewed with notes.

The commands here are Odnu 0.28.0's. `odnu --version` says which you have, and
`odnu help COMMAND` lists a command's options.

## Inside Odnu, or not

Every Odnu terminal sets `ODNU_TERMINAL_ID` (its id, such as `t3`) and `ODNU_SOCKET`.
If `ODNU_TERMINAL_ID` is set, you're running in Odnu and your turns are being recorded.
They are too in Claude Code in a window of its own, with Odnu's plugin: there
`ODNU_TERMINAL_ID` isn't set, and `odnu get me` answers. If it says that Odnu has neither,
nothing records you.

Every command that takes an `ID` accepts a terminal's id or its name, or `me` for your own
(before Odnu 0.28, `"$ODNU_TERMINAL_ID"`). A shell's name, when no one gave one, follows
what runs in it (`bash`, then `claude`), so keep ids.

`odnu ls` lists the terminals:

```text
ID    NAME             STATUS       WHAT
t1    worker           done!        Finished: add a --json flag to the list
```

## Check your own turns

```sh
odnu turns me       # every turn: its state, files and lines
odnu diff me 2      # what turn 2 changed (default: the latest finished turn)
odnu show me 2      # as a review reads it: the ask, what ran, the diff
odnu ran me 2       # the tool calls, from the agent's session log
odnu notes me 2     # what reviews said about it
```

A turn in `odnu turns`:

```text
t1   worker         turn 2   auto-kept   2 files  +2    -1    Finished: add a --json flag…
     ran 1 command · 1 edit
```

A turn shows `open` while it runs, then `unreviewed`, `kept` (`auto-kept` when Odnu kept
it because no review was coming), or `undone`. Its files and lines are counted a moment
after it ends. A line starting with ⚑ or ✗ under a turn is a review's note.

## Undo, rewind, redo

```sh
odnu undo me 2                # put back the files turn 2 changed
odnu redo me 2                # apply it again
odnu rewind me 2 --dry-run    # list what a rewind would undo
odnu rewind me 2              # undo turn 2 and every later turn in this checkout
```

- `undo` touches only the files the turn changed. If any of them changed since, it
  refuses, names them, and exits with 3. `--force` undoes anyway and keeps the newer
  edits in a backup.
- Each undo prints a backup line, `git restore --source=<tree> -- <path>`, that gets a
  file back as it was just before.
- `rewind` undoes, newest first, every later turn in the same checkout, other agents'
  turns too. Run it with `--dry-run` first and show the user the list.
- After an undo, the files are back but your memory of them isn't: read them again
  before you go on.

## Reviews

- `odnu note ID TURN --verdict ok|look|problem "what you found"` attaches a note to a
  turn. `ok` (✓) lets the turn keep itself. `look` (⚑) and `problem` (✗) leave it
  waiting for the user, and with it every later turn in that checkout. With `-` as the
  words, they come from stdin.
- `odnu ask ID TURN --wait` asks the review command in the user's config for a second
  opinion, and prints its note.
- `odnu reviewer` shows which terminals review each project's turns, and their
  queues; `odnu reviewer --start`, in a project, starts one there.
- `odnu keep ID TURN` marks a turn reviewed and kept. Keeping is the user's call: do it
  when asked.

## Run and drive other agents

```sh
id=$(odnu run --bg --name worker -- claude | cut -f1)    # start one and take its id
odnu send "$id" "Write tests for src/status.rs" --wait  # type a task; returns when the turn ends
odnu read "$id" --lines 200                             # its screen, plus scrollback
odnu wait "$id" --until attention --timeout 600         # until it needs someone; exit code 124 on timeout
odnu keys "$id" down enter                              # answer a menu
odnu turns "$id"                                        # what its turns changed
```

- `odnu run --worktree` gives the agent a git worktree of its own beside the repository
  (`REPO.worktrees/NAME`, on the branch `odnu/NAME`), so agents working side by side
  don't edit the same files. `odnu merge ID` squashes its branch into the one it was
  started from, as one commit.
- `odnu wait ID` returns once the terminal settles. `--until attention` waits until it
  needs someone, and `--until exit` until its program ends.
- `odnu get ID` prints a terminal's facts as JSON, such as `life`, `attention`, `turn`
  and `turns_unreviewed`. `odnu events` streams every change as JSON lines.
- `odnu kill ID` ends a terminal's program. `odnu rm ID` forgets a finished terminal,
  and removes its worktree and branch once they're merged.
- A terminal you start from inside Odnu records yours as its parent.

## Rules

- Undo, rewind or redo only your own turns, unless the user asks you to touch another
  agent's. Run `rewind` with `--dry-run` first.
- Never use `--force` without the user's yes.
- Say what you undid: the turn, its files, and the backup line Odnu printed.
- Don't answer a terminal that is waiting for the user, such as a permission prompt,
  unless the user asked you to.
- Read a terminal's screen before you send it keys, and check the result after.
- Kill and remove only the terminals you started.
- Leave the server alone: don't stop, restart or upgrade it. Other agents may be
  running under it.
