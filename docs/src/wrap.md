# Alongside Herdr, tmux, or any terminal

Keep the multiplexer you use. `odnu wrap` records an agent that runs in a tmux
pane, a Herdr pane or a plain window, with the same status, attention and review
queue as Odnu's own terminals:

```sh
# in a tmux pane, a Herdr pane, or any terminal
odnu wrap -- claude
```

For [Claude Code](claude-code.md), [Codex](codex.md), [Copilot CLI](copilot.md),
[Grok Build](grok.md), [Antigravity CLI](antigravity.md), [OpenCode](opencode.md) and
[Droid](droid.md) there's also a plugin: their turns are recorded in any window, without
starting them through `odnu wrap`. What `odnu wrap` adds is the agent's screen and keyboard: you can watch it and
type to it from Odnu and from your phone.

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
- **It goes by the agent's name.** The Herdr TUI picks the agent in a pane by the
  name of the pane's program, so on Linux the wrapper takes the agent's name
  (`claude`). The TUI then tracks it as it would without Odnu. The full command line
  still says `odnu wrap`. Herdr's core, `hc`, goes by the agent's own reports
  instead: it names the agent by the app they give, and a program that reports
  nothing by its command, `odnu`.
- **An agent's own status reaches Herdr too.** Herdr's core reads OSC 7501, and so do
  the TUI's previews since Dec 5, 2026: an agent that reports its status is shown as
  it reports, not by its screen. The reports pass through `odnu wrap` like every
  other byte.
- **It never gets in the agent's way:**
  - With no server to reach, the agent runs anyway, with a one-line note.
  - Inside one of Odnu's own terminals, it runs directly, since that terminal
    already records it.
  - If the server goes away mid-run, the agent carries on.
  - When the pane closes, the agent gets the hangup a terminal would give it. If the
    wrapper itself is killed, Odnu records a hangup and closes the open turn.

In Herdr's core, a template starts an agent by name with its task. Save this as
`~/.config/herdr-core/templates/odnu-claude.md`, and every Claude Code you start with
it is recorded by Odnu:

```markdown
---
description: Claude Code, with its turns recorded by Odnu
command: odnu wrap -- claude
---
```

```sh
hc run --bg --name fix --cwd ~/code/app odnu-claude "Fix the failing test"
```

Herdr sends the task once Claude Code's first status report comes through the
wrapper, as it would without Odnu. For an agent that reports no status, add
`ready: quiet`, and Herdr waits for its output to settle instead.

Tested in tmux with Claude Code 2.1.332, with prompts typed into the pane: every
prompt became one turn with the right files, and `odnu send`, resizing and closing
the pane all came through (42 of 42 checks, [report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-tmux-claude-code-2.1.332.md)).
And again on WSL with Claude Code 2.1.353 and tmux 3.4 (7 of 7,
[report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-wsl-claude-code-2.1.353.md)).
And in the Herdr TUI 0.9.5: it saw each wrapped pane as Claude Code and showed it idle
after every turn, while Odnu recorded the same turns (50 of 50 checks,
[report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-herdr-claude-code-2.1.332.md)). With its interface
attached and the prompts typed through it, its sidebar showed each agent at rest after
every turn, and resizing its window reached both agents and Odnu (57 of 57,
[report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-herdr-interface-claude-code-2.1.332.md)).

And in Herdr's core, `hc` 0.1.23, with Claude Code 2.1.353 on WSL: Odnu and `hc` both
got Claude Code's status (`hc send --wait` ended when it said done), Odnu recorded each
task as one turn with the file it wrote, `odnu send` reached it and both counted the
turn, `odnu undo` put its files back, and `hc kill` ended it for both (6 of 6,
[report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-wsl-claude-code-2.1.353.md)).
The same by hand with the stand-in, which also showed the status probe answered first
(7 of 7, [report](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-herdr-core-0.1.23.md)).
Started from a template like the one above, the stand-in got its task once its first
report came through, and Odnu recorded the task as one turn.
