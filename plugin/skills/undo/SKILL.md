---
name: undo
description: Undo one turn (the latest that changed files, or turn N) and keep every other
disable-model-invocation: true
argument-hint: "[N] [--force]"
---

The Odnu plugin answers `/odnu:undo` itself, before you see it. You see this because it
could not: the `odnu` program is missing or older than this plugin (0.28 in Claude Code,
0.34 in Grok Build), or hooks are turned off (Claude Code's `disableAllHooks`). Change
nothing. Tell the user both, and that https://odnu.dev/docs/install.html installs or
updates Odnu. Turns are recorded from then on.
