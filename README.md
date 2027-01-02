<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="site/logo-dark.svg">
    <img src="site/logo-light.svg" alt="Odnu" width="224" height="45">
  </picture>
</h1>

<h3 align="center">Execution infrastructure for AI coding agents.</h3>

<p align="center">
  One integration to run, observe, review, and recover agent executions.
</p>

<p align="center">
  <a href="https://crates.io/crates/odnu"><img src="https://img.shields.io/crates/v/odnu?color=FFB547&amp;label=crates.io" alt="Version on crates.io"></a>
  <a href="https://github.com/odnudev/odnu/actions/workflows/ci.yml"><img src="https://github.com/odnudev/odnu/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI on main"></a>
  <a href="https://odnu.dev/docs/"><img src="https://img.shields.io/badge/docs-odnu.dev-FFB547" alt="Docs at odnu.dev"></a>
  <img src="https://img.shields.io/badge/runs_on-Linux_%7C_macOS_%7C_Windows-555" alt="Runs on Linux, macOS and Windows">
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT_or_Apache--2.0-555" alt="License: MIT or Apache-2.0"></a>
</p>

<p align="center">
  <a href="https://odnu.dev">Website</a> ·
  <a href="https://odnu.dev/docs/">Docs</a> ·
  <a href="https://odnu.dev/docs/quick-start.html">Quick start</a> ·
  <a href="https://odnu.dev/blog/">Blog</a> ·
  <a href="https://github.com/odnudev/odnu/releases">Releases</a> ·
  <a href="https://x.com/odnudev">X</a>
</p>

<p align="center">
  English ·
  <a href=".github/readme/README.zh-CN.md">简体中文</a> ·
  <a href=".github/readme/README.ja.md">日本語</a> ·
  <a href=".github/readme/README.ko.md">한국어</a> ·
  <a href=".github/readme/README.hi.md">हिन्दी</a> ·
  <a href=".github/readme/README.es.md">Español</a> ·
  <a href=".github/readme/README.pt-BR.md">Português (Brasil)</a> ·
  <a href=".github/readme/README.de.md">Deutsch</a> ·
  <a href=".github/readme/README.fr.md">Français</a>
</p>

https://github.com/user-attachments/assets/d1238a07-3dc0-4f05-8318-29e4c020a360

## Why Odnu

**A coding agent can do ten turns of good work and one bad one. Odnu lets you keep the
ten and undo the one.**

- **Every turn is recorded.** Odnu captures each agent turn as it ends: its prompt, file
  changes and commands. Shell edits count too, including changes made by subagents that
  ordinary agent checkpoints can miss.
- **Undo one turn, not the session.** Each turn is its own diff. Undo restores just that
  turn's files, without disturbing other work. If you've edited one of them since, Odnu
  touches nothing.
- **One review queue for every agent.** Claude Code, Codex and Gemini CLI, together in
  one place. Every turn has its prompt, diff, commands and your verdict. Review work
  across agents without switching between their histories.
- **Your agents keep running.** Close the terminal, restart Odnu, upgrade it, or recover
  from a crash. Your running agents and their sessions persist.
