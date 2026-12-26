# A reviewer agent

One agent can review the work of all the others in a project: one model can check
another's, and it keeps what it learns about the code from one review to the next.
Each project (the git repository its agents work in) has its own, since it checks in
a copy of that project and runs that project's checks. In the project, run:

```sh
odnu reviewer --start
```

That starts Claude Code in an Odnu terminal named `reviewer`, in a worktree of its own
beside the repository, made to read and to run the project's own checks only (below),
and marks it as the project's reviewer. Claude Code asks a question or two the first
time: answer them in its terminal, and from then on it takes turns. Run again, it says
which one reviews the project already, and starts it again if it had stopped. A program
after `--` runs instead of Claude Code (`odnu reviewer --start -- codex ...`). By hand,
the same is:

```sh
odnu run --bg --name reviewer --cwd ~/code/app --worktree -- claude \
  --setting-sources user --strict-mcp-config --permission-mode dontAsk \
  --mcp-config '{"mcpServers":{"odnu":{"command":"odnu","args":["mcp","--review"],"alwaysLoad":true}}}' \
  --disallowedTools Edit Write NotebookEdit \
  --allowedTools mcp__odnu__show_turn mcp__odnu__note_turn "Bash(cargo test *)"
odnu attach reviewer      # once: past Claude Code's first questions, then Ctrl-b d
odnu reviewer reviewer
```

From then on, each turn of another agent in the project that changes files waits for
it. When it is free, Odnu types in the next task: one line that names the turn, says
to read it (what the agent was asked, what it ran and what it changed) and to answer
with a verdict and what it found. It reads and answers with [Odnu's tools](mcp.md),
`show_turn` and `note_turn`, if it was started with them as above, else with `odnu show
ID TURN` and `odnu note ID TURN --verdict ...` in its shell. Turns of one agent
that wait together go as one task, up to five. `odnu ask` and `a` go to the turn's
project's reviewer too, ahead of the rest, and the review command's `every_turn`
waits in a project that has one. A turn in a project with no reviewer gets none.

```console
$ odnu reviewer
reviewer: reviewer t3 (app)
reviewing: t1 turns 4, 5
waiting: t2 turn 1
reviewer: reviewer-2 t9 (api)
waiting: nothing
```

(With one reviewer, its line names no project.)

- **Free means:** running, no turn open, settled (idle, done or error), and nothing
  typed into it for 2 s, so a task never lands in the middle of yours.
- **Its tasks come from Odnu.** It says `reviewer` in the sidebar, on the board, in
  its pane's title and in `odnu ls`, and the board and [your phone](phone.md) say
  which turns it is reading (`claude turns 2 and 3`). An Enter typed into it waits for
  a second one, so a task meant for another agent isn't sent to it by mistake
  (answering its own menu isn't held). The task tells it its own name and id, so it
  knows its own work when it shows up in another agent's turn.
- **Its answer is a note.** A note from its terminal on a turn it was given takes that
  turn off its hands. A turn it ends without one gets a note from Odnu saying there
  was no review, and so does a task it hasn't started on after a minute.
- **Finishing, it doesn't need you.** What it found is on the turns, so a review it
  finishes puts no `!` beside it, no `needs you` on its project's line, and sends no
  notification. A question it asks does, and so does an error.
- **What `--start` lets it run,** besides reading and Odnu's two tools: the checks the
  project's files show. For `package.json`, what installs its
  packages in the copy (`npm ci` with a `package-lock.json`, else `npm install`;
  pnpm, yarn and bun by their lock files) and its `test`, `lint`, `typecheck`,
  `check` and `build` scripts; for `Cargo.toml`, `cargo test` and `cargo clippy`; for
  `go.mod`, `go test` and `go vet`; for Python, `pytest`; and `make test` when the
  `Makefile` has it. All but the install and `make test` take any arguments (one test
  file, say). It says which.
- **In a worktree of its own, it checks.** Started with `--worktree`, it works in a
  copy: before each task Odnu puts there the files as the task's last turn left them,
  so it can rerun the tests and the build instead of trusting what the agent says it
  ran, and the task tells it so. Allow the commands those take (`Bash(cargo test *)`
  above): the task names the ones its `--allowedTools` allow, each to run on its own,
  the install first, and says that one refusal says nothing about the others, since
  a reviewer that knew only that one command was refused took it that all were, and
  ran none. The agent's files that git ignores, such as
  `.env` files, don't come with the copy, and the task says so. The copy is made
  afresh for every task: what isn't in the turn goes, but the reviewer's own ignored
  files (`target/`, `node_modules/`) stay, so builds stay warm, and `git diff HEAD~1`
  there shows the change. Odnu doesn't make the copy where another agent works, or
  over changes that aren't committed and aren't its own earlier copy; the task then
  says the folder wasn't refreshed, and why.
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
  flags above leave it reading files, the shell's read-only commands, Odnu's two tools
  and `cargo test`. Its folder holds what the agents wrote, `.claude/`
  and `.mcp.json` included: `--setting-sources user` and `--strict-mcp-config` keep
  Claude Code from taking hooks and servers from there. What it reads can carry text
  aimed at it, so the worst a fooled reviewer can do is write a wrong note, or run the
  tests (which run the agents' code, as you would to check it).
- **It answers with Odnu's tools, not in its shell.** Claude Code's rules for the shell
  refuse a command with a backtick or a `$` in double quotes, and what a review finds
  often has one. A reviewer that Odnu started before 0.29 goes on in its shell, as it
  did. To give it the tools, remove it with `odnu rm reviewer --force` and run
  `odnu reviewer --start` again.
- **A ✓ keeps a turn; ⚑ and ✗ stay yours.** A turn it finds fine keeps itself, as
  long as nothing before it in the checkout still waits. One it flags waits for you in
  the review queue, and so do the turns after it ([Nothing waits on
  you](review.md#nothing-waits-on-you)). With `keep = "you"` under `[review]`, every
  turn waits for you.
- **One per project.** Marking another in the same project moves the mark, and what
  the first had in hand goes to the new one; one in another project stays.
- **It stays the reviewer** through `odnu server stop`, as long as it runs, and its
  work stays with it: the task in its hands, which its answer still takes off them,
  and the turns waiting for it come back with the next server, even after a crash.
  `odnu reviewer ID --off` ends that for one, `odnu reviewer --off` for all, and so
  does removing its terminal: what waited for it is kept as far as it can be.
- **One that isn't running holds nothing up.** Once its program has ended (Ctrl-b x,
  say, or a crash with no restart) or was gone when the server started (the machine
  restarted), it stays marked but takes nothing. What waited for it, and every turn
  after that, goes on without a review: Odnu notes on the turn that the reviewer
  isn't running, and keeps it as it keeps any turn no review is coming for.
  `odnu reviewer` and the review queue say it isn't running, and so does asking for
  a second opinion. Ctrl-b r or `odnu restart` starts it again, as the reviewer. One
  restarting by itself, or a wrapped one whose wrapper isn't back yet, still takes
  turns.
