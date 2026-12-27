---
name: undo
description: Undo one turn (the latest that changed files, or turn N) and keep every other
---

Odnu's hook answers `$odnu:undo` itself, before you see it. You see this because it could not:
Codex wasn't told to trust the plugin's hooks, or the `odnu` program is missing or older than
0.30. Change nothing. Tell the user to start Codex again and choose "Trust all and continue",
and that https://odnu.dev/docs/install.html installs or updates Odnu. Turns are recorded from
then on.
