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
`sandbox=NAME`.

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
  `/home/agent/.claude/projects`, and each turn reads the log written there last.
  Claude Code's sign-in and settings stay inside. For other agents, what each turn
  ran doesn't come through yet: their logs stay inside.
- **The agent doesn't ask before it acts.** `sbx` starts Claude Code with its
  permission checks off, so the review queue is where you see what it did.
- **Termaxa isn't inside.** Odnu gives Termaxa's hooks only to a Claude Code that runs
  on this machine.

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

- **One Claude Code to a sandbox.** Each turn reads the log written there last, so
  two sessions at once in one sandbox could take each other's. A second agent in the
  same folder gets its own sandbox with `--sandbox=NAME`.
- **A sandbox you made yourself.** Odnu shares the folder for the logs when it starts
  `sbx run`. Whether `sbx` adds it to a sandbox made before with a plain `sbx run`
  hasn't been tried: remove that one with `sbx rm`, and let `--sandbox` make it.
- **By hand, without `--sandbox`,** `odnu run --name boxed -- sbx run --name
  app-claude claude` works too, without what each turn ran.

Tried on Dec 22, 2026 with `sbx` 0.57.0, on WSL (Ubuntu 24.04). By hand first, with
Claude Code 2.1.353: the board showed the agent as done, by its own report; a turn
that added a flag and its test showed as 2 files, +19, with the right diff; and
undoing it put both files back as they were. Then with `odnu run --sandbox -- claude`:
Odnu made the sandbox `claude-sbx-try-7a8edc` and named the terminal `claude`; after
`/login`, a turn that added a `--quiet` flag and its tests showed as 2 files, +38 -1;
and `odnu ran` listed the turn's three commands, the one that failed marked, from the
log in `~/.local/state/odnu/sandboxes/claude-sbx-try-7a8edc/projects`.
