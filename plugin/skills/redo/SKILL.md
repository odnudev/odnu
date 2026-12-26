---
name: redo
description: Bring back a turn that was undone (the latest, or turn N)
disable-model-invocation: true
argument-hint: "[N] [--force]"
---

The Odnu plugin answers `/odnu:redo` itself, before you see it. You see this because it
could not: the `odnu` program is missing, or older than 0.28. Change nothing. Tell the
user to install or update it (https://odnu.dev/docs/install.html), and that turns are
recorded from then on.
