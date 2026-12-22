# Contributing to Odnu

Thank you for helping. A bug report, a corrected sentence or a translation fix counts as
much as code.

## Ways to help

- **Report a bug** in an [issue](https://github.com/odnudev/odnu/issues): what you ran,
  what you expected and what happened, with `odnu --version`, your system, and the
  agent and its version. Look through a log for keys and private code before you paste it.
- **Suggest a change** in an issue. Say what you were trying to do when you missed it.
- **Correct a translation** of the README. They are in [`.github/readme/`](readme/), and
  one word is enough.
- **Fix the docs.** They are in [`docs/src`](../docs/src).
- **Send code.** For anything larger than a small fix, open an issue first, so nobody
  builds something that doesn't fit.

Don't open an issue for a vulnerability. Report it as [SECURITY.md](../SECURITY.md) says.

## Building and testing

You need Rust 1.88 or newer, and `git`, `python3` and `tmux` for the tests.

```sh
git clone https://github.com/odnudev/odnu && cd odnu
cargo build
cargo test --release --locked
```

The tests start a server of their own and leave the Odnu you use alone. Before you open
a pull request, also run:

```sh
cargo fmt --all -- --check
cargo clippy --release --locked --all-targets -- -D warnings
```

[AGENTS.md](../AGENTS.md) has the rest: where things are in the source, every check CI
runs, how to build the site, and the rules that came from real failures. It's written for
agents and reads just as well for people.

## Pull requests

- Keep each one to one change. It lands on `main` as a single commit.
- Title it with what changes, as a plain sentence: "A turn's prompt is the line sent last
  before it", with no `feat:` in front.
- Say why, and how you tested it.
- A change in behaviour comes with a test and its docs.
- A new dependency needs a reason.

## Using a coding agent

You're welcome to. Odnu is built with them too. Read and understand what you send, run
the tests yourself, and be ready to answer questions about it. Say in the pull request
if an agent wrote most of it.

## License

Odnu is licensed under MIT OR Apache-2.0. Unless you say otherwise, what you send in for
inclusion is under the same two licenses, with no further terms.

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md).
