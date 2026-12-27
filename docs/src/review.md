# Review: every agent turn is a diff you can keep or undo

A **turn** runs from the moment an agent reports `working` until it settles on
`done`, `idle` or `error`. Permission prompts stay inside the turn, including
when the agent clears its status once the prompt is answered (Claude Code does)
and carries on without a fresh `working`. Odnu
snapshots the repository when the turn starts and when it ends, so the turn
becomes exactly what that agent changed in that turn, shell edits included. It is
the repository the agent works in, even when it runs in a shell opened somewhere
else and started there after a `cd`:

```console
$ odnu turns
t1   alpha          turn 1   auto-kept   2 files  +2    -0    Finished: add the parser
t2   beta           turn 1   auto-kept   2 files  +2    -1    Finished: write docs
$ odnu diff alpha 1
$ odnu undo beta 1
t2 turn 1 undone: restored [NOTES.fake.md, fake-out/1.txt] deleted []
backup of the files as they were: git restore --source=5b56e53f24… -- <path>
```

Without an id, `odnu turns` lists the turns waiting for review and the latest kept and
undone ones; with `--all`, every turn. An undone turn isn't lost: `odnu redo beta 1` puts
its changes back, also after the agent has quit.

In the TUI, **Ctrl-b v** (or `odnu review`) opens the queue: the turns waiting for
review across all agents, then the latest kept and undone ones, each with its prompt,
its result and a colored diff.

| Key | Action |
|---|---|
| `y` | keep, or redo an undone turn |
| `u` | undo, a kept turn too (refuses files you edited since; nothing is touched) |
| `R` | rewind: undo this turn and every later one in its checkout (press it twice) |
| `Y` | keep every ✓ turn, as far as the first that waits |
| `U` | undo, or redo, anyway (your edits go to a backup snapshot first) |
| `j` / `k` | move |
| `J` / `K` | scroll the diff |
| `o` | open that agent's terminal |
| `a` | ask the review command for a [second opinion](second-opinion.md) |
| `q` | back |

## Nothing waits on you

An agent never stops for a review: it goes straight on to its next turn. A finished
turn waits in the queue only while a review is on its way to it.

- **No reviewer, nothing waits.** With no [reviewer agent](reviewer-agent.md) marked,
  and no [review command](second-opinion.md) set to review every turn, each turn is
  kept as it ends: `auto-kept` in `odnu turns`. Kept is no promise: `odnu undo`, and
  `u` in the queue, undo a kept turn as they do a waiting one, for 30 days.
- **With a reviewer, ✓ turns keep themselves.** A turn waits for its verdict. One
  found fine is kept, as long as every turn before it in the same checkout is kept or
  undone.
- **⚑ and ✗ wait for you, and so does what follows.** A turn with ⚑ or ✗ waits, and
  so does every turn after it in that checkout, even a ✓ one: it may be built on the
  problem. `odnu turns` and the queue say which turn it waits behind. Keep that turn,
  undo it, or let a later turn answer it, and what can be kept after it is.
- **A later ⚑ or ✗ brings a turn back.** A verdict like that for a turn Odnu kept
  puts it back in the queue: nobody chose to keep it.
- **One line of work per checkout.** Agents sharing a checkout count as one line, in
  the order their turns started. An agent in a [worktree](worktrees.md) of its own has
  its own.

To look at every turn yourself, set this in the config, then run `odnu server stop`
once so that the next server reads it:

```toml
[review]
keep = "you"   # every turn waits for you; "auto", the default, is the above
```

**Keep the ✓ turns at once.** `odnu keep --fine`, or `Y` in the queue, keeps every
turn the review found fine, in each checkout as far as the first that has to wait,
and says where it stopped:

```console
$ odnu turns
t1   alpha          turn 1   unreviewed  2 files  +2    -0    Finished: add the parser
     ✓ fine · sh: looks right for: add the parser
t1   alpha          turn 2   unreviewed  2 files  +2    -0    Finished: add the lexer
     ✓ fine · sh: looks right for: add the lexer
t1   alpha          turn 3   unreviewed  2 files  +2    -0    Finished: TODO add the printer
     ✗ a problem · sh: a TODO was left in, for: TODO add the printer
t1   alpha          turn 4   unreviewed  2 files  +2    -0    Finished: add the docs
     ✓ fine · sh: looks right for: add the docs
     after alpha turn 3, ✗ a problem: this turn may be built on it
$ odnu keep --fine
kept 2 turns the review found fine: alpha turn 1, alpha turn 2
waiting: alpha turn 3 (✗ a problem), and the turn after it
```

**Rewind.** When a turn went wrong and later ones were built on it, undoing it alone
leaves them standing on it. `odnu rewind alpha 3`, or `R` twice in the queue, undoes
turn 3 and every turn after it in its checkout, any agent's, newest first.
`--dry-run` lists them first. It stops at the first turn it can't undo, as `undo`
does, and `--force` undoes anyway.

```console
$ odnu rewind alpha 3 --dry-run
would undo, newest first: alpha turn 4, alpha turn 3
$ odnu rewind alpha 3
undid, newest first: alpha turn 4, alpha turn 3
backup of the files as they were: git restore --source=49085245f2… -- <path>
```

