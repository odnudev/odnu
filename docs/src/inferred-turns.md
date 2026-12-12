# Agents that report nothing

Claude Code, Codex, Pi and Crush say when they start and finish work. Gemini CLI
(0.71) doesn't, so Odnu infers its turns from what is typed and what it prints, and
marks them with `~` (`turn 3~` in `odnu turns`, and a note in the review queue):

- A turn opens when Enter is pressed on typed text: a prompt. So does Enter after Up
  or Down with nothing typed, which sends a prompt from the agent's history; that
  turn shows "(nothing typed: …)" for its prompt. An Enter alone answers a menu, and
  a line break inside a paste is text, so neither opens one.
- It ends once the agent has printed nothing of its own for 2 seconds. The echo of
  what you type and the redraw after a resize don't count as the agent's output.
- An agent waiting on a menu is quiet too (Gemini CLI asks before edits and most
  commands), so the turn ends there. When the agent goes back to work for at least a
  second without a new prompt, the turn picks up again, and its diff covers it all.
- Text sent while a turn is open went to the working agent, and belongs to that turn.

This is on by itself for Gemini CLI, found by its command name (`gemini`, also
behind `env`, `npx` or `node`). Any other program that reports nothing gets it with
`odnu run --infer-turns` or `odnu wrap --infer-turns`. A program that reports
its status, even once, has turns that follow its reports instead.

Because the edges are guessed, a few things come out differently than with an agent
that reports:

- A slash command such as `/help` gets a turn of its own. It changes nothing, so it
  never reaches the review queue.
- A menu answered with typed text and Enter (`y`, Enter), or with Up or Down and
  then Enter, starts a new turn for the rest of the work, if the first one had already
  ended at the menu. A menu answered with a key (`1`) or a bare Enter doesn't.
- Work after an answered menu that lasts under a second can fall between two turns.
  The next turn then notes that files changed before it started.
- No attention is raised and no status is shown beyond `active` and `quiet`, because
  nothing was reported.
