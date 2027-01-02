# Quick start

```sh
odnu                          # the TUI; starts the server if needed
```

Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI, OpenCode or Droid in a window
you already have open can stay there: a plugin ([Claude Code](claude-code.md),
[Codex](codex.md), [Copilot CLI](copilot.md), [Grok Build](grok.md),
[Antigravity CLI](antigravity.md), [OpenCode](opencode.md), [Droid](droid.md)) records its
turns, and has a way to undo each that changed files.

In the TUI, press **Ctrl-b** then:

| Key | Action |
|---|---|
| `c` | new shell, in the folder the current terminal works in now |
| `n` / `p`, `1`–`9` | next / previous, pick |
| `a` | jump to the next terminal that needs you |
| `b` | the board: every terminal by project and what it needs (below) |
| `%` / `"` | split the pane left and right / top and bottom (below) |
| `o`, arrows | the next pane, the pane on that side |
| Alt or Ctrl with an arrow | move the pane's border 5 cells or 1 that way |
| `z` | the pane fills the screen, or the panes come back |
| `!` | close the pane (its terminal keeps running) |
| `v` | the review queue ([Review](review.md)) |
| `[` or `PgUp` | read the scrollback (below) |
| `y` | the copy view: the terminal's text alone, to select and copy (below) |
| `x` | end the program; on one that has ended, twice to remove the terminal |
| `r` | restart |
| `,` | rename it (below) |
| `M` | merge its worktree into your branch, as `odnu merge` does ([worktrees](worktrees.md)) |
| `s` | show or hide the sidebar (below) |
| `m` | mouse on or off |
| `d` | detach (everything keeps running) |
| `Ctrl-b` | send a literal Ctrl-b |

The sidebar lists terminals by **project**: the git repository each works in (a
worktree goes with the repository it came from), found from the folder of what runs
in it, so a shell that changes into a repository moves there. Each project's line
says what it needs from you, most pressing first: `needs you`; `2 agents, 1 file`
when agents working at the same time in one checkout changed the same files (or both
have turns waiting for review that did), until you look at each; turns a review
`flagged`; turns `to review`; `1 to merge` for each [worktree](worktrees.md) whose
kept work its last merge hasn't taken, with no turn open or waiting; then `working`
or `idle`. A project where nothing runs
any more folds into one line at the bottom ("old · 2 stopped"); a click on it, or
showing one of its terminals, opens it. Projects keep the order their first terminal
came in.

The sidebar shows by itself in a window 100 columns wide or more, where the panes
beside it keep 69. A narrower one, such as a phone's, starts without it and gives the
panes the whole width; Ctrl-b `s` shows it there (from 60 columns) and hides it in a
wide one, and that holds as the window changes size.

The sidebar shows each terminal's status. ◆ blocked, ✗ error, ✓ done and the
◐ spinner (working) are reported states; `~` active and `·` quiet are inferred
from output timing. `!` means it needs you: blocked, an unseen error or done, a
failed exit, a notice, another agent changing a file it changed, or the bell. `◉3`
counts its turns waiting for you to keep or undo. Looking at a terminal clears done,
error, another agent's change and the bell; typing into it clears a notice, once it
has been up for a few seconds. The [reviewer agent](reviewer-agent.md) says
`reviewer` there, in its pane's title and in `odnu ls`, and gets no `!` for being done.
When there are more terminals than fit, the sidebar says how many more are above
and below: the wheel scrolls it, a click on "↓ 3 more" turns a page, and it scrolls
by itself to show the terminal you switch to.

**Names.** A shell you didn't name is named after what runs in front in it, as tmux
names its windows: a new shell is `bash`, then `claude` while Claude Code runs in it,
then `bash` again, and `npm` while it runs a dev server. A program started in a
terminal of its own (`odnu run -- claude`) keeps its name. A second at once is
`claude-2`. A name you give (Ctrl-b `,`, `odnu rename`, `odnu run --name`) stays, and
an empty one gives back the automatic name. Commands take a name or an id (`t6`), and
ids never change.

