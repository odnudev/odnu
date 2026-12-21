<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/logo-dark.svg">
    <img src="site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

**Undo for every agent turn.** A coding agent does a few turns of good work, then one
turn breaks something, and getting back to just before it is messy: agents don't commit
after every turn, and Claude Code's checkpoints miss files that shell commands changed.
Odnu is a runtime for coding agents that makes each turn a diff you can keep or undo.

- **Undo one turn, not the session.** Each turn is a diff, shell edits included. Undo
  puts back just that turn's files, and touches nothing if you've edited one since.
- **One review queue for every agent.** Claude Code, Codex and Gemini CLI, each turn
  with its prompt, its diff, what it ran and your verdict.
- **Agents that keep running** after you close the window, and through a restart,
  upgrade or crash of Odnu itself.
- **Status from the agents themselves.** Claude Code and Codex report theirs over OSC
  7501, and Odnu infers it for an agent that doesn't, so you see which one needs you.
- **Keep tmux or Herdr.** `odnu wrap -- claude` records an agent's turns inside any
  pane.
- **Your repository untouched.** Snapshots are git trees under one ref of Odnu's own:
  your branches, index, HEAD and `git status` stay as they were.

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

```console
$ pytest
FF
2 failed in 0.01s
$ odnu turns
t1   agent          turn 1   auto-kept   2 files  +13   -0    Added --json, with a test
t1   agent          turn 2   auto-kept   2 files  +0    -10   Removed the config module
$ odnu undo agent 2
t1 turn 2 undone: restored [tasks/config.py, tasks/store.py] deleted []
backup of the files as they were: git restore --source=bb5c9f70f1… -- <path>
$ pytest
..
2 passed in 0.01s
```

