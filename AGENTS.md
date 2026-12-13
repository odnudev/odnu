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
- `tests/e2e.rs`: end-to-end tests against a real server. Unit tests sit in each module.
- `examples/`: stand-in agents for tests and trials. `fake-claude.py` keeps a session
  log like Claude Code's.
- `docs/src`: the docs at <https://odnu.dev/docs>. `docs/PROTOCOL.md`: the API.
- `site/` and `scripts/site/`: odnu.dev and how it's built. `blog/`: the blog at
  <https://odnu.dev/blog/>, and how to write a post (`blog/README.md`).
- The README's Layout table names every other file, and `docs/src/design.md` says why
  Odnu is built the way it is.

## Building and testing

- Rust stable, at least 1.88 (`rust-version` in `Cargo.toml`).
- `cargo test --release` runs the unit tests and the end-to-end tests. They need `git`,
  `python3` and `tmux`. Three act as another user, which needs root; without it they
  pass at once.
- One test: `cargo test --release --test e2e NAME -- --exact`.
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
cargo package --locked
shellcheck install.sh scripts/demo/*.sh scripts/demo/film/*.sh scripts/site/*.sh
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

For Python, `ruff check` and `ruff format --check`. For workflows, `actionlint`.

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

## Security

Report a vulnerability as `SECURITY.md` says. Never commit credentials or tokens.
