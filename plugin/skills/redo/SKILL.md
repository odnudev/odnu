---
name: redo
description: Bring back a turn that was undone (the latest, or turn N)
disable-model-invocation: true
argument-hint: "[N] [--force]"
---

The Odnu plugin answers `/odnu:redo` itself, before you see it. You see this because it
could not: the `odnu` program is missing or older than this plugin (0.28 in Claude Code,
0.34 in Grok Build), or hooks are turned off (Claude Code's `disableAllHooks`). Change
nothing. Tell the user both, and that https://odnu.dev/docs/install.html installs or
updates Odnu. Turns are recorded from then on.
