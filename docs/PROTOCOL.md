# The Odnu protocol

One protocol for every client. The TUI, the CLI, agents and services use exactly
what is described here; there is no private client channel.

## Transport and framing

- JSON-RPC 2.0. Each message is one JSON object on one line, terminated by `\n`.
- The default transport is a Unix socket at `$ODNU_SOCKET`, else
  `$XDG_RUNTIME_DIR/odnu/<session>.sock`, else `/tmp/odnu-<uid>/<session>.sock`.
  The directory is 0700 and the socket is 0600. Each end refuses another user at the
  other.
- On Windows it is a named pipe, `\\.\pipe\odnu-<session>-<hash>`, where `<hash>` is the
  first 24 hex digits of the SHA-256 of that path in lowercase (`%TEMP%\odnu\<session>.sock`
  unless `ODNU_RUNTIME_DIR` or `ODNU_SOCKET` says otherwise). Only its user may open it, and
  only from this machine; each end refuses a process that Windows doesn't show to be
  running as the same user.
- `odnu connect` bridges stdin/stdout to the local socket (starting the server if
  needed), so `ssh host odnu connect` carries the protocol to another machine.
- Responses can arrive out of order (`terminal.wait` replies when its condition holds);
  match them by `id`. Requests without an `id` are notifications and get no reply.

## Compatibility rules

- Unknown fields are ignored in both directions. New fields are optional.
- `hello` returns `protocol` (currently `1`), `features` and `methods`. Check for a
  feature before relying on it.
- A breaking change bumps `protocol`. Clients refuse a server whose protocol they
  don't speak.

## Errors

| code | meaning |
|---|---|
| -32700 | parse error |
| -32601 | unknown method |
| -32602 | invalid params |
| 1 | no such terminal |
| 2 | terminal not running |
| 3 | spawn failed |
| 4 | server stopping |
| 5 | merge refused (`terminal.merge`): a turn is open, there is nothing to merge, or it doesn't merge cleanly |

Terminals are addressed by id (`t3`) or by name. A name given (`run`'s `name`,
`terminal.rename`) stays. A shell's other name is made from what runs in front in it
and follows it, as tmux names its windows (`bash`, then `claude` while Claude Code
runs in that shell); any other terminal's is its program's. So an id is what scripts
should keep.

## Methods

### Session

