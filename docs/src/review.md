# Review: every agent turn is a diff you can keep or undo

A **turn** runs from the moment an agent reports `working` until it settles on
`done`, `idle` or `error`. Permission prompts stay inside the turn, including
when the agent clears its status once the prompt is answered (Claude Code does)
and carries on without a fresh `working`. Odnu
snapshots the repository when the turn starts and when it ends, so the turn
becomes exactly what that agent changed in that turn, shell edits included:

```console
$ odnu turns
t1   alpha          turn 1   unreviewed  2 files  +2    -0    Finished: add the parser
t2   beta           turn 1   unreviewed  2 files  +2    -1    Finished: write docs
$ odnu diff alpha 1
$ odnu undo beta 1
t2 turn 1 undone: restored [NOTES.fake.md, fake-out/1.txt] deleted []
backup of the files as they were: git restore --source=5b56e53f24… -- <path>
$ odnu keep alpha 1
```

In the TUI, **Ctrl-b v** (or `odnu review`) opens the queue: every unreviewed
turn across all agents, each with its prompt, its result and a colored diff.

| Key | Action |
|---|---|
| `y` | keep |
| `u` | undo (refuses files you edited since; nothing is touched) |
| `U` | undo anyway (your edits go to a backup snapshot first) |
| `j` / `k` | move |
| `J` / `K` | scroll the diff |
| `o` | open that agent's terminal |
| `a` | ask the review command for a [second opinion](second-opinion.md) |
| `q` | back |

**Notes.** A turn can carry notes: what a review found, with a verdict, ✓ fine,
⚑ worth a look or ✗ a problem. Anyone can write one, you or an agent in another
terminal, and a note from inside an Odnu terminal says which terminal it came from:

```console
$ odnu note alpha 1 --verdict look "the retry loop never stops if the server is down"
t1 turn 1: ⚑ worth a look · you
$ odnu notes alpha 1
⚑ worth a look · you · just now
  the retry loop never stops if the server is down
```

The latest verdict leads the turn in the review queue, on the board's card and in
`odnu turns`, and the queue shows every note above the diff, as it arrives. Notes
are saved with the turn. The words are cleaned first: no escape sequences or control
characters, at most 4,000 characters.

How it stays safe and honest:

- **Your repo is untouched.** Snapshots are tree objects written from a *copy*
  of the index. Your index, HEAD, branches, tags and `git status` are untouched,
  and that is tested byte for byte. Odnu adds one ref of its own,
  `refs/odnu/ledger`, which keeps the ledger (see below).
- **Undo checks first.** It only restores files that still match what the turn
  left. If any was edited since, nothing is touched unless you force it. An undo or
  redo that changes files under another turn still waiting for review leaves a note
  from Odnu on it: that turn's diff no longer matches what is on disk.
  Forcing first snapshots the current state as a backup.
- **Undo waits for working agents.** It refuses while an agent is working in
  the same checkout, because you'd be editing files under it, and its turn would
  count the undo as its own change. `--force` (`U` in the queue) undoes anyway.
- **Shared checkouts are flagged, and each change is credited.** When two agents'
  turns overlap in time in the same checkout, each turn says so, because their
  changes can mix. For agents whose log Odnu reads (Claude Code, Codex and Gemini
  CLI), each changed file is credited to the agents whose edit calls wrote it while
  the turn was open. Undo then
  leaves alone the files that only another agent wrote, and asks for `--force` before
  it touches a file both wrote. A file no call wrote (a formatter's output, say) can't
  be credited, and undo treats it as before. A [worktree for each agent](worktrees.md) still
  gives the cleanest turns: `odnu run --worktree` makes one.
- **Edits between turns are flagged and left out.** Files changed before a turn
  started, by you or another tool, are not counted in it, and the turn notes
  that this happened.

Limits:

- Turns follow an agent's own reports (OSC 7501). An agent that reports nothing
  gets turns [inferred from typing and quiet](inferred-turns.md) if it is Gemini CLI or was
  started with `--infer-turns`. Turns are recorded only in a git repository.
- Ignored files aren't snapshotted. Untracked files over 5 MB are skipped and listed.
- The prompt shown with a turn is reconstructed from what was typed or sent, so
  it is best effort. Ctrl-C throws away what was typed before it, and a prompt
  over 64 KB keeps its end, marked with `…`.

The ledger survives a restart. Each repository's turns, with their prompts and
reviews, are saved under one ref, `refs/odnu/ledger`: a tree holding
`turns.jsonl` and every snapshot those turns name, so `git gc` keeps them. It sits
outside branches and tags, so it isn't pushed or cloned unless you ask, and
`git log --all` doesn't show it. A terminal that outlives the server keeps its turns,
an open one included. Each earlier run whose terminal is gone (ended with `--kill`,
say) comes back as a restored terminal: its turns are in `odnu turns` and the
review queue, with keep, undo and redo, and `odnu ls --all` lists it. With servers
for more than one session (`--session`), each brings back and saves only its own
runs, so two of them working in one repository leave each other's turns alone. A
turn still open when its terminal went is closed then, diffed to the files as they
are. Turns waiting for review stay until reviewed; reviewed ones are dropped after
30 days, and their snapshots go at the next `git gc`. The repositories with a
ledger are listed in `~/.local/state/odnu/ledgers`, so they are found again;
deleting the ref (`git update-ref -d refs/odnu/ledger`) forgets a repository's
ledger.
