# Agents in Docker Sandboxes

[Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) run an agent in a small
virtual machine that can reach only the folder you give it. `--sandbox` starts an
agent in one, in the folder it would have started in:

```sh
~/code/app$ odnu run --sandbox -- claude
~/code/app$ odnu run --sandbox=app-box -- codex
```

Odnu runs `sbx run` in the terminal for the agent you name, by the name `sbx` knows
it by (`claude`, `codex` and the others `sbx` installs), with the rest as the agent's
arguments. The sandbox is named for the agent and the folder (`claude-app-3f9a1c`),
so the next `odnu run --sandbox` there goes back to the same one, still signed in;
`--sandbox=NAME` names it yourself. The terminal is named for the agent, and labelled
`sandbox=NAME`. Started again (`odnu restart`), it goes back to its sandbox too. Odnu
0.25.0 failed there, with "already exists and can't be given new workspaces": 0.25.1
fixes that.

- **Its status comes through.** Claude Code's status reports travel in its output,
  through `sbx`, so the board and the review queue show it working, done or needing
  you.
- **Its turns come through, with their diffs, and undo works.** The sandbox shares
  the folder rather than copying it: the agent's edits land in the folder as it makes
  them, Odnu snapshots them on your side as usual, and undoing a turn puts the files
  back in the folder the sandbox works in.
- **What each turn ran comes through for Claude Code.** Claude Code keeps its session
  logs inside the sandbox, so Odnu shares one folder of its own with the sandbox, for
  those logs only: `~/.local/state/odnu/sandboxes/NAME/projects` is the sandbox's
  `/home/agent/.claude/projects`, and each turn reads the log that took its prompt.
  Claude Code's sign-in and settings stay inside. For other agents, what each turn
  ran doesn't come through yet: their logs stay inside.
- **The agent doesn't ask before it acts.** `sbx` starts Claude Code with its
  permission checks off, so the review queue is where you see what it did.
- **Termaxa watches there too,** if you said yes to it: see [below](#with-termaxa).

Before the first run, install `sbx`, sign in with a Docker account, and pick a network
policy, as Docker's [install guide](https://docs.docker.com/sandboxes-cli/install/)
says (on Ubuntu or WSL, your user needs to be in the `kvm` group). Claude Code in a
new sandbox asks you to sign in once: type `/login`, or store an API key first with
`sbx secret set anthropic`.

```sh
sbx login
sbx policy init balanced
```

`sbx ls` lists your sandboxes, and `sbx rm NAME` removes one; the folder keeps every
change. Odnu doesn't remove a sandbox: `odnu rm` leaves it for the next run.

- **Two at once in a folder.** `--sandbox` puts both in the one sandbox, and each turn
  still lists its own calls, from the log that took its prompt. A slash command isn't
  logged as it was typed: with both at work when one runs, its turn can list the
  other's. `--sandbox=NAME` gives the second a sandbox of its own; they share the
  folder either way.
- **A sandbox you made yourself.** `--sandbox=NAME` goes to one that is there, whoever
  made it, but `sbx` shares folders with a sandbox only when it makes it. In one made
  with a plain `sbx run`, what each turn ran doesn't come through: remove it with
  `sbx rm`, and let `--sandbox` make it.
- **By hand, without `--sandbox`,** `odnu run --name boxed -- sbx run --name
  app-claude claude` works too, without what each turn ran.

Tried on Dec 22, 2026 with `sbx` 0.57.0, on WSL (Ubuntu 24.04). By hand first, with
Claude Code 2.1.353: the board showed the agent as done, by its own report; a turn
that added a flag and its test showed as 2 files, +19, with the right diff; and
undoing it put both files back as they were. Then with `odnu run --sandbox -- claude`:
Odnu made the sandbox `claude-sbx-try-7a8edc` and named the terminal `claude`; after
`/login`, a turn that added a `--quiet` flag and its tests showed as 2 files, +38 -1;
and `odnu ran` listed the turn's three commands, the one that failed marked, from the
log in `~/.local/state/odnu/sandboxes/claude-sbx-try-7a8edc/projects`. A second
run there failed on Dec 24, as said above. With the fix, the same day, it went back to
that sandbox, still signed in, beside the first Claude Code; a turn of its own showed as
1 file, +5 -1; and `odnu ran` listed each later turn's commands, the one after `/clear`
included, from that session's own log.

## With Termaxa

Where [Termaxa](termaxa.md) watches the Claude Code sessions Odnu starts, it watches
the ones in a sandbox too. The folder is shared, so a `rm -rf` in there is one out here:
Termaxa copies the files aside first, and each turn says what it did.

```console
$ odnu ran claude 1
…
Termaxa, watching: judged 4 · enforcement would have refused 1 · 1 copied first
  ◌ would refuse: rm -rf build
    → Recursive force delete blocked by default policy.
    → copied first: /home/me/code/app/build — 3 files (sbx exec -it claude-app-3f9a1c termaxa rollback b-1798056383769)
```

- **Your `termaxa` goes in, read-only.** Odnu shares a folder with a copy of the one on
  your PATH and the settings that run it, which nothing in the sandbox can change, not
  even as root. A second folder holds Termaxa's record and copies, so they outlive the
  sandbox: `~/.local/state/odnu/sandboxes/NAME/termaxa`.
- **It has to run in there.** A sandbox is Linux, so Termaxa's Linux release and
  Homebrew's build on Linux do, and one built with cargo does unless your system's
  libraries are newer than the sandbox's. A Mac's doesn't yet. Odnu tries it in the
  sandbox before Claude Code starts. When it doesn't run, Claude Code starts without it,
  and each turn says why Termaxa wasn't watching.
- **A sandbox made before Termaxa was on doesn't have it,** as `sbx` shares folders only
  when it makes one. Odnu says so when you go back to it, and on each turn there: `sbx
  rm NAME`, and the next run makes one that has it, where you sign in again.
- **Put a copy back from inside,** with the command the turn shows. The agent can write
  the folder the copies are in, so a rollback out here would trust what it left there.
- **A project that runs Termaxa itself** (`termaxa init --claude-code`) finds `termaxa`
  in the sandbox too. Without it there, its hook refuses every command.

Tried on Dec 25, 2026 with `sbx` 0.57 on WSL and a Termaxa 0.27.0 built with cargo,
which ran in the sandbox as it was. Claude Code made a folder of three files and deleted
it with `rm -rf`; the turn said `judged 2 · enforcement would have refused 1 · 1 copied
first`, and the command it showed put the folder back. Going back to a sandbox made
without Termaxa, the reason was only on the screen, and gone once Claude Code had drawn
its own: that's why Odnu says it, and the turns do.