## Flags: what a turn mustn't change without you

An agent that can't make a check pass may change the check instead: delete the
failing test, mark it skipped, loosen a contract, switch proofs off. A project's
flags watch for that. List them in `.odnu.toml` at the project's root:

```toml
[[flag]]
why = "a test was skipped"
files = ["**/*.test.ts"]
added = ['\.skip\(', '\bxit\(']      # lines a turn puts in (regexes)

[[flag]]
why = "an assertion changed"
files = ["tests/**"]
removed = ['\bassert']                 # lines a turn takes out, or changes

[[flag]]
why = "CI changed"                      # no lines: any change to these files
files = [".github/workflows/**"]
```

When a turn ends, Odnu checks what it changed, with no agent involved. A turn that
sets a flag off gets a note from Odnu with ⚑, saying which flag, which file and
which line, and it waits for you, with every turn after it in the checkout, whatever
a review says of it later: only you keep it (`odnu keep`, `y` in the queue) or undo
it. A turn that changes `.odnu.toml` is flagged too, and while the file can't be read,
every turn is, saying why: a check that can't run doesn't pass quietly.

`files` are globs from the project's root, as git reads them: `*` stays within a
folder and `**` crosses folders. A changed line counts as taken out and put in again.
Flags see the lines a turn changed, one at a time: a contract that runs over several
lines is watched through the lines the patterns name.

**For proofs.** Code proved by a checker, such as
[Rattle](https://github.com/anthropics/rattle)'s, has its own ways to a pass that
isn't one. Its skill file tells an agent never to get a pass by weakening a contract,
strengthening a requires, or adding `proved = False`, `unproved` or axioms. These
flags watch for those; treat them as a start, to tune on your project:

```toml
[[flag]]
why = "a contract changed"
files = ["**/*.rt"]
removed = ['^\s*(requires|ensures)\b']

[[flag]]
why = "proofs switched off"
files = ["**"]
added = ['proved\s*=\s*False', '\bunproved\b', '--allow-axioms']

[[flag]]
why = "the axioms allowed changed"
files = ["**/antt-project.json"]

[[flag]]
why = "an axiom was added"
files = ["**/*.antt"]
added = ['^\s*axiom\b']
```

[Termaxa](termaxa.md) can refuse the commands that switch proofs off before they
run; flags catch what's left in the diff.

**Checks.** A flag reads the diff; a check runs something. List commands to run after
each turn in the same file:

```toml
[[check]]
name = "tests"
run = ["npm", "test"]          # words, run as they are: no shell unless you name one
files = ["src/**", "test/**"]  # only after a turn that changed one (all turns: leave out)
timeout = 600                  # seconds; 900 when left out
```

They run in a copy of what the turn left, never in the checkout an agent works in:
`REPO.worktrees/odnu-checks`, beside the repository, which Odnu brings to each turn's
files first and keeps between turns, so what's ignored there (`node_modules`,
`target`) stays and builds stay warm. They run one turn at a time, with the
environment the server's terminals get. While they run, the turn waits (`checking` in
`odnu turns --json`). When they pass, the turn gets a note saying so and goes on as
before: kept, or waiting for its review. When one fails, or runs past its time and is
ended, the turn gets Odnu's ⚑, with how it ended and the last lines it printed, and
waits for you like a flagged one. A check under way when the server stops isn't run
again.

A check can do what an agent mustn't, since it works on a copy. Rattle's skill file
tests a contract by breaking the code on purpose after a proof passes: if the proof
still passes, the contract says too little. As a check, that's a script that breaks
each function's body in turn and exits 1 if any still proves.

## Reading a run back

`odnu replay ID` writes a terminal's turns as one HTML page, oldest first: what each
turn was asked, when and how it ended, what it ran, the notes on it (Odnu's flags and
checks among them), the files it changed and its diff, with a strip of turns at the
top that marks the flagged ones. It goes to `odnu-replay-NAME-ID.html` in the current
folder, or where `--out` says (`-` for standard output). The page is one file with
nothing to fetch, to keep beside a long run or to publish: it holds what the agent was
asked and wrote, so read it before you share it.

## Notes, and what keeps it safe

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
- **Files come back as a checkout writes them,** with the line endings and filters your
  repository sets: a file with Windows's line endings, in a repository that keeps them
  so (`core.autocrlf`, `eol` in `.gitattributes`), still has them after an undo or a
  redo.
- **Undo waits for working agents.** It refuses while an agent is working in
  the same checkout, because you'd be editing files under it, and its turn would
  count the undo as its own change. `--force` (`U` in the queue) undoes anyway.
- **Shared checkouts are flagged, and each change is credited.** When two agents'
  turns overlap in time in the same checkout, each turn says so, because their
  changes can mix. When both changed the same file, each terminal needs you until you
  look at it, and the project's line says how many agents and files ("2 agents, 1
  file"); so does a file two agents' turns waiting for review both changed. For agents whose log Odnu reads (Claude Code, Codex and Gemini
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
  it is best effort. It's the line sent last before the turn: a command that starts
  no turn, such as `/login` or `/model`, and what's typed into its menus give way
  to the prompt after them. Ctrl-C throws away what was typed before it, and a
  prompt over 64 KB keeps its end, marked with `…`.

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
