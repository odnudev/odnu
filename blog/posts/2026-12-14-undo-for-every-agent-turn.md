---
title: Undo for every agent turn
description: Why we built Odnu: each turn a coding agent takes becomes a diff you can keep or undo on its own, shell edits included.
image: media/undo-for-every-agent-turn.png
---

A coding agent works in turns. You ask for something, and it reads, edits files, runs
commands, and tells you it's done. Most turns are fine. Some aren't, and you often find
out a turn or two later, when the tests fail or a file you needed is gone.

Odnu keeps each of those turns as a diff, so you can undo the one that went wrong and
keep the rest.

<figure>
<video controls playsinline preload="metadata" width="1920" height="1080" poster="/blog/media/odnu-demo.jpg">
<source src="/blog/media/odnu-demo.mp4" type="video/mp4">
</video>
<figcaption>Thirty seconds: an agent's second turn breaks the tests, and one key undoes that turn alone. The agent here is a stand-in script.</figcaption>
</figure>

## What goes wrong

A turn rarely touches one file. An agent edits with its own tools, and it also runs
commands: a formatter, a code generator, `sed`, `git` itself. Those change files too.

The agents' own undo covers part of that. Claude Code's checkpoints, for one, restore the
files Claude edited with its editing tools, but
[a file that only shell commands changed isn't tracked](https://code.claude.com/docs/en/checkpointing).
Other agents have their own rules, or no undo at all.

Git sees the result, not the turns. By the time you notice, three turns of changes sit
together in the working tree, and `git checkout` throws away the good ones with the bad.
With two agents in one checkout, it's hard even to say which change was whose.

## What Odnu does

Odnu runs your agents in terminals that keep running after you leave, and through a
restart, an upgrade or a crash of Odnu itself. When an agent starts a turn, Odnu takes a
snapshot of the repository's files, and when the turn ends, it takes another. The
difference is the turn: every file it changed, whatever changed it. The snapshots are
git trees written from a copy of the index, so your own index, HEAD and branches are
never touched.

Every turn is then a diff you can look at, keep or undo:

```console
$ odnu turns
t1   agent          turn 1   auto-kept   2 files  +13   -0    Added --json, with a test
t1   agent          turn 2   auto-kept   2 files  +0    -10   Removed the config module
$ odnu undo agent 2
t1 turn 2 undone: restored [tasks/config.py, tasks/store.py] deleted []
backup of the files as they were: git restore --source=bb5c9f70f1… -- <path>
```

- `odnu undo` puts back exactly the files that turn changed, and leaves later turns
  alone. If you've edited one of those files since, it stops and says which, rather than
  overwrite your work.
- `odnu redo` brings an undone turn back. `odnu rewind` undoes a turn and every turn
  after it in that checkout, newest first.
- Each undo keeps a backup of the files as they were, one `git restore` away.

When two agents share a checkout, each turn says so. For Claude Code, Codex and Gemini
CLI, Odnu also reads the agent's own log to credit each changed file to the agent that
wrote it, so undoing one agent's turn leaves the other's files alone. A
[worktree for each agent](/docs/worktrees.html) is cleaner still.

Agents tell Odnu when a turn starts and ends over [OSC 7501](https://areweosc7501yet.com/),
a small terminal protocol that Claude Code, Codex, Pi and Crush speak. For an agent that
reports nothing, such as Gemini CLI, Odnu
[infers its turns from typing and quiet](/docs/inferred-turns.html), and marks them as
inferred.

## Review that holds no one up

Nothing waits for you by default: a turn keeps itself as it ends, and stays a command
away from undo for 30 days. If you want a second look, set up a
[reviewer](/docs/reviewer-agent.html): another agent, or a command of your own. A turn it
finds fine keeps itself. One it flags waits for you in a single review queue across all
your agents, and so do the turns after it in that checkout, since they may be built on
the problem.

## Where it fits

Odnu isn't another way to arrange terminals. Keep tmux or herdr: `odnu wrap -- claude`
in any pane records that agent's turns in the same queue, and leaves its screen alone.
Or use Odnu's own TUI. It runs Claude Code, Codex and Gemini CLI, on Linux and macOS,
and on Windows through WSL.

## Try it

```sh
curl -fsSL https://odnu.dev/install.sh | sh
odnu
```

The script checks the download against the release's checksums before it installs
anything, and you can [read it first](https://odnu.dev/install.sh).
`brew install odnudev/tap/odnu` and `cargo install odnu --locked` work too. The
[quick start](/docs/quick-start.html) covers the rest, and agents can learn to drive
Odnu with [a skill](/docs/agent-skill.html).

Odnu is open source, under MIT or Apache-2.0, on
[GitHub](https://github.com/odnudev/odnu). Tell us what gets in the way: write to
[support@odnu.dev](mailto:support@odnu.dev), or open an issue.
