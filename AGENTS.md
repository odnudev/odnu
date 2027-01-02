# AGENTS.md

Odnu is a runtime for coding agents. A headless server keeps each program in a
terminal that outlives the server, reads each agent's status from OSC 7501, and
records every agent turn as a diff that can be kept, undone or redone. The TUI
(`odnu ui`) and the CLI are both clients of the server's JSON-RPC API.

This file is for agents changing Odnu itself. An agent that wants to use Odnu, to
check and undo its turns or to run other agents, has a skill for that:
[`skills/odnu/SKILL.md`](skills/odnu/SKILL.md).

## Where things are

- `src/server.rs`: terminals, holders, supervision, the turn ledger and the API.
  `src/ledger.rs` takes the snapshots, as git trees from a private index, so the
  repository's own index, HEAD and refs are never touched. `src/status.rs` is OSC 7501.
- `src/proto.rs`: the wire types, and the lists of methods and features. The CLI
  (`src/cli.rs`) and the TUI (`src/tui.rs`) share the client in `src/client.rs`.
- `tests/e2e.rs`: end-to-end tests against a real server, on Unix; `tests/windows.rs`, on
  Windows. Unit tests sit in each module.
- `src/phone.rs` and `src/phone/`: the page for a phone (`odnu phone`), a client of the
  server like the others, and in `src/phone/page/` its files, which go into the program.
- `examples/`: stand-in agents for tests and trials. `fake-claude.py` keeps a session
  log like Claude Code's.
- `docs/src`: the docs at <https://odnu.dev/docs>. `docs/PROTOCOL.md`: the API.
- `site/` and `scripts/site/`: odnu.dev and how it's built. `blog/`: the blog at
  <https://odnu.dev/blog/>, and how to write a post (`blog/README.md`).