- **Know which agent needs you.** Agents report their own status through OSC 7501 where
  supported. Odnu infers status for agents that don't. Get notified, and review, Keep or
  Undo from your phone with `odnu phone`, over your own private network.
  [How](https://odnu.dev/docs/phone.html).
- **Fits the way you already work.** Keep tmux or Herdr. Use `odnu wrap -- claude` to
  record turns inside any pane without changing its screen
  ([how](https://odnu.dev/docs/wrap.html)). Use the Claude Code and Codex plugins to get
  turn-level Undo directly in your agent ([Claude Code](https://odnu.dev/docs/claude-code.html),
  [Codex](https://odnu.dev/docs/codex.html)). Run in a
  [Docker Sandbox](https://odnu.dev/docs/sandboxes.html) when you need isolation.
- **Your repository stays yours.** Odnu stores snapshots as Git trees under its own ref.
  Your branches, HEAD, index and working-tree state remain untouched.

## Undo, inside Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode and Droid

![Claude Code in a terminal. Three turns each end with the files they changed and an Undo button, and a pane beside the conversation shows the diff of the second.](docs/src/claude-code.png)

With [Odnu's plugin](https://odnu.dev/docs/claude-code.html), each turn that changed files
ends with an Undo, in the Claude Code you already use. One click takes back that turn, also
one you stopped midway, and keeps every other. [Install Odnu](#install), then send this in
Claude Code:

```text
/plugin install odnu --marketplace odnudev/odnu
```

In [Codex](https://odnu.dev/docs/codex.html), each such turn ends with the message that
takes it back, such as `odnu undo 3`:

```sh
codex plugin marketplace add odnudev/odnu && codex plugin add odnu@odnu
```

In [Copilot CLI](https://odnu.dev/docs/copilot.html), send `/odnu:undo` to take back the
latest turn that changed files, or `/odnu:turns` to list them:

```sh
copilot plugin marketplace add odnudev/odnu && copilot plugin install odnu@odnu
```

In [Grok Build](https://odnu.dev/docs/grok.html), which takes the plugin for Claude Code too,
`/odnu:undo` works the same way, and `/turns` lists the turns:

```sh
grok plugin marketplace add odnudev/odnu && grok plugin install odnu --trust
```

In [Antigravity CLI](https://odnu.dev/docs/antigravity.html), send `/odnu:undo` to take back
the latest turn that changed files, or `/odnu:turns` to list them:

```sh
agy plugin install https://github.com/odnudev/odnu/tree/main/antigravity-plugin
```

In [OpenCode](https://odnu.dev/docs/opencode.html), pick `/odnu:undo` in its menu to take
back the latest turn that changed files, or `/odnu:turns` to pick one:

```sh
opencode plugin https://github.com/odnudev/odnu/releases/latest/download/opencode-odnu.tgz --global
```

In [Droid](https://odnu.dev/docs/droid.html), send `/odnu-undo` to take back the latest
turn that changed files, or `/odnu-turns` to list them:

```sh
droid plugin marketplace add odnudev/odnu && droid plugin install odnu@odnu --scope user
```

## Undo, in a real run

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
stand-in agent.

## Install

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

For Linux on x86_64, WSL included, and macOS. The script checks the download against
the release's checksums and puts `odnu` in `~/.local/bin`: [read it first](install.sh).
On Windows, in PowerShell, this one does the same and puts `odnu` on your `PATH` too:
[read it first](install.ps1), and [what Odnu does on Windows so far](https://odnu.dev/docs/install.html#on-windows).

```powershell
irm https://odnu.dev/install.ps1 | iex
```

Or:

```sh
brew install odnudev/tap/odnu     # Homebrew on Linux and macOS
cargo install odnu --locked       # anywhere Rust builds
```

## Quick start

```sh
cd ~/code/my-project              # a git repository
odnu run -- claude                # or codex, gemini
```

Ask for something. When the turn ends, press Ctrl-b `v` to see its diff and keep or undo
it. Run `odnu` alone to come back to everything that's running.

| Keys | |
|---|---|
| Ctrl-b `v` | The review queue: `y` keeps a turn, `u` undoes it |
| Ctrl-b `a` | Jump to the next agent that needs you |
| Ctrl-b `b` | The board: every terminal, and what it needs |
| Ctrl-b `c` | A new shell |
| Ctrl-b `%` or `"` | Split side by side, or top and bottom |
| Ctrl-b `d` | Detach: everything keeps running |

The [quick start](https://odnu.dev/docs/quick-start.html) has the rest.

## How it compares

| | Undo one agent turn | Review across agents | When the tool itself restarts | Agent status | Where it runs |
|---|---|---|---|---|---|
| **Odnu** | Each agent's turns, shell edits included | One queue, with verdict notes | Agents keep running: each terminal has a holder process | Reported over OSC 7501, inferred when an agent reports nothing | Its own TUI in your terminal, `odnu wrap` inside tmux and Herdr, plugins for Claude Code and Codex in any window, and a page on your phone |
| [Herdr](https://herdr.dev), its app and core | — | — | Agents run in herdr-core, apart from the app, and keep running when the app quits or crashes and through `hc update` | Reported over OSC 7501; a program that reports nothing has none | Its app on macOS, Linux and Windows, its phone apps, or `hc` in your terminal |
| [Herdr TUI](https://herdr.dev/tui/) | — | — | Supported agents are relaunched and their sessions resumed; live handoff is experimental | Read from the screen, or reported by an integration | In your terminal |
| [tmux](https://github.com/tmux/tmux) | — | — | Sessions last while its server runs; `kill-server` destroys them | — | In your terminal |
| [cmux](https://github.com/manaflow-ai/cmux) | — | — | Layout and scrollback come back; running processes don't | Reported over OSC 7501 | Its own macOS app |
| [Claude Squad](https://github.com/smtg-ai/claude-squad) | — | A diff per session | Sessions run in tmux | — | In your terminal, on tmux |
| [Claude Code checkpoints](https://code.claude.com/docs/en/checkpointing) | Claude's own file edits; a file only shell commands changed isn't tracked | — | n/a | n/a | Inside Claude Code |

<details>
<summary>Sources, and what each of them does that Odnu doesn't</summary>

A dash means the tool's own docs don't describe it, as of December 2026. The sources:
Herdr's [home page](https://herdr.dev) and [herdr-core's README](https://github.com/herdrdev/herdr-core),
the Herdr TUI's docs on [session state](https://herdr.dev/tui/docs/session-state/) and
[agents](https://herdr.dev/tui/docs/agents/), the
[tmux manual](https://man7.org/linux/man-pages/man1/tmux.1.html), cmux's and Claude
Squad's READMEs, Claude Code's
[checkpointing docs](https://code.claude.com/docs/en/checkpointing), and
[areweosc7501yet.com](https://areweosc7501yet.com/) for OSC 7501. Each of them does
things Odnu doesn't: Herdr's desktop app and native phone apps, the Herdr TUI's plugins,
cmux's built-in browser, Claude Squad's commit and push, and Claude Code's rewinding of
the conversation as well as the code. Odnu is meant to sit beside Herdr and tmux, not to
replace them.

</details>

## Documentation

- [Install](https://odnu.dev/docs/install.html) and the
  [quick start](https://odnu.dev/docs/quick-start.html): the TUI, its keys, the board,
  splits and scrollback.
- [Review](https://odnu.dev/docs/review.html): turns, keeping and undoing,
  [worktrees](https://odnu.dev/docs/worktrees.html),
  [a second opinion](https://odnu.dev/docs/second-opinion.html) and
  [a reviewer agent](https://odnu.dev/docs/reviewer-agent.html).
- [Claude Code](https://odnu.dev/docs/claude-code.html) and
  [Codex](https://odnu.dev/docs/codex.html), in any window: the plugins, and Odnu's turns
  [as MCP tools](https://odnu.dev/docs/mcp.html) for any agent.
- [Agents in Docker Sandboxes](https://odnu.dev/docs/sandboxes.html):
  `odnu run --sandbox` starts an agent in its own virtual machine, with its status,
  turns and what each turn ran.
- [Driving it from agents and scripts](https://odnu.dev/docs/agents-and-scripts.html),
  with [an agent skill](https://odnu.dev/docs/agent-skill.html),
  [building on the API](https://odnu.dev/docs/api.html),
  [notifications](https://odnu.dev/docs/notifications.html),
  [your phone](https://odnu.dev/docs/phone.html),
  [services](https://odnu.dev/docs/services.html) and
  [other machines](https://odnu.dev/docs/other-machines.html).
- [Why it is built this way](https://odnu.dev/docs/design.html),
  [the protocol](https://odnu.dev/docs/protocol.html),
  [what is tested](https://odnu.dev/docs/testing.html) and
  [what isn't done yet](https://odnu.dev/docs/not-yet.html).
- [The blog](https://odnu.dev/blog/): what we're building into Odnu, and why.

The docs are written in [`docs/src`](docs/src) and published to odnu.dev from `main`.

## Help

Stuck, or found a bug? Write to [support@odnu.dev](mailto:support@odnu.dev), or open an
[issue](https://github.com/odnudev/odnu/issues). Report a vulnerability as
[SECURITY.md](SECURITY.md) says, or to [security@odnu.dev](mailto:security@odnu.dev).
Anything else goes to the founder, at [founder@odnu.dev](mailto:founder@odnu.dev).

## Contributing

Bug reports, docs, translations and code are all welcome.
[CONTRIBUTING.md](.github/CONTRIBUTING.md) says how to send them, and
[AGENTS.md](AGENTS.md) where things are in the source. Everyone taking part follows the
[code of conduct](.github/CODE_OF_CONDUCT.md).

## License

MIT OR Apache-2.0.
