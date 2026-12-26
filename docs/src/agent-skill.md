# An agent skill

Agents can drive Odnu themselves. The skill in
[`skills/odnu`](https://github.com/odnudev/odnu/blob/main/skills/odnu/SKILL.md) teaches an
agent, such as Claude Code, Codex or Cursor, to check what its own turns changed, to undo
or rewind them, to read and write review notes, and to start, watch and drive other agents
in Odnu terminals.

Install it for every agent on this machine:

```sh
npx skills add odnudev/odnu --skill odnu -g
```

Claude Code gets it with [Odnu's plugin](claude-code.md).

Without `-g`, it goes into the project you run it in, for everyone who works on it.
[skills.sh](https://skills.sh) has more on `npx skills`.

Agents that work on Odnu's own code read
[`AGENTS.md`](https://github.com/odnudev/odnu/blob/main/AGENTS.md) instead: how Odnu is
built, tested and checked.