- [Every file](#every-file), below, names the rest, and `docs/src/design.md` says why
  Odnu is built the way it is.

## Building and testing

- Rust stable, at least 1.88 (`rust-version` in `Cargo.toml`).
- `cargo test --release` runs the unit tests and the end-to-end tests. They need `git`,
  `python3` and `tmux`. Three act as another user, which needs root; without it they
  pass at once.
- One test: `cargo test --release --test e2e NAME -- --exact`.
- On Windows, `cargo test --release` runs the unit tests and `tests/windows.rs`, which need
  `git`. Odnu's own terminals run there in pseudo consoles (`src/conpty.rs`), and `odnu ui`
  in a console set up as a terminal (`ConsoleModes` and `Keys` in `src/sys.rs`). The
  phone's page runs there too: `odnu phone` finds Tailscale on `PATH` with the endings
  Windows runs, or where its installer puts it.
  `pwsh tests/windows-install.ps1 PATH\TO\odnu.exe` tries `install.ps1` in Windows
  PowerShell and PowerShell 7; it puts a folder of its own on the user's `PATH` while
  it runs.
- `node --test tests/phone/*.test.mjs` tests how the phone's page draws a terminal, and
  what it shows of a message while it isn't open. `python3 tests/phone/browsers.py` uses
  the page as a thumb does, in Chromium and in WebKit, Safari's engine; the file says what
  it needs. A change to the page comes with its test there.
- `claude plugin test plugin` tests what the Claude Code plugin draws, and what a click does,
  in Claude Code's own test kit: no session, no sign-in. `claude --plugin-dir plugin` tries it
  in a real one, which loads every change as it is saved. `python3 tests/claude-code/plugin.py`
  has the real Claude Code take the plugin, with a stand-in for the model: its hooks record a
  turn, and its MCP server answers. It runs on Windows too, where the hooks need Git Bash.
- `python3 tests/codex/plugin.py` has the real Codex take the Codex plugin and work with it,
  with a stand-in for the model: no sign-in. `python3 tests/copilot/plugin.py` does the same
  with the real Copilot CLI and the Copilot CLI plugin, `python3 tests/grok/plugin.py`
  with the real Grok Build and the plugin, which Grok takes as Claude Code's,
  `python3 tests/antigravity/plugin.py` with the real Antigravity CLI and its plugin, which
  `tests/antigravity/install.sh` downloads and checks, `python3 tests/opencode/plugin.py`
  with the real OpenCode and its plugin, in a tmux of its own for its window, and
  `python3 tests/droid/plugin.py` with the real Droid's `droid exec` and its plugin.
- The tests start a server of their own, in folders of their own (`ODNU_RUNTIME_DIR`,
  `ODNU_STATE_DIR`, `ODNU_CONFIG`), and they clear `ODNU_SOCKET` and `ODNU_TERMINAL_ID`,
  so running them inside Odnu never touches the server you run under. Anything else that
  starts a server does the same, and stops it with `odnu server stop --kill`: terminals
  outlive their server, and the next server in that state folder would take them over.
- Leave the user's own server alone: don't stop, restart or upgrade it.

## Before a pull request

CI runs these on every change. Clippy and the tests also run for the static musl build
and on macOS.

```sh
cargo fmt --all -- --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --release --locked
cargo +1.88 check --locked --all-targets   # with Rust 1.88 installed
cargo clippy --release --locked --all-targets --target x86_64-pc-windows-gnu -- -D warnings   # with mingw-w64: what Windows builds
cargo package --locked --target-dir target/crate
shellcheck install.sh scripts/demo/*.sh scripts/demo/film/*.sh scripts/site/*.sh plugin/scripts/*.sh plugin/scripts/mcp codex-plugin/scripts/*.sh copilot-plugin/scripts/*.sh tests/antigravity/install.sh
claude plugin validate --strict plugin && claude plugin test plugin   # with Claude Code installed
python3 tests/claude-code/plugin.py   # with Claude Code installed, after cargo build --release
python3 tests/codex/plugin.py   # with Codex installed
python3 tests/copilot/plugin.py   # with Copilot CLI installed
python3 tests/grok/plugin.py   # with Grok Build installed
python3 tests/antigravity/plugin.py   # with Antigravity CLI installed (tests/antigravity/install.sh)
python3 tests/opencode/plugin.py   # with OpenCode installed (npm install --global opencode-ai@1.19.6)
python3 tests/droid/plugin.py   # with Droid installed (npm install --global droid@1.44.1)
```

When `site/`, `docs/`, `blog/` or `scripts/site/` change, build the site and check its
links. The blog needs Python-Markdown, at the version and hash pinned in
`scripts/site/requirements.txt`:

```sh
python3 -m venv /tmp/site-venv && . /tmp/site-venv/bin/activate
pip install --require-hashes -r scripts/site/requirements.txt
sh scripts/site/fetch-mdbook.sh /tmp/mdbook
MDBOOK=/tmp/mdbook/mdbook sh scripts/site/build.sh /tmp/site
python3 scripts/site/check-links.py /tmp/site
```

For Python, `ruff check` and `ruff format --check`. For workflows, `actionlint`. For
PowerShell, PSScriptAnalyzer, with the settings the Windows job in
`.github/workflows/ci.yml` gives it.

## Rules that came from real failures

- **Tests wait for a state, never for a time.** `Server::eventually` polls a condition
  until it holds. Wait for what the program itself shows, and hold a stand-in agent at a
  gate (`[await PATH]` in `examples/fake-claude.py`) instead of sleeping. Sleeps pass
  for weeks, then fail on a busy CI runner.
- **Prove a race before fixing it.** Widen the gap on purpose, with a sleep in the
  program, until the test fails every time. Fix it with the gap still wide, then take
  the sleep out.
- In `eventually`, return `Some(what you saw)` while still waiting, errors included.
  `None` means done, so `.ok()?` would count an error as success.
- Screen text holds multi-byte characters such as `◆`, `─` and `▌`: index it with
  `chars()`, never by bytes.
- A process a test starts inherits the test's output. Send its output elsewhere, and
  kill it when the test ends.
- **`cargo package` gets a folder of its own,** as above. It builds from a copy of the
  sources, and in `target/` itself cargo goes by that copy from then on: what you edit
  next isn't built, and the end-to-end tests run the old program (cargo 1.100).
- A new Rust release brings new lints: after updating the toolchain, run clippy again.
- Read a scripted rename's diff line by line before committing it.

## How Odnu is built

- Status comes from what programs report (OSC 7501, or `status.report` from tools),
  never from reading an agent's screen. A program that reports nothing gets inferred
  activity, labelled as inferred.
- What's particular to one agent stays at the edge, in `src/agentlog.rs`, not in the
  core.
- The API grows without breaking: unknown fields are ignored, and new abilities are
  announced in `hello`. A new method goes into `src/proto.rs` and `docs/PROTOCOL.md`.
- Stopping, crashing or upgrading the server must never cost a running program or the
  turn it is in.
- No new dependency without a reason, given in the pull request. `Cargo.lock` is
  checked against RustSec advisories every night.
- `.github/readme/` holds the README's first half, down to the quick start, in other
  languages. A change there goes into each of them.
- Files that aren't part of the crate go in the `exclude` list in `Cargo.toml`.

## Docs and words

- A change in behaviour comes with its docs in the same pull request: `docs/src` for
  people, `docs/PROTOCOL.md` for the API.
- Write plainly, in short sentences: what happened, and what to do next. Numbers and
  names, not adjectives. The TUI's and the CLI's messages follow the same rule.
- Commit subjects and pull request titles say what changes, as a plain sentence, with
  no `feat:`-style prefix.
- The counts in `docs/src/design.md` and `docs/src/testing.md` are updated at each
  release (`RELEASING.md`), not in every pull request.

## Every file

| File | What |
|---|---|
| `src/status.rs` | OSC 7501: parsing, records, lifetime rules |
| `src/ledger.rs` | Turn snapshots, diffs and restores with git plumbing |
| `src/agentlog.rs` | What each turn ran, from the agent's own log: Claude Code's, Codex's, Gemini CLI's, Copilot CLI's, Grok Build's, Antigravity CLI's, whose times are whole seconds, or Droid's, which is Claude Code's in other entries; and for OpenCode, which keeps none, the one its plugin writes |
| `src/term.rs` | Screen model (vt100), query answers, the 7501 side channel; [vtsift](https://github.com/odnudev/vtsift) says where the parser stands |
| `src/visible.rs` | Text a program wrote, made safe to show: which characters are kept, dropped or marked, and what a terminal shows of output, read with [vtsift](https://github.com/odnudev/vtsift) |
| `src/sandbox.rs` | Agents in Docker Sandboxes: what `sbx` is asked for, the folders a sandbox shares, and Termaxa in there |
| `src/server.rs` | Terminals, PTYs, supervision, the turn ledger, the API |
| `src/server/outside.rs` | Agents in windows of their own: a terminal for each from what its hooks say (`agent.event`), followed by its process and its own files |
| `src/hook.rs` | `odnu hook claude-code`, `odnu hook codex`, `odnu hook copilot`, `odnu hook grok`, `odnu hook antigravity`, `odnu hook opencode` and `odnu hook droid`: an agent's events in Odnu's words, the plugins' commands, and what the agent is told of an undo |
| `src/mcp.rs` | `odnu mcp`: turns as tools, over the Model Context Protocol |
| `src/hold.rs` | Holders: keep each program's terminal open while servers come and go |
| `src/hold_windows.rs` | Holders on Windows, where a console can't be handed over: the holder carries its program's terminal to the server, over a named pipe |
| `src/conpty.rs` | A pseudo console on Windows: the terminal a program of Odnu's runs in there, and which program a name runs |
| `src/procs.rs` | Other processes on macOS: state, start, session and environment, which Linux reads from `/proc` |
| `src/sys.rs` | What Unix and Windows do differently: other processes, files only their owner reads, a program started apart from this one, the server's lock |
| `src/ipc.rs` | How the CLI and the server reach each other: a Unix socket, or on Windows a named pipe, only this user's at either end |
| `src/wrap_windows.rs` | `odnu wrap` on Windows, which records nothing yet: the program runs as it is |
| `src/proto.rs` | Wire types and compatibility rules |
| `src/supervise.rs` | Restart policies, services, login environment |
| `src/notify.rs` | Notifications: their words, the desktop's own tool to show them, and a command of yours |
| `src/click.rs` | Clicking a notification on WSL: what Windows is given to run, and the one window it shows in |
| `src/phone.rs`, `src/phone/` | The page for a phone: who gets in (`phone.rs`), requests (`http.rs`), which lines of a screen changed (`screen.rs`), notifications through the browser's push service (`push.rs`), and `odnu phone` with Tailscale and the code to scan (`setup.rs`). In `page/`, what the phone runs: nothing a terminal, a file or an agent says goes on it but as text, and a test reads it for that |
| `src/client.rs` | Client used by the CLI, the TUI and the phone's page |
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
| `.github/workflows/` | CI on every change, on Linux, macOS and Windows, and the release: tests, then the static Linux binary, the macOS ones and the Windows one on GitHub. Each night, the friction trial, and `Cargo.lock` against RustSec advisories. odnu.dev, its docs and its blog, published from `site/`, `docs/` and `blog/` |
| `install.sh` | The one-line install: the latest release's binary for this machine, checked against the release's `SHA256SUMS`, into `~/.local/bin` |
| `install.ps1` | The one-line install on Windows, in PowerShell: the latest release's `odnu.exe`, checked the same way, into `%USERPROFILE%\.local\bin`, and that folder on the user's `PATH` |
| `site/` | odnu.dev's home page, its icons and the logo, `.well-known/security.txt`, and in `replays/` pages made by `odnu replay` that the blog links to, served by GitHub Pages with `install.sh`, `install.ps1` and the docs beside them |
| `blog/` | The blog at odnu.dev/blog: a Markdown file for each post, its pictures and video, and how to write one |
| `docs/` | The docs at odnu.dev/docs, written in `docs/src` and built with mdBook; the protocol (`PROTOCOL.md`); the trials' reports, and in `trials/termaxa-wildcard/` a proof run as it ran, with `setup.sh` to run it again |
| `scripts/site/` | Builds odnu.dev (the page, the docs, the blog and its feed, a sitemap) and checks every link inside it, and that `security.txt` hasn't run out |
| `.github/CONTRIBUTING.md`, `.github/CODE_OF_CONDUCT.md` | How to help with Odnu, and how people treat each other here |
| `RELEASING.md` | How a release is cut, checked and published |
| `AGENTS.md` | For agents working on Odnu itself: how it's built, tested and checked |
| `skills/odnu/` | The agent skill: how an agent checks and undoes its turns, and drives other agents, with `odnu` |
| `plugin/`, `.claude-plugin/` | Odnu's plugin for Claude Code: its hooks, their scripts, its commands and the MCP server (`scripts/mcp`, and `scripts/mcp.cmd` that Claude Code finds by that name on Windows), with a copy of the agent skill (a test keeps the two the same), and the marketplace file that lists it. `plugin/hooks/*.js` is the module Claude Code runs: the Undo at the end of a turn, the pane, and the commands' answers, with its tests in `plugin/tests/`. Grok Build takes the plugin too, from the marketplace file or from Claude Code's plugins, and reads its own manifest first: `plugin/.grok-plugin/plugin.json` gives it the hooks in `plugin/grok/hooks.json`, each `odnu hook grok` run with no shell, kept apart from `plugin/hooks/odnu.js` |
| `codex-plugin/`, `.agents/plugins/` | Odnu's plugin for Codex: its hooks, two scripts and a `.cmd` for each that Codex runs on Windows, three entries for its menu, and the marketplace file that lists it (Codex reads that one before Claude Code's). Codex takes it from `main` and updates it as it starts, and asks each person to trust its hooks again when any file in it has changed. So change it only for a reason, with a new version in its `plugin.json`, and so that it works with the Odnu that is released: what can be in `src/hook.rs` goes there |
| `tests/codex/` | The Codex plugin in the real Codex, with a stand-in for the model |
| `copilot-plugin/`, `.github/plugin/` | Odnu's plugin for Copilot CLI: its hooks, by Claude Code's names, which run one script, or `odnu.exe` in PowerShell on Windows, and three skills that are commands in Copilot's menu; and the marketplace file that lists it, which Copilot CLI reads before Claude Code's. Copilot hands a skill on to its model as the skill's text, and the hook knows it by the line that names it (`/odnu:undo $ARGUMENTS`): keep that line |
| `tests/copilot/` | The Copilot CLI plugin in the real Copilot CLI, with a stand-in for the model |
| `antigravity-plugin/` | Odnu's plugin for Antigravity CLI: its manifest, its hooks file at the plugin's root (where Antigravity reads it, in its own format), which runs `odnu hook antigravity`, and three skills that are commands in Antigravity's menu. Antigravity installs it from its folder on GitHub. It has a version of its own, new whenever its files change |
| `tests/antigravity/` | The Antigravity CLI plugin in the real Antigravity CLI, with a stand-in for the Gemini API, and Antigravity in a terminal of Odnu's own with no plugin; and `install.sh`, which downloads the Antigravity CLI the tests run and checks it |
| `opencode-plugin/` | Odnu's plugin for OpenCode, a package with two halves: `server.js` runs with OpenCode's server, tells `odnu hook opencode` what happens and writes down what each turn ran, and `tui.js` runs in its window, with the three commands in its menu and their answers; `odnu.js` is what they share. Each release packs it as `opencode-odnu.tgz`, which OpenCode takes from the latest release, so its version is Odnu's. OpenCode draws no message over one it showed on another screen: `tui.js` lets the old one go first |
| `tests/opencode/` | The OpenCode plugin in the real OpenCode, with a stand-in for the model, in its window in tmux and with `opencode run` |
| `droid-plugin/`, `.factory-plugin/` | Odnu's plugin for Droid: its manifest, its hooks file, which runs `odnu hook droid` with no shell, and three skills that are commands in Droid's menu, `/odnu-undo` and the others, as Droid gives a plugin's skills no prefix; and the marketplace file that lists it, which Droid reads before Claude Code's. Droid runs every hook in a plugin it takes, hooks/hooks.json and the manifest's alike, and warns of an event it doesn't have each time it starts: give it none. It has a version of its own, new whenever its files change |
| `tests/droid/` | The Droid plugin in the real Droid, with `droid exec` and a stand-in for the model: Droid's own window needs a Factory account |
| `tests/grok/` | The plugin in the real Grok Build, with a stand-in for the model, and Grok in a terminal of Odnu's own with no plugin |
| `tests/claude-code/` | The Claude Code plugin in the real Claude Code, with a stand-in for the model, on Linux and on Windows |
| `tests/windows.rs` | Odnu on Windows, end to end: the server on its named pipe, programs in terminals of its own, agents in windows of their own through their hooks, and the phone's page with a stand-in Tailscale |
| `tests/windows-install.ps1` | `install.ps1` in Windows PowerShell 5.1 and PowerShell 7, from a copy of a release served on the machine |

## Security

Report a vulnerability as `SECURITY.md` says. Never commit credentials or tokens.
