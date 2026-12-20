# odnu wrap with Claude Code 2.1.353 on WSL: in tmux and in Herdr's core

- when: 2026-12-20, on WSL 2 (Ubuntu 24.04, Linux 6.18.33.2-microsoft-standard-WSL2)
- agent: `2.1.353 (Claude Code)`, started as `claude --permission-mode acceptEdits`
- odnu 0.24.0, tmux 3.4, and Herdr's core, `hc` 0.1.23
- Claude Code ran with `odnu wrap` in a tmux pane, then in a terminal of Herdr's core;
  its folder-trust question was answered by hand

## Checks: 13/13 passed

| | where | check | detail |
|---|---|---|---|
| ✅ | tmux | Claude Code runs wrapped in a tmux pane, at the pane's size | Odnu 125x27, pane 125x27 |
| ✅ | tmux | Claude Code reports its status through the wrapper | reported true, idle, app claude-code |
| ✅ | tmux | A prompt typed into the pane is one turn in Odnu, with the file it wrote | turn 1: tmux-1.txt |
| ✅ | tmux | odnu send reaches Claude Code in the pane | turn 2: tmux-2.txt |
| ✅ | tmux | odnu undo puts that turn's files back | tmux-2.txt gone, tmux-1.txt kept |
| ✅ | tmux | Resizing the pane reaches Odnu | pane 125x27 -> 150x40, Odnu 150x40 |
| ✅ | tmux | Closing the pane ends Claude Code, and Odnu records it | Odnu: exited; Claude Code's process gone |
| ✅ | hc | Claude Code runs wrapped in Herdr's core and reports its status to Odnu | reported true, idle, app claude-code |
| ✅ | hc | Herdr's core gets the status Claude Code reports | hc: claude-code/idle |
| ✅ | hc | A prompt sent with hc send is one turn in Odnu, with the file it wrote | turn 1: hc-1.txt; hc send --wait: done, reason status, turn 1 |
| ✅ | hc | odnu send reaches Claude Code in Herdr's core, and both count the turn | turn 2: hc-2.txt; hc's turn 1 -> 2 |
| ✅ | hc | odnu undo puts that turn's files back | hc-2.txt gone, hc-1.txt kept |
| ✅ | hc | hc kill ends Claude Code, and Odnu records it | hc: killed; Odnu: exited; Claude Code's process gone |

## How it ran

In a scratch git repo, `proj`, with an Odnu server of its own (`--session wrapcheck`)
and a tmux server of its own, so nothing else on the machine took part. Each task asked
Claude Code for one file with one line in it, for example: "Use your Write tool to
create the file tmux-1.txt containing the line hello from a tmux pane, and do nothing
else."

In tmux, the first task was typed into the pane with `tmux send-keys`, and Enter
pressed once it showed; the second came through `odnu send --wait`. Then `odnu undo`
of turn 2, `tmux resize-window -x 150 -y 40`, and `tmux kill-server`:

```sh
tmux -L odnu-wrapcheck new-session -d -s check -x 200 -y 50 -c proj \
  "odnu wrap --session wrapcheck --name tmux-142326 -- claude --permission-mode acceptEdits"
```

In Herdr's core, the first task went with `hc send --wait`, the second with
`odnu send --wait`. Then `odnu undo` of turn 2, and `hc kill`:

```sh
hc run --bg --name hc-142326 --cwd proj \
  odnu wrap --session wrapcheck --name hc-142326 -- claude --permission-mode acceptEdits
```

Not tried here: Herdr's app, `hc update` with an agent running, and macOS.
