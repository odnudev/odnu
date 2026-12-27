---
name: redo
description: Bring back a turn you undid (the latest, or turn N)
---

Odnu's hook answers `$odnu:redo` itself, before you see it. You see this because it could not:
Codex wasn't told to trust the plugin's hooks, or the `odnu` program is missing or older than
0.30. Change nothing. Tell the user to start Codex again and choose "Trust all and continue",
and that https://odnu.dev/docs/install.html installs or updates Odnu. Turns are recorded from
then on.