| method | params | result |
|---|---|---|
| `hello` | `client?` | `server, version, protocol, features[], methods[], instance` (this server process's own name, to know it again through another machine's command; absent before 0.21) |
| `rpc.methods` | — | `[{name, summary}]` |
| `server.status` | — | `version, protocol, pid, uptime_ms, socket, terminals, running, notify[], notify_machines{}` (where notifications go: `notify-send`, `osascript`, `windows`, `command`, `phone` when one is told; and how each other machine followed for them is: `up`, `this machine`, or why it can't be reached; none from a server before 0.21) |
| `server.stop` | `kill?` | `{stopping: true, running, terminals: "kept" \| "ended"}`. By default every terminal keeps running, and the next server takes it over (feature `survive`). With `kill`, every terminal's session is ended (HUP, then TERM after 1 s, then KILL after 2 s) and none comes back. Then the server exits. A server from before 0.9 replies `{stopping: true}` only, and ends every terminal. One server runs per socket: a server started while the last one is still stopping waits for it. |

### Terminals

| method | params | result |
|---|---|---|
| `terminal.run` | `argv?` (default: config `shell`, then `$SHELL`, then `/bin/sh`), `cwd?` (default `~`), `env?` (full environment map; default: the login environment), `name?`, `labels?`, `restart?` (`never` · `on-failure` · `always`), `rows?`, `cols?`, `parent?`, `ledger?` (record turns; default `true`), `infer_turns?` (infer turns from typing and quiet while the program reports nothing; default: only for Gemini CLI, by its command name), `worktree?` (start it in a git worktree of its own; see below), `sandbox?` (run the agent in a Docker Sandbox; see below) | TerminalInfo, and with `worktree` its `repo`, `created`, `from` and `dirty` (below); `shares_checkout_with[]` when other agents work where it starts (below); `termaxa` for Claude Code while Termaxa is to watch (below); with `sandbox`, `sandbox`: its name |
| `terminal.list` | `labels?` (all must match), `all?` (include restored terminals) | `[TerminalInfo]` |
| `terminal.get` | `id` | TerminalInfo |
| `terminal.read` | `id`, `lines?` (scrollback lines to include) | `id, text, rows, cols, cursor: [row, col], alternate_screen` |
| `terminal.history` | `id`, `lines?` (scrollback lines to include; default all, up to 5,000) | `id, rows, cols, lines[], cursor?: [row, col], alternate_screen, mouse`: the scrollback, oldest first, then every row of the screen, each drawn as it showed, colours included. `cursor` is where it is on the screen, absent while the program hides it and once it has ended. Each line starts from no attributes, and the cursor has to be placed before each one. A program in the alternate screen has no scrollback here. `mouse` says it asked for the mouse, and so takes `terminal.scroll`. Feature `history`. |
| `terminal.send` | `id`, `text?`, `data?` (base64 bytes), `enter?`, `paste?` (`auto` · `always` · `never`) | `turn, at_ms` |
| `terminal.keys` | `id`, `keys[]` (`enter esc tab backtab backspace space up down left right home end pageup pagedown delete ctrl-a…ctrl-z`) | `sent` |
| `terminal.scroll` | `id`, `by` (notches of the wheel; up is less than 0), `row?`, `col?` (the cell it is turned over, from 0; default: the middle) | `taken`: the program asked for the mouse, and got the notches, as many reports. Without it, nothing is sent |
| `terminal.resize` | `id`, `rows`, `cols`, `lend_to?` (below) | `rows, cols`. A new width lays the text out again at that width, the scrollback's too, as a terminal window does: a line the program wrote runs on to as many rows as it needs. What a program draws in the alternate screen is its own to draw again. Every viewer gets a `terminal.snapshot`. |
| `terminal.attach` | `id`, `rows?`, `cols?`, `lend_to?` (below) | `id, rows, cols, snapshot` (base64), then notifications |
| `terminal.detach` | `id` | `detached` |
| `terminal.snapshot` | `id` | `id, rows, cols, snapshot` |
| `terminal.wait` | `id`, `until?` (`settled` · `attention` · `exit`), `timeout_ms?`, `quiet_ms?` (default 2000), `after_turn?`, `since_ms?` | `reason, terminal` |
| `terminal.ack` | `id` | TerminalInfo |
| `terminal.kill` | `id` | TerminalInfo |
| `terminal.restart` | `id` | TerminalInfo |
| `terminal.rm` | `id`, `force?` | TerminalInfo (the last one); with a worktree, its `removed` and `kept` (below) |
| `terminal.merge` | `id`, `message?` | `id, branch, into, commit, files, committed, message` (below) |
| `terminal.rename` | `id`, `name` (empty: the automatic name again) | TerminalInfo |
| `terminal.label` | `id`, `set?`, `unset?` | TerminalInfo |

Notes:

- **`send`** uses bracketed paste when the program has enabled it (`paste: auto`).
  With `enter`, the Enter key follows the text after a 150 ms pause, so TUI agents
  submit the text instead of treating Enter as part of the paste.
- **`wait`** reasons: `settled` (the root status is not `working`), `turn` (the turn
  counter passed `after_turn`), `quiet` (nothing reported, and no output for
  `quiet_ms`, counted from the later of the last output and the program's start),
  `attention`, `exit`, `timeout`, `removed`. To wait for a reply to something you
  just sent, pass `after_turn` and `since_ms` from the `send` result. A turn that has
  just ended counts as settled once it is recorded, its review no longer `open`, so
  what the client asks next finds its files (feature `wait.recorded`).
- **`resize` and `attach` with `lend_to`** (feature `resize.lend`), the client's name,
  lend the size to this connection: when it closes, or calls `resize` with `lend_to`
  and no size, the terminal goes back to the size it had. A phone borrows it so for as
  long as it shows the terminal. A size any other client gives it meanwhile ends the
  loan and stays, and one lent to another client goes back to the size from before the
  first. A program that ended on the alternate screen keeps its size: it can't draw
  again what a smaller one would cut off.
- **`run` with `worktree`** (feature `worktrees`) starts the program in a git worktree
  of its own, beside the checkout `cwd` is in: `REPO.worktrees/NAME`, on the branch
  `odnu/NAME`, made from the commit checked out there. `NAME` is the value given, or
  the terminal's name when it is empty, cleaned to letters, digits, `.`, `_` and `-`.
  A worktree of that name made before is used again as it is. The program starts in
  the same folder inside it as `cwd` is in the checkout, or the nearest folder above
  it there. It is refused (`-32602`) when `cwd` isn't in a git repository, the
  repository has no commit yet, or the folder is there and isn't one of its
  worktrees. Git hooks don't run. The result's `worktree` adds `created`, and when it
  was made now, `from` (the commit, short) and `dirty` (the checkout had changes not
  committed, which aren't in it).
- **`merge`** (feature `worktrees.merge`) squashes the work on a terminal's worktree
  branch into the branch checked out in the checkout it was made from (`worktree.repo`;
  for a worktree from before 0.20, the repository's main checkout), as one new commit
  whose only parent is that branch's last commit. What isn't committed in the worktree
  (untracked files included, ignored ones not) is committed on its branch first, and
  `committed` says so. The work is what came after `worktree.merged`, the tip the last
  merge took in, when the branch goes on from it; else all of it since the branches
  met. `message` is the commit's message; without one, it is the first prompt of the
  turns since the last merge, then where the work came from and, for more than one
  turn, each one's prompt. The checkout moves to the commit as a fast-forward would:
  its own uncommitted changes stay, unless the commit changes the same files, and then
  nothing moves. With git 2.38 or later the merge is worked out without touching the
  checkout; with an older git it is done in the checkout, which must then have nothing
  uncommitted, and taken back whole on a conflict. Commits are signed when
  `commit.gpgsign` says so, and git hooks don't run. The result has the worktree's
  `branch`, the branch it went `into`, the `commit` (short), how many `files` it
  changes, and the `message`. Refused with `-32602` for a terminal with no worktree
  and for the reviewer, and with `5` while one of its turns is open, when the worktree
  or the checkout has no branch checked out, when the checkout's branch has all of it
  already (`nothing to merge`), when it doesn't merge cleanly (the files in conflict
  are named), and when the checkout's uncommitted changes are in the way. After a
  merge, the worktree's `merged` and `merged_turn` record it. One merge runs at a time.
- **`rm` of a terminal with a worktree** also removes the worktree, and its branch,
  (and `REPO.worktrees` once it holds no other) when nothing in them would be lost: nothing uncommitted in it, and its last commit
  either the one `merge` took in or already in the checkout's branch. The branch goes
  only when it is still at that commit. Otherwise both stay. The result's `worktree`
  has `removed` (`true` or `false`) and, when it stays, `kept`: why, in a few words
  (`it has changes not committed`, `odnu/NAME has work not merged`, `t5 is in it
  too` for another terminal started in it). In a worktree at a copy Odnu made (the
  reviewer's), what changed in the copy doesn't count: only its branch must be merged.
- **`run` and Termaxa** (feature `termaxa`): while Termaxa is to watch the Claude Code
  sessions Odnu starts (`termaxa.answer`, or `[termaxa] watch` in the config, which
  decides over it), a `run` of Claude Code (`claude`, or its npm package, past a
  launcher) gets `--settings FILE` just after the program, `FILE` holding the hooks
  Termaxa's Claude Code plugin registers, with the `termaxa` found on the program's
  PATH. Not where the plugin is on (an `enabledPlugins` entry `termaxa@…` in the
  settings that decide it), nor for one of Claude Code's commands (`claude update`),
  nor without `termaxa` 0.23.0 or later on that PATH, nor when the command has
  `--settings` of its own. The result's `termaxa` is `{watching, plugin, version,
  why}`: `why` when it should watch and doesn't. A terminal started again loses
  `--settings FILE` once watching is off or `termaxa` isn't on its PATH. In a sandbox,
  see the next point.
- **`run` with `sandbox`** (feature `sandbox`) runs the agent `argv` names in a
  Docker Sandbox: the terminal's program is `sbx run --name NAME AGENT . [SHARE]`,
  then `--` and the rest of `argv` if there is more, in the folder the program would
  have started in (with `worktree`, the worktree's). `AGENT` is `argv[0]`'s program
  name, past its folder (`/usr/local/bin/claude` is `claude`). `NAME` is the value
  given, or when it is empty, the program's name, the folder's and six hex digits from
  the folder's whole path, in lower case (`claude-app-3f9a1c`), so the next run there
  goes back to that sandbox. Where `sbx ls -q` lists `NAME` already as the program
  starts, a restart included, it is `sbx run --name NAME` instead, with the same `--`
  and what follows: `sbx` shares folders with a sandbox only when it makes it. For
  Claude Code, `SHARE` is
  `STATE/sandboxes/NAME/projects:/home/agent/.claude/projects`, `STATE` being the
  server's state folder: the sandbox's session logs are written to that folder, made
  with mode 0700, and each turn's `ran` comes from the log there that took its prompt,
  found as the turn ends, as Codex's is (below): in the project folder named for the
  terminal's folder, else anywhere there. With none, from the only log that took a
  prompt while the turn ran, else the one written last in that time. A link there is
  not followed. The terminal is named for the program unless `name` is given, and
  gets the label `sandbox` (`NAME`). Refused
  (`-32602`) with no `argv`, when `argv[0]` is a launcher (`npx`, `env` and the like),
  when `sbx` isn't on the program's `PATH`, and for a name `sbx` wouldn't take (2 to
  63 letters, digits, `-` and `.`, the first and last a letter or digit, no `..`). A
  server without the feature ignores `sandbox` and runs the program on this machine:
  check `hello`'s features first, as `odnu run` does. A terminal whose `argv` is
  `sbx run --name NAME AGENT …` is named for that agent, and counts as it wherever
  the program matters (`shares_checkout_with`, which programs are agents).
- **`sandbox` and Termaxa** (feature `sandbox.termaxa`): Claude Code in a sandbox gets
  two more `SHARE`s while Termaxa is to watch, or where the project's own
  `.claude/settings.json` or `settings.local.json` runs `termaxa hook` before each
  call. `STATE/sandbox-tools:/home/agent/.odnu:ro`, the same for every sandbox, holds a
  copy of the `termaxa` on the program's PATH (0.23.0 or later) and
  `claude-settings.json`, with the hooks above.
  `STATE/sandboxes/NAME/termaxa:/home/agent/.termaxa` is for Termaxa's record and
  copies. Unless the project's settings run the hook themselves, `--settings
  /home/agent/.odnu/claude-settings.json` goes first in what follows `--`. Such a
  terminal makes a sandbox that isn't there with `sbx create`, then asks it, with
  `sbx exec`, whether that `termaxa` runs (`--version`), and links it there as
  `/usr/local/bin/termaxa` when its PATH has none. Only then does it start Claude Code.
  Where `termaxa` isn't there, as in a sandbox made without it, or doesn't run, Claude
  Code starts without those settings, whose hooks would refuse its every call, and the
  terminal leaves the reason in `STATE/sandboxes/NAME/unwatched`, which its turns give
  (`why` in a turn's `termaxa`). The result's `termaxa` has `watching` null when Termaxa
  goes in, as whether it runs is found out later. It is false, with `why`, when it
  doesn't go in, or when `sbx ls --json` has a sandbox of that name made without it.
- **`run`'s `shares_checkout_with[]`**, `"NAME ID"` each: other running terminals
  with an agent working in the checkout (or worktree) the new one starts in. Only for
  a program that is an agent Odnu knows by its command name (`claude`, `codex`,
  `gemini` and others); the others count when they are one by name, report status,
  or have turns. Absent when there are none.
- **`kill`** ends the whole session, not just the leader, and stops restart policies.
- **`attach`**: the response carries a snapshot (escape sequences that redraw the
  screen and its input modes). Output notifications follow, in order. A viewer that
  falls behind gets a fresh `terminal.snapshot` instead of a backlog.

### Status from outside

| method | params | result |
|---|---|---|
| `status.report` | `id`, `source` (`[A-Za-z0-9_.+-]{1,32}`), `state`, `kind?`, `progress?`, `app?`, `title?`, `msg?`, `record?` (OSC 7501 id grammar) | TerminalInfo |
| `status.clear` | `id`, `source`, `record?` (removes the record and its children; omit for all of the source's records) | `removed` |

These records use the OSC 7501 record model and the same text rules (no control
characters, `msg` at most 2048 bytes, `title` at most 192). They follow the same
lifetime rules: `working`, `blocked` and `idle` drop when the program exits.

### Termaxa

Termaxa is offered, never bundled: a client asks the person once, before it starts
Claude Code, and the server keeps the answer (feature `termaxa`). While it is yes,
the Claude Code sessions the server starts get Termaxa's hooks (see `terminal.run`).

| method | params | result |
|---|---|---|
| `termaxa.status` | `cwd?`, `env?` (where a program would start, and its environment; default: the login environment), `parent?` (the terminal the client runs in) | `installed` (`path, version, error`, or null: the `termaxa` on that PATH), `min` (`"0.23.0"`), `plugin` (Termaxa's Claude Code plugin is on there), `watch` (true, false, or null before any answer), `set_by` (`"config"` or `"answer"`), `offer` (ask now: no answer, no config, no plugin, and `parent` isn't an agent's terminal, where the agent could answer for the person) |
| `termaxa.answer` | `watch` (true or false), `cwd?`, `env?` | as `termaxa.status`; the answer is kept in the state folder (`termaxa.json`), and `[termaxa] watch` in the config still decides over it |
| `termaxa.argv` | `argv`, `cwd?`, `env?` | `argv`: the command as the server would start it, and `termaxa` (as in `terminal.run`'s result) when it is Claude Code and the answer is yes; for a client that starts the program itself (`odnu wrap`) |

### Wrapping a program that runs elsewhere

`odnu wrap` runs a program in another terminal (tmux, herdr, a plain window) and
feeds the server a terminal for it (feature `wrap`):

| method | params | result |
|---|---|---|
| `wrap.open` | `argv`, `cwd`, `name?`, `labels?`, `rows?`, `cols?`, `ledger?`, `infer_turns?`, `worktree?` (as for `terminal.run`; not with `resume`), `resume?`, `session?` | TerminalInfo with `wrapped: true`, and `session`: the run the terminal is. With `worktree`, its `cwd` is where the wrapper starts the program, in the worktree, and `worktree` says whether it was `created` (with `from` and `dirty`) |
| `wrap.started` | `id`, `pid` | `ok` |
| `wrap.output` (notification) | `id`, `data` (base64): what the program wrote | |
| `wrap.typed` (notification) | `id`, `data` (base64): what was typed in the outer terminal, kept for the next turn's prompt | |
| `wrap.resize` | `id`, `rows`, `cols`: the outer terminal's size | `ok` |
| `wrap.exit` | `id`, `code?`, `signal?` | `ok` |
| `wrap.pause` (notification) | `id`: the server said it is stopping and keeps its terminals; nothing more comes on this connection, and the rest goes to the next server. The stopping server writes down what the terminal shows once it has this. | |

- The terminal gets the same emulator, status, attention and turns as one Odnu
  runs.
- Only the connection that opened it can feed it.
- Input for the program, from `terminal.send`, `terminal.keys` or a TUI, arrives on
  that connection as `wrap.input` notifications.
- Its size is the outer terminal's: `terminal.resize` and `terminal.attach` sizes
  leave it alone.
- `terminal.restart` is refused. `terminal.kill` signals the program's session.
- If the connection closes without `wrap.exit`, the program has lost its terminal.
  The terminal exits with signal `Hangup`, and an open turn closes.
- When the server stops and keeps its terminals, a wrapped one is `waiting` for its
  wrapper in the next server, its open turn still open. The wrapper comes back with
  `resume` (the terminal's id) and `session` (from `wrap.open`'s answer) and gets the
  same terminal, then sends what the program printed meanwhile. One that hasn't come
  back after 15 s gets a `Hangup`, as above.
- The server never answers the program's queries (`CSI c`, DSR, the OSC 7501
  probe): the terminal it runs in does. That terminal may not know OSC 7501, so the
  wrapper answers the probe itself, in order with the terminal's other answers.
  `odnu wrap` sends a `CSI c` in the probe's place and passes the terminal's
  answer to that one back as the probe's.
- `wrap.typed` may carry the terminal's answers as well as keys. Strings such as an
  OSC or DCS answer are left out of the prompt it records.

### Agents in windows of their own

An agent that runs in a window Odnu has no part in (a terminal, an editor, an app) can
have its hooks say what happens in it (feature `agent.event`). It gets a terminal like any
other's, with its status, its turns and what needs you. `odnu hook claude-code` does this
for Claude Code, `odnu hook codex` for Codex, `odnu hook copilot` for Copilot CLI,
`odnu hook grok` for Grok Build, `odnu hook antigravity` for Antigravity CLI,
`odnu hook opencode` for OpenCode and `odnu hook droid` for Droid, and Odnu's plugins for
them run those. Grok Build takes
the plugin made for Claude Code too: `odnu hook claude-code` knows its events, and answers
them as `odnu hook grok` does. Antigravity CLI's turn ids are its conversation's with the
number of its steps, and its transcript has whole seconds: a call goes with the turn whose
prompt it follows there. OpenCode keeps its sessions in a database, so its plugin writes the
file that `log` names, and OpenCode's turn ids are those of its messages. Droid takes plugins
made for Claude Code too: `odnu hook claude-code` knows its events by their permission mode,
and answers them as `odnu hook droid` does. A turn of Droid's is the id of its prompt's
message.

| method | params | result |
|---|---|---|
| `agent.event` | `app` (the agent's name, `[A-Za-z0-9_.+-]{1,32}`), `event`, `pid` (its process), `name?` (the terminal's, `app` by default), `cwd?` (where it works now; its process's folder by default), `text?`, `kind?`, `turn?` (its own id for the turn), `log?` (its session log), `conversation?` (its own id for the conversation, below), `own?`, `terminal?` | `terminal`, `name`, `turn` (its latest). To `prompt`, `done`, `idle` and `error` also `recorded`, and `error` when the turn isn't. To `prompt` also `undone[]` and `redone[]` |

`event` is one of:

| | |
|---|---|
| `start` | its window opened, or was cleared |
| `answered` | a hook answered the prompt in `text` itself, and the agent never got it. In a terminal of Odnu's, where its status says it works all the same, the turn that opened with it is taken back, and one that opens with it a moment later is none |
| `prompt` | it was asked `text`: a turn starts. `own` says it gave itself the prompt, as when something it started in the background has ended |
| `blocked` | it waits for the person: `kind` (as in OSC 7501), and `text` for what it asks |
| `working` | it goes on |
| `done`, `idle`, `error` | the turn is over: finished, with its last words in `text`; interrupted; or failed |
| `exit` | its window closes |

- **One terminal for each process**, from its first `start` or `prompt`. Other events from
  a process nobody knows are answered with `terminal: null`, and so is an agent that
  another one, or a program in one of Odnu's terminals, started: it works in that one's
  turn (`within` names the terminal).
- **One for each `conversation`**, where an event names it (feature `agent.conversation`):
  Codex has one background process for all its windows, which runs the hooks of each. What
  started that process, and the terminal its environment names, then say nothing. A
  conversation is in one of Odnu's terminals if its `prompt` was just given to the Codex
  there, or that terminal's turns come from its `log`. A server without that feature takes
  all of them for one: look for it in `hello` first.
- **The answer to a prompt** comes once the files its turn starts from are recorded
  (`recorded: true`), or after 3 s: an agent whose hook waits for it changes nothing before
  then. `undone` and `redone` are its turns (`turn, input, files[]`) that were undone, or
  brought back, since it was last told. Nobody else tells it.
- **A prompt with the `turn` of the turn it is in** is a message in that turn. Any other
  ends that turn first.
- **What hooks leave out** the server finds out itself: that the process is gone, and from
  the files Claude Code keeps, that a question was answered or a turn interrupted. After
  `done`, the turn stays open while the agent says there it is still busy, as another hook
  may have it carry on. From Codex's `log`: that an error ended a turn, and that Codex goes on
  by itself, for its goal or after its process was replaced. A command that Codex asked a
  permission for was given it once a child of that process runs it. When Codex replaces its
  background process, each conversation it opens again goes on in the new one, and the turn it
  was in with it.
- `terminal` names the terminal the agent runs in, when that is one of Odnu's. Its turns
  come from what it reports there, so nothing is recorded, but a prompt is answered with
  `undone` and `redone`. A turn there whose prompt nobody typed (`codex "Fix it"`) has its
  words from the event.
- Its TerminalInfo has `outside: true`. Its screen here is text: what it was asked, what it
  asks, and what it said last. `terminal.send`, `terminal.keys`, `terminal.kill`,
  `terminal.restart` and `turns.reviewer` are refused, and no `server.stop` ends it.
- When its process ends, subscribers get `removed`, and its turns stay as an earlier run's
  (`restored`). A process that comes with the same `log` gets that terminal back, and
  subscribers get `created`.

### Turns

A turn runs from when the terminal's root status enters `working` until it is
`done`, `idle` or `error`, or the program exits. `blocked` stays inside the turn,
and so does a `clear` that follows it: that is how an agent says a prompt was
answered (Claude Code clears the record, then either reports `working` again or
goes on to `done`). If an agent clears and then reports nothing and prints
nothing for 5 seconds, the turn ends as `cleared`. A shell prompt (OSC 133) or
a reset that drops the status ends the turn at once. Turns follow the root
record only: records with an id of their own (Claude Code reports each subagent
and background task this way) never open or close a turn. A turn that opens with
no input sent since the last one was started by the agent itself (Claude Code does
this when a background task it launched ends); its `input` is empty, and the TUI
and `odnu turns` label it "(started by the agent)".
The repository is snapshotted at both ends as git tree objects, written from a
copy of the index, so the repository's own index, HEAD and refs are untouched.

A program that reports nothing has no status to follow. If its turns are inferred
(`infer_turns` in TerminalInfo, feature `turns.inferred`), they come from what is
typed and what it prints instead, and are marked `inferred`:

- A turn opens on an Enter on typed text, from `terminal.send`, `terminal.keys` or
  `wrap.typed`: a carriage return, or the kitty keyboard protocol's `CSI 13 u`. An
  Enter after Up or Down with nothing typed opens one too, since it sends a prompt
  from the agent's history; its `input` is empty. Any other Enter with nothing typed
  before it, or a line break inside a bracketed paste, opens nothing.
- It ends, as `quiet`, once the program has printed nothing of its own for 2 s.
  Output within 150 ms of input or of a resize is an echo or a redraw, not its own.
  `ended_ms` is its last output of its own.
- If the program then prints on its own for 1 s (with no gap over 0.5 s) before
  the next turn opens, the turn opens again: the agent was waiting on a menu and has
  been answered, or it paused. Keys pressed meanwhile were the answer, not the next
  prompt. A turn that was kept or undone in between stays closed.
- Text sent with an Enter while a turn is open went to the working agent: it belongs
  to that turn and opens no other.
- Gemini CLI gets inferred turns by itself: its command is `gemini`, also behind
  `env`, `npx`, `bunx`, `pnpx`, `node` or `bun`, and its package `@google/gemini-cli`.
  Any program can ask for them with `infer_turns: true`. A program that sends any
  OSC 7501 report stops inferring: from then on its turns follow its reports.

| method | params | result |
|---|---|---|
| `turns.list` | `id?` (one terminal: all its turns), `turn?` (with `id`: only that one), `unreviewed?` (across terminals, oldest first), `kept?`, `undone?` (with `unreviewed`: the latest kept turns too, as many as this, and the latest undone; feature `turns.keep`), `limit?` | `[TurnInfo]` |
| `turns.diff` | `id`, `turn?` (default: the latest finished turn), `path?` | `terminal, turn, diff, truncated` (diffs over 2 MB are truncated) |
| `turns.review` | `id`, `turn?`, `action` (`keep` · `undo` · `redo`), `force?`, `from?` (the terminal it is asked from) | `applied, restored[], deleted[], conflicts[], skipped[], backup, turn, left[], shared[], busy[]` |
| `turns.keep_fine` | (none) | `kept[]` (TurnInfo), `waiting[]` (`turn`: TurnInfo, `behind`: how many turns wait after it): in each checkout, every turn waiting with a ✓ kept, as far as the first that has to wait (feature `turns.keep`) |
| `turns.rewind` | `id`, `turn`, `force?`, `dry?`, `from?` | with `dry`: `turns[]` (TurnInfo), what it would undo, newest first. Else `applied, undone[]` (TurnInfo), `backup` (the files before the rewind), `stopped`: null, or the answer `turns.review` gave for the turn it couldn't undo, or `error, turn` (feature `turns.keep`) |
| `turns.note` | `id`, `turn?` (default: the latest finished turn), `text`, `verdict?` (`ok` · `look` · `problem`), `by?` or `from?` (a terminal id) | the turn's TurnInfo, with the note last in `notes` (feature `turns.note`) |
| `turns.ask` | `id`, `turn?` (default: the latest finished turn) | `terminal, turn, by`: the review has started, by the reviewer agent if one is marked, else the review command (feature `turns.ask`) |
| `turns.reviewer` | `id?` (mark that terminal's agent as the reviewer of the project it works in) and `off?` (that one, or with no `id` every one, is no reviewer any more); with neither, nothing changes | `reviewers[]` (`id, name, running, project, task, waiting[]` each: `task` is `terminal, turns[], sent_ms`, what it was given and hasn't answered, or null; `waiting[]` its project's turns in the queue, `terminal, turn`, in order), and as before there were several, `reviewer` (`id, name, running` of the first, or null), `task` and `waiting[]` (its) (feature `turns.reviewer`) |

- **undo** restores the turn's files to how they were before it, and **redo**
  re-applies them. Both refuse, with `applied: false` and the list of `conflicts`,
  if any of those files changed since. They also refuse, with an error, while any
  terminal has an open turn in the same checkout. `force` overrides both checks.
- Every undo or redo first snapshots the current state. Its tree id is `backup`,
  so `git restore --source=<backup> -- <path>` brings back anything a forced
  restore overwrote.
- **Who keeps a turn.** With `keep = "auto"` under `[review]` in the server's config
  (the default), the server keeps a turn that ends `unreviewed` when no review is
  coming for it: no reviewer agent is marked, and the review command doesn't review
  every turn. It sets `auto_kept`. With a review coming, the turn waits; a note with
  the verdict `ok` keeps it, as long as every earlier finished turn in the same
  checkout (`repo`), any terminal's, in the order they started, is kept, undone or
  kept then too. One with `look` or `problem` waits, and so does every turn after it
  in that checkout; their `after` names it. A note with `look` or `problem` on an
  `auto_kept` turn makes it `unreviewed` again. Each keep sends a turn event
  (`turns`). With `keep = "you"`, turns are kept only by `turns.review` and
  `turns.keep_fine`.
- **The bulk keep** (`turns.keep_fine`) keeps, in each checkout and in that order,
  each waiting turn whose verdict is `ok` and that isn't being reviewed, and stops at
  the first that isn't. These are kept as by `turns.review`: not `auto_kept`.
- **A turn's verdict** is that of its note by `odnu` with `look` or `problem`, if it
  has one, which no later note takes back; else its latest note's that has one.
- **A project's flags.** When a turn ends with files changed, the server checks the
  change against the `[[flag]]` tables in `.odnu.toml` at the root of its project
  (the main checkout, for a worktree): `why`, `files` (globs from the root, as git
  reads them), and `removed` and `added` (regexes for lines the change took out or
  put in; a changed line is both; with neither, any change to a file counts). A
  turn that sets one off, changes `.odnu.toml`, or ends while the file can't be read
  gets a note by `odnu` with the verdict `look`, listing each, before any keep: it
  waits until `turns.review` keeps or undoes it. Not for the reviewer agent's own
  turns.
- **A project's checks.** `[[check]]` tables in the same file (`name`, `run` as
  words, `files` globs, `timeout` in seconds, 900 when left out) name commands the
  server runs after such a turn, each that names no files or a file the turn changed:
  in the worktree `odnu-checks` beside the repository, brought to the turn's end
  snapshot first, one turn at a time, with the login environment. Meanwhile the turn
  has `checking: true`, and nothing keeps it. The answer is a note by `odnu`: with no
  verdict when every check passed, else `look`, with how each failed one ended
  (`exit N`, or `didn't finish in N s`, when it was ended) and the last 15 lines it
  printed. A check under way when the server stops isn't run again.
- **A rewind** (`turns.rewind`) undoes the turn and every later finished turn in its
  checkout, any terminal's, that is `unreviewed` or `kept`, newest first, each as
  `turns.review` undoes one, `force` included. It stops at the first that isn't
  undone, and answers what was.
- **A note** is what a review found: a verdict, `ok` (fine), `look` (worth a look)
  or `problem`, or none for a plain note, and its words. Anyone may write one: you,
  a review command, an agent in another terminal. `by` says who in a few words; or
  `from`, the id of the terminal it came from, which the server names as
  `<name> <id>` (`odnu note` sends the id of the terminal it runs in, from
  `ODNU_TERMINAL_ID`); with neither it is `you`. The words are cleaned before they
  are kept, to what a terminal would show of them: escape sequences are taken out
  where vte, the parser under Odnu's screen, ends them, and so are the bodies of DCS,
  SOS, PM and APC strings, which no terminal shows. Control characters other than
  line breaks (tabs become spaces) and characters that reorder text are taken out
  too. Hidden characters, which a model reads and a person doesn't see, are shown as
  marks such as `⟨U+E0049⟩`: tag characters, variation selectors 17 to 256, and
  U+200B, U+2060 and U+FEFF. Spaces at line ends and blank lines at either end are
  trimmed, and past 4,000 characters the rest is cut, marked with `…`. Words that clean to nothing are refused, as is a verdict not in
  the list. A turn keeps its last 20 notes. A note is saved with the turn before
  the answer, and a turn event (`turns`) follows.
- **A second opinion** (`turns.ask`) runs the review command set under `[review]`
  in the server's config, in the turn's repository, with the turn on stdin. Its
  answer comes back as a note by the command's `name` (by default the program's),
  with the verdict from its first `VERDICT:` line. Reviews run one at a time; while
  one is asked for or running, the turn has `reviewing: true`, and a turn event
  (`turns`) follows each change. Refused with no command set, and for a turn that
  is still open, already being reviewed, or `empty`. A review that fails, gives no
  answer or runs past its `timeout` leaves a note saying so. With `every_turn`,
  each turn that ends `unreviewed` is asked about with no call, and one undone
  before its review starts is passed over. [A second opinion](https://odnu.dev/docs/second-opinion.html)
  describes what the command reads and how it answers.
- **The reviewer agent** (`turns.reviewer`) is one terminal's agent that reviews the
  others' turns in the project it works in (its `project`): each project has one at
  most, and marking another there moves the mark. A turn's project is the one of the
  checkout it was recorded in. While a project's reviewer runs, `turns.ask` queues a
  turn of the project for it, ahead of the rest, and the review command's
  `every_turn` waits there. Every other terminal's turn in the project that ends
  `unreviewed` is queued; a turn in a project with none gets no review. When the reviewer is free (running, no turn
  open, its root record `idle`, `done` or `error`, or quiet when its turns are
  inferred, and nothing typed into it for 2 s), the server types in the next task as
  `terminal.send` does, text then Enter: one line naming the turn, `odnu show ID
  TURN` to read it and `odnu note ID TURN --verdict ...` to answer. The turns of one
  terminal waiting together go as one task, up to five. A note from the reviewer's
  terminal (`from`) on a turn it was given takes that turn off its hands. When its
  turn ends, or a minute after a task it never started on, each turn left gets a note
  by `odnu` saying there was no review. Its own turns are never queued, and one that
  changes files gets a note by `odnu` with the verdict `look`. An undone turn leaves
  the queue. While a turn is queued or in the task, it has `reviewing: true`.
  Refused as a reviewer: a terminal restored from the ledger, one without the
  ledger, or one in no project yet. When a reviewer's program isn't running (it
  ended, or was gone when the server started), its task and its project's queue are
  let go, each turn with a note by `odnu` saying so, and the turns after go on as if
  it had none, until it runs again. The mark is kept with the terminal across a server restart, and so are the
  task (with its `sent_ms`), the queue and the turns waiting for a second look: the
  server writes them down with its terminals as they change, so the next server, even
  after a crash, takes them up, leaving out a turn that is gone or undone. Removing
  the terminal ends it.
- In a shared checkout, undo and redo leave alone the files whose `by` names only
  other agents, and list them in `left`. A file whose `by` names this turn's agent and
  another is in `shared`: without `force`, nothing is touched and `applied` is
  `false`.
- While an agent has a turn open in the same checkout, undo and redo touch nothing
  without `force`: `applied` is `false` and `busy` names those terminals. Its next
  snapshot would take the undo for its own change, and what it is writing could be
  undone with the rest. (Before 0.15.0 this was an error.) The agent in `from` doesn't
  count: it is waiting for the answer, and what it undoes in its turn is a change of its
  turn. `turns.rewind` takes `from` too.
- The reviewer agent's task starts by naming the reviewer itself (`You are NAME
  (ID), the reviewer`), so it knows its own changes in another agent's turn.
- **The reviewer's own copy:** when the reviewer's terminal was started with
  `worktree` (`terminal.run`), the server first puts the task's last turn (the latest
  of its turns and of the later turns it names) in that worktree: a commit of the
  turn's end snapshot, with its start snapshot as the parent, by `Odnu
  <odnu@localhost>` and unsigned, checked out detached, then `git clean -fd`
  (ignored files stay). Not when another running terminal works in that worktree,
  when the turn was made there or has no snapshot, or when the worktree holds changes
  not committed and isn't at such a commit already. The task then says where the
  copy is and to rerun the checks there, or that the folder wasn't refreshed and why.
  The reviewer's turns in its copy that change files are kept by the server, with a
  note by `odnu` and no verdict; its next turn's start isn't counted as a change
  between turns.
- **A second look:** when a terminal's turn ends while a reviewer is marked, and the
  latest verdict among that terminal's earlier turns is `look` or `problem` (on a
  turn not undone and not being reviewed), that earlier turn is queued again, and
  the task names the later turn to read first. Its answer is a note on the earlier
  turn, as for any task.
- **Notes from Odnu** (`by: "odnu"`): a review that got no answer; the reviewer's
  own turn that changed files (verdict `look`, or none, kept, in its own copy); and,
  after an undo or redo, each turn
  still `unreviewed` in that checkout that didn't end before the undone turn began,
  whose diff names a file the undo or redo wrote, and whose version of that file
  differs from what is on disk now.

TurnInfo:

| field | meaning |
|---|---|
| `terminal`, `name`, `turn` | which turn; numbered per terminal from 1 |
| `state` | `open` · `finished` |
| `started_ms`, `ended_ms` | server clock |
| `input` | the line typed or sent last while no turn was open (best effort): a line sent with Enter that started no turn, such as `/login` or an answer to a menu, gives way to the next, an Enter with nothing typed keeps the line before it (after Up or Down it sent a prompt from the agent's history, and `input` is empty), and an Enter after a backslash starts a new line of the same prompt; with no Enter, what was typed or sent. Ctrl-C throws away what came before it, and past 64 KB the end is kept, marked with `…`. For an inferred turn, what was typed before the Enter that opened it |
| `app`, `end_state`, `end_msg` | the reporting app, and how the turn ended (`done`, `idle`, `error`, `exited`, `cleared`, `quiet` for an inferred turn, or `stopped`: the server stopped during it) with its message |
| `notices[]` | `title, body, at_ms`: desktop notifications sent while the turn was open, at most 50; absent when there were none |
| `repo`, `base`, `head` | repository root and the snapshot trees |
| `files[]` | `path, status` (A/M/D/T), `added?, removed?` (absent for binary files), and `by[]`: the agents, by terminal name, whose edit calls (`Edit`, `MultiEdit`, `Write`, `NotebookEdit`; Gemini CLI's `write_file` and `replace`; Codex's `apply_patch`, one call per file) wrote the file while the turn was open, this turn's own and others' in the same checkout. `by` is absent when no call wrote the file or no session log could be read |
| `added`, `removed` | line totals |
| `skipped[]` | untracked files over 5 MB that were left out |
| `overlaps[]` | other terminals' turns that overlapped in time in the same checkout |
| `gap` | files changed between the previous turn and this one; not counted |
| `review` | `open` · `unreviewed` · `kept` · `undone` · `empty` (no changes, or no repository) |
| `auto_kept` | `true` when the server kept it, not a person (above); absent otherwise |
| `after` | for an `unreviewed` turn: `terminal, name, turn, verdict` of the earliest turn before it in its checkout that waits with `look` or `problem`; it may be built on it. Absent otherwise |
| `error` | why there is no diff, e.g. `not in a git repository` |
| `backup` | the snapshot taken before the last undo or redo |
| `ran[]` | the agent's tool calls, in order, as RanInfo (below); absent when there is no session log to read (feature `turns.ran`) |
| `ran_more` | calls past the 400 a turn keeps: counted, not listed; absent when none |
| `log` | the session log they were read from |
| `inferred` | `true` when the turn's start and end were inferred from typing and quiet, because its program reports nothing (above); absent otherwise |
| `notes[]` | `by, verdict?, text, at_ms`: what reviews found, oldest first (`turns.note`); absent when there are none |
| `reviewing` | `true` while the review command or the reviewer agent is asked about it or reviewing it (`turns.ask`, `turns.reviewer`); absent otherwise |
| `checking` | `true` while the project's checks run on what it left; absent otherwise |
| `termaxa` | what Termaxa did with the agent's commands and writes, as TermaxaInfo (below); absent unless Termaxa judged some (feature `turns.termaxa`) |

RanInfo:

| field | meaning |
|---|---|
| `tool` | the agent's own name for it: `Bash`, `Edit`, `Write`, `Read`, `Grep`, `Glob`, `Agent`, `WebFetch`, an MCP tool's name... for Claude Code; `exec_command`, `apply_patch` (one call per file the patch writes), `web_search`... for Codex, and `exec` for code that called nothing its log tells of; `run_shell_command`, `write_file`, `replace`, `read_file`... for Gemini CLI |
| `what` | what it was given, on one line, at most 1,000 characters: the command (a newline shown as `⏎`), the file (relative to the repository when inside it), the pattern, the URL, a subagent's task |
| `at_ms` | when the agent made the call, by the log's clock |
| `ok` | `true` or `false`; absent when the log has no result for it (interrupted, or still running when the turn ended) |
| `error` | what came back when it failed, on one line, at most 300 characters: an exit code and output, a hook's refusal, a prompt answered no |
| `by` | the subagent that made it, as `agent: <its task>` |
| `gap` | `true` when it was made after the turn before ended and before this one started, by a subagent left running, say |

The calls come from the agent's own session log. Claude Code keeps one per session,
and while it runs, `<config>/sessions/<pid>.json` names the session of that process
(`<config>` is the program's `$CLAUDE_CONFIG_DIR`, else `~/.claude`). The server uses
the session of the terminal's program, or of a process it started, and reads
`<config>/projects/<folder>/<session>.jsonl` and its subagents' logs. A turn's calls
are read when it ends, and again 2 s later, since Claude Code writes its log a moment
after the fact. A turn event (`turns`) follows when they change.

Codex and Gemini CLI name their logs nowhere a terminal could look. Codex's plugin does
(`log` in `agent.event`), and then that one is read. Otherwise, when a turn ends, the
server looks for a Codex or Gemini CLI process in the terminal's process session,
and among the logs that agent wrote while the turn ran (Codex's
`$CODEX_HOME/sessions/<day>/rollout-*.jsonl` for the folder it works in, Gemini CLI's
`<home>/.gemini/tmp/<project>/chats/*.jsonl` for its project) takes the one that took
the turn's prompt, the same but for spacing. With none, it keeps the log the
terminal's turns came from so far, or takes the only log that took a prompt at all.

Each log's format is its agent's own and undocumented: if one changes, `ran` is empty
for that agent's turns and nothing else is affected.

TermaxaInfo:

| field | meaning |
|---|---|
| `mode` | how Termaxa judged them: `watch` (a project with no policy, by its built-in starter), `observe` or `enforce` |
| `judged` | the agent's commands and writes it judged in the turn |
| `calls[]` | each verdict that wasn't a plain allow, in order, at most 50: `at_ms, command, decision` (`deny`, `ask`, or `allow` for an allowed command it copied files for first), `enforced` (`false`: what enforcement would have done; the command ran), `floor` (held by its floor), `reason?`, `copied?` (what it copied aside first, `PATH — N files`), `backup?` (that copy's name), `ran?` (for an ask put to the person: whether the command then ran). Text on one line, at most 1,000 characters for a command and 300 for the rest |
| `more` | verdicts past the 50: counted, not listed; absent when none |
| `sandbox` | the Docker Sandbox the turn ran in, which has the copies: `sbx exec -it NAME termaxa rollback BACKUP` puts one back; absent outside one |
| `why` | why Termaxa judged none of it, in a sandbox where it was to watch and couldn't: `judged` is 0 then. Absent otherwise |

Termaxa's verdicts come from its own record. For a Claude Code turn whose calls
include a command or a write, once the turn has ended, the server runs
`termaxa log --json -n 2000` from the program's PATH, with the program's environment,
in the turn's repository, and keeps the lines of the terminal's Claude Code session
(the session its log is named for) from after the turn before ended to the turn's
end: `hook` lines are verdicts, and `post` lines say what then ran. It reads them with
the session log, so again 2 s later; a later read that sees less keeps what was read
before. Without `termaxa` on that PATH, or when it doesn't answer within 3 s, a turn
has no `termaxa`. An MCP tool's call, which Termaxa only notes (`seen`), isn't counted.

For a terminal in a sandbox, the server reads the record's own files instead, the last
16 MiB of each `STATE/sandboxes/NAME/termaxa/projects/*/logs/audit.jsonl`, and follows
no link: the agent in the sandbox can write that folder, and a `termaxa` run on it here
could be led out of it.

`terminal.run` takes `ledger: false` to switch turns off for a terminal.

Each repository's turns are saved under `refs/odnu/ledger`: a tree with
`turns.jsonl`, one record per turn, and the snapshots they name. A turn is saved when
it opens, when it closes, and before a review's answer. When the server starts, each
earlier run comes back as a terminal with `restored: true` that holds its turns and
runs nothing; `terminal.restart` refuses it, and a new terminal can take its name. A
turn still open when the server stopped is closed then (`stopped`), diffed to the
files as they are. Turns waiting for review are kept until reviewed; reviewed ones
are dropped 30 days after they ended. Each record names the session of the server
that saved it (`server`), and a server brings back and saves only its own session's
runs: another session's records, and another worktree's, are kept as they are. A
record saved before 0.17.1 names none: its run is the session's whose layout lists
its terminal, else the default session's, and that session's server names it when
it next saves. A repository with no `refs/odnu/ledger` yet is read from
`refs/corral/ledger`, where corral (Odnu's name before 0.12) saved it; the first save
writes `refs/odnu/ledger` and leaves the old ref as it was.

### Events

| method | params | result |
|---|---|---|
| `events.subscribe` | `terminals?`, `labels?` | `seq, terminals[]`, then `event` notifications |

### The window for clicks

A clicked notification shows its terminal in one window, which every click shares
(feature `ui.show`):

| method | params | result |
|---|---|---|
| `ui.window` | — | `id?`. This connection is that window until it ends, and gets a `ui.show` notification for each terminal to show. `id` is the one clicked last while there was no window, in the 20 seconds after one was asked for |
| `ui.show` | `id?` | `window`: `open`, and it was told to show terminal `id`; `none`, so open one (`odnu ui --clicks`), which starts on `id`; or `opening`, when another caller was told that in the last 20 seconds, and it starts on `id` instead. Without `id`, it only says which |

With more than one such window open, the newest is told.

### The page for a phone

The server can serve a page for a phone (feature `phone`), on this machine only: it
listens on `127.0.0.1`, and a private network in front of it carries it to the phone.
`odnu phone` does these calls, and sets Tailscale up:

| method | params | result |
|---|---|---|
| `phone.status` | — | `on, port, url, error?, pairing: {expires_ms} \| null, phones[]`: whether the page is on, the port it listens on (null when it doesn't, `error` then saying why if it should), the address phones reach it at, whether a code waits to be used, and each paired phone's `id, name, paired_ms, seen_ms, open` (it has the page open now) and `notified` (it is told when a terminal needs you) |
| `phone.on` | `port?` (default: the last one used, else 7501; 0: any free one), `url?` (the address phones reach it at: `https://HOST[:PORT]` and nothing after it, or plain http for `localhost`), `parent?` (the terminal the client runs in) | as `phone.status`. It stays on for the next server too |
| `phone.off` | — | as `phone.status`. Forgets `url`, and keeps the phones |
| `phone.pair` | `parent?` | `code, expires_ms, url`: a code that pairs one phone, in ten minutes and five tries. A new one ends the one before it. Refused (`2`) while the page is off |
| `phone.unpair` | `id` (its id or name) or `all` | `unpaired[]` (`id, name`). What it has open closes at once |
| `phone.log` | `limit?` (default 50) | what phones did, the latest last: `at_ms, phone, name, did` (a method, `paired`, or `notify` with `on`), its parameters, with `text_chars` in place of a `text`, and `failed` when it was refused |

`phone.on` and `phone.pair` are refused (`-32602`) for a `parent` that is an agent's
terminal.

**Over HTTP**, the page itself needs no key: `GET /` and its files. The rest is for the
page alone. A request's `Host` must be `url`'s, or `localhost` or `127.0.0.1` with the
port, else it gets `421`. A POST must have the page's own `Origin`, and nothing may come
from another site (`Origin`, `Sec-Fetch-Site`) or over Tailscale's Funnel
(`Tailscale-Funnel-Request`), else `403`. All but `/pair` need both halves of the key
`/pair` gave, one in its cookie and one in the header `Odnu-Key`, else `401`. The cookie
is `odnu-SESSION-PORT`, PORT being that of the address the page was opened at, since a
browser sends a name's cookies to all its ports: two Odnus behind one name, such as in WSL
and on Windows itself, keep their phones apart. One paired by 0.33.0 or before holds
`odnu-SESSION`, read until the page renews it under the new name. A refusal is
`{"refused": WHY}`.

| request | what it does |
|---|---|
| `POST /pair` | `{code, name?}`: pairs the phone: `{id, name, key}`, `key` being the half for the header, with the other in a cookie. A phone that sends the key it has gets a new one, and stays the phone it was |
| `POST /rpc` | `{method, params?}`: one call of this protocol, answered with `{result}` or `{error: {code, message}}`. Only what the page uses: `terminal.run` (its `env` left out), `send`, `keys`, `scroll`, `resize`, `ack`, `kill`, `restart`, `rm` and `merge`, `turns.list`, `diff` and `review`, `phone.status` and `unpair`. `resize` and `scroll` are for a terminal the phone has a `/screen` of: the size is lent to that stream, and without `rows` and `cols` it goes back. `turns.list` without a `turn` has `ran_count` in place of each turn's `ran` |
| `GET /events` | a stream of notifications as `text/event-stream`: `phone.hello` (`id, name` of the phone, `notified`, `machine, version, now_ms`), `events.resync` with every terminal, then `event`s. Each terminal has `board` too: its `group` on the board (`needs`, `working`, `review`, `idle`), the board's `words` for it and since when (`since_ms`), and whether it's an `agent`. It renews the cookie |
| `GET /screen?id=ID&lines=N` | a stream of one terminal's lines (as `terminal.history`, `N` of scrollback, at most 1,000). With `&rows=R&cols=C`, at that size, lent to the phone until the stream ends. Each `phone.screen` has `rows, cols, cursor?, alternate_screen, mouse` and how to make the lines from those before: take `drop` off the front, make it `total` long, and put each `[index, line]` of `set` in its place. The first makes them from none. `phone.gone` (`message`) says there is no such terminal, and ends it |
| `POST /notify` | whether this phone is told when a terminal needs you: `{key, on, away_s}`, `key` being the one to make a browser's push subscription with (`applicationServerKey`) and `away_s` how long nobody must have typed at the computer (`phone_after`). `{subscription}`, as the browser's `toJSON()` has it, turns it on or changes where, and `{off: true}` turns it off. With `test: true` a message goes there first, and if it can't, nothing changes and the refusal (`502`) says why |

A message to a phone is a Web Push one (RFC 8030, 8188, 8291 and 8292). It says, in JSON,
`title`, `body`, the terminal's `id` and since when (`at_ms`), or has `test: true`.

Both streams say `phone.beat` (`now_ms`) every 15 seconds.

## Notifications

| method | params |
|---|---|
| `terminal.output` | `id, data` (base64): the program's output as the screen took it. An escape sequence or a character cut off at the end of one read comes with the next, so a `terminal.snapshot` never lands inside one. |
| `terminal.snapshot` | `id, rows, cols, snapshot` (base64), after a resize or when a viewer fell behind |
| `event` | `seq, type, changes[], terminal` |
| `events.resync` | `seq, terminals[]`, when a subscriber fell behind; replaces its state |
| `wrap.input` | `id, data` (base64), to an `odnu wrap` connection: input for its program |
| `ui.show` | `id`, to a `ui.window` connection: the terminal to show |
| `server.stopping` | `terminals`: `kept` (they keep running, for the next server) or `ended`. Sent to every connection as the server stops, so a client can wait for the next server or not. |

`type` is `created`, `updated`, `exited`, `restarted` or `removed`. For `updated`,
`changes` names what changed: `status`, `activity`, `attention`, `notice` (a
desktop notification arrived), `title`, `size`, `life`, `name`, `labels`, `turns`
(a turn opened, closed, or was reviewed), `shared` (its `shared` files), `worktree`
(a merge took its work in), `dir` (its program works in another folder now) or
`project` (and so in another project). Every event carries the complete TerminalInfo after the change.

## TerminalInfo

| field | meaning |
|---|---|
| `id`, `name`, `argv`, `cwd`, `labels`, `parent` | identity; `cwd` is the folder it started in |
| `dir` | the folder the program in front in it works in, as last looked at (every second while it runs): where the TUI starts a new shell beside it. Absent until known, and for a wrapped terminal |
| `life` | `running` · `exited` · `restarting` · `stopped` (back after the machine restarted, its program gone: `terminal.restart` starts it again) · `waiting` (a wrapped program the server expects its wrapper to bring back) |
| `pid`, `exit_code`, `exit_signal` | the process |
| `restart`, `restarts`, `restart_at_ms` | the restart policy, how many restarts, and when the next one happens |
| `rows`, `cols`, `title` | the terminal; `title` is the one the program set (OSC 0 or 2), without control characters, characters that reorder text or hidden characters, cut at 200 characters |
| `lent_to` | the client that has that size on loan, by the name it gave in `lend_to`: a phone that shows the terminal (absent otherwise) |
| `reported` | the program ever sent an OSC 7501 report |
| `records[]` | `id, via, state, kind?, progress?, app?, title?, msg?, at_ms`. `via` is `osc` for in-band reports, otherwise the `status.report` source. `app` is inherited from the nearest ancestor. |
| `activity` | `active` · `quiet`, inferred from output timing (quiet after 1.5 s) |
| `attention` | `{reason, kind?, msg?, from}`, or absent. Reasons in priority order: `blocked`, `error` (unseen), `exited` (failed, unseen), `notice` (unseen), `overlap` (another agent changed a file in `shared`, unseen; `msg` says who and which), `done` (unseen, and not the reviewer's), `bell`. "Unseen" means newer than the last `terminal.ack`. |
| `notice` | `{title, body, at_ms}`: the latest desktop notification (OSC 777), kept after it is seen; absent if there never was one |
| `summary` | one word: the most urgent reported state, else `exited` · `restarting` · `stopped` · `waiting` · `active` · `quiet` |
| `turn` | goes up each time the root record leaves `working` (including into `blocked`, so it counts more often than ledger turns) |
| `turns_unreviewed`, `turn_open` | the ledger: finished turns waiting for review, and whether one is in progress |
| `turns_flagged` | of the turns waiting for review, those whose latest verdict is `look` or `problem` (absent when none) |
| `created_ms`, `last_output_ms` | server clock |
| `last_input_ms` | server clock: when someone last typed into it (absent if no one has, and before 0.21) |
| `wrapped` | its program runs in another terminal through `odnu wrap` (absent otherwise) |
| `outside` | an agent in a window of its own, known by what its hooks say (`agent.event`); nothing is typed into it from here (absent otherwise) |
| `conversation` | its agent's own id for the conversation it is in, once Odnu knows it: Claude Code's session or Codex's (absent otherwise, and before 0.30) |
| `restored` | an earlier run's turns, brought back from the saved ledger or left by an agent in a window of its own that ended; runs nothing (absent otherwise) |
| `reviewer` | its agent is the reviewer (`turns.reviewer`): other terminals' turns go to it (absent otherwise) |
| `worktree` | `{path, branch, repo, merged?, merged_turn?}`: the git worktree it was started in (`terminal.run` with `worktree`), the checkout it was made from (absent for one from before 0.20), and from `terminal.merge`, the branch's last commit as the last merge took it in (full) and that merge's last turn; absent otherwise |
| `shared` | `[{path, with[]}]`: files its recent turns changed that other agents (`with`, by id) changed too in the same checkout: in a turn of theirs that ran at the same time (by that turn's files, or by this turn's `by`), or in a turn of theirs waiting for review while this one's waits too. Recent: waiting for review, or kept by Odnu and ended since the last `terminal.ack`. Absent when none. Feature `turns.shared` |
| `to_merge` | its worktree has kept work that the last `terminal.merge` hasn't taken in, and no turn of its is open or waits for review (absent otherwise). Feature `worktrees.to_merge` |
| `project` | `{name, root}`: the project it works in, from the folder of what runs in front in it, looked at every second: the git repository that folder is in (a worktree's is the repository it came from, so its root is that repository's), or the folder itself when it is in none. `name` is the root's folder name, `~` for the home folder |
| `infer_turns` | its turns are inferred from typing and quiet now: asked for (or Gemini CLI), recorded, and nothing reported yet (absent otherwise) |
| `brief` | the turn a board shows, absent before the first: the open one, else the latest waiting for review, else the latest. `{turn, state: "open" \| "finished", started_ms, ended_ms?, input, files, review}`, where `input` is the prompt's first line with text, at most 120 characters (empty when the agent started the turn itself; for a task Odnu gave the reviewer, the turns it is about: `alpha turns 2 and 3`), and `files` how many files it changed (known once it ends). `verdict` is the latest verdict among its notes (`ok`, `look`, `problem`), else `note` when none has one; absent when the turn has no notes. |

## OSC 7501 inside terminals

Odnu implements the [Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status),
revision 0.4:

- Full replacement per record. `clear` removes a subtree. Records are capped at 256,
  and the least recently updated record is evicted.
- Reports that break a limit or the id grammar are discarded in full, whichever pair
  breaks it: also one that a later pair with the same key replaces, or that is skipped
  for a byte outside the value set. An `id` with such a byte discards the report
  rather than reaching the root record. So are reports whose base64 fails to decode,
  or whose text contains a control character. The server log names the rule that
  discarded each one. An empty `title` or `msg` is the same as none.
- A report counts only when BEL or ST ends it. One that CAN, SUB or another escape
  sequence cuts off is not acted on, and the same goes for titles, OSC 133 and OSC 777.
- [termstate's conformance cases](https://github.com/linyiru/termstate/tree/c96016687b4613fddc9a213477910795f0f5ba37/spec-tests)
  check all this: Odnu gives their answer in every case it runs but two, which keep
  `idle` records at a prompt (see the next point).
  [`tests/osc7501`](https://github.com/odnudev/odnu/tree/main/tests/osc7501) says which
  cases are left out, and why.
- On process exit or OSC 133 `A` (a new prompt), `working`, `blocked` and `idle`
  records are dropped, and `done` and `error` records stay. RIS clears all records.
- The probe `ESC ] 7501 ; ? ST` is answered with
  `ESC ] 7501 ; ? : states=idle,working,done,blocked,error : kinds=permission,question,auth ESC \`
  (without the spaces). Odnu also answers DA1, DA2 and DSR (5, 6, ?6), so the
  probe-then-`CSI c` detection scheme works.
- That reply is the only thing the terminal ever sends back. Ids, titles and messages
  are never echoed.

## OSC 777 inside terminals

`ESC ] 777 ; notify ; <title> ; <body> BEL` (or `ST`) is a desktop notification.
Odnu draws nothing for it. It becomes attention instead (feature `osc777-notify`):

- `attention` is `{reason: "notice", from: "notify", msg: "<title>: <body>"}` until
  the terminal is acked. It ranks below `blocked`, `error` and a failed exit and
  above `done` and the bell. A `blocked` prompt that comes after hides it until the
  prompt is answered; an ack clears it with everything else.
- The event that carries it lists `notice` (and `attention`) in `changes`.
  `TerminalInfo.notice` keeps the latest one after it is seen; the open turn, if
  any, keeps each in `notices`.
- The body may contain `;`. vte, the parser, keeps the first 16 fields of an OSC,
  so a body keeps 12 semicolons; when the limit is hit the body ends in `…`.
- Text is shown on one line: whitespace runs become one space, control characters
  and characters that reorder text are dropped, and hidden characters are shown as
  marks, as in a note's words. The title is cut at 80 characters and the body at
  500, a cut marked with `…`.
- Other OSC 777 commands (`precmd`, `preexec`, …) are ignored, as is a notification
  with neither title nor body.

Termaxa sends one when it refuses a command under Claude Code: its PreToolUse hook
answers with `terminalSequence` set to
`ESC ] 777 ; notify ; Termaxa ; refused: <reason> (<command>) BEL`, and Claude Code
writes it to the terminal. Since Termaxa 930f6eb the reason comes first and the text
carries no `;` (Termaxa shows one as `,`), so the field limit above never cuts it.
The agent goes on working, so this is the only sign of the refusal outside the
agent's own screen.
