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

Start with [Install](install.md) and the [Quick start](quick-start.md). To stay where you
work now, there are plugins for [Claude Code](claude-code.md), [Codex](codex.md),
[Copilot CLI](copilot.md), [Grok Build](grok.md), [Antigravity CLI](antigravity.md),
[OpenCode](opencode.md) and [Droid](droid.md), which record their turns in any window,
and [`odnu wrap`](wrap.md) for any agent in a tmux or Herdr pane. The site is [odnu.dev](https://odnu.dev).

Stuck, or found a bug? Write to [support@odnu.dev](mailto:support@odnu.dev), or open an
[issue](https://github.com/odnudev/odnu/issues). A vulnerability goes to
[security@odnu.dev](mailto:security@odnu.dev), or privately through
[GitHub](https://github.com/odnudev/odnu/security/advisories/new).
