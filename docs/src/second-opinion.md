# A second opinion

A review command is any program that reads a turn on stdin and answers on stdout.
Odnu asks it when you ask, and its answer comes back as a note on the turn. Set one
in `~/.config/odnu/config.toml`, then run `odnu server stop` once so the next server
reads it:

```toml
[review]
command = ["claude", "-p", "--setting-sources", "user", "--strict-mcp-config",
           "--tools", "Read,Grep,Glob", "Review the coding agent's turn on stdin."]
# name = "claude"      # who its notes are by; the program's name by default
# every_turn = false   # true: each turn that changed files gets a review, unasked
# timeout = 300        # seconds; then it is stopped, and its note says so
# keep = "auto"        # "you": every turn waits for you, whatever the review says
```

Ask with `odnu ask alpha 1` (without the number, its latest finished turn), or `a`
in the review queue. While a [reviewer agent](reviewer-agent.md) is marked, asking goes to it
instead. `--wait` waits for the answer and prints it:

```console
$ odnu ask alpha 1 --wait
t1 turn 1: asked claude
⚑ worth a look · claude
  src/retry.rs:42 retries forever when the server is down
```

While it works, the turn shows ⧗ in the queue and in `odnu turns`, and the answer
appears above the diff when it comes. Reviews run one at a time, in the turn's
repository. A review that fails, says nothing or runs past `timeout` still leaves a
note that says so. With `every_turn`, a turn undone before its review starts is
passed over, and each turn waits for its review: a ✓ keeps it, as long as nothing
before it in the checkout still waits, and ⚑ or ✗ leave it for you ([Nothing waits on
you](review.md#nothing-waits-on-you)).

- **What it reads.** Instructions first: answer `VERDICT: ok`, `VERDICT: look` or
  `VERDICT: problem` on the first line, then a few short lines of what it found, and
  change nothing. Then the turn: the repository, the agent and the turn's number,
  what it was asked, [what it ran](what-each-turn-ran.md), [what Termaxa did with that](termaxa.md#what-termaxa-did-on-each-turn), how it
  ended, what Termaxa or another program flagged meanwhile (its refusals), the files
  it changed and who wrote each,
  any other agent at work in the checkout then, and its diff, cut after 150 KB. It is
  read once the agent's log has caught up, so every call is there. `odnu show ID
  TURN` prints the same.
- **What it answers.** The first line that starts with `VERDICT:` gives the verdict
  (Markdown around it is fine, case doesn't matter); the rest are the note's words.
  An answer with no such line is a note with no verdict.
- **It runs your command, in a repository an agent just changed.** Pick one that
  can only read. Run in a repository, `claude -p` uses that repository's own
  `.claude/settings.json` hooks and connects its `.mcp.json` servers, and an agent
  can write both. The flags above keep them out (`--setting-sources user`,
  `--strict-mcp-config`) and leave Claude only tools that read. The answer is a
  second opinion, not a guarantee: the agent wrote what the reviewer reads.
- **Each review costs what the command costs.** With `every_turn`, that is one per
  turn that changed files.