An agent's second turn broke the tests, and undoing that turn alone brought them back.
Nothing waited on the way: with no reviewer set up, each turn keeps itself as it ends,
and stays a command away from undo.
This is a real run of [`scripts/demo/session.sh`](scripts/demo/session.sh), with a
stand-in agent. The site is [odnu.dev](https://odnu.dev), and the docs are at
[odnu.dev/docs](https://odnu.dev/docs/).

## Install

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

For Linux on x86_64, WSL included, and macOS. The script checks the download against
the release's checksums and puts `odnu` in `~/.local/bin`: [read it first](install.sh).
Or:

```sh
brew install odnudev/tap/odnu     # Homebrew on Linux and macOS
cargo install odnu --locked       # anywhere Rust builds
```

Then run `odnu`. It starts the server when it needs one, and Ctrl-b c opens a shell.
The [quick start](https://odnu.dev/docs/quick-start.html) has the rest of the keys.

## Where you already work

Keep tmux or Herdr. `odnu wrap -- claude` in any pane records that agent's turns,
status and attention in the same review queue, and leaves its screen untouched. See
[Alongside Herdr, tmux, or any terminal](https://odnu.dev/docs/wrap.html).

## How it compares

| | Undo one agent turn | Review across agents | When the tool itself restarts | Agent status | Where it runs |
|---|---|---|---|---|---|
| **Odnu** | Each agent's turns, shell edits included | One queue, with verdict notes | Agents keep running: each terminal has a holder process | Reported over OSC 7501, inferred when an agent reports nothing | Its own TUI in your terminal, or `odnu wrap` inside tmux and Herdr |
| [Herdr](https://herdr.dev), its app and core | — | — | Agents run in herdr-core, apart from the app, and keep running when the app quits or crashes and through `hc update` | Reported over OSC 7501; a program that reports nothing has none | Its app on macOS, Linux and Windows, its phone apps, or `hc` in your terminal |
| [Herdr TUI](https://herdr.dev/tui/) | — | — | Supported agents are relaunched and their sessions resumed; live handoff is experimental | Read from the screen, or reported by an integration | In your terminal |
| [tmux](https://github.com/tmux/tmux) | — | — | Sessions last while its server runs; `kill-server` destroys them | — | In your terminal |
| [cmux](https://github.com/manaflow-ai/cmux) | — | — | Layout and scrollback come back; running processes don't | Reported over OSC 7501 | Its own macOS app |
| [Claude Squad](https://github.com/smtg-ai/claude-squad) | — | A diff per session | Sessions run in tmux | — | In your terminal, on tmux |
| [Claude Code checkpoints](https://code.claude.com/docs/en/checkpointing) | Claude's own file edits; a file only shell commands changed isn't tracked | — | n/a | n/a | Inside Claude Code |

A dash means the tool's own docs don't describe it, as of December 2026. The sources:
Herdr's [home page](https://herdr.dev) and [herdr-core's README](https://github.com/herdrdev/herdr-core),
the Herdr TUI's docs on [session state](https://herdr.dev/tui/docs/session-state/) and
[agents](https://herdr.dev/tui/docs/agents/), the
[tmux manual](https://man7.org/linux/man-pages/man1/tmux.1.html), cmux's and Claude
Squad's READMEs, Claude Code's
[checkpointing docs](https://code.claude.com/docs/en/checkpointing), and
[areweosc7501yet.com](https://areweosc7501yet.com/) for OSC 7501. Each of them does
things Odnu doesn't: Herdr's desktop and phone apps, the Herdr TUI's plugins, cmux's
built-in browser, Claude Squad's commit and push, and Claude Code's rewinding of the
conversation as well as the code. Odnu is meant to sit beside Herdr and tmux, not to
replace them.

## Documentation

- [Install](https://odnu.dev/docs/install.html) and the
  [quick start](https://odnu.dev/docs/quick-start.html): the TUI, its keys, the board,
  splits and scrollback.
- [Review](https://odnu.dev/docs/review.html): turns, keeping and undoing,
  [worktrees](https://odnu.dev/docs/worktrees.html),
  [a second opinion](https://odnu.dev/docs/second-opinion.html) and
  [a reviewer agent](https://odnu.dev/docs/reviewer-agent.html).
- [Agents in Docker Sandboxes](https://odnu.dev/docs/sandboxes.html):
  `odnu run --sandbox` starts an agent in its own virtual machine, with its status,
  turns and what each turn ran.
- [Driving it from agents and scripts](https://odnu.dev/docs/agents-and-scripts.html),
  with [an agent skill](https://odnu.dev/docs/agent-skill.html),
  [building on the API](https://odnu.dev/docs/api.html),
  [notifications](https://odnu.dev/docs/notifications.html),
  [services](https://odnu.dev/docs/services.html) and
  [other machines](https://odnu.dev/docs/other-machines.html).
- [Why it is built this way](https://odnu.dev/docs/design.html),
  [the protocol](https://odnu.dev/docs/protocol.html),
  [what is tested](https://odnu.dev/docs/testing.html) and
  [what isn't done yet](https://odnu.dev/docs/not-yet.html).
- [The blog](https://odnu.dev/blog/): what we're building into Odnu, and why.

The docs are written in [`docs/src`](docs/src) and published to odnu.dev from `main`.

## Layout

| File | What |
|---|---|
| `src/status.rs` | OSC 7501: parsing, records, lifetime rules |
| `src/ledger.rs` | Turn snapshots, diffs and restores with git plumbing |
| `src/agentlog.rs` | What each turn ran, from the agent's own log: Claude Code's, Codex's or Gemini CLI's |
| `src/term.rs` | Screen model (vt100), query answers, the 7501 side channel |
| `src/visible.rs` | Text a program wrote, made safe to show: which characters are kept, dropped or marked, and what a terminal shows of output, read with [vtsift](https://github.com/odnudev/vtsift) |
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
| `src/termaxa.rs` | Termaxa, offered: its version, its plugin or a hook already running it, the hooks file, the stored answer, the question |
| `src/cli.rs`, `src/tui.rs` | The two clients |
| `src/tui/board.rs` | The board: terminals by project and by what they need, in plain words |
| `src/far.rs` | The other machines, followed by the TUI, `odnu events --all` and notifications: a connection to each, their ids named `NAME:ID` |
| `src/tui/panes.rs` | Splits: how the panes divide the screen |
| `scripts/real-agent-trial.py` | Runs a real agent inside Odnu and checks its turns against the disk |
| `scripts/demo/` | The session on odnu.dev and in the demo video: a small project and a stand-in agent whose second turn breaks it, run by `session.sh`, and filmed in the TUI by `film/` |
| `docker/` | Linux image with Odnu and Claude Code, for the trial (works from Windows and macOS) |
| `tests/osc7501/` | termstate's conformance cases for OSC 7501 (MIT), which `src/status.rs` runs |
| `examples/` | Stand-in agents (one keeps a session log like Claude Code's, one a log like Codex's or Gemini CLI's, one reports nothing, one reviews the others), a stand-in review command, an example service, and in `api/` a small client for the protocol with programs built on it |
| `.github/workflows/` | CI on every change, on Linux and macOS, and the release: tests, then the static Linux binary and the macOS ones on GitHub. Each night, the friction trial, and `Cargo.lock` against RustSec advisories. odnu.dev, its docs and its blog, published from `site/`, `docs/` and `blog/` |
| `install.sh` | The one-line install: the latest release's binary for this machine, checked against the release's `SHA256SUMS`, into `~/.local/bin` |
| `site/` | odnu.dev's home page, its icons and the logo, `.well-known/security.txt`, and in `replays/` pages made by `odnu replay` that the blog links to, served by GitHub Pages with `install.sh` and the docs beside it |
| `blog/` | The blog at odnu.dev/blog: a Markdown file for each post, its pictures and video, and how to write one |
| `docs/` | The docs at odnu.dev/docs, written in `docs/src` and built with mdBook; the protocol (`PROTOCOL.md`); the trials' reports, and in `trials/termaxa-wildcard/` a proof run as it ran, with `setup.sh` to run it again |
| `scripts/site/` | Builds odnu.dev (the page, the docs, the blog and its feed, a sitemap) and checks every link inside it, and that `security.txt` hasn't run out |
| `RELEASING.md` | How a release is cut, checked and published |
| `AGENTS.md` | For agents working on Odnu itself: how it's built, tested and checked |
| `skills/odnu/` | The agent skill: how an agent checks and undoes its turns, and drives other agents, with `odnu` |

## Help

Stuck, or found a bug? Write to [support@odnu.dev](mailto:support@odnu.dev), or open an
[issue](https://github.com/odnudev/odnu/issues). Report a vulnerability as
[SECURITY.md](SECURITY.md) says, or to [security@odnu.dev](mailto:security@odnu.dev).
Anything else goes to the founder, at [founder@odnu.dev](mailto:founder@odnu.dev).

## License

MIT OR Apache-2.0.
