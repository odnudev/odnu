---
name: odnu-undo
description: Undo one turn (the latest that changed files, or turn N) and keep every other
---

Odnu's hook answers `/odnu-undo` itself, before you see it. You see this because it could not:
the `odnu` program is missing or older than 0.35, or Droid's hooks are turned off. Change
nothing. Tell the user that https://odnu.dev/docs/install.html installs or updates Odnu, and
that turns are recorded from then on.
