# Agents in Docker Sandboxes

[Docker Sandboxes](https://docs.docker.com/ai/sandboxes/) run an agent in a small
virtual machine that can reach only the folder you give it. Odnu records an agent
there as it records any other: start `sbx` in one of Odnu's terminals, in the
project's folder.

```sh
odnu run --name boxed --cwd ~/code/app -- sbx run --name app-claude claude
```

- **Its status comes through.** Claude Code's status reports travel in its output,
  through `sbx`, so the board and the review queue show it working, done or needing
  you.
- **Its turns come through, with their diffs.** The sandbox shares the folder rather
  than copying it: the agent's edits land in the folder as it makes them, and Odnu
  snapshots them on your side as usual.
- **What each turn ran doesn't yet.** Claude Code keeps its session log inside the
  sandbox, so `odnu ran` finds none.
- **The agent doesn't ask before it acts.** `sbx` starts Claude Code with its
  permission checks off, so the review queue is where you see what it did.

Before the first run, install `sbx`, sign in with a Docker account, and pick a network
policy, as Docker's [install guide](https://docs.docker.com/sandboxes-cli/install/)
says (on Ubuntu or WSL, your user needs to be in the `kvm` group). Claude Code in a
new sandbox asks you to sign in once: type `/login`, or store an API key first with
`sbx secret set anthropic`.

```sh
sbx login
sbx policy init balanced
```

`sbx ls` lists your sandboxes. Running the same `sbx run --name` again in the same
folder goes back to that sandbox, and `sbx rm NAME` removes it; the folder keeps
every change.

Tried on Dec 22, 2026 with `sbx` 0.57.0 and Claude Code 2.1.353, on WSL (Ubuntu
24.04): the board showed the agent as done, by its own report, and a turn that added
a flag and its test showed as 2 files, +19, with the right diff. Undo hasn't been
tried there yet. It puts files back in your folder, which the sandbox shares.
