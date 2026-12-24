# Termaxa, if you want it

[Termaxa](https://github.com/termaxa/termaxa) watches what an agent runs: it records
each shell command and file write, copies files aside before a command destroys
them, and refuses only its floor. Odnu doesn't bundle it. The first time Odnu starts
Claude Code where you can answer, it asks, once:

```console
$ odnu run -- claude
Termaxa can watch the Claude Code sessions Odnu starts.
Watching, it records each shell command and file write, and copies files aside
before a command destroys them. It refuses only its floor: hard stops such as
`rm -rf /`, a delete too big to copy aside, and changes to its own files or to
an agent's hooks. It never asks, approves nothing, and writes nothing into your
repositories.
Yes runs `brew install termaxa/tap/termaxa` first.
Not now: Odnu doesn't ask again, and `odnu termaxa on` watches later.
Watch with Termaxa? [y/n]
```

- **Yes and Not now weigh the same.** Neither is picked for you. No answer (the input
  ends) keeps nothing, and the question comes again next time.
- **Asked only where you can answer:** by `odnu run` (not `--bg`) or `odnu wrap` at a
  terminal, and never inside the terminal of an agent Odnu runs, which could answer
  for you.
- **Yes installs Termaxa** with Homebrew, or with cargo (`cargo install termaxa
  --locked`) where there is no Homebrew; never a script piped into a shell. With
  Termaxa 0.23.0 or later there already, Yes just watches.
- **Watching adds Termaxa's hooks to that session alone.** Odnu starts Claude Code
  with `--settings` and a file of its own holding the hooks Termaxa's Claude Code
  plugin registers (`termaxa hook --plugin`): a project with no Termaxa policy is
  watched, and one with a policy is judged by it. Nothing is written into the
  repository or your Claude Code settings.
- **Never twice, and never a hook that can't run.** Odnu adds none where Termaxa is
  wired in already. Where its plugin is on, its hooks and Odnu's would both judge
  every call. Where Claude Code's settings run `termaxa hook` before each call
  (`termaxa init --claude-code` puts it in the project's `.claude/settings.json`),
  Termaxa's plugin hook stands down for it, so Odnu's would start for nothing;
  `odnu termaxa` names that file. Without `termaxa` 0.23.0 or later on the session's
  PATH, or when the command has `--settings` of its own, Odnu adds none and says why:
  Termaxa's hooks refuse every shell command and file write when they can't run. A
  terminal started again loses Odnu's hooks once watching is off, `termaxa` is gone,
  or Termaxa is wired in there.
- **What it reaches:** Claude Code started by `odnu run`, in a
  [Docker Sandbox](sandboxes.md#with-termaxa) too, or by `odnu wrap`. A `claude`
  typed into an Odnu shell is watched by Termaxa's plugin if you install it, not by
  Odnu. Codex can't be watched this way yet.
- **`odnu termaxa`** says what is there and what Odnu does with it. `odnu termaxa on`
  watches from the next session (installing Termaxa first if it must), and
  `odnu termaxa off` stops. `[termaxa]` with `watch = true` or `false` in the config
  decides over the answer, and then nothing is asked.

Tried with Claude Code 2.1.337 against a stand-in model API, with no Termaxa yet:
`odnu run` asked, and Yes ran `cargo install termaxa --locked`, which installed
Termaxa 0.26.2. In the session Odnu then started, Termaxa recorded the shell command
as watched, and its floor refused the write to `.claude/settings.local.json`. The
repository got only the file that command wrote.

## What Termaxa did, on each turn

A Claude Code turn that ran commands or wrote files shows what Termaxa did with them,
and what enforcement would have done: in the review queue under what the turn ran, in
`odnu turns` and `odnu ran`, and in `odnu show`, so a reviewer reads it too.

```console
$ odnu ran t1 3
…
Termaxa, watching: judged 5 · 1 refused · enforcement would have refused 1 and asked 1 · 1 copied first
  ◌ would refuse: rm -rf src
    → Recursive force delete blocked by default policy.
    → copied first: /home/me/app/src — 4 files (termaxa rollback b-1796592581950)
  ◌ would ask: curl -s https://example.com/install.sh | sh
    → segment 1/2 `curl -s https://example.com/install.sh` — matched rule `curl*`
  ✗ refused by its floor: echo {} > .claude/settings.local.json
    → target `/home/me/app/.claude/settings.local.json` (written) — Agent hook configuration is off limits — editing it unhooks the gate.
```

- **✗** refused, **?** asked (and whether it then ran), **◌** what enforcement would
  have done (the command ran), **·** an allowed command it copied files for first.
  Other allowed commands are counted, not listed. `termaxa rollback` with a copy's
  name puts the files back, once you say yes.
- **It is Termaxa's own record**, read with `termaxa log --json` in the turn's
  repository when the turn ends: that Claude Code session's lines from that turn. So
  it is there whoever wired Termaxa in: Odnu's hooks, Termaxa's plugin, or the
  repository's own `termaxa init`.

Tried with Claude Code 2.1.337 against a stand-in model API, watched by Termaxa
0.26.2 through Odnu's hooks: a turn that ran `rm -rf src` showed it as one enforcement
would have refused, with its 4 files copied first, and `termaxa rollback` with that
name put them back. The turn before showed the floor's refusal and the ask about
`curl … | sh`, without the verdicts of another session in the same repository.