**The board.** Ctrl-b `b` (or `odnu board`) shows every terminal on one screen,
project by project, in four columns by what it needs from you: **Needs you** (a
question, an error, a failed exit, a refusal from Termaxa, another agent changing
the same file), **Working**, **To
review** (a finished turn with files to keep or undo, or one you haven't looked at)
and **Idle**. Each project is a band of its own under the line the sidebar gives it
("api  needs you · 1 to review"), in the sidebar's order, and the columns' headings
at the top count the whole board. Each card says it in a few words: the question it
asks, the prompt it is working on, how many files wait for review and the prompt
that changed them, with how long it has been like that.
Cards move between columns as their terminals change. The arrows or `h` `j` `k` `l`
move: across stays in the project, and up or down goes on into the project above or
below, to its column nearest. Enter (or a click) opens the terminal, `v` opens its
turn in the review queue, `r` starts a stopped terminal again, `M` merges its
worktree, and `q` goes back. The wheel scrolls the board, taking the selection along
only if it would go off it, and the title says how many cards are above and below. A
window narrower than about 90 columns, such as a phone's, shows each project's
groups one under another.

**Splits.** As in tmux: Ctrl-b `%` splits the pane left and right, Ctrl-b `"` top
and bottom, as deep as there is room. The new half shows the next terminal not
already on screen (a new shell if every one is) and gets the keys. Each pane shows
its own terminal at its own size, with its name and status in its title, and the
focused one marked. Keys, the mouse and scrollback go to the focused pane: Ctrl-b
`o` or an arrow moves to another, and so does a click. Picking a terminal (from the
sidebar, the board, `n`/`p` or `1`–`9`) shows it in the focused pane, or goes to the
pane that already shows it. Ctrl-b `z` lets the focused pane fill the screen until
you press it again. Ctrl-b `!` closes a pane and leaves its terminal running in the
sidebar. A terminal that is removed takes its pane with it. A new split halves its
pane. Ctrl-b and Alt with an arrow moves the focused pane's border five cells that
way, Ctrl and an arrow one cell, and more of those right after go on without Ctrl-b,
as in tmux. A border can be dragged too: the column between panes side by side, or
the title of the lower of two. No pane gets smaller than 20 columns by 4 rows.
`odnu ui` remembers its panes: started again, it shows the same panes at the same
sizes, each with its terminal (found by name after a reboot), and the same one
focused. A pane whose terminal is gone closes. `odnu ui ID` (an id or name, or a
notification's link) opens on that terminal instead, and leaves the panes it
remembers as they were.

**One terminal on two screens.** A terminal has one size at a time: that of the
pane that last opened it, or where it was last typed into, clicked or scrolled. Open it
[on your phone](phone.md) and it has the phone's size until you leave it there; use it
on the laptop meanwhile and it takes the laptop pane's back. Each time its width
changes, its text is laid out again at the new width, scrollback included, so a line
printed at the phone's width reads whole on the laptop, as it would in a terminal
window made wider. A program that draws its own screen (an editor, an agent's prompt)
draws it again at the new size, as it does in any terminal. The scrollback keeps 5,000
rows at whatever width they are, so making a terminal narrower can let its oldest lines
go.

**Scrollback.** The wheel, or Ctrl-b `[`, shows what scrolled off the top: a copy
of the terminal's last 5,000 lines, taken when you start, in their colours. `j`/`k`
or the arrows move a line, `PgUp`/`PgDn` (or space and `b`) a page, `g` and `G` go
to the top and bottom, and `q` goes back. So does the wheel scrolling down to the
bottom. `/` searches down and `?` up, from the edge of the screen, going round past
the end; `n` finds the next match the same way and `N` the other way. Every match
on screen is marked, and the footer says which of how many it is. A search in lower
case matches either case; one with a capital matches exactly. A program that draws
a full screen of its own (an editor, a pager) has no scrollback here; its own keys
scroll it.

**Copying.** Your terminal's own selection, a Shift-drag or a press and hold on a
phone, takes whole rows of the window, the sidebar's and other panes' with them.
Ctrl-b `y` opens the copy view: the selected terminal's text alone in the window, from
a copy taken then, at the bottom. Scrollback's keys move through it and search it, and
`q` goes back. While it shows, the mouse is your terminal's, so a plain drag selects
too.

**Restarts and upgrades.** `odnu server stop` stops only the server: every
terminal keeps running, and the next server takes them all over as they were, with
the same ids and names, screens, status and open turns. Any `odnu` command starts
it, the TUI waits for it, and agents run through `odnu wrap` come back to it. So
upgrading is installing the new version, then `odnu server stop`.
`odnu server stop --kill` ends every terminal too. After the machine restarts, the
terminals come back stopped, with their names, folders and commands: Ctrl-b `r` (or
`odnu restart ID`) starts one again, and ones set to `--restart always` start by
themselves. Each running terminal has a small `odnu-hold` process that keeps it
open. One server runs per session: one started while the last is still stopping
waits for it.

**Starting with the machine.** `odnu server autostart` has the server start whenever
you log in, so it's there when you come to the machine
[from your phone](phone.md), and terminals set to `--restart always` run again after a restart without you. On Linux
that's a systemd user unit (with `loginctl enable-linger` it starts when the machine
does, before you log in), on macOS a LaunchAgent, and on WSL a Windows task that runs
at your Windows login. WSL also stops a distro soon after its last window closes,
Odnu and its terminals with it, so on WSL it also sets `instanceIdleTimeout=-1` under
`[general]` in `.wslconfig` in your Windows profile folder, which takes effect once
WSL starts again (when Windows restarts, say). The server starts through your login
shell, so terminals started again after a restart find what your login sets up, on
PATH and elsewhere. `odnu server autostart --off` undoes all of it.

**Mouse.** On by default. The wheel scrolls back, and over the sidebar or the board
scrolls them; a click in the sidebar picks a terminal. In the review queue a click
picks a turn and the wheel scrolls its diff. A
program that asks for the mouse gets its clicks, drags and wheel at its own cells, and
every move if it asks for that; Shift and the wheel still scroll back. When it copies
what you dragged over, as Claude Code does (with OSC 52), the copy goes on to the
terminal Odnu runs in, and from there to your clipboard if that terminal takes such
copies (Windows Terminal does). That holds for a copy made within 5 seconds of a key
or click you sent the program; one it makes on its own is left out, and the footer
says so. To select text yourself, drag with Shift held, or turn the mouse off with
Ctrl-b `m` and drag as usual.
