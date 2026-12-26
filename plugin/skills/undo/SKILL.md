---
name: undo
description: Undo one turn (the latest that changed files, or turn N) and keep every other
disable-model-invocation: true
argument-hint: "[N] [--force]"
---

The Odnu plugin answers `/odnu:undo` itself, before you see it. You see this because it
could not: the `odnu` program is missing, or older than 0.28. Change nothing. Tell the
user to install or update it (https://odnu.dev/docs/install.html), and that turns are
recorded from then on.
