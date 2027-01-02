# What each turn ran

A diff shows what changed, not the commands that ran, what was only read, or what
failed. For Claude Code, Codex and Gemini CLI, each turn also lists its agent's tool
calls, read from the agent's own log: every command, edit, read, fetch and subagent,
and what failed with what came back.

```console
$ odnu turns
t1   claude         turn 1   unreviewed  1 files  +3    -0    Added the parser tests
     ran 3 commands · 1 edit · 2 reads · 1 other · 1 failed
     ✗ $ cargo test parser → Exit code 101 · error[E0425]: cannot find function `parse_line`
$ odnu ran claude 1
t1 turn 1: ran 3 commands · 1 edit · 2 reads · 1 other · 1 failed
   +0:04  read src/parser.rs
   +0:06  agent Find the existing tests
   +0:07  grep fn parse in tests  (agent: Find the existing tests)
   +0:12  write tests/parser.rs
   +0:15  ✗ $ cargo test parser
          → Exit code 101 · error[E0425]: cannot find function `parse_line`
   +0:41  $ cargo test parser
   +0:58  $ git status
  from /home/you/.claude/projects/-home-you-code-app/5f0c….jsonl
```

The review queue shows the list above the diff, with reads and searches only
counted, and `turns.list` returns it as `ran` ([docs/PROTOCOL.md](protocol.md)).

- **How the log is found.** While Claude Code runs, it keeps
  `<config>/sessions/<pid>.json`, which names its session. `<config>` is
  `$CLAUDE_CONFIG_DIR` from the program's own environment, or `~/.claude`. Odnu
  takes the session of the terminal's program, or of one it started (from a shell,
  say), and reads `<config>/projects/<folder>/<session>.jsonl` and the logs of its
  subagents. Claude Code in a [Docker Sandbox](sandboxes.md) started with
  `odnu run --sandbox` writes its logs to a folder Odnu shares with the sandbox,
  and each turn reads the one written there last.
- **Copilot CLI** keeps a log of each session, `~/.copilot/session-state/<session>/events.jsonl`
  (under `$COPILOT_HOME` where that is set), which [Odnu's plugin](copilot.md) names.
- **Grok Build** keeps a log of each session too,
  `~/.grok/sessions/<folder>/<session>/updates.jsonl` (under `$GROK_HOME` where that is set),
  `<folder>` being the folder it started in, percent-encoded. [Odnu's plugin](grok.md) names
  it; in a terminal of Odnu's, Odnu finds it as it finds Codex's, below. A subagent keeps a
  log of its own, which a turn doesn't read: its list has the subagent.
- **Antigravity CLI** keeps a transcript of each conversation,
  `~/.gemini/antigravity-cli/brain/<conversation>/.system_generated/logs/transcript_full.jsonl`,
  which [Odnu's plugin](antigravity.md) names; in a terminal of Odnu's, Odnu finds it as it
  finds Codex's, below. Its times are whole seconds, so a call goes with the turn whose
  prompt it follows there.
- **OpenCode** keeps its sessions in a database, so [Odnu's plugin](opencode.md) writes down
  what each turn asked and called, `~/.local/share/opencode/odnu/<session>.jsonl`, and names
  it. A patch there keeps only the lines that name its files, and a text over 2,000
  characters is cut.
- **Droid** keeps a log of each session, `~/.factory/sessions/<folder>/<session>.jsonl`,
  `<folder>` naming the folder it started in, in much the format Claude Code's has.
  [Odnu's plugin](droid.md) names it. A subagent works in a session of its own, which a turn
  doesn't read: its list has the subagent.
- **Codex and Gemini CLI name their logs nowhere,** so a turn's log is the one written
  while the turn ran that took the turn's prompt. Codex writes
  `$CODEX_HOME/sessions/<day>/rollout-*.jsonl` (`~/.codex` by default), for the
  folder it works in; Gemini CLI writes `<home>/.gemini/tmp/<project>/chats/*.jsonl`,
  `<home>` being `$GEMINI_CLI_HOME` or `~`. Odnu goes by the Codex or Gemini CLI it
  finds running in the terminal's process session, and its environment and folder.
  Two sessions of one agent in one folder are told apart by their prompts. With
  [Odnu's plugin](codex.md), Codex says itself which log is its. When no
  prompt matches (an answer typed at an approval menu opened Gemini CLI's turn, say),
  the turn reads the log the terminal's turns came from so far.
- **Codex's newer models write code** that calls their tools, several at once at times. The
  list has what that code called: each command, patch, search and MCP tool, and how it
  ended. Code that called nothing the log tells of shows as it is, as `exec`.
- **What a turn gets.** The calls made while it was open, plus any made after the
  turn before ended (by a subagent left running, say), marked as made before the
  turn. Up to 400 calls, each argument up to 1,000 characters on one line, and each
  error up to 300.
- **When it is read.** When the turn ends, and again 2 s later, since Claude Code
  writes its log about a tenth of a second after the fact.
- **It is saved with the turn**, in the ledger. Commands are kept as they were run,
  so a secret on a command line is kept too, as in shell history.
- **It is not an interface.** Each log is its agent's own and undocumented (checked
  with Claude Code 2.1.332, Codex 0.180.0 and Gemini CLI 0.73.0). If one changes,
  that agent's turns lose this list and nothing else. Other agents don't get one yet.

Measured on herdr's repository (3,113 tracked files): a snapshot takes about
22 ms with nothing changed, and 32–42 ms with five files changed. A cold first
run took 175 ms. Snapshots run on a background thread, never under the server
lock.
