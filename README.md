# Odnu

**A runtime for coding agents.** Terminals that keep running after you leave,
and through a restart, upgrade or crash of Odnu itself, one API that the TUI,
the CLI, your agents and your tools all share, agent
status that comes from the agents themselves (OSC 7501), never from scraping
their screens, and **a review queue where every agent turn is a diff you can
keep or undo.**

```console
$ odnu run --bg --name agent -- sh examples/fake-agent.sh
t1	agent
$ odnu send agent "delete the cache" --wait
t1 turn: blocked Allow deleting build/?
$ odnu send agent y --wait
t1 turn: done Finished: delete the cache
$ odnu ls
ID    NAME             STATUS       WHAT
t1    agent            done!        Finished: delete the cache
t2    build            quiet~       cargo watch -x test
```

(`examples/fake-agent.sh` stands in for an agent here. Any program that speaks
OSC 7501 behaves the same way.)

`~` marks a status that was *inferred* from output timing because the program
reports nothing. Reported words (`idle`, `working`, `blocked`, `done`, `error`)
only ever come from the program. An agent that reports nothing, such as Gemini CLI,
still gets its turns recorded, inferred from typing and quiet and marked the same way.

## Why it is built this way

Odnu is a deliberately different take on the agent-multiplexer idea:

| Decision | What Odnu does | Why |
|---|---|---|
| **Runtime first** | A headless server owns the PTYs, the screens and the status. The TUI is one client of the public API, with no private socket and no server-side UI. | Every surface (TUI, CLI, agents, services, a future phone app) sees the same facts, and an API the TUI depends on can't be incomplete. |
| **Status is a protocol** | [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status) (rev 0.4), implemented to the letter. Claude Code (2.1.295+), Codex (0.172), Pi and Crush emit it. | No regexes against other vendors' UIs, so no breakage every time an agent changes its spinner. Status arrives in order with the output, so there are no stale or out-of-order hook reports, and it passes through SSH, containers and wrappers. |
| **…with an honest fallback** | Programs that report nothing get an *inferred* `active`/`quiet` from output timing, labelled as inferred, kept out of the status records. Agents among them (Gemini CLI) get turns inferred from typing and quiet, marked as inferred. | A non-reporting program still shows signs of life, and nothing pretends to know more than it does. |
| **Tools can report too** | `status.report` lets a hook, a gate or CI attach a record to a terminal under a source name. | Agent hooks can't emit OSC 7501 through the agent itself, so a tool outside the terminal needs another way to say "this pane needs you, and why". |
| **Desktop notifications need you** | An OSC 777 `notify` from any program raises attention (`notice`) until you look, flashes in the TUI, and is kept on the turn it happened in. | Termaxa refuses a command under Claude Code by sending one through the agent's hook, and the agent keeps working, so no status ever shows the refusal. A notification that only pops up once is easy to miss. |
| **What needs you reaches you** | When a terminal starts needing you, Odnu sends a desktop notification (notify-send on Linux, osascript on macOS, Windows' own from WSL), once, and runs a command of yours if you set one, say to reach your phone. | An agent waiting on you shouldn't wait on a script beside it. A program's words reach the desktop as text, never as code. |
| **Terminals outlive the server** | Each program runs under a small holder process that keeps its terminal open. When the server stops, crashes or is upgraded, the programs keep running, and the next server takes them over: the same ids, screens, status and open turns. After a reboot they come back stopped, a key away from running again. | Upgrading Odnu, or a bug in it, must never cost you a running agent or the turn it is in. |
| **Services are supervised terminals** | `[[service]]` entries run as terminals with a restart policy (backoff 1s→60s), the login shell's environment, and a whole-session kill on stop. | No orphaned watchers, no missing `PATH`, and you can attach to a service and read its logs like any other terminal. |
| **One evolvable wire format** | JSON-RPC 2.0, one object per line. Unknown fields are ignored, and features are advertised in `hello`. | Clients and servers of different versions keep working together; no frozen binary codecs. |
| **Turns are reviewable** | Each agent turn is snapshotted at its start and end (git trees from a private index; your index, HEAD and refs are untouched), so it becomes a diff you can keep, undo or redo, in one queue across all agents. | Review is now the bottleneck. The multiplexers know when turns start and end but record nothing; the agents' own checkpoints are private, per-agent, and miss shell edits. |
| **Small core** | About 22,200 lines of Rust plus about 13,100 lines of tests. | Agent-specific knowledge belongs in the agents (OSC 7501) or in tools at the edge, not in the core. |

## Install

Odnu runs on Linux, WSL included, and on macOS.

```sh
cargo install odnu --locked       # from crates.io
brew install odnudev/tap/odnu     # Homebrew on Linux and macOS
```

Or download it from [Releases](https://github.com/odnudev/odnu/releases):
`odnu-linux-x86_64`, a static build that runs on any distribution, or for a Mac
`odnu-macos-arm64` (Apple silicon) or `odnu-macos-x86_64` (Intel). Each has its
checksum in `SHA256SUMS` and is attested by GitHub (`gh release verify-asset`). macOS
won't open a file a browser downloaded until it's let out of quarantine
(`xattr -d com.apple.quarantine odnu-macos-arm64`); Homebrew and cargo need no such
step. From a clone, `cargo install --path . --locked`. It's one binary, `odnu`.

## Quick start

```sh
odnu                          # the TUI; starts the server if needed
```

In the TUI, press **Ctrl-b** then:

| Key | Action |
|---|---|
| `c` | new shell |
| `n` / `p`, `1`–`9` | next / previous, pick |
| `a` | jump to the next terminal that needs you |
| `b` | the board: every terminal by what it needs (below) |
| `%` / `"` | split the pane left and right / top and bottom (below) |
| `o`, arrows | the next pane, the pane on that side |
| Alt or Ctrl with an arrow | move the pane's border 5 cells or 1 that way |
| `z` | the pane fills the screen, or the panes come back |
| `!` | close the pane (its terminal keeps running) |
| `v` | the review queue (below) |
| `[` or `PgUp` | read the scrollback (below) |
| `x` | end the program (again to remove it) |
| `r` | restart |
| `M` | merge its worktree into your branch, as `odnu merge` does (below) |
| `s` | toggle the sidebar |
| `m` | mouse on or off |
| `d` | detach (everything keeps running) |
| `Ctrl-b` | send a literal Ctrl-b |

The sidebar shows each terminal's status. ◆ blocked, ✗ error, ✓ done and the
◐ spinner (working) are reported states; `~` active and `·` quiet are inferred
from output timing. `!` means it needs you: blocked, an unseen error or done, a
failed exit, a notice, or the bell. `◉3` counts its turns waiting for you to keep
or undo. Looking at a terminal clears done, error and the bell; typing into it clears
a notice, once it has been up for a few seconds. The reviewer agent (below) says
`reviewer` there, in its pane's title and in `odnu ls`.
When there are more terminals than fit, the sidebar says how many more are above
and below: the wheel scrolls it, a click on "↓ 3 more" turns a page, and it scrolls
by itself to show the terminal you switch to.

**The board.** Ctrl-b `b` (or `odnu board`) shows every terminal on one screen,
in four columns by what it needs from you: **Needs you** (a question, an error, a
failed exit, a refusal from Termaxa), **Working**, **To review** (a finished turn
with files to keep or undo, or one you haven't looked at) and **Idle**. Each card
says it in a few words: the question it asks, the prompt it is working on, how many
files wait for review and the prompt that changed them, with how long it has been
like that.
Cards move between columns as their terminals change. The arrows or `h` `j` `k` `l`
move, Enter (or a click) opens the terminal, `v` opens its turn in the review queue,
`r` starts a stopped terminal again, `M` merges its worktree, and `q` goes back. The wheel scrolls the column
under it, taking the selection along only if it would go off the board. A window
narrower than about 90 columns shows the groups one under another.

**Splits.** As in tmux: Ctrl-b `%` splits the pane left and right, Ctrl-b `"` top
and bottom, as deep as there is room. The new half shows the next terminal not
already on screen (a new shell if every one is) and gets the keys. Each pane shows
its own terminal at its own size, with its name and status in its title, and the
focused one marked. Keys, the mouse and scrollback go to the focused pane: Ctrl-b
`o` or an arrow moves to another, and so does a click. Picking a terminal (from the
sidebar, the board, `n`/`p` or `1`–`9`) shows it in the focused pane, or goes to the
pane that already shows it. Ctrl-b `z` lets the focused pane fill the screen until
you press it again. Ctrl-b `!` closes a pane and leaves its terminal running in the
sidebar. A terminal that is removed takes its pane with it. A new split halves its
pane. Ctrl-b and Alt with an arrow moves the focused pane's border five cells that
way, Ctrl and an arrow one cell, and more of those right after go on without Ctrl-b,
as in tmux. A border can be dragged too: the column between panes side by side, or
the title of the lower of two. No pane gets smaller than 20 columns by 4 rows.
`odnu ui` remembers its panes: started again, it shows the same panes at the same
sizes, each with its terminal (found by name after a reboot), and the same one
focused. A pane whose terminal is gone closes.

**Scrollback.** The wheel, or Ctrl-b `[`, shows what scrolled off the top: a copy
of the terminal's last 5,000 lines, taken when you start, in their colours. `j`/`k`
or the arrows move a line, `PgUp`/`PgDn` (or space and `b`) a page, `g` and `G` go
to the top and bottom, and `q` goes back. So does the wheel scrolling down to the
bottom. `/` searches down and `?` up, from the edge of the screen, going round past
the end; `n` finds the next match the same way and `N` the other way. Every match
on screen is marked, and the footer says which of how many it is. A search in lower
case matches either case; one with a capital matches exactly. A program that draws
a full screen of its own (an editor, a pager) has no scrollback here; its own keys
scroll it.

**Restarts and upgrades.** `odnu server stop` stops only the server: every
terminal keeps running, and the next server takes them all over as they were, with
the same ids and names, screens, status and open turns. Any `odnu` command starts
it, the TUI waits for it, and agents run through `odnu wrap` come back to it. So
upgrading is installing the new version, then `odnu server stop`.
`odnu server stop --kill` ends every terminal too. After the machine restarts, the
terminals come back stopped, with their names, folders and commands: Ctrl-b `r` (or
`odnu restart ID`) starts one again, and ones set to `--restart always` start by
themselves. Each running terminal has a small `odnu-hold` process that keeps it
open. One server runs per session: one started while the last is still stopping
waits for it.

**Mouse.** On by default. The wheel scrolls back, and over the sidebar or the board
scrolls them; a click in the sidebar picks a terminal. In the review queue a click
picks a turn and the wheel scrolls its diff. A
program that asks for the mouse gets its clicks, drags and wheel at its own cells, and
every move if it asks for that; Shift and the wheel still scroll back. To select text,
drag with Shift held, or turn the mouse off with Ctrl-b `m` and drag as usual.

### Coming from corral

Odnu was called corral until 0.12. It keeps its sockets, state and config in
folders of its own, so it can't take over the terminals a corral server runs.
Before switching, end them once with `corral server stop --kill` (then
`cargo uninstall corral` removes the old binary). Your turns and your config carry
over:

- Odnu reads a repository's `refs/corral/ledger` until it first saves to
  `refs/odnu/ledger`, and it finds the repositories listed in
  `~/.local/state/corral/ledgers`. The old ref stays as corral left it until you
  delete it; a repository forgets its ledger once both refs are gone.
- `~/.config/corral/config.toml` is read while `~/.config/odnu/config.toml`
  doesn't exist. Move it there to make it Odnu's.

The names don't carry over. The command is `odnu`, and each `CORRAL_` variable is
now `ODNU_`, including `ODNU_SOCKET`, `ODNU_TERMINAL_ID` and the `ODNU` marker every
terminal gets. Scripts and hooks that use the old names need the new ones.

## Review: every agent turn is a diff you can keep or undo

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
| `a` | ask the review command for a second opinion (below) |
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
  be credited, and undo treats it as before. A worktree for each agent still gives
  the cleanest turns: `odnu run --worktree` makes one (below).
- **Edits between turns are flagged and left out.** Files changed before a turn
  started, by you or another tool, are not counted in it, and the turn notes
  that this happened.

Limits:

- Turns follow an agent's own reports (OSC 7501). An agent that reports nothing
  gets turns inferred from typing and quiet (below) if it is Gemini CLI or was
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

### A worktree for each agent

Agents in one checkout share its files: each one's turns can show the other's
changes, and undoing one can take back the other's work. `--worktree` starts an agent
in a checkout of its own, a git worktree beside the repository:

```console
~/code/app$ odnu run --worktree -- claude
claude t1 works in a worktree of its own: /home/me/code/app.worktrees/claude, on the new branch odnu/claude from 1a2b3c4.
~/code/app$ odnu run --worktree=docs -- codex
codex t2 works in a worktree of its own: /home/me/code/app.worktrees/docs, on the new branch odnu/docs from 1a2b3c4.
```

`odnu wrap --worktree -- claude` does the same for an agent in a tmux or herdr pane:
the wrapper starts it in its worktree, and says where. Where no worktree can be made,
or no server reached to make it, nothing runs, rather than run in the checkout.

- **Beside the repository, on a branch of its own:** `REPO.worktrees/NAME`, on the
  branch `odnu/NAME`, from the commit checked out. What isn't committed isn't in it,
  and `odnu run` says so. NAME is the terminal's name unless you give one.
- **Found again.** A worktree of that name made before is used as it is, with its
  branch and what is in it, so an agent can come back to its work. A folder of that
  name that isn't one of the repository's worktrees is refused.
- **The same place inside it.** The agent starts in the folder you were in, inside
  the worktree (or the nearest folder above it there, as git keeps no empty folder).
  Its turns are recorded and saved there like in any checkout. Its pane's title
  shows the branch, and `odnu get` its `worktree`.
- **Nothing from the repository runs** to make it: git hooks are off for that.
- **An agent started where another works is told.** Without `--worktree`, `odnu run`
  names the agents already working in that checkout (Claude Code, Codex, Gemini CLI
  and other agents it knows by name, and any program that reports its status; a
  shell or a dev server doesn't count).

`odnu merge` brings an agent's work back as one commit on your branch (in the TUI,
Ctrl-b `M` on its terminal, or `M` on its card on the board):

```console
~/code/app$ odnu merge claude
What t1 left uncommitted is committed on odnu/claude first.
odnu/claude merged into main as 4d5e6f7: 3 files.
Its worktree and branch stay while it works on; odnu rm t1 removes them, once merged.
```

- **One commit, on the branch you started it from.** What the agent did on its
  branch since the last merge is squashed into one new commit on the branch checked
  out where you ran `odnu run`. What it left uncommitted is committed on its branch
  first. The message is the first prompt since the last merge, then where it came
  from and, for more than one turn, each one's prompt; `-m` gives your own. Commits
  are signed when yours are (`commit.gpgsign`), and git hooks don't run.
- **Again later, only what is new.** The agent can work on, and the next merge brings
  what came after the last one. What you changed in the meantime in its earlier work
  doesn't conflict with it, unless its new work changes the same lines.
- **Nothing changes unless it merges cleanly.** A conflict names the files, to merge
  yourself. What you have uncommitted in your checkout stays, unless the commit
  changes the same files, and then nothing moves. With a git older than 2.38 the
  squash is done in your checkout itself, so there it needs nothing uncommitted.
- **Between turns.** It is refused while the agent's turn is open: merge once it
  ends. The reviewer's worktree holds copies of other agents' turns, so it has
  nothing to merge.
- **It goes with its terminal, once merged.** `odnu rm` removes the worktree and its
  branch when nothing in them would be lost: nothing uncommitted, and its work
  merged, by `odnu merge` or by hand. Otherwise both stay, and `odnu rm` says why and
  how to remove it: `git -C PATH worktree remove .`, which refuses while anything in
  it isn't committed. So does one that another terminal is in.

### Agents that report nothing

Claude Code, Codex, Pi and Crush say when they start and finish work. Gemini CLI
(0.71) doesn't, so Odnu infers its turns from what is typed and what it prints, and
marks them with `~` (`turn 3~` in `odnu turns`, and a note in the review queue):

- A turn opens when Enter is pressed on typed text: a prompt. So does Enter after Up
  or Down with nothing typed, which sends a prompt from the agent's history; that
  turn shows "(nothing typed: …)" for its prompt. An Enter alone answers a menu, and
  a line break inside a paste is text, so neither opens one.
- It ends once the agent has printed nothing of its own for 2 seconds. The echo of
  what you type and the redraw after a resize don't count as the agent's output.
- An agent waiting on a menu is quiet too (Gemini CLI asks before edits and most
  commands), so the turn ends there. When the agent goes back to work for at least a
  second without a new prompt, the turn picks up again, and its diff covers it all.
- Text sent while a turn is open went to the working agent, and belongs to that turn.

This is on by itself for Gemini CLI, found by its command name (`gemini`, also
behind `env`, `npx` or `node`). Any other program that reports nothing gets it with
`odnu run --infer-turns` or `odnu wrap --infer-turns`. A program that reports
its status, even once, has turns that follow its reports instead.

Because the edges are guessed, a few things come out differently than with an agent
that reports:

- A slash command such as `/help` gets a turn of its own. It changes nothing, so it
  never reaches the review queue.
- A menu answered with typed text and Enter (`y`, Enter), or with Up or Down and
  then Enter, starts a new turn for the rest of the work, if the first one had already
  ended at the menu. A menu answered with a key (`1`) or a bare Enter doesn't.
- Work after an answered menu that lasts under a second can fall between two turns.
  The next turn then notes that files changed before it started.
- No attention is raised and no status is shown beyond `active` and `quiet`, because
  nothing was reported.

### What each turn ran

A diff shows what changed, not the commands that ran, what was only read, or what
failed. For Claude Code, Codex and Gemini CLI, each turn also lists its agent's tool
calls, read from the agent's own log: every command, edit, read, fetch and subagent,
and what failed with what came back.

```console
$ odnu turns
t1   claude         turn 1   unreviewed  1 files  +3    -0    Added the parser tests
     ran 3 commands · 1 edit · 2 reads · 1 other · 1 failed
     ✗ $ cargo test parser → Exit code 101 · error[E0425]: cannot find function `parse_line`
$ odnu ran claude 1
t1 turn 1: ran 3 commands · 1 edit · 2 reads · 1 other · 1 failed
   +0:04  read src/parser.rs
   +0:06  agent Find the existing tests
   +0:07  grep fn parse in tests  (agent: Find the existing tests)
   +0:12  write tests/parser.rs
   +0:15  ✗ $ cargo test parser
          → Exit code 101 · error[E0425]: cannot find function `parse_line`
   +0:41  $ cargo test parser
   +0:58  $ git status
  from /home/you/.claude/projects/-home-you-code-app/5f0c….jsonl
```

The review queue shows the list above the diff, with reads and searches only
counted, and `turns.list` returns it as `ran` ([docs/PROTOCOL.md](docs/PROTOCOL.md)).

- **How the log is found.** While Claude Code runs, it keeps
  `<config>/sessions/<pid>.json`, which names its session. `<config>` is
  `$CLAUDE_CONFIG_DIR` from the program's own environment, or `~/.claude`. Odnu
  takes the session of the terminal's program, or of one it started (from a shell,
  say), and reads `<config>/projects/<folder>/<session>.jsonl` and the logs of its
  subagents.
- **Codex and Gemini CLI name their logs nowhere,** so a turn's log is the one written
  while the turn ran that took the turn's prompt. Codex writes
  `$CODEX_HOME/sessions/<day>/rollout-*.jsonl` (`~/.codex` by default), for the
  folder it works in; Gemini CLI writes `<home>/.gemini/tmp/<project>/chats/*.jsonl`,
  `<home>` being `$GEMINI_CLI_HOME` or `~`. Odnu goes by the Codex or Gemini CLI it
  finds running in the terminal's process session, and its environment and folder.
  Two sessions of one agent in one folder are told apart by their prompts. When no
  prompt matches (an answer typed at an approval menu opened Gemini CLI's turn, say),
  the turn reads the log the terminal's turns came from so far.
- **What a turn gets.** The calls made while it was open, plus any made after the
  turn before ended (by a subagent left running, say), marked as made before the
  turn. Up to 400 calls, each argument up to 1,000 characters on one line, and each
  error up to 300.
- **When it is read.** When the turn ends, and again 2 s later, since Claude Code
  writes its log about a tenth of a second after the fact.
- **It is saved with the turn**, in the ledger. Commands are kept as they were run,
  so a secret on a command line is kept too, as in shell history.
- **It is not an interface.** Each log is its agent's own and undocumented (checked
  with Claude Code 2.1.332, Codex 0.175.0 and Gemini CLI 0.73.0). If one changes,
  that agent's turns lose this list and nothing else. Other agents don't get one yet.

Measured on herdr's repository (3,113 tracked files): a snapshot takes about
22 ms with nothing changed, and 32–42 ms with five files changed. A cold first
run took 175 ms. Snapshots run on a background thread, never under the server
lock.

### A second opinion

A review command is any program that reads a turn on stdin and answers on stdout.
Odnu asks it when you ask, and its answer comes back as a note on the turn. Set one
in `~/.config/odnu/config.toml`, then run `odnu server stop` once so the next server
reads it:

```toml
[review]
command = ["claude", "-p", "--setting-sources", "user", "--strict-mcp-config",
           "--tools", "Read,Grep,Glob", "Review the coding agent's turn on stdin."]
# name = "claude"      # who its notes are by; the program's name by default
# every_turn = false   # true: each turn that changed files gets a review, unasked
# timeout = 300        # seconds; then it is stopped, and its note says so
```

Ask with `odnu ask alpha 1` (without the number, its latest finished turn), or `a`
in the review queue. While a reviewer agent is marked (below), asking goes to it
instead. `--wait` waits for the answer and prints it:

```console
$ odnu ask alpha 1 --wait
t1 turn 1: asked claude
⚑ worth a look · claude
  src/retry.rs:42 retries forever when the server is down
```

While it works, the turn shows ⧗ in the queue and in `odnu turns`, and the answer
appears above the diff when it comes. Reviews run one at a time, in the turn's
repository. A review that fails, says nothing or runs past `timeout` still leaves a
note that says so. With `every_turn`, a turn undone before its review starts is
passed over.

- **What it reads.** Instructions first: answer `VERDICT: ok`, `VERDICT: look` or
  `VERDICT: problem` on the first line, then a few short lines of what it found, and
  change nothing. Then the turn: the repository, the agent and the turn's number,
  what it was asked, what it ran (above), what Termaxa did with that (below), how it
  ended, what Termaxa or another program flagged meanwhile (its refusals), the files
  it changed and who wrote each,
  any other agent at work in the checkout then, and its diff, cut after 150 KB. It is
  read once the agent's log has caught up, so every call is there. `odnu show ID
  TURN` prints the same.
- **What it answers.** The first line that starts with `VERDICT:` gives the verdict
  (Markdown around it is fine, case doesn't matter); the rest are the note's words.
  An answer with no such line is a note with no verdict.
- **It runs your command, in a repository an agent just changed.** Pick one that
  can only read. Run in a repository, `claude -p` uses that repository's own
  `.claude/settings.json` hooks and connects its `.mcp.json` servers, and an agent
  can write both. The flags above keep them out (`--setting-sources user`,
  `--strict-mcp-config`) and leave Claude only tools that read. The answer is a
  second opinion, not a guarantee: the agent wrote what the reviewer reads.
- **Each review costs what the command costs.** With `every_turn`, that is one per
  turn that changed files.

### A reviewer agent

One agent can review the work of all the others: one model can check another's, and
it keeps what it learns about the code from one review to the next. Start it in an
Odnu terminal, in a worktree of its own beside the repository the other agents work
in, and mark it:

```sh
odnu run --bg --name reviewer --cwd ~/code/app --worktree -- claude \
  --setting-sources user --strict-mcp-config --permission-mode dontAsk \
  --disallowedTools Edit Write NotebookEdit \
  --allowedTools "Bash(odnu show *)" "Bash(odnu note *)" "Bash(cargo test *)"
odnu attach reviewer      # once: past Claude Code's first questions, then Ctrl-b d
odnu reviewer reviewer
```

From then on, each turn of another agent that changes files waits for it. When it is
free, Odnu types in the next task: one line that names the turn, says to read it with
`odnu show ID TURN` (what the agent was asked, what it ran and what it changed) and to
answer with `odnu note ID TURN --verdict ...`. Turns of one agent that wait together
go as one task, up to five. `odnu ask` and `a` go to the reviewer too, ahead of the
rest, and the review command's `every_turn` waits while one is marked.

```console
$ odnu reviewer
reviewer: reviewer t3
reviewing: t1 turns 4, 5
waiting: t2 turn 1
```

- **Free means:** running, no turn open, settled (idle, done or error), and nothing
  typed into it for 2 s, so a task never lands in the middle of yours.
- **Its tasks come from Odnu.** It says `reviewer` in the sidebar, on the board, in
  its pane's title and in `odnu ls`. An Enter typed into it waits for a second one,
  so a task meant for another agent isn't sent to it by mistake (answering its own
  menu isn't held). The task tells it its own name and id, so it knows its own work
  when it shows up in another agent's turn.
- **Its answer is a note.** A note from its terminal on a turn it was given takes that
  turn off its hands. A turn it ends without one gets a note from Odnu saying there
  was no review, and so does a task it hasn't started on after a minute.
- **In a worktree of its own, it checks.** Started with `--worktree`, it works in a
  copy: before each task Odnu puts there the files as the task's last turn left them,
  so it can rerun the tests and the build instead of trusting what the agent says it
  ran, and the task tells it so. Allow the commands those take (`Bash(cargo test *)`
  above). The copy is made afresh for every task: what isn't in the turn goes, but
  ignored files (`target/`, `node_modules/`) stay, so builds stay warm, and
  `git diff HEAD~1` there shows the change. Odnu doesn't make the copy where another
  agent works, or over changes that aren't committed and aren't its own earlier copy;
  the task then says the folder wasn't refreshed, and why.
- **It changes nothing.** Its own turns are never reviewed, and one that changes files
  gets a note from Odnu, ⚑ worth a look. In its own copy, what its checks write is
  kept instead, with a note saying so: it is no one else's work.
- **An undone turn leaves the queue.** Asking still reviews one.
- **A later turn can answer a ⚑.** When an agent's last verdict was ⚑ or ✗, its next
  turn sends that turn back to the reviewer for a second look, naming the later
  turn to read first, even when the later turn changed nothing (it reran the checks,
  say, or committed). The review command doesn't do this: ask it again with `a`.
- **A plain note doesn't hide a verdict.** The mark a turn shows is its latest
  verdict; a note without one (from Odnu, say) only adds words.
- **Start it narrow.** It needs to read files, run `odnu` and, in its copy, the
  checks, nothing more. Taking away Claude Code's tools that edit isn't enough: it can
  still write through a shell command (one ran `cargo update`). In `dontAsk` mode
  Claude Code refuses, without asking, every call that would otherwise ask, so the
  flags above leave it reading files, the shell's read-only commands, `odnu show`,
  `odnu note` and `cargo test`. Its folder holds what the agents wrote, `.claude/`
  and `.mcp.json` included: `--setting-sources user` and `--strict-mcp-config` keep
  Claude Code from taking hooks and servers from there. What it reads can carry text
  aimed at it, so the worst a fooled reviewer can do is write a wrong note, or run the
  tests (which run the agents' code, as you would to check it).
- **A ✓ doesn't keep a turn.** Keeping or undoing stays yours, in the review queue.
- **It stays the reviewer** through `odnu server stop`, as long as it runs, and its
  work stays with it: the task in its hands, which its answer still takes off them,
  and the turns waiting for it come back with the next server, even after a crash.
  `odnu reviewer --off` ends that, and so does removing its terminal.

## Alongside herdr, tmux, or any terminal

Keep the multiplexer you use. `odnu wrap` records an agent that runs in a tmux
pane, a herdr pane or a plain window, with the same status, attention and review
queue as Odnu's own terminals:

```sh
# in a tmux pane, a herdr pane, or any terminal
odnu wrap -- claude
```

- **Nothing changes on screen.** The agent gets a PTY of its own, and every byte
  reaches your terminal unchanged.
- **Odnu keeps a copy.** It holds the agent's screen and records its turns.
  `odnu ls` lists the agent, `odnu turns` and the review queue show its turns,
  and input from `odnu send` or the TUI reaches it.
- **Your terminal owns it.** The terminal it runs in decides its size, and Odnu
  can't restart it.
- **Your terminal answers the agent's questions,** as it would without Odnu, all
  but one. Agents ask whether status is supported with the OSC 7501 probe followed
  by `CSI c`, and take whichever answer arrives first. tmux doesn't know OSC 7501, so
  `odnu wrap` passes the probe on as a `CSI c` of its own and turns tmux's answer
  to it into the probe's answer, in the right place. Without that, Claude Code in
  tmux reported no status at all.
- **It goes by the agent's name.** herdr picks the agent in a pane by the name of
  the pane's program, so on Linux the wrapper takes the agent's name (`claude`).
  herdr then tracks it as it would without Odnu. The full command line still
  says `odnu wrap`.
- **An agent's own status reaches herdr too.** herdr's previews since Dec 5, 2026
  read OSC 7501, and an agent that reports its status is shown as it reports, not
  by its screen. The reports pass through `odnu wrap` like every other byte.
- **It never gets in the agent's way:**
  - With no server to reach, the agent runs anyway, with a one-line note.
  - Inside one of Odnu's own terminals, it runs directly, since that terminal
    already records it.
  - If the server goes away mid-run, the agent carries on.
  - When the pane closes, the agent gets the hangup a terminal would give it. If the
    wrapper itself is killed, Odnu records a hangup and closes the open turn.

Tested in tmux with Claude Code 2.1.332, with prompts typed into the pane: every
prompt became one turn with the right files, and `odnu send`, resizing and closing
the pane all came through (42 of 42 checks, [report](docs/trials/wrap-tmux-claude-code-2.1.332.md)).
And in herdr 0.9.5: herdr saw each wrapped pane as Claude Code and showed it idle after
every turn, while Odnu recorded the same turns (50 of 50 checks,
[report](docs/trials/wrap-herdr-claude-code-2.1.332.md)). With herdr's interface
attached and the prompts typed through it, its sidebar showed each agent at rest after
every turn, and resizing its window reached both agents and Odnu (57 of 57,
[report](docs/trials/wrap-herdr-interface-claude-code-2.1.332.md)).

## Termaxa, if you want it

[Termaxa](https://github.com/termaxa/termaxa) watches what an agent runs: it records
each shell command and file write, copies files aside before a command destroys
them, and refuses only its floor. Odnu doesn't bundle it. The first time Odnu starts
Claude Code where you can answer, it asks, once:

```console
$ odnu run -- claude
Termaxa can watch the Claude Code sessions Odnu starts.
Watching, it records each shell command and file write, and copies files aside
before a command destroys them. It refuses only its floor: hard stops such as
`rm -rf /`, a delete too big to copy aside, and changes to its own files or to
an agent's hooks. It never asks, approves nothing, and writes nothing into your
repositories.
Yes runs `brew install termaxa/tap/termaxa` first.
Not now: Odnu doesn't ask again, and `odnu termaxa on` watches later.
Watch with Termaxa? [y/n]
```

- **Yes and Not now weigh the same.** Neither is picked for you. No answer (the input
  ends) keeps nothing, and the question comes again next time.
- **Asked only where you can answer:** by `odnu run` (not `--bg`) or `odnu wrap` at a
  terminal, and never inside the terminal of an agent Odnu runs, which could answer
  for you.
- **Yes installs Termaxa** with Homebrew, or with cargo (`cargo install termaxa
  --locked`) where there is no Homebrew; never a script piped into a shell. With
  Termaxa 0.23.0 or later there already, Yes just watches.
- **Watching adds Termaxa's hooks to that session alone.** Odnu starts Claude Code
  with `--settings` and a file of its own holding the hooks Termaxa's Claude Code
  plugin registers (`termaxa hook --plugin`): a project with no Termaxa policy is
  watched, and one with a policy is judged by it. Nothing is written into the
  repository or your Claude Code settings.
- **Never twice, and never a hook that can't run.** Where Termaxa's plugin is on, its
  own hooks watch and Odnu adds none. Without `termaxa` 0.23.0 or later on the
  session's PATH, or when the command has `--settings` of its own, Odnu adds none and
  says why: Termaxa's hooks refuse every shell command and file write when they can't
  run. A terminal set to restart loses them once watching is off or `termaxa` is gone.
- **What it reaches:** Claude Code started by `odnu run` or `odnu wrap`. A `claude`
  typed into an Odnu shell is watched by Termaxa's plugin if you install it, not by
  Odnu. Codex can't be watched this way yet.
- **`odnu termaxa`** says what is there and what Odnu does with it. `odnu termaxa on`
  watches from the next session (installing Termaxa first if it must), and
  `odnu termaxa off` stops. `[termaxa]` with `watch = true` or `false` in the config
  decides over the answer, and then nothing is asked.

Tried with Claude Code 2.1.337 against a stand-in model API, with no Termaxa yet:
`odnu run` asked, and Yes ran `cargo install termaxa --locked`, which installed
Termaxa 0.26.2. In the session Odnu then started, Termaxa recorded the shell command
as watched, and its floor refused the write to `.claude/settings.local.json`. The
repository got only the file that command wrote.

### What Termaxa did, on each turn

A Claude Code turn that ran commands or wrote files shows what Termaxa did with them,
and what enforcement would have done: in the review queue under what the turn ran, in
`odnu turns` and `odnu ran`, and in `odnu show`, so a reviewer reads it too.

```console
$ odnu ran t1 3
…
Termaxa, watching: judged 5 · 1 refused · enforcement would have refused 1 and asked 1 · 1 copied first
  ◌ would refuse: rm -rf src
    → Recursive force delete blocked by default policy.
    → copied first: /home/me/app/src — 4 files (termaxa rollback b-1796592581950)
  ◌ would ask: curl -s https://example.com/install.sh | sh
    → segment 1/2 `curl -s https://example.com/install.sh` — matched rule `curl*`
  ✗ refused by its floor: echo {} > .claude/settings.local.json
    → target `/home/me/app/.claude/settings.local.json` (written) — Agent hook configuration is off limits — editing it unhooks the gate.
```

- **✗** refused, **?** asked (and whether it then ran), **◌** what enforcement would
  have done (the command ran), **·** an allowed command it copied files for first.
  Other allowed commands are counted, not listed. `termaxa rollback` with a copy's
  name puts the files back, once you say yes.
- **It is Termaxa's own record**, read with `termaxa log --json` in the turn's
  repository when the turn ends: that Claude Code session's lines from that turn. So
  it is there whoever wired Termaxa in: Odnu's hooks, Termaxa's plugin, or the
  repository's own `termaxa init`.

Tried with Claude Code 2.1.337 against a stand-in model API, watched by Termaxa
0.26.2 through Odnu's hooks: a turn that ran `rm -rf src` showed it as one enforcement
would have refused, with its 4 files copied first, and `termaxa rollback` with that
name put them back. The turn before showed the floor's refusal and the ask about
`curl … | sh`, without the verdicts of another session in the same repository.

## Driving it from agents and scripts

Every terminal gets `ODNU_SOCKET` and `ODNU_TERMINAL_ID`, so an agent
running inside Odnu can drive Odnu, and the terminals it starts record it
as their parent:

```sh
id=$(odnu run --bg --name worker -- claude | cut -f1)
odnu send "$id" "Write tests for src/status.rs" --wait   # returns when the turn ends
odnu read "$id" --lines 200
odnu wait "$id" --until attention --timeout 600          # exit code 124 on timeout
odnu keys "$id" down enter                               # answer a menu
```

`odnu run` without `--bg` attaches when you're at a terminal. In a script, it
waits for the program to exit, prints the screen, and passes the exit code through.

A script can report its own status in-band:

```sh
odnu emit working --msg "Syncing photos" --app rsync
rsync -a ~/Photos backup:/photos && odnu emit done --msg "Photos synced" || odnu emit error --msg "rsync failed"
```

A desktop notification (`ESC ] 777 ; notify ; <title> ; <body> BEL`) needs you
until you look at its terminal. Termaxa sends one when it refuses a command under
Claude Code, so a refusal shows up with no setup:

```text
$ odnu ls
ID    NAME             STATUS       WHAT
t2    claude           working!     Termaxa: refused: Force pushes are blocked by policy. Open…
```

The TUI flashes it in the footer (`⚠ claude t2 · Termaxa: refused: …`) and marks the
terminal until you look. Having the terminal on screen doesn't count, since you may
be away. Switching to it (Ctrl-b a), typing into it, or `odnu ack` does, and
switching shows the refusal again first. `odnu turns` and the review queue mark
the turn it happened in, and your desktop shows it too ([Notifications](#notifications)).

A tool outside the terminal can report through the API:

```sh
# e.g. from a CI job or a deploy script:
odnu status "$ODNU_TERMINAL_ID" --source deploy blocked --kind question \
  --msg "Staging is red: deploy anyway?"
odnu status "$ODNU_TERMINAL_ID" --source deploy --clear
```

External records follow the spec's lifetime rules. `working`, `blocked` and
`idle` records are dropped when the program exits; `done` and `error` records stay.

## Notifications

When a terminal starts needing you, Odnu sends a desktop notification: through
`notify-send` on Linux, `osascript` on macOS, and Windows' own notifications from WSL.
A question, a permission prompt, an error, a program that failed, a notification of
its own (OSC 777) and an agent that's done each send one, once. The same thing again
within 10 seconds sends no second one, since whoever answered is there. Nor does a
program that ends or finishes within 3 seconds of you typing into it, the window an
`odnu wrap` ran in being closed, or the reviewer agent finishing a review (its answers
come as notes). On Linux it takes a display: a server started over SSH sends none.

```toml
# ~/.config/odnu/config.toml
[notify]
# desktop = false     # no desktop notifications
# reasons = ["blocked", "notice"]
#                     # only these (default: blocked, error, exited, notice and
#                     # done; bell is the one left out)
# command = ["sh", "-c", "curl -s -H \"Title: $ODNU_TITLE\" -d \"$ODNU_BODY\" ntfy.sh/a-name-no-one-would-guess"]
#                     # run for each one too, with ODNU_TITLE, ODNU_BODY,
#                     # ODNU_REASON, ODNU_KIND, ODNU_ID, ODNU_NAME and, for a
#                     # terminal on another machine, ODNU_MACHINE set
# machines = false    # not for the other machines' terminals
```

That command sends each one to your phone through [ntfy](https://ntfy.sh). Anyone who
knows a topic's name there can read it, so pick one no one would guess, or run your
own. The words reach a command, and the desktop, as arguments or in the environment,
never inside a script: nothing a program says can make them run anything.

The server reads this when it starts: after a change, `odnu server stop`, and the next
`odnu` starts one that has it, your terminals still running. `odnu server status` says
where notifications go (`"notify": ["notify-send"]`). To see one:

```sh
odnu run --bg --name try -- sh -c "printf '\033]777;notify;Odnu;Is this on?\007'; sleep 60"
```

macOS shows them as Script Editor's, and Windows as Windows PowerShell's: if none
appear, check that their notifications are allowed.

The terminals of the [other machines](#other-machines) in the config are notified here
too ("claude on box has a question"): the server follows each one while it runs,
reaching it as the TUI does and trying again when it goes away, and `odnu server status`
says how each is (`"notify_machines": {"box": "up"}`). What needs you there when it
answers, it doesn't tell you of again. A machine whose own server notifies too, on a
desktop of its own or through a `command`, still does: give a phone command to one of
them only.

## Services

`~/.config/odnu/config.toml`:

```toml
# shell = ["zsh"]            # default program for new terminals
# restore_env = "saved"      # after a reboot, terminals start again with their own
#                            # environment, kept in a private file, API keys and
#                            # tokens included (default "login": the login
#                            # environment, and nothing written to disk)

[[service]]
name = "attention"
argv = ["sh", "/path/to/odnu/examples/attention-service.sh"]
# cwd = "~/code/app"
# restart = "always"         # always (default) | on-failure | never
# env = { SLACK_WEBHOOK = "..." }
```

Services start with the server, get the environment your login shell would
give, restart with backoff, keep running when the server restarts, and are ended
(with their whole session) by `odnu server stop --kill`.
`examples/attention-service.sh` is a complete one: it follows `odnu events --all` and
prints every terminal that starts needing you, on any machine in the config, a start
for anything [Notifications](#notifications) don't do.

## Other machines

The protocol runs over any byte stream, so a command that reaches another machine's
server will do:

```sh
odnu --via "ssh box odnu connect" ls
odnu --via "ssh box odnu connect"        # the TUI, for box's terminals
```

The machines you use go in `~/.config/odnu/config.toml`, each with a name. The CLI
reads them there each time, so no server needs a restart for them:

```toml
[[machine]]
name = "box"
via = "ssh -o BatchMode=yes box odnu connect"
```

```console
$ odnu ls --all
ID     NAME             STATUS       WHAT
t1     claude           working      Fixing the parser
box:t1 codex            idle         codex
box:t2 build            exited       cargo build --release
lab    can't reach it: ssh: Could not resolve hostname lab: Name or service not known
$ odnu send box:t1 "and the tests"
```

- **`odnu ls --all`** lists this machine's terminals, then every machine's, asked at
  once, as `NAME:ID`. One that doesn't answer within 10 seconds, or whose command
  fails, gets a line saying why. `--json` adds each one's `machine`.
- **`odnu events --all`** gives every machine's events in one stream: this machine's
  as `odnu events` does, then each machine's as it answers, a snapshot with its
  `machine`, ids `NAME:ID`, and each event after saying its `machine` too. One that
  can't be reached, or goes away, gets a line, `{"type": "down", "machine": "box",
  "why": "..."}`, and is tried again as the TUI does: its next snapshot says it is
  back. A service that follows it sees every machine's terminals.
- **`odnu turns --all`** lists every turn here, reviewed or not, then every machine's,
  their terminals `NAME:ID`, and a line for one that didn't answer. `--json` adds each
  one's `machine`. Without `--all` it lists this machine's turns waiting for review;
  the TUI's review queue has every machine's.
- **`NAME:ID` names a terminal there** for any command that takes one: `odnu diff
  box:t1`, `odnu attach box:t2`. An id whose part before the `:` isn't a machine's
  name is this machine's.
- **`--machine box`** is `--via` with box's command: `odnu --machine box run -- claude`
  starts one there, `odnu --machine box` opens the TUI on box's terminals.
- **`odnu machines`** checks them: each one's Odnu version and how many terminals it
  has, or why it didn't answer.
- **A machine that is this one**, as a config shared between machines lists it, is
  known by its server and left out: `odnu ls --all` and `odnu machines` say "this
  machine", and its terminals show once, in the TUI and everywhere else.
- **The TUI shows them all.** `odnu ui` lists every machine's terminals after this
  machine's, each marked with its machine. Picking one shows it, what you type goes to
  it, and Ctrl-b c starts a shell on the machine of the terminal you're on. The board
  and the review queue have every machine's too. A machine that goes away takes its
  terminals out of the list, says so, and is tried again: after 15 seconds, then less
  and less often, at most every 5 minutes.

The command must not ask for anything, so with ssh use a key (`BatchMode` makes ssh
fail instead of asking for a password). The other machine needs Odnu, and if ssh
doesn't find it there, give its path: `ssh box ~/.cargo/bin/odnu connect`.

## The protocol

See [docs/PROTOCOL.md](docs/PROTOCOL.md). In short: connect to the socket, send
`{"jsonrpc":"2.0","id":1,"method":"hello"}`, then use `terminal.*`,
`status.*` and `events.subscribe`. `odnu methods` lists everything.

## What is tested

`cargo test` runs 188 unit tests and 93 end-to-end tests against a real server process.
Three of them act as another user, which needs root; without it they pass at once.
CI runs them on every change, both on the glibc build and on the static musl build that
releases ship, and the release workflow runs them again on the very binary it
publishes. What they check:

- **OSC 7501 conformance:** the parsing rules, limits, id grammar, lifetime rules and
  the feature probe from the rev 0.4 spec. The probe reply is checked to arrive before
  the DA1 sentinel, as the spec's detection scheme requires.
- **Status, turns and waits:** reports drive status, `send --wait` returns at the end
  of the turn, a permission prompt raises attention, and answering it finishes the turn.
  An answered prompt keeps one turn even when the agent clears its status first, and a
  turn held that way closes if the agent then goes silent. A turn the agent starts
  without a prompt is recorded and labelled as such.
- **Inferred activity:** for silent programs, status only ever comes from output
  timing, and it never creates status records.
- **Inferred turns:** a stand-in agent that reports nothing
  (`examples/fake-quiet-agent.py`) gets a turn per prompt, with its files, from an
  Enter on typed text until its output stops. Typing without Enter, an Enter alone,
  and line breaks inside a paste open no turn; Up and then Enter, a prompt from
  history, does. A turn that ended at a menu picks up again once the menu is answered
  and the agent works on, and undo works on it. Echoes and redraws don't count as the
  agent's output, and a turn already kept isn't picked up again. A program named
  `gemini` gets inferred turns by itself, also behind a launcher; the same program
  under another name doesn't, and a program that reports status never does.
- **External reports:** they raise attention, refuse control characters, and drop on exit.
- **`odnu wrap`:**
  - The API feeds a terminal whose program runs elsewhere. Status comes from its
    output, and what's typed becomes the turn's prompt.
  - Input sent through Odnu comes back to the wrapper. The outer terminal decides
    the size, and restart is refused.
  - Only the opening connection may feed it, and a wrapper that vanishes means a
    hangup that closes the open turn.
  - The real wrapper, inside a terminal, records typed input and input sent through
    Odnu as two turns with their files.
  - It passes on the program's exit code, and it runs the program directly when it
    can't record.
  - Inside tmux, a program that asks what Claude Code asks first (background colour,
    kitty keyboard, the status probe, each followed by `CSI c`) gets each answer
    exactly once, with the probe's answer in its place. Sequences split between
    reads are put back together, and a key is never held back.
  - Answers from the terminal (colour, version, the probe's) never end up in a
    turn's prompt.
  - The wrapper goes by the agent's name, so herdr can see the agent. Its command
    line stays Odnu's.
- **Desktop notifications (OSC 777):** Termaxa's exact bytes, both terminators, split
  reads, `;` inside the body, the field limit, and text that tries to reorder or
  control the screen. A notice is attention until acked, a permission prompt
  outranks it and it comes back after, it outranks `done`, it is kept on its turn,
  and `wait --until attention` returns on it. In the TUI it flashes without being
  acked, on the terminal you're on as well as on others, and it is acked once you
  switch to it (also when the TUI starts after it arrived), type into it, or pick
  it again. A key typed as it arrives leaves it; one typed three seconds later acks
  it.
- **Notifications:** a terminal that starts needing you sends one notification,
  through a command in the config with it in the environment: a question, a
  permission prompt, a finish, a program that fails, and a notice from any program.
  The same report again sends nothing, nor does the same reason right after it was
  answered or with another in between, nor a finish right after typing. A wrapped
  program that fails sends one, and a wrapper whose window is closed doesn't. The
  next server takes over a terminal that needed you without notifying it again, and
  notifies what's new. With a display, the desktop's own tool gets the title and
  text, for the reasons the config names only. Stand-ins for notify-send, osascript
  and Windows' PowerShell come first on every test server's PATH, so no test shows
  one on the desktop of whoever runs it. Unit tests check that a program's words
  reach each tool as arguments or in its environment, never inside a script, that
  each way sends them one at a time in the order things happened, however long one
  takes, and that Windows is reached through a WSL session still open.
- **Restarts:** policies back off, and an explicit kill stops them.
- **Terminals that outlive the server:** through `odnu server stop` and a new
  server, terminals keep their ids, names, programs (the same processes) and screens,
  colours included, and still take input. A program printing all along loses not one
  line, and one that prints far more than a terminal holds unread never blocks while
  no server reads it. A program that ends while no server is there is reported with
  its exit code by the next. A crashed server (`kill -9`) loses no terminal either,
  and the next shows each screen with its scrollback as the crashed one last wrote it
  down. An agent's open turn stays open across the restart and ends with every file and
  every call it made, before the restart and after. An agent run through
  `odnu wrap` comes back to the next server with its turn, after a stop and after a
  crash, and lets go after `--kill`. The TUI waits for the next server and comes back
  to the terminal it showed. After a reboot (holders killed), terminals come back
  stopped, without raising attention, and start again on `odnu restart`; one set
  to restart always starts by itself. They get the login environment, or their own
  with `restore_env = "saved"`. A server started while the last one still holds the
  session waits for it, and one started while a server listens leaves at once. Unit
  tests cover a screen carried to the next server (scrollback, colours, cursor, modes,
  the alternate screen) and passing a terminal between processes.
- **Checked with real Claude Code 2.1.332** against a stand-in model: a server restart
  in the middle of a turn left it running and `working`, and the turn ended on the
  new server as one turn, with the file written before the restart and the one after,
  and both calls.
- **Stop with `--kill`:** ends every process in each terminal's session, including
  `nohup` jobs (Linux and macOS), and nothing comes back.
- **Services:** start from config, labelled and supervised.
- **Attach and events:** a snapshot, then ordered output; events are sequenced.
- **A reader that stops reading:** `ls`, `get`, `read`, `methods`, `server status`
  and `run` end quietly, with status 0, when what they print goes to a pipe nobody
  reads any more, as after `| head`.
- **Protocol tolerance:** unknown fields are ignored; bad JSON and unknown methods
  get JSON-RPC errors.
- **The TUI:** it runs inside an Odnu terminal, draws the sidebar, starts a shell on
  Ctrl-b c, and exits cleanly on Ctrl-b d.
- **The board:** `odnu board` shows an agent asking a question under Needs you
  with its question, one with a finished turn under To review with "2 files" and its
  prompt, and a shell under Idle. Enter opens the selected terminal, Ctrl-b `b`
  brings the board back, `l` moves across, `v` opens that turn in the review queue,
  and a click opens a card's terminal. Unit tests cover where each kind of terminal
  goes (a refusal, an inferred turn, a busy shell), what each card says, wrapping,
  moving across and along (also when stacked), the selection staying with its
  terminal as it changes column, drawing both layouts, and the wheel scrolling a
  column (or the stacked list) with the selection pushed along only when it would go
  off, while keys move the view no further than it takes. The server's unit test
  covers which turn a board is told about.
- **The sidebar:** with 14 terminals in a TUI 24 rows tall, the sidebar shows ten and
  "↓ 4 more"; the wheel scrolls one at a time without changing the terminal shown, a
  click on "↓ 3 more" turns a page up to the last, a click picks one, and Ctrl-b `p`
  scrolls back to show the terminal it switches to. Unit tests cover the window and
  drawing "↑ 7 more" and "↓ 8 more".
- **Splits:** in a TUI 100 columns wide, Ctrl-b `%` puts the next terminal beside
  the first, both resized to 34 columns with a border between, and typing reaches
  only the new pane. Ctrl-b `o` goes back, and Ctrl-b `"` splits that pane into 10
  and 11 rows. Ctrl-b and an arrow, and a click, move the keys to the pane on that
  side or clicked. Ctrl-b `z` gives the focused terminal the whole 69 columns and
  gives it back. Ctrl-b `!` closes a pane, leaving its terminal running and the other
  half filling the space. A terminal removed while it is shown takes its pane with
  it. Unit tests cover halving, the smallest pane, closing, which pane an arrow
  reaches, and zooming.
- **Resizing and remembered panes:** side by side, Ctrl-b Alt-Right twice (the second
  without Ctrl-b) makes the panes 44 and 24 columns, Ctrl-b Ctrl-Left 43 and 25, and
  dragging the border from column 75 to 71 makes them 39 and 29. Detached and
  started again, the TUI shows both panes at 39 and 29. Unit tests cover moving a
  border from either side, the innermost split along that way, the smallest panes
  (also of a split inside a split), finding and dragging a border or a lower pane's
  title, and saving and loading panes, including a layout saved before borders moved
  and one that makes no sense.
- **Scrollback and the mouse:** after 300 lines, Ctrl-b `[` and `g` show line 1;
  `/line 42` finds it below and shows it in the middle, `?line 7` finds the nearest of
  eleven above, and `N` the next one down, the footer counting each. `q` goes back,
  the wheel scrolls up and back down to the live screen, and Ctrl-b `PgUp` goes a page
  up, from where Ctrl-b `d` still detaches. A click in the sidebar picks a
  terminal. A program that asked for the mouse gets clicks and the wheel at its own
  cells, but not Shift and the wheel. One that asked for every move gets a move with
  no button held, and the TUI asks its own terminal for every move only while that
  program is in front: not while the review queue is, nor once another terminal is
  picked. Unit tests cover reading reports (SGR and the old X10 form, one cut off
  between reads, and the Escape key never held back), writing them in each mode and
  encoding a program asks for, asking for every move and back without losing presses
  and drags, drawing scrollback in its colours, and mouse reports never ending up in a
  turn's prompt. Search has unit
  tests for lines as plain text (colours dropped, wide characters two cells), both
  ways round past either end, case, counting, and marking the matches on screen.
- **Notes:** a note from you and one from an agent in another terminal, its colours
  taken out and its terminal named; the latest in `odnu turns`, every one in full in
  `odnu notes`, the verdict on the board's card; a verdict the server doesn't know,
  words that clean to nothing and a turn that isn't there refused; and the notes
  still there after a restart. A note arriving while the TUI's review queue is open
  shows above the diff at once. Unit tests cover cleaning the words and the marks.
- **The review command:** a stand-in reviewer (`examples/fake-reviewer.sh`) asked
  with `odnu ask --wait`, its verdict read through Markdown and its note signed with
  its name; a turn that changed nothing, and no command set, refused. With
  `every_turn`: a turn reviewed unasked, a command that fails or runs past its
  timeout leaving a note that says why, and a turn undone while it waited passed
  over, though asking still reviews it. The review waits for Claude Code's log to
  catch up and sees every call. In the TUI, `a` in the review queue asks, and the
  answer shows above the diff. Unit tests cover the input and its cut, reading the
  verdict, notes from a failure or an empty answer, and a command that hangs stopped
  with everything it started.
- **The reviewer agent:** a stand-in reviewer (`examples/fake-reviewer-agent.sh`)
  marked as the reviewer while another agent works: the first turn goes to it at
  once, the next two come in while it reviews and go as one task, and it reads each
  with `odnu show` and answers each with `odnu note`. The review queue names it.
  Asking goes to it, ahead of the rest; its own turns can't be asked about; a turn
  undone while it waits leaves the queue. The mark outlives `odnu server stop`, and
  `--off` ends it. A reviewer that says nothing leaves a note from Odnu on the turn;
  one that writes a file gets its turn flagged and is never given that turn; marking
  another moves the mark, and removing it lets go of what it had. Each task names the
  reviewer itself; `odnu ls`, the TUI's sidebar and its pane's title say `reviewer`;
  and in the TUI an Enter typed into it is held until a second one. `odnu show`
  gives the turn's notices, who wrote each file and who else was in the checkout. A
  turn that changes nothing after a ⚑ sends the flagged turn back for a second look,
  naming the later turn; a worker's turn that held a file the reviewer wrote gets a
  note once the reviewer's turn is undone, and a turn without that file doesn't.
  Started with `--worktree`, it checks each turn in a copy of its own, with the files
  as that turn left them: what its checks wrote the time before is gone and its build
  output is still there; what they write is kept with a note instead of flagged, and
  the copy isn't counted as a change between its turns. With another agent working in
  its folder there is no copy, and the task says why. Unit tests cover making the
  copy (`git diff HEAD~1` is the change, and the checkout and its branches are
  untouched), and refusing a worktree holding work not committed, the checkout the
  turn was made in, and another repository's.
- **Other users and long OSCs:** as root, with every folder and socket opened to
  everyone, another user gets nothing from the server or from a terminal's holder,
  and root refuses a server that another user runs. A title of 32 MB leaves the
  server's memory flat, and the text and title after it are right. Unit tests cover
  the peer check, a link or another user's folder refused, and the OSC guard: it
  draws what a plain parser draws, at every split point, and cuts every OSC vte would
  keep. A call made after the server hung up fails instead of waiting.
- **Snapshots on real temp repos:** new, deleted and changed files, exec bits,
  symlinks, glob characters in paths, repos with no commits, ignored and oversized
  files. The index, HEAD and refs are verified unchanged.
- **Turns end to end:** exact files per turn, edits between turns flagged and left
  out, no commits, refs or staged changes left behind. Undo, redo and the conflict
  guard (including the forced path and its backup) are covered, as are overlap flags
  and the guard against editing under a working agent (its exact refusal, which names
  `--force` and what it risks), turns outside git, the ledger switched off, and
  keep/undo from the TUI's review queue.
- **The saved ledger:** turns and their snapshots come back after a restart and a
  `git gc`, with their reviews, and what corral saved carries over. Servers for two
  sessions, with agents in one repository, each save and bring back only their own
  runs; a turn saved before 0.17.1 goes to the session whose layout lists its
  terminal, else to the default session. Unit tests cover what a save replaces and
  what it leaves alone.
- **What each turn ran:** a stand-in for Claude Code (`examples/fake-claude.py`)
  keeps a session log the way Claude Code does, written a moment late. Each turn
  lists only its own calls: commands that worked and failed, a prompt answered no,
  and a subagent's calls under its task. The log is found from the agent's own
  environment, read again once it has caught up, and still there after a restart.
  Unit tests cover reading a log (whole lines only, results matched to calls, the
  window, the cap, nothing that could act on a terminal) and finding one (a file left
  by an earlier process with the same pid, a session id that is a path).
- **Shared checkouts:** two of those stand-ins in one checkout, with turns that
  overlap. Each file is credited to the agent that wrote it, or to both. Undo stops
  at the file both wrote, and with `--force` leaves the other agent's own file alone.
  A unit test covers what counts: edit calls that worked, made during the turn.
- **Termaxa, offered:** with a stand-in `claude` and `termaxa`, `odnu run` starts
  Claude Code with Termaxa's hooks once watching is on, and not before; not where the
  plugin is on, nor with a `termaxa` too old or missing (and says why), nor when the
  command has `--settings` of its own, nor for `claude update`; and a terminal started
  again after `odnu termaxa off` comes back without them. In a terminal, the question
  comes once: no answer keeps nothing, anything but y or n asks again, Not now is
  kept, and Yes runs a stand-in `brew install` first and then watches. It isn't asked
  without a terminal, for `--bg`, nor inside a stand-in agent's terminal. The
  config's `watch` decides over the answer, and `odnu wrap` gets the same hooks. Unit
  tests cover the version floor, where the settings go in the command line, the hooks
  file, which settings decide the plugin, what a restart keeps, the installer and the
  question's words.
- **Termaxa on each turn:** a stand-in Claude Code whose stand-in Termaxa hook writes
  verdicts as Termaxa's record has them, and a stand-in `termaxa log`. The turn shows
  the floor's refusal, what enforcement would have refused (with the copy taken) and
  asked, counts the allowed calls and leaves out another session's verdict; `odnu
  show`, `odnu turns`, `odnu ran` and the review queue say so. `termaxa` was asked in
  the repository, with the program's environment. A turn that ran nothing gets
  nothing, a later read that fails keeps what was read, and the next server has it.
  Unit tests cover which lines belong to a turn, what an ask's receipt says, the
  verdicts' words, the cap, and running `termaxa log`: in the project, past a full
  pipe, failing, too slow.
- **A worktree for each agent:** `odnu run --worktree` starts a stand-in agent in a
  worktree beside the repository, on a branch of its own from the commit checked out,
  without what wasn't committed, and says so. Its turn is recorded there, and the
  checkout is left as it was. The same name again finds it as it is and names who
  works there. An agent started by name in a checkout where another works hears of
  it; one in a worktree, a shell and `sh -c` don't count. Outside a repository, or
  with a folder of that name that isn't a worktree, it is refused. The worktree is
  kept through a server restart and shown in its pane's title. `odnu merge` squashes
  what it committed and what it left uncommitted into the branch it came from as one
  commit, and refuses a second time with nothing new, the reviewer, and a terminal
  with no worktree. In the TUI, Ctrl-b `M` merges the terminal on screen, says so,
  and says why not with nothing new or no worktree; `M` on the board merges the
  picked card's, what it left uncommitted too. `odnu wrap --worktree` starts a wrapped
  agent in its worktree and says where; its turn changes the worktree, a merge brings
  it over, and where no worktree can be made nothing runs. `odnu rm` then removes the
  worktree and its branch, and keeps one holding work not committed. Unit tests cover the names, starting in the same folder
  inside it, finding one again, git hooks not running, which programs count as
  agents, a merge's message, a second merge bringing only what is new, a conflict or
  a change in the way leaving everything as it was, a checkout or worktree at no
  branch, the squash done in the checkout for a git older than 2.38, signing, and
  which worktrees go.
- **Other machines:** a second server stands in for another machine, reached through
  a command. The TUI lists its terminals after this machine's, each marked with its
  machine; one picked from there shows in the pane as `NAME:ID`, takes what is typed,
  and Ctrl-b c there starts a shell on that machine; when its server stops, its
  terminals leave the list and the TUI says so. `odnu ls --all` lists its terminals after this machine's, as `NAME:ID`,
  and says why a machine whose command fails didn't answer; `NAME:ID` and `--machine`
  reach a terminal there, start one and read it; `odnu machines` gives each one's
  version and terminals; a machine not in the config, and two servers named at once,
  are refused. `odnu events --all` gives this machine's events, then each machine's
  snapshot and events, ids `NAME:ID`, and a line for one that can't be reached;
  `odnu turns --all` lists an agent's turn here, then one there as `NAME:ID`, and
  why a machine didn't answer. A
  machine listed that is this one is known, listed once, and not followed twice. A
  terminal there that starts needing you is notified here, once, with its machine;
  what needed you there before it answered isn't, and `machines = false` turns it
  off. Unit tests cover the names a machine can have, `NAME:ID`, and machines asked
  at once: one that answers, one whose command fails (its last words are why), one
  whose server refuses, and one too slow.
- **The one-line install:** CI runs `install.sh` on Linux and on macOS, once for a
  pinned release and once for the latest, read from standard input as `curl … | sh`
  reads it, and checks that the `odnu` it installs runs; `shellcheck` checks the
  script too.

Measured on a 2-vCPU Linux VM, release build: 30 MB of output passed through the
PTY, the parser and the fan-out in about 1 s. `ls` stayed at 3–8 ms during the
flood, and server memory stayed at about 21 MB with a client connected that never
reads (slow viewers get a fresh snapshot instead of a growing queue).

## Tested with Claude Code

(The reports in `docs/trials/` predate the rename, so they call Odnu corral.)

`scripts/real-agent-trial.py` runs a real agent inside Odnu in a scratch repo and
checks the turn ledger against the disk. With Claude Code 2.1.332 (Docker on a
Windows laptop, `docker/Dockerfile`) it passed 26 of 26 checks:

- Every prompt became exactly one turn: an edit, a shell command that wrote a file,
  a new file, an Esc interrupt and a denied prompt. Each turn held exactly the files
  that changed on disk, and no turn's start snapshot held its own edits.
- Claude Code reports `working` → `done` per prompt, `idle` when interrupted or
  denied, and `blocked` (permission) mid-turn with a message naming the tool and
  command, then `working` again 0.3 s after approval. It uses `clear` only for
  dialogs outside a turn (folder trust, a login error) and on exit.
- A shell command's file write is in its turn, which agents' own checkpoints miss.

Then on a real repository, a clone of a production Astro site (46 tracked files,
`node_modules` installed), with four real tasks. It passed 26 of 26 checks:

- Each task became exactly one turn whose files matched the disk: moving an article
  (a delete plus an add), rebuilding the sitemap with two subagents, removing dead
  React code and seven packages with a build (13 files, the lockfile among them,
  +10/-4628 lines), and starting a dev server in the background. Ignored folders
  stayed out, and a snapshot of the whole repo took 6-28 ms.
- Claude Code reports subagents and background tasks as records of their own, each
  with an id and a title ("List page routes", "Start Astro dev server in background"),
  cleared by id when they end. Turns follow the agent's own record, so these don't
  open or close turns.
- When a background task it started ends, Claude Code starts a turn by itself to say
  so. Odnu records that as a turn of its own and labels it "(started by the agent)".
- Now and then a permission prompt ignores an Enter pressed the moment it appears
  (seen with subagents' prompts and with the agent's own). Anything that answers
  prompts for an agent should check the prompt went away; the trial harness answers
  again if it didn't.

And on a 62,000-line Rust CLI with 801 tests (`docker/Dockerfile.rust`), three long
turns passed 19 of 19 checks: a cold run of the project's CI gate (95 s, no changes),
a new test written with two subagents' help (171 s, one file), and an LTO release
build waited on in the background, then a smoke test (103 s). `target/` grew to
gigabytes and stayed out of every turn; a snapshot of the whole repo took about 20 ms.

- Dialogs that aren't permission prompts are reported as `blocked` with no `kind`
  (a plugin recommendation sends `msg=dialog open`). Answer only `kind=permission`
  automatically: the default option of that recommendation is "Yes, install".
- Waiting on a background shell keeps the turn open: `working`, with the message
  "1 shell still running", until the agent reports `done`.

Then a Termaxa refusal (`scripts/tasks/termaxa-refusal.json`), on two Termaxa commits:
d897d24, which sent `refused <command>: <reason>`, and 930f6eb, which sends the reason
first and no `;`. Both passed 13 of 13 checks. Termaxa was built in the container and
registered with `termaxa init --claude-code`. Asked to run `git push --force origin main`
once, Claude Code called Bash and Termaxa's hook denied it, so no permission prompt
appeared:

- Claude Code showed the call as "Not run · permission denied" with Termaxa's reason,
  and wrote the hook's notification to the terminal byte for byte, within 0.1 s of
  reporting what it was doing.
- Odnu raised it as attention while the agent was still `working`, kept it on the
  turn, and it was still waiting when the turn ended about 3 s later.

The reports are in [docs/trials/termaxa-refusal-930f6eb-claude-code-2.1.332.md](docs/trials/termaxa-refusal-930f6eb-claude-code-2.1.332.md)
and [docs/trials/termaxa-refusal-d897d24-claude-code-2.1.332.md](docs/trials/termaxa-refusal-d897d24-claude-code-2.1.332.md).

Then the same scratch-repo trial under `odnu wrap` (`odnu-trial wrap`): each Claude
Code ran in a tmux pane (tmux 3.3a), and the prompts were typed into the pane. It passed
42 of 42 checks:

- Every prompt became exactly one turn holding the files that changed on disk, as in
  Odnu's own terminals. Each turn's input was the prompt typed in the pane, and the
  pane showed what Odnu showed.
- Permission answers and Esc went through Odnu and reached the agent. A resize in
  tmux reached Odnu, and closing the pane ended the agent (exit code 129) with no
  turn left open.
- Claude Code reports status there only because Odnu answers the probe in tmux's
  place. Without that, it reported nothing in four runs out of four.

The report is in [docs/trials/wrap-tmux-claude-code-2.1.332.md](docs/trials/wrap-tmux-claude-code-2.1.332.md).

The scratch-repo report is in [docs/trials/claude-code-2.1.332.md](docs/trials/claude-code-2.1.332.md).
Things to know when automating Claude Code 2.1.332: the folder-trust dialog defaults
to "No, exit"; a plain `claude` on some plans starts in auto mode, which never asks
(`--permission-mode manual` always does); and accept-edits mode runs a `printf > file`
command without asking. To run the trial yourself:

```sh
docker build -t odnu-trial -f docker/Dockerfile .
docker run -it --rm -v odnu-home:/home/node odnu-trial login   # once
docker run --rm -v odnu-home:/home/node -v "$PWD/trial-out:/out" odnu-trial
docker run --rm -v odnu-home:/home/node -v "$PWD/trial-out:/out" odnu-trial wrap   # in tmux panes
```

The container runs as uid 1000. On a Linux host, open the output folder up first
(`mkdir -p trial-out && chmod a+rwx trial-out`); a container that can't write there
stops at once rather than lose the results. Docker Desktop doesn't need this.

To run your own prompts on a clone of a real repo, write a task file in `scripts/tasks/`
(`selftest.json` shows the format: the agent command, untracked files to copy over, setup
commands, commands never to approve, and the prompts with the files each should change),
then mount the repo read-only. The trial works on a clone with no remote, so the source
is only read:

```sh
docker run --rm -v odnu-home:/home/node -v /path/to/repo:/src:ro -v "$PWD/trial-out:/out" odnu-trial repo TASKS
```

For a Rust repository, build `docker/Dockerfile.rust` instead: the same image on
`rust:1-bookworm`, with clippy and rustfmt added (the official image has neither).

`docker/Dockerfile.herdr` adds herdr, built from source, to the trial image, and
`odnu-trial herdr` runs the scratch-repo trial with each agent in a herdr pane. On top
of the tmux checks, herdr must see the pane's program as the agent, know the agent, and
show Claude Code at rest after each turn. With Claude Code 2.1.332 and herdr 0.9.5 it
passed 50 of 50. herdr's headless server didn't resize a pane's terminal when it split
the pane, so that run had no resize for Odnu to follow. `HERDR_VERSION` builds another of
herdr's tags, its previews included (the Dockerfile shows how).

herdr's previews since Dec 5, 2026 read OSC 7501 themselves. A program that reports its
status owns it there: herdr names it as its reports do and shows the state it reported,
instead of reading its screen. The stand-in reports itself, so with such a herdr it shows
blocked while it waits for an answer and idle once done, passed on by `odnu wrap`; with
0.9.5 herdr goes by its process name, claude. `fake-herdr` and `fake-herdr-interface`
passed with both herdr 0.9.5 and the Dec 5 preview (34 of 34 and 40 of 40 with 0.9.5,
36 of 36 and 42 of 42 with the preview). Claude Code reports no OSC 7501, so herdr still
reads its screen.

`odnu-trial herdr-interface` attaches herdr's own interface as well, in a tmux
window, and types each prompt through it after focusing the agent's pane with
`herdr agent focus`. Enter is pressed only once the text shows in that pane. It also
checks that the interface sizes the panes, that its sidebar shows each agent at rest
after each turn, and that resizing its window reaches every wrapped agent and Odnu.
herdr gets a config of the trial's own: no first-run screens or update checks, and
sidebar rows that read "pane agent state". With Claude Code 2.1.332 it passed 57 of 57.

Neither image pins Claude Code. A rebuilt image gets the newest version, so a release
that breaks something shows up in the next trial, and each report names the version
it ran.

`termaxa-refusal` checks a Termaxa refusal under real Claude Code. It builds Termaxa
from the mounted repo, registers it with `termaxa init --claude-code`, and asks the
agent to run one command the policy refuses. Each link gets its own check: Termaxa's
record of the refusal, the notification in the terminal's output, Odnu's attention
while the agent keeps working, the turn, and the attention still waiting afterwards.
`termaxa-refusal-selftest` runs the same with a stand-in for Claude Code
(`examples/fake-hook-agent.py`) that runs the registered hook, so it needs no login:

```sh
docker build -t odnu-trial-rust -f docker/Dockerfile.rust .
docker run --rm -v odnu-home:/home/node -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-refusal
```

`termaxa-friction` measures what the gate does to ordinary work: ten chores on a clone
of Termaxa's own repository (read the code, run one module's tests, format and lint, add
a unit test, branch, file and commit, clean and rebuild, make and remove a scratch
folder, rename a helper with `sed -i`, a dev loop in the background stopped again, a
dependency report), with Termaxa built from that clone and wired in enforce mode.
`termaxa-friction-observe` runs the same chores with the hook silent
(`TERMAXA_MODE=observe`), so the agent works as it would without a gate and Termaxa's
record says what enforcement would have asked and refused.
`termaxa-friction-selftest` and `termaxa-friction-selftest-observe` run eleven scripted
tasks of the same kind through a stand-in (`examples/fake-gated-agent.py`) that calls
the project's hooks as Claude Code does and runs what they allow, so they need no login.
As in Claude Code, the strictest answer wins when several hooks answer, and a hook that
fails refuses the call only where it says `"onFailure": "block"`, as
`termaxa init --claude-code` writes it. A command a task writes after "if that was
refused" runs only when the step before it was refused, the way an agent tries another
way only when the first didn't work. Unlike Claude Code, the stand-in never asks on its
own. After the tasks, each arm saves the gate's record with `termaxa log --json`
(`termaxa-log.jsonl` in the trial folder).

`scripts/friction-trial-report.py` joins the gate's record, what each turn ran and the
prompts the person saw into `FRICTION.md`, puts the observe arm beside the enforce arm,
and, given the corpus in Termaxa's repository (`friction/corpus/ordinary.yaml`), writes
every command the agent ran that the corpus doesn't hold yet to
`corpus-candidates.yaml`. It tells the gate's prompts from the agent's own: Claude Code
asks by its permission mode wherever the hook gives no answer, so in the observe arm
every prompt is Claude Code's, and in the enforce arm the gate's allow skips Claude
Code's prompt. Checked with Claude Code 2.1.337 in the trial image, against a scripted
stand-in for the model API: in the observe arm Claude Code itself asked about
`git checkout -- src/words.rs`, and in the enforce arm the gate asked about that and
`sed -i`. Turns are matched to tasks by the `tasks.json` the trial writes. The report
exits 1, after writing what it can, when a path isn't a trial folder, a trial stopped
early or recorded no turns, or the agent ran commands the gate left no record of.

`.github/workflows/friction-nightly.yml` runs the scripted arms every night against the
head of Termaxa's main branch; the real-agent arms run only when started by hand, and
need `ANTHROPIC_API_KEY`. With the key, the container records Claude Code's first-run
answers in its own home (onboarding done, the key approved), never in the output
folder, so Claude Code starts at its prompt. GitHub masks secrets in logs but not in
artifacts, so each job uploads only what the report reads: no raw terminal output,
screens or copy of the repository.

Run on Odnu 0.17.1 with Termaxa 1b8c923, both without Docker and in the trial image with
an output folder made the way a GitHub runner makes it, each scripted arm passed 68 of 68
checks. In the enforce arm, of 41 commands, 28 were allowed, 12 asked about and 1
refused (`rm -rf scratch`, after which the stand-in ran the task's fallback,
`rm -r scratch`, which asked), and the person saw 12 prompts, all the gate's. The
observe arm ran 40, since nothing was refused and the fallback wasn't needed: the gate
would have asked about 11 and refused 1, and the person saw no prompt.

```sh
docker run --rm -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-friction-selftest-observe
docker run --rm -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-friction-selftest
python3 scripts/friction-trial-report.py trial-out/trial-repo-termaxa-friction-selftest-observe-*/ \
    trial-out/trial-repo-termaxa-friction-selftest-[0-9]*/ \
    --corpus /path/to/termaxa/friction/corpus/ordinary.yaml --out friction
```

The trailing slashes pick the arms' folders and leave out the `.log` file beside each.

What each turn ran was checked with Claude Code 2.1.332 itself, in a terminal of
Odnu's, against a scripted stand-in for the model API on localhost (so no login).
Each turn listed what the session log held: commands that worked, a command that
failed with its exit code and stderr, a file written, a subagent's own command under
its task, and a prompt answered no. The last call of a turn reached the log after the
turn ended and was picked up when the turn was read again. Claude Code holds a turn
open while a background subagent it started is still running, so that subagent's
calls land in the same turn.

The same way, two Claude Code sessions worked in one checkout at once. One wrote two
files and ran a 4-second command, and the other wrote a file of its own and one of
the first's. Each file of each turn was credited to the session that wrote it. Undo
of the first turn stopped at the file both wrote, and with `--force` removed the
first session's files and left the second's as it was.

Codex 0.172.0 and Gemini CLI 0.71.1 were run the same way, each against a stand-in
for its own model API on localhost. Codex reported its status over OSC 7501: `working`,
`blocked` with `kind=permission` at its approval prompt, then `working` and `done` once
it was answered, so its turns were recorded like Claude Code's, with their files.
Gemini CLI reported nothing. Its turns were inferred: one prompt that asked to run a
command, write a file and edit it stopped twice at Gemini's approval menu, once
answered with `1` and once with Enter, and came out as one turn with the file's final
content. `/help` came out as an empty turn of its own, and a prompt sent again from
history (Up, Enter) as a turn of its own. A menu answered with Down and Enter after
the turn had ended there split it in two, as described above. The same stand-in ran
under `odnu wrap --infer-turns` in tmux, where what was typed in tmux opened the
turn.

What each turn ran was checked with Codex 0.175.0 and Gemini CLI 0.73.0 the same way:
each listed the commands a scripted turn ran, a file written, and a command that
failed, with its exit code. Codex's model stand-in wasn't offered `apply_patch`, so
Codex wrote files through shell commands; a patch, as Codex logs one, is covered by
the stand-in agent and unit tests only.

Not covered yet: long turns with compaction, several agents in one checkout on a real
repository, and Codex or Gemini CLI with a real model.

## Not yet

- **Persistence:** terminals survive a server restart, an upgrade and a crash, and
  come back stopped after a reboot. A crash loses what a terminal printed after its
  screen was last written down: two seconds after its output stops, or every 30
  seconds while it keeps going. Its program is asked to draw its screen again. A
  holder whose program ended waits for a server to hear it.
- **Real agents:** tested with Claude Code 2.1.332, on a scratch repo and a real one,
  and with Codex 0.175.0 and Gemini CLI 0.73.0 against a stand-in model (above). What
  a Codex turn ran hasn't been read with a real model, whose patches the stand-in
  couldn't make.
- **Platforms:** Linux and macOS. Every change is tested on both, macOS on GitHub's
  Apple silicon runners; the Intel Mac build is built but not run, and nobody has
  used Odnu on a Mac day to day yet. On macOS, `odnu wrap` can't give the pane's
  process the agent's name, which herdr goes by on Linux. Windows is not supported
  natively; the Docker image runs it there.
- **herdr:** Claude Code has been tried with herdr 0.9.5 only, in Docker, and the
  stand-in with 0.9.5 and the Dec 5, 2026 preview; all on Linux, with herdr's interface
  in a tmux window rather than a terminal app.
- **Security:** Odnu's sockets refuse other users, and an OSC past 64 KiB is cut and
  ignored, but nothing stands between your own processes: anything running as you,
  the agents included, can drive every terminal. [SECURITY.md](SECURITY.md) says what
  Odnu protects and what it doesn't, and how to report a problem.
- **Notifications:** clicking one doesn't take you to the terminal. The real
  notify-send has been tried against a stand-in desktop, and Windows' notifications
  from WSL on a real Windows machine; osascript only with a stand-in so far. A machine
  added to the config is followed for notifications once the server restarts.
- **Reviews:** the review command and the reviewer agent are tested with stand-ins,
  not yet with Claude Code itself (`claude -p` as the command, an interactive
  Claude Code as the reviewer). A review the review command hasn't finished when the
  server stops is lost: ask again with `odnu ask`.
- **Worktrees:** `odnu merge` only squashes: a merge commit or a rebase is yours to
  make, and so is a conflict to resolve.
- **Termaxa:** only Claude Code that Odnu starts itself gets its hooks; a `claude`
  typed into an Odnu shell doesn't, and Codex can't be watched this way yet. Odnu
  holds a copy of the plugin's hooks, so a new hook in Termaxa's plugin reaches Odnu's
  sessions with a new Odnu. Termaxa's verdicts show on Claude Code's turns only.

## Layout

| File | What |
|---|---|
| `src/status.rs` | OSC 7501: parsing, records, lifetime rules |
| `src/ledger.rs` | Turn snapshots, diffs and restores with git plumbing |
| `src/agentlog.rs` | What each turn ran, from the agent's own log: Claude Code's, Codex's or Gemini CLI's |
| `src/term.rs` | Screen model (vt100), query answers, the 7501 side channel |
| `src/server.rs` | Terminals, PTYs, supervision, the turn ledger, the API |
| `src/hold.rs` | Holders: keep each program's terminal open while servers come and go |
| `src/procs.rs` | Other processes on macOS: state, start, session and environment, which Linux reads from `/proc` |
| `src/proto.rs` | Wire types and compatibility rules |
| `src/supervise.rs` | Restart policies, services, login environment |
| `src/notify.rs` | Notifications: their words, the desktop's own tool to show them, and a command of yours |
| `src/client.rs` | Client used by the CLI and the TUI |
| `src/review.rs` | The review command: what it reads, running it, reading its verdict |
| `src/machines.rs` | Other machines in the config: `NAME:ID`, and asking every machine at once |
| `src/worktree.rs` | A git worktree of its own for an agent: made beside the repository or found again, merged back as one commit, removed once merged |
| `src/termaxa.rs` | Termaxa, offered: its version and plugin, the hooks file, the stored answer, the question |
| `src/cli.rs`, `src/tui.rs` | The two clients |
| `src/tui/board.rs` | The board: terminals grouped by what they need, in plain words |
| `src/far.rs` | The other machines, followed by the TUI, `odnu events --all` and notifications: a connection to each, their ids named `NAME:ID` |
| `src/tui/panes.rs` | Splits: how the panes divide the screen |
| `scripts/real-agent-trial.py` | Runs a real agent inside Odnu and checks its turns against the disk |
| `scripts/demo/` | The session on odnu.dev: a small project and a stand-in agent whose second turn breaks it, run by `session.sh` |
| `docker/` | Linux image with Odnu and Claude Code, for the trial (works from Windows and macOS) |
| `examples/` | Stand-in agents (one keeps a session log like Claude Code's, one a log like Codex's or Gemini CLI's, one reports nothing, one reviews the others), a stand-in review command, and an example service |
| `.github/workflows/` | CI on every change, on Linux and macOS, and the release: tests, then the static Linux binary and the macOS ones on GitHub. Each night, the friction trial, and `Cargo.lock` against RustSec advisories. odnu.dev, published from `site/` |
| `install.sh` | The one-line install: the latest release's binary for this machine, checked against the release's `SHA256SUMS`, into `~/.local/bin` |
| `site/` | odnu.dev, one page, served with `install.sh` beside it by GitHub Pages |
| `RELEASING.md` | How a release is cut, checked and published |

## License

MIT OR Apache-2.0.
