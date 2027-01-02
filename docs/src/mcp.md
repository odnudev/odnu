# Turns as MCP tools

`odnu mcp` is an MCP server on standard input and output. It gives an agent Odnu's turns as
tools, so it can answer "what did you change?" from the record, take back a turn of its
own, or look at what another agent did.

| tool | |
|---|---|
| `agents` | the agents Odnu knows on this computer: where each works, what it does, whether it waits for you |
| `turns` | an agent's latest turns: what each was asked, which files it changed, how it ended |
| `show_turn` | all of one turn: the ask, what it ran, the notes, the diff; or one file's diff |
| `undo_turn`, `redo_turn` | take back one turn and keep the others; bring it back |
| `note_turn` | attach what a review found to a turn (`ok`, `look` or `problem`) |

An agent that names no terminal means itself: Odnu finds the one it runs in, or its window
if it has one of its own ([Claude Code](claude-code.md), [Codex](codex.md),
[Copilot CLI](copilot.md), [Grok Build](grok.md), [Antigravity CLI](antigravity.md),
[OpenCode](opencode.md)). All of Codex's
windows share one process, so with more than one of them at work in the same folder the tools
can't tell which one asks, and say that it has to name a terminal.

Claude Code has these with [Odnu's plugin](claude-code.md). Without the plugin, or for
another agent:

```sh
claude mcp add odnu -- odnu mcp      # Claude Code
codex mcp add odnu -- odnu mcp       # Codex
```

Or in the JSON most others read:

```json
{ "mcpServers": { "odnu": { "command": "odnu", "args": ["mcp"] } } }
```

`odnu mcp --review` offers only `show_turn` and `note_turn`, for an agent that should read
and judge turns and change nothing. The [reviewer agent](reviewer-agent.md) that `odnu
reviewer --start` starts has these.

Your agent asks you before it uses a tool, as its own settings say. `undo_turn` refuses
when a file changed after the turn, and tells the agent to ask you before it forces it. The
server only talks to the Odnu on this computer, and speaks the protocol's versions from
2024-11-05 to 2026-07-28.
