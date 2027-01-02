# What is tested

`cargo test` runs 358 unit tests and 180 end-to-end tests against a real server process.
Three of them act as another user, which needs root; without it they pass at once.
CI runs them on every change, both on the glibc build and on the static musl build that
releases ship, and the release workflow runs them again on the very binary it
publishes. On Windows, CI runs the unit tests and Windows's own end-to-end tests
(`tests/windows.rs`) on the build the release ships, and checks, as the release does,
that the C runtime is inside `odnu.exe`. What they check:

- **OSC 7501 conformance:** the parsing rules, limits, id grammar, lifetime rules and
  the feature probe from the rev 0.4 spec. The probe reply is checked to arrive before
  the DA1 sentinel, as the spec's detection scheme requires. termstate's conformance
  cases run too, 176 of its 185 (the rest read replies to the probe, or keep fewer
  records), each stream cut at every byte. Odnu gives their answer in all but two,
  where it drops `idle` records at a prompt, as the spec allows.
- **Status, turns and waits:** reports drive status, `send --wait` returns at the end
  of the turn, a permission prompt raises attention, and answering it finishes the turn.
  An answered prompt keeps one turn even when the agent clears its status first, and a
  turn held that way closes if the agent then goes silent. A turn the agent starts
  without a prompt is recorded and labelled as such. An agent started in a shell
  after a `cd`, the shell opened outside any repository, has its turns taken where
  it works, with its files.
- **Inferred activity:** for silent programs, status only ever comes from output
  timing, and it never creates status records.
- **Inferred turns:** a stand-in agent that reports nothing
  (`examples/fake-quiet-agent.py`) gets a turn per prompt, with its files, from an
  Enter on typed text until its output stops. Typing without Enter, an Enter alone,
  and line breaks inside a paste open no turn; Up and then Enter, a prompt from
  history, does. A turn that ended at a menu picks up again once the menu is answered
  and the agent works on, and undo works on it. Echoes and redraws don't count as the
  agent's output, and a turn already kept isn't picked up again. A program named
  `gemini` gets inferred turns by itself, also behind a launcher; the same program
  under another name doesn't, and a program that reports status never does.
- **External reports:** they raise attention, refuse control characters, and drop on exit.
- **`odnu wrap`:**
  - The API feeds a terminal whose program runs elsewhere. Status comes from its
    output, and what's typed becomes the turn's prompt.
  - A turn's prompt is the line sent last before it: `/login`, a menu answered with
    Enter and a pasted code before it are left out, and a backslash and Enter join
    two lines of one prompt.
  - Input sent through Odnu comes back to the wrapper. The outer terminal decides
    the size, and restart is refused.
  - Only the opening connection may feed it, and a wrapper that vanishes means a
    hangup that closes the open turn.
  - The real wrapper, inside a terminal, records typed input and input sent through
    Odnu as two turns with their files.
  - It passes on the program's exit code, and it runs the program directly when it
    can't record.
  - Inside tmux, a program that asks what Claude Code asks first (background colour,
    kitty keyboard, the status probe, each followed by `CSI c`) gets each answer
    exactly once, with the probe's answer in its place. Sequences split between
    reads are put back together, and a key is never held back.
  - Answers from the terminal (colour, version, the probe's) never end up in a
    turn's prompt.
  - The wrapper goes by the agent's name, so herdr can see the agent. Its command
    line stays Odnu's.
- **Agents in windows of their own:**
  - A process tells of itself through the API, and has a terminal with its status, what
    it asks and its turns. The answer to its prompt comes with the start's snapshot
    taken, and says which of its turns were undone or brought back, once.
  - Nothing is typed into it, ended or started again from Odnu, and neither forgetting
    it nor `odnu server stop --kill` ends it.
  - What hooks leave out is read from the files Claude Code keeps: a question, its
    answer, an interrupt, and a turn that goes on after its end was announced. So it is
    where there is only a session log.
  - It outlives the server with its turn open. Once its process is gone it leaves every
    list and its turns stay; the same conversation in another process goes on in the same
    terminal, and one that ended while no server ran comes back as an earlier run.
  - The Claude Code plugin's own scripts start the server, record a turn, answer
    `/odnu:undo` and `/odnu:turns`, and tell of the undo with the next prompt. With no
    Odnu, or one from before 0.28, they say so when a session starts, and never stop a
    prompt. In a folder without a git repository they say that nothing is recorded, and
    after `git init` the next turn is. An agent another one started is part of its turn.
    An answer that an app draws as Markdown, as T3 Code does, keeps its lines and names.
  - Copilot CLI's plugin hooks, run as Copilot runs them, record a turn with what it ran from
    Copilot's log, show a permission it asks for as needing you, answer `/odnu:undo`, and
    tell of the undo with the next prompt. Without Odnu they say nothing.
  - Grok Build's plugin hooks, run as Grok runs them, with no shell, greet a first session,
    record a turn with what it ran from Grok's log, show a permission it asks for as needing
    you, with what for from that log, answer `/turns` and `/odnu:undo`, and tell of the undo
    once, with the result of the next tool call. A turn stopped with Ctrl-C ends as it was.
    The hooks of an older plugin made for Claude Code, which Grok runs too, record Grok as
    itself. The plugin's manifest for Grok gives it those hooks, each the program alone.
  - Antigravity CLI's plugin hooks, run in `sh` as Antigravity runs them, record a turn with
    what it ran from Antigravity's transcript, leave a subagent's events to its turn, answer
    `/odnu:undo` in the model's place and tell of the undo with the next prompt, once. A turn
    stopped with Esc, of which no hook hears, is the one the next command ends and undoes, and
    the commands are no turns of their own.
  - OpenCode's plugin, as it calls `odnu hook opencode`, greets once, records a turn with what
    it ran from the file the plugin keeps, and answers its commands, the turns to pick from
    among them. A permission OpenCode asks for needs you until it is answered, and a turn
    stopped with Esc ends as it was. An undo is told of with the next prompt, once, and a
    command sent as a message is answered and no turn of its own. The same session in
    another process goes on in the same terminal once the first has closed.
  - Droid's plugin, as Droid runs `odnu hook droid`, greets once, records a turn with what it
    ran from Droid's log, a failed command with its exit code, and its last words from there.
    A permission Droid asks for needs you, with the call it waits on, until that call has run.
    A turn stopped with Esc, of which no hook hears, is the one the next command ends and
    undoes; the commands, typed either way, are answered in the model's place and take no turn,
    and the undo is told of with the next prompt. The same session in another process goes on
    in the same terminal. Droid running the plugin made for Claude Code is recorded as itself.
  - Codex's windows share one process, and each conversation has a terminal and turns of its
    own. One in a terminal of Odnu's is recorded there alone, also when its prompt came with
    the command or from the ones before. A turn goes on when Codex replaces that process in
    the middle of it, with or without a server there to see it, and a window that was closed
    meanwhile leaves the list. That an error ended a turn, that Codex goes on for its goal,
    and that what it asked for was allowed, is read from its log and its processes.
  - On the phone's page and in the TUI it is read, not typed to; notifications on the
    desktop come only when the config asks for them.
- **On Windows** (`tests/windows.rs`): Claude Code's hooks start the server on its named
  pipe, record a turn, and undo and redo it, by its commands and by Odnu's, with the
  file's line endings as they were; each answers at once, though the server it started
  runs on. The Codex plugin's own Windows hooks, run as Codex runs them (`cmd /C`, the
  plugin's folder in `PLUGIN_ROOT`), do the same, and answer at once though `cmd` hands
  on what their redirections replaced: the server is handed no handle but its own. The
  Claude Code plugin's MCP server starts from `mcp.cmd` with Odnu on `PATH`, or where
  install.ps1 puts it. The Copilot CLI plugin's hooks, run in PowerShell, record a turn and
  undo it, a prompt in other letters than English's coming and going back whole. None runs
  the `odnu` left in the folder it runs in. `odnu.exe hook grok`, as Grok Build runs it,
  records a turn with what it ran from Grok's log, and undoes it. Antigravity CLI's hooks, run
  in `cmd` in the plugin's folder, record a turn with what it ran from Antigravity's
  transcript, a file it wrote shown by its place in the repository, and undo it, a prompt in
  other letters than English's coming back whole. `odnu.exe hook opencode`, as OpenCode's
  plugin runs it, does the same with what the plugin keeps, and `odnu.exe hook droid`, as
  Droid runs it, with Droid's own log. An agent's terminal and its turns
  outlive a restart of the server. A program in a terminal of Odnu's own shows what it
  printed and how it ended to `odnu run`, takes what is typed, has the size it was
  given and Odnu's variables, reports its status in OSC 7501 through its console, and
  ends when killed. It outlives a restart of the server with what was set in it and its
  size, and one that ends while no server runs is heard of by the next. `odnu ui`, run in
  one of those terminals as in a console, shows a terminal, passes on what is typed and
  the arrow keys, opens PowerShell for `Ctrl-b c`, and leaves with `Ctrl-b d`, the
  terminals running on. One server listens for a session, and `odnu server stop` returns
  once its process is gone. `odnu wrap` runs a program as it is, and says that nothing is
  recorded; `odnu server autostart` says that it isn't on Windows yet. `odnu phone` finds
  a stand-in Tailscale on `PATH` as a `.cmd`, has it carry the page, opens the page once
  with Windows' own way of calling `curl`, and shows a code; a phone paired with it types
  into a program in a terminal of Odnu's own, the log keeping only how much, and
  `odnu phone off` takes the page off Tailscale again.
- **The Codex plugin in the real Codex** (`tests/codex/`), with a stand-in for the model;
  CI runs these on Linux with the oldest Codex the plugin is known to work with and with a
  newer one, and on a Mac with the newer. Codex takes it from the marketplace file and has its
  hooks reviewed. A turn of `codex exec` and one in Codex's own window are recorded and
  undone, the model never gets the message that undoes one, and hears of it with the next.
  What a model calls from code, as Codex's newer ones do, is listed by what it called.
- **The Copilot CLI plugin in the real Copilot CLI** (`tests/copilot/`), with a stand-in for
  the model; CI runs these on Linux and on a Mac. Copilot takes it from the marketplace file.
  A turn of `copilot -p` and one in Copilot's own window are recorded and undone, the model
  never gets the message that undoes one, and hears of it with the next. What a turn ran is
  read from Copilot's log, a turn stopped with Ctrl-C is the one `/odnu:undo` takes back, and
  a permission Copilot asks for needs you in Odnu.
- **The plugin in the real Grok Build** (`tests/grok/`), with a stand-in for the model; CI
  runs these on Linux and on a Mac. Grok takes it from the marketplace file. A turn of
  `grok -p` and one in Grok's own window are recorded and undone, the model never gets the
  message that undoes one, and hears of it with its next tool call; the session going on in
  another process keeps what its first turn ran. What a turn ran is read from Grok's log, a
  turn stopped with Ctrl-C is the one `/odnu:undo` takes back, and a permission Grok asks for
  needs you in Odnu. In a terminal of Odnu's own, Grok with no plugin has its turns recorded
  by what it reports, and what each ran read from its log.
- **The Antigravity CLI plugin in the real Antigravity CLI** (`tests/antigravity/`), with a
  stand-in for the Gemini API; CI runs these on Linux and on a Mac. Antigravity installs it
  from its folder. A turn of `agy -p` and one in Antigravity's own window are recorded and
  undone, the model never gets the message that undoes one, and hears of it with the next
  prompt; the conversation going on in other processes keeps what each turn ran. What a turn
  ran is read from Antigravity's transcript, a failed command with its exit code, and a turn
  stopped with Esc is the one `/odnu:undo` takes back. In a terminal of Odnu's own,
  Antigravity with no plugin has its turns recorded by what it reports, what each ran read
  from its transcript, and a permission it asks for needs you.
- **The OpenCode plugin in the real OpenCode** (`tests/opencode/`), with a stand-in for the
  model; CI runs these on Linux and on a Mac. OpenCode installs it with `opencode plugin`. A
  turn of `opencode run` and one in OpenCode's own window are recorded and undone, and
  OpenCode hears of an undo with the next prompt, the session going on in other processes.
  What a turn ran is read from what the plugin keeps, a failed command with its exit code, and
  a subagent works in the turn that started it. In OpenCode's window the commands are answered
  there and take no turn, one sent as a message with a word after it too; a turn stopped with
  Esc is the one `/odnu:undo` takes back, and a permission OpenCode asks for needs you in Odnu.
- **The Droid plugin in the real Droid** (`tests/droid/`), with a stand-in for the model;
  CI runs these on Linux and on a Mac. Droid installs the plugin from this repository as a
  marketplace, and takes every hook in it. A turn of `droid exec` is recorded and undone, the
  model never gets the command, and hears of the undo with the next prompt, the session going
  on in another run in the same terminal. What a turn ran is read from Droid's log, a failed
  command with its exit code. The commands answer typed either way and take no turn. Without
  Odnu, the command's own words tell the model what to say. Droid running the plugin made for
  Claude Code is recorded as itself.
- **What the Claude Code plugin draws** (`plugin/tests/`), in Claude Code's own test kit and
  with a stand-in for Odnu; CI runs these with the oldest Claude Code the plugin takes and
  with a newer one:
  - A turn that changed files ends with what it changed and an Undo for that very turn, also
    when it was stopped or cut off by an error, and in a conversation that is taken up again.
    One that changed nothing, one Odnu didn't hear of, and a subagent's are left as Claude
    Code draws them. Where nothing can be clicked the line names the command.
  - The pane lists the latest turn first, opens on the turn that was clicked, in front of
    another pane, unfolds its first files, and draws no more of a large turn than an app
    takes. It follows an undo made elsewhere, and once closed it asks for nothing.
  - A refused undo says why, and goes on only with **Undo anyway**. One runs at a time, and an
    older answer never overtakes a newer one.
  - Text from a file or an agent shows what a person can't see in it, as everywhere in Odnu.
  - With no Odnu, or one from before 0.28, it says what to do.
  - On Windows it runs `odnu.exe` by its path: the one on `PATH`, else where install.ps1 or
    cargo put it, and never a bare `odnu`, which Windows would look for in the project
    first. It finds one installed since it looked last.
- **The Claude Code plugin in the real Claude Code** (`tests/claude-code/`), in print mode
  with a stand-in for the model; CI runs it on Linux with the oldest Claude Code the plugin
  takes and with a newer one, and on Windows, where Claude Code runs the hooks in Git Bash
  and finds `mcp.cmd` for the MCP server. Claude writes a file and asks the plugin's MCP
  server which agents Odnu knows: the server names this Claude Code, which the hooks told
  Odnu of, and Odnu records the turn with the file it wrote.
- **The MCP server (`odnu mcp`):** run by an agent in a window of its own, it lists its
  turns and the agents, shows a turn or one file of it, undoes it, brings it back, refuses
  to undo what changed since, and leaves a note under the agent's name. Unit tests cover
  the protocol with its handshake and without, what a reviewer is offered, and answers too
  long to give whole.
- **Desktop notifications (OSC 777):** Termaxa's exact bytes, both terminators, split
  reads, `;` inside the body, the field limit, text that tries to reorder or control
  the screen, and hidden characters, marked. A notice is attention until acked, a permission prompt
  outranks it and it comes back after, it outranks `done`, it is kept on its turn,
  and `wait --until attention` returns on it. In the TUI it flashes without being
  acked, on the terminal you're on as well as on others, and it is acked once you
  switch to it (also when the TUI starts after it arrived), type into it, or pick
  it again. A key typed as it arrives leaves it; one typed three seconds later acks
  it.
- **Notifications:** a terminal that starts needing you sends one notification,
  through a command in the config with it in the environment: a question, a
  permission prompt, a finish, a program that fails, and a notice from any program,
  each titled with the terminal, its project and what it needs.
  The same report again sends nothing, nor does the same reason right after it was
  answered or with another in between, nor a finish right after typing. A wrapped
  program that fails sends one, and a wrapper whose window is closed doesn't. The
  next server takes over a terminal that needed you without notifying it again, and
  notifies what's new. With a display, the desktop's own tool gets the title and
  text, for the reasons the config names only. Stand-ins for notify-send, osascript
  and Windows' PowerShell come first on every test server's PATH, so no test shows
  one on the desktop of whoever runs it; Windows' gets only what WSLENV lets cross,
  as WSL does. Unit tests check that a program's words reach each tool as arguments
  or in its environment, never inside a script, that WSLENV lets them cross to
  Windows (a name flagged `/u` alone doesn't), that each way sends them one at a time
  in the order things happened, however long one takes, and that Windows is reached
  through a WSL session still open.
- **A notification's link:** each one carries `odnu:terminal/SESSION/ID` to a
  command of the config's own; `odnu ui` with that link, and no `--session`, opens
  on that terminal though another needs you, and a link to a terminal that's gone
  opens the TUI as usual. Unit tests cover the link (nothing in it a shell reads as
  more than words), what a Windows notification is given to open it with, and the
  script that registers `odnu:` for the Windows user before the notification links
  to it.
- **Clicking one, on WSL:** with a stand-in for Windows that opens each window Odnu asks
  for in a terminal, the first click opens one on its terminal, without looking at
  another that needs you on the way. The next ones show theirs in the same window and
  bring it forward: with the board open over it, after the server restarted, and for a
  terminal on another machine. One that's gone leaves the window as it is, and it says
  so. Clicks that come before the window is there open no second one, and it starts on
  the last. Once it's closed, the next click opens it again. Another machine's server
  can't say what it shows. What goes wrong is in the server's log. Unit tests cover what
  Windows is given to run: the link reaches `odnu` as one argument and no shell reads it,
  and Windows Terminal, which would end a command at a `;` in it, never gets it.
- **A project's flags:** a stand-in agent that runs each task as a command, in a
  project whose `.odnu.toml` watches a contract, proofs switched off, an axioms list
  and itself. A change to a function's body is kept as it ends; a weakened contract
  waits with Odnu's ⚑ naming the line, and so does the turn after it, and a ✓ from a
  review doesn't keep it. Proofs switched off and an axiom added in one turn are both
  said, and so is a change to the flags that leaves them unreadable. Keeping the
  flagged turn keeps what waited only behind it. Unit tests cover reading the flags,
  checking a change against real snapshots, and the note.
- **A project's checks:** a turn the checks pass waits while they run
  (`checking`), then gets a note saying so and is kept; they ran in the copy beside the
  repository, not in the agent's checkout. A turn they fail waits with Odnu's ⚑ and
  the end of what they printed; one that runs past its time is ended and flags the
  turn; one whose files the turn didn't change doesn't run.
- **The replay page:** after two turns of a stand-in agent, one of them flagged,
  `odnu replay` writes a page with both turns' prompts (an agent's markup escaped),
  the flag's note, the files and the diff's lines, counts and a strip that marks the
  flagged turn; `--out -` writes it out instead. Unit tests cover times, lengths,
  escaping, and file names any system takes.
- **Restarts:** policies back off, and an explicit kill stops them.
- **Terminals that outlive the server:** through `odnu server stop` and a new
  server, terminals keep their ids, names, programs (the same processes) and screens,
  colours included, and still take input. A program printing all along loses not one
  line, and one that prints far more than a terminal holds unread never blocks while
  no server reads it. A program that ends while no server is there is reported with
  its exit code by the next. A crashed server (`kill -9`) loses no terminal either,
  and the next shows each screen with its scrollback as the crashed one last wrote it
  down. An agent's open turn stays open across the restart and ends with every file and
  every call it made, before the restart and after. An agent run through
  `odnu wrap` comes back to the next server with its turn, after a stop and after a
  crash, and lets go after `--kill`. The TUI waits for the next server and comes back
  to the terminal it showed. After a reboot (holders killed), terminals come back
  stopped, without raising attention, and start again on `odnu restart`; one set
  to restart always starts by itself. They get the login environment, or their own
  with `restore_env = "saved"`. A program in a terminal of Odnu's is told that its terminal
  is Odnu's, and nothing of the terminal app, tmux, screen or zellij that the terminal was
  started from, the rest of its environment kept. A server started while the last one still holds the
  session waits for it, and one started while a server listens leaves at once. Unit
  tests cover a screen carried to the next server (scrollback, colours, cursor, modes,
  the alternate screen) and passing a terminal between processes.
- **Starting with the machine:** with a stand-in `systemctl`, `odnu server autostart`
  writes a systemd user unit and enables it (on macOS, a LaunchAgent); what it runs at
  login, a login shell starting this Odnu, starts the server; `--off` takes it away,
  and with no systemd to reach, it says so and leaves no unit behind. The test does
  nothing on WSL, where it would set up a real Windows task. Unit tests cover the
  Windows task's command line and `.wslconfig`: the setting added, with the file's own
  line ends and settings kept, and put back as it was.
- **Checked with real Claude Code 2.1.332** against a stand-in model: a server restart
  in the middle of a turn left it running and `working`, and the turn ended on the
  new server as one turn, with the file written before the restart and the one after,
  and both calls.
- **The Claude Code plugin with real Claude Code 2.1.358**, against a stand-in model
  (Dec 26, 2026): prompts, a permission given, a question left with Esc, an interrupt, a
  message sent while it worked, a background command whose end started a turn, `/clear`, a
  killed process, and its conversation taken up again with `claude --resume -p` each did
  what they should. `/odnu:undo` brought back a file a shell command had removed, with no
  call to the model, and the next prompt carried word of it. Claude Code used the MCP
  server's tools. With no Odnu, and with 0.27.0, prompts went through as without the plugin.
  In a folder without git the plugin said so, and recorded the turn after `git init`.
  The same day, on WSL and with a real model, it recorded a turn that made a file and undid
  it, and Claude, asked, said what had been undone. Installed from GitHub, it did what each
  of the examples in its README says.
- **The plugin in real T3 Code 0.1.18**, in its web page on Linux, with Claude Code 2.1.358
  against a stand-in model (Dec 27, 2026): turns in the project's folder and in worktrees
  that T3 Code made, two at once; one stopped halfway; a command it had to approve, which
  showed in Odnu as waiting; undo, redo and the list of turns, typed and picked from its
  menu; the same chat after T3 Code had quit and started again, and after its own rewind; a
  folder without git; and prompts sent by a script, which go by what they ask. The next
  prompt told Claude of an undo.
  The same day, on WSL and with a real model, two turns each made a file, undoing the first
  left the second's in place, and Claude, asked, said which was gone.
- **The Codex plugin with real Codex 0.180.0**, against a stand-in model (Dec 27, 2026): added
  from the marketplace, its hooks reviewed and trusted as Codex asks. Turns in two windows of
  one folder, each undoing its own; the same through `odnu undo` typed and picked from Codex's
  menu; the next prompt told Codex of it. A turn stopped with Esc, a message sent while it
  worked, one that an error of the API ended, and a permission, given to a command that then ran
  for a while. `codex exec`; `codex resume`, with `odnu redo` as its first message; and
  `--no-daemon`. Codex's background process replaced in the middle of a turn, by its own
  command, once after it let the turn finish and once cutting it off, and Odnu's server
  restarted at the same time: each time the turn was one, with every file it wrote. Killed
  outright, the turn kept what it had written. In a terminal of Odnu's and under `odnu wrap`,
  each turn was recorded once. In T3 Code 0.1.18's web page the line at the end of a turn and
  the answers showed, and what T3 Code asks Codex on the side stayed out.
  The same day, on WSL and with a real model, two turns each made a file, undoing the first
  left the second's in place, and Codex, asked, said which was gone.
- **Its Undo and its pane in real Claude Code**, against a stand-in model (Dec 26, 2026),
  with clicks and keys. With 2.1.337, the oldest it takes, and 2.1.358: an undo from a
  turn's own line and from the pane; one refused because a file had changed, and done
  anyway, with what was there brought back by the command it names; an undo made in a
  shell, which the open pane showed within four seconds; a turn stopped with Esc; and the
  pane beside Claude Code's own diff. With 2.1.358 alone: a turn that an error of the API
  cut off; 42 turns; `/clear`; `--resume`, `/resume` and `/tui`, after which the turns
  from before had their Undo; windows of 46 to 170 columns, resized in between; the
  classic renderer; a terminal of Odnu's own; and no Odnu, 0.27.0, a folder without git,
  and hooks turned off.
- **The reviewer that `odnu reviewer --start` starts, with real Claude Code 2.1.358**,
  against a stand-in model (Dec 26, 2026): with nothing allowed but Odnu's two tools and
  the project's checks, it read a turn and left a note with a backtick, quotes, `$5` and
  `$(whoami)` in it, whole. As a command in the shell, Claude Code had refused such a note.
- **Five more agents, against a stand-in model** (December 2026): Crush 1.0.0, Qwen
  Code 0.30.0, pi 1.10.0, OpenCode 2.5.1 and goose 1.63.0 each reported its status in
  an Odnu terminal. Each of two turns was recorded with the file it wrote, and undoing
  the second left the first in place. Asked to approve a change, Crush, Qwen Code (in
  its `default` approval mode), OpenCode and goose showed as blocked, with their own
  words; pi doesn't ask. No real model was used, and what each turn ran is read only
  from Claude Code's, Codex's and Gemini CLI's logs.
- **Stop with `--kill`:** ends every process in each terminal's session, including
  `nohup` jobs (Linux and macOS), and nothing comes back.
- **Services:** start from config, labelled and supervised.
- **Attach and events:** a snapshot, then ordered output; events are sequenced.
- **A reader that stops reading:** `ls`, `get`, `read`, `methods`, `server status`
  and `run` end quietly, with status 0, when what they print goes to a pipe nobody
  reads any more, as after `| head`.
- **Protocol tolerance:** unknown fields are ignored; bad JSON and unknown methods
  get JSON-RPC errors.
- **The API examples:** the programs in `examples/api/` run against a real server
  with the stand-in agent. `run_and_review.py` shows a turn's diff and keeps it, undoes
  the next, and says so when the agent stops to ask something; `seven_lines.py`
  prints its diff and keeps it; `needs_you.py` names each of these as it happens; and
  the client reaches the server through `odnu connect` too. A `terminal.wait` with
  `after_turn` ends only once the turn is recorded, its files there to read.
- **The TUI:** it runs inside an Odnu terminal, draws the sidebar, starts a shell on
  Ctrl-b c, and exits cleanly on Ctrl-b d. A shell started in the test's folder says
  so in `dir`; after `cd app/src` its `dir` is that folder while its `cwd` stays, and
  Ctrl-b c starts the new shell there. A TUI whose terminal shrinks from 24x100
  to 14x66 before it listens for resizes (while it waits for a machine that never
  answers) draws its footer on the 14th row: it takes its terminal's size before each
  draw.
- **Ending and removing:** in the TUI, Ctrl-b x ends a running program and its
  terminal stays. On an ended terminal the first Ctrl-b x only asks ("Ctrl-b x again
  to remove …"); pressed on another ended terminal it asks about that one instead,
  and a second Ctrl-b x on the same terminal soon after removes it and only it.
- **Names:** two shells no one named are `bash` and `bash-2`; one running `sleep` is
  `sleep` until Ctrl-c, then `bash-2` again, while a script started on its own keeps
  its name though `sh` runs it. A name given with `odnu rename` stays while `sleep`
  runs and through a new server, an empty one gives the automatic name back, and one
  that reads as an id is refused. In the TUI, Ctrl-b `,` offers the
  name to change, Enter names it, Esc lets a new one go, and an empty one is
  automatic again. Unit tests cover the name a program gives (past `node`, a login
  shell's `-`, npm's rewritten title), which terminals are shells to type into (not a
  script or `sh -c`), and which saved names were made by Odnu.
- **The board:** `odnu board` shows the test's folder as a project, under its line
  ("needs you"), with an agent asking a question under Needs you with its question
  and a shell under Idle, and below it app ("needs you · 1 to review") with an agent
  whose finished turn is under To review with "2 files" and its prompt. Enter opens
  the selected terminal, Ctrl-b `b` brings the board back, `j` goes down from the
  asker into app, to the finished turn, `v` opens that turn in the review queue, and
  a click opens a card's terminal. Unit tests cover where each kind of terminal goes
  (a refusal, an inferred turn, a busy shell), what each card says, wrapping, moving
  across and along (also when stacked), the selection staying with its terminal as
  it changes column, drawing both layouts with the project's line, "↑ 4 more" when
  the board is too short, and the wheel scrolling the board with the selection pushed
  along only when it would go off, while keys move the view no further than it takes
  (moving up, to the project's line when the card fits under it). Two projects each
  get their band and line, in the order their first terminal came; down a column
  goes on into the next project, to the group nearest, and back up; across stays in
  the project; stacked, down and across go on through both projects in reading
  order. The server's unit test covers which turn a board is told about.
- **The project line:** with turns kept by Odnu, as by default, two stand-in agents
  working at the same time in one checkout both append to NOTES.fake.md and write
  fake-out/1.txt: each terminal's `shared` names both files and the other, it needs
  you (`overlap`, "slow (t2) changed NOTES.fake.md and 1 more of its files too"), and
  the board's line says "needs you · 2 agents, 2 files". Each looked at needs you no
  more and shares nothing seen; once both are, the line says "idle". An agent in a
  worktree of its own shares nothing, and with its turn kept it is `to_merge`: the
  line says "1 to merge" until `odnu merge`. Unit tests cover what is shared: by two
  turns waiting for review, or by turns that ran at the same time (their files, or
  edit calls credited to an agent whose turn overlapped), and not by turns one after
  the other, by one undone or kept by a person, or by one seen already. Sharing more
  needs you again, and less or as much doesn't. A worktree is ready to merge with kept
  work since its last merge and no turn open or waiting, never for the reviewer. The
  line's order and counts (another machine's agents by its ids too), the terminal's
  line under its name, the board's words and column, and the notification's words
  are covered too.
- **The sidebar:** with 14 terminals in a TUI 24 rows tall, the sidebar shows their
  project's line, ten terminals and "↓ 4 more"; the wheel scrolls one entry at a time
  without changing the terminal shown, a click on "↓ 3 more" turns a page up to the
  last, a click picks one, and Ctrl-b `p` scrolls back to show the terminal it
  switches to. Unit tests cover the window with projects' lines, following the
  terminal shown, and drawing "↑ 7 more" and "↓ 8 more". A TUI 66 columns wide, as a
  phone held upright, starts without the sidebar and gives the pane all 66; Ctrl-b `s`
  shows it, leaving the pane 35; at 100 columns the pane has 69 beside it, Ctrl-b `s`
  hides it, and at 120 it stays hidden with the pane 120 wide. A unit test covers when
  it shows by itself (from 100 columns) and when Ctrl-b `s`'s choice holds.
- **Projects:** terminals in two repositories each have theirs as their `project`; a
  shell started elsewhere that changes into a folder of one moves to it; a worktree
  goes with the repository it came from. The TUI lists each project's line with its
  terminals, in the order their first terminal came, and folds a project where
  nothing runs into "old · 1 stopped" after them. Unit tests cover the order, each
  project's line (needs you, flagged, to review), folding and unfolding the one
  shown, and finding a folder's repository without git, a worktree's included.
- **Splits:** in a TUI 100 columns wide, Ctrl-b `%` puts the next terminal beside
  the first, both resized to 34 columns with a border between, and typing reaches
  only the new pane. Ctrl-b `o` goes back, and Ctrl-b `"` splits that pane into 10
  and 11 rows. Ctrl-b and an arrow, and a click, move the keys to the pane on that
  side or clicked. Ctrl-b `z` gives the focused terminal the whole 69 columns and
  gives it back. Ctrl-b `!` closes a pane, leaving its terminal running and the other
  half filling the space. A terminal removed while it is shown takes its pane with
  it. Unit tests cover halving, the smallest pane, closing, which pane an arrow
  reaches, and zooming.
- **Resizing and remembered panes:** side by side, Ctrl-b Alt-Right twice (the second
  without Ctrl-b) makes the panes 44 and 24 columns, Ctrl-b Ctrl-Left 43 and 25, and
  dragging the border from column 75 to 71 makes them 39 and 29. Detached and
  started again, the TUI shows both panes at 39 and 29. Unit tests cover moving a
  border from either side, the innermost split along that way, the smallest panes
  (also of a split inside a split), finding and dragging a border or a lower pane's
  title, and saving and loading panes, including a layout saved before borders moved
  and one that makes no sense.
- **One terminal on two screens:** a shell in a TUI's pane of 22x69, made 30 columns
  wide by another connection (as a phone's would), prints a line of 60 characters in
  two rows of 30. A key typed in the TUI takes the shell back to 22x69, and the line
  is one row, in the TUI too. A size on loan, as a phone has one: the pane says who has
  it, a click or the wheel over the pane takes it back, and once the client goes, so
  does the size, unless another client gave the terminal one meanwhile. Two that borrow
  it one after the other leave the size from before the first, the next server has it at
  that size too, and what a program that ended left on the alternate screen isn't cut
  off for one. Unit tests cover laying text out again at a new width:
  a line the program wrote runs on to as many rows as it needs and back, one it ended
  stays apart (even one as wide as the screen), colours and wide characters go with
  their text, the scrollback is laid out too, a screen full to its bottom row keeps
  its last row there, a cleared screen keeps its prompt at the top, the cursor stays
  on its character (also waiting at the end of a full row, and past what a row
  shows), the saved cursor and the attributes being drawn with stay, the screen
  behind a full-screen program is laid out for when it ends, and a carried screen
  keeps the lines that ran on. A read cut off inside an escape sequence or a
  character waits for the rest, so a new width between two reads lands outside it.
- **A program's copies:** a program that copies "nope" (OSC 52) on its own, with no
  key from the TUI, has it left out, and the footer says so. After a line typed to it,
  its copy of "hello" reaches the TUI's terminal whole, and the footer says 5
  characters were copied. A unit test covers a copy split across two reads, a read of
  the clipboard (never passed on), one cut short past 64 KiB, and a snapshot, which
  copies nothing.
- **Scrollback and the mouse:** after 300 lines, Ctrl-b `[` and `g` show line 1;
  `/line 42` finds it below and shows it in the middle, `?line 7` finds the nearest of
  eleven above, and `N` the next one down, the footer counting each. `q` goes back,
  the wheel scrolls up and back down to the live screen, and Ctrl-b `PgUp` goes a page
  up, from where Ctrl-b `d` still detaches. A click in the sidebar picks a
  terminal. A program that asked for the mouse gets clicks and the wheel at its own
  cells, but not Shift and the wheel. One that asked for every move gets a move with
  no button held, and the TUI asks its own terminal for every move only while that
  program is in front: not while the review queue is, nor once another terminal is
  picked. Unit tests cover reading reports (SGR and the old X10 form, one cut off
  between reads, and the Escape key never held back), writing them in each mode and
  encoding a program asks for, asking for every move and back without losing presses
  and drags, drawing scrollback in its colours (in the copy view without where it
  is), and mouse reports never ending up in a
  turn's prompt. Search has unit
  tests for lines as plain text (colours dropped, wide characters two cells), both
  ways round past either end, case, counting, and marking the matches on screen.
  The copy view: with 40 lines printed, Ctrl-b `y` shows them alone in the window,
  with no sidebar, "line 40" starting its row and the footer saying "copy view · q
  back"; the TUI hands the mouse back (`?1000l`), `g` shows line 1 at the top, and `q`
  brings the sidebar back and takes the mouse again (`?1000h`).
  `terminal.history` says where the cursor is, but not while the program hides it, nor
  once it has ended.
- **The phone's page:** a stand-in browser, over a real connection. Pairing: a code, in
  any case and with its dash, pairs one phone and is spent; a wrong one is refused, the
  fifth ends the right one too, a new code ends the one before, and one past its ten
  minutes pairs nobody. A phone that is in already gets a new key and stays the phone it
  was; its old key, and what that opened, are out. What Odnu keeps hasn't the phone's
  key in it, and is its owner's alone. Half a key opens nothing, nor do halves of two
  phones' keys, nor the key of a phone unseen for ninety days. Who may ask: only the
  page at its own address, so not without its `Origin`, from another site or another
  port, under another `Host`, nor over Tailscale's Funnel, which doesn't get the page
  either. An unpaired phone's streams end and its next call is refused, on the
  computer's word or another phone's. The page is there again with the next server, or
  stays off. A phone starts a program and types into it, and what it sees is what the
  terminal shows, from the changed lines alone; the record has how much was typed, not
  what. A terminal has the phone's size from the first lines the phone is sent until it
  is left or put away there, and the wheel turned on the phone reaches a program that
  asked for the mouse, at its cell, and no other. It can't call what the page doesn't
  use, and an agent's terminal can't pair one.
  `odnu phone` with a stand-in Tailscale: what it runs, that it asks first, the code,
  the wait and its ends; that it leaves nothing on when Tailscale isn't signed in, needs
  something first, or isn't told yes; and that it shows no code when what answers at the
  address can't get to Odnu. Unit tests cover reading requests (any that reads two ways
  is refused), the address `--url` takes, a port of Tailscale's that is free, taken,
  ours or open to the internet, the QR code's shape, and which lines of a screen
  changed, over 3,000 random changes. Others read the page's own source: it calls only
  what a phone may, puts nothing on the page as HTML, and every file it names is served.
  How it draws a terminal's line, and what it shows of a message while it isn't open,
  have tests of their own, in Node (`tests/phone/`). By hand: `odnu phone` with a real
  Tailscale, two of them on one machine, with Tailscale's own test control server.
- **The phone's page, as a thumb uses it** (`tests/phone/browsers.py`): in Chromium and in
  WebKit, Safari's engine, at a phone's size, against a server with stand-in agents. A
  code lets the phone in, and unpaired it is at the door. Undo asks first over a later
  change, or beside an agent at work in the same folder, and Redo and Keep are there. A
  name, an output or a diff that looks like HTML is only text. A shell started there takes
  ten quick taps in order, and 20,000 lines go by. A link over two lines is whole, and a
  message half written stays. One that ended says so, is folded away and starts again. A
  terminal has the phone's size while the phone shows it and is awake, on its side and
  with larger letters too, and its own after. A finger turns the wheel of a program that
  fills the screen, as far as it goes itself. The page says when the computer is away,
  opens with it off, and is back by itself. Another terminal that needs you says so at
  the top, and a reviewer that stopped is started from there. Notifications are turned on,
  tried and turned off, in Chromium with a stand-in for its push service.
- **Telling a phone:** with stand-ins for its browser and the push service that reaches it.
  A test comes at once. A question comes with the agent's name and in its own words, for
  whoever has the browser's keys: on the way neither shows, and every message is as long
  as the next. A phone that turned it off, or is unpaired, hears nothing. While someone
  types at the computer nothing comes; then what still waits does, once, in its latest
  words, and not what was answered or finished meanwhile. What finishes with nobody there
  comes, though a window left open has it in sight and a script types elsewhere. An
  address the service doesn't know yet is tried again, one it has given up is dropped,
  and one that isn't a push service's is refused. Unit tests hold the encryption to RFC
  8291's own example and check the signature. By hand: through Mozilla's own service, read
  by `http_ece`, which knows nothing of Odnu; and through Google's into Chrome on Linux,
  shown by a stand-in desktop, clicked there, and opened at its terminal.
- **Notes:** a note from you and one from an agent in another terminal, its colours
  taken out and its terminal named; the latest in `odnu turns`, every one in full in
  `odnu notes`, the verdict on the board's card; a verdict the server doesn't know,
  words that clean to nothing and a turn that isn't there refused; and the notes
  still there after a restart. A note arriving while the TUI's review queue is open
  shows above the diff at once. Unit tests cover cleaning the words (a DCS or APC
  body, which no terminal shows, left out, and hidden characters marked) and the
  verdicts' marks.
- **The review command:** a stand-in reviewer (`examples/fake-reviewer.sh`) asked
  with `odnu ask --wait`, its verdict read through Markdown and its note signed with
  its name; a turn that changed nothing, and no command set, refused. With
  `every_turn`: a turn reviewed unasked, a command that fails or runs past its
  timeout leaving a note that says why, and a turn undone while it waited passed
  over, though asking still reviews it. The review waits for Claude Code's log to
  catch up and sees every call. In the TUI, `a` in the review queue asks, and the
  answer shows above the diff. Unit tests cover the input and its cut, reading the
  verdict, notes from a failure or an empty answer, and a command that hangs stopped
  with everything it started.
- **The reviewer agent:** a stand-in reviewer (`examples/fake-reviewer-agent.sh`,
  which takes its input as it comes, so a task past the 1024 bytes a macOS terminal
  holds of a line arrives whole) marked as the reviewer while another agent works: the first turn goes to it at
  once, the next two come in while it reviews and go as one task, and it reads each
  with `odnu show` and answers each with `odnu note`; started with Odnu's MCP tools, as
  `odnu reviewer --start` starts Claude Code, it is told of those and answers with them.
  A board says which turns it is reading, and once it is done with them it needs no one.
  The review queue names it.
  Asking goes to it, ahead of the rest; its own turns can't be asked about; a turn
  undone while it waits leaves the queue. The mark outlives `odnu server stop`, and
  `--off` ends it. A reviewer that says nothing leaves a note from Odnu on the turn;
  one that writes a file gets its turn flagged and is never given that turn; marking
  another moves the mark, and removing it lets go of what it had. One whose program
  ended, or was gone when the next server started, holds nothing up: what waited for
  it is kept with a note saying it isn't running, and so is the next turn;
  `odnu reviewer` says so, asking says how to start it, and started again it takes
  the turn after. Each project has its own: two reviewers take their own projects'
  turns, a project with none keeps its turns unreviewed, a second marked in one
  project takes its place while the other's stays, `--off` with an id lets one go,
  and asking about a turn in a project with none says how to get one.
  `odnu reviewer --start`, from a folder of a repository, starts one in a worktree
  named `reviewer` and marks it, says so again when run twice, starts it again when it
  had stopped, reviews the next turn with a task that names what its `--allowedTools`
  let it run, and refuses outside any repository. Unit tests cover the checks it may run for npm, pnpm, Cargo and
  make projects (a build among them, with any arguments), Claude Code's flags,
  reading those rules back from a reviewer's command line, the task's words for
  them, the turns read back out of a task, and that a reviewer let go doesn't need you
  for what it had finished. Each task names the
  reviewer itself; `odnu ls`, the TUI's sidebar and its pane's title say `reviewer`;
  and in the TUI an Enter typed into it is held until a second one. `odnu show`
  gives the turn's notices, who wrote each file and who else was in the checkout. A
  turn that changes nothing after a ⚑ sends the flagged turn back for a second look,
  naming the later turn; a worker's turn that held a file the reviewer wrote gets a
  note once the reviewer's turn is undone, and a turn without that file doesn't.
  Started with `--worktree`, it checks each turn in a copy of its own, with the files
  as that turn left them: what its checks wrote the time before is gone and its build
  output is still there; what they write is kept with a note instead of flagged, and
  the copy isn't counted as a change between its turns. With another agent working in
  its folder there is no copy, and the task says why. Unit tests cover making the
  copy (`git diff HEAD~1` is the change, and the checkout and its branches are
  untouched), and refusing a worktree holding work not committed, the checkout the
  turn was made in, and another repository's.
- **Other users and long OSCs:** as root, with every folder and socket opened to
  everyone, another user gets nothing from the server or from a terminal's holder,
  and root refuses a server that another user runs. A title of 32 MB leaves the
  server's memory flat, and the text and title after it are right. Unit tests cover
  the peer check, a link or another user's folder refused, and the OSC guard: it
  draws what a plain parser draws, at every split point, and cuts every OSC vte would
  keep. A call made after the server hung up fails instead of waiting.
- **Output cut anywhere:** 5,000 random streams of escape sequences, whole, cut short
  and malformed, among characters, read the same whole and in pieces of 1 to 9 bytes:
  the same reports, titles and notices, and the same screen. Between pieces the parser
  is never left waiting inside a sequence, where a redraw would break it: a status
  report whose last two bytes come in two reads survives a new window size between them.
- **Snapshots on real temp repos:** new, deleted and changed files, exec bits,
  symlinks, glob characters in paths, repos with no commits, ignored and oversized
  files, and Windows's line endings, which come back as a checkout writes them. The
  index, HEAD and refs are verified unchanged.
- **Turns end to end:** exact files per turn, edits between turns flagged and left
  out, no commits, refs or staged changes left behind. Undo, redo and the conflict
  guard (including the forced path and its backup) are covered, as are overlap flags
  and the guard against editing under a working agent (its exact refusal, which names
  `--force` and what it risks), turns outside git, the ledger switched off, and
  keep/undo from the TUI's review queue.
- **Who keeps a turn:** with no review coming, a turn is kept as it ends, `auto-kept`
  in `odnu turns`, and still undoes; a ✗ noted later puts it back in the queue. With
  the stand-in review command on every turn, a ✓ turn keeps itself, a ✗ turn waits, and
  so does the ✓ turn after it, which names the one it waits behind; keeping the ✗ turn
  lets it keep. With `keep = "you"` nothing keeps itself, and `odnu keep --fine` keeps
  the ✓ turns as far as the first ✗ and says what waits. `odnu rewind` lists what it
  would undo, stops at a turn whose file was edited since having undone nothing, and
  then undoes three turns newest first, a kept one included. The other tests' servers
  run with `keep = "you"`, so their turns wait as before.
- **The saved ledger:** turns and their snapshots come back after a restart and a
  `git gc`, with their reviews, and what corral saved carries over. Servers for two
  sessions, with agents in one repository, each save and bring back only their own
  runs; a turn saved before 0.17.1 goes to the session whose layout lists its
  terminal, else to the default session. Unit tests cover what a save replaces and
  what it leaves alone.
- **What each turn ran:** a stand-in for Claude Code (`examples/fake-claude.py`)
  keeps a session log the way Claude Code does, written a moment late. Each turn
  lists only its own calls: commands that worked and failed, a prompt answered no,
  and a subagent's calls under its task. The log is found from the agent's own
  environment, read again once it has caught up, and still there after a restart.
  Unit tests cover reading a log (whole lines only, results matched to calls, the
  window, the cap, nothing that could act on a terminal) and finding one (a file left
  by an earlier process with the same pid, a session id that is a path).
- **Shared checkouts:** two of those stand-ins in one checkout, with turns that
  overlap. Each file is credited to the agent that wrote it, or to both. Undo stops
  at the file both wrote, and with `--force` leaves the other agent's own file alone.
  A unit test covers what counts: edit calls that worked, made during the turn.
- **Termaxa, offered:** with a stand-in `claude` and `termaxa`, `odnu run` starts
  Claude Code with Termaxa's hooks once watching is on, and not before; not where the
  plugin is on or the project's settings run `termaxa hook` before each call (which
  `odnu termaxa` names), nor with a `termaxa` too old or missing (and says why), nor
  when the command has `--settings` of its own, nor for `claude update`; and a
  terminal started again after `odnu termaxa off`, or once its project runs
  `termaxa hook` itself, comes back without them. In a terminal, the question comes
  once: no answer keeps nothing, anything but y or n asks again, Not now is kept, and
  Yes runs a stand-in `brew install` first and then watches. It isn't asked without a
  terminal, for `--bg`, nor inside a stand-in agent's terminal. The config's `watch`
  decides over the answer, and `odnu wrap` gets the same hooks. Unit tests cover the
  version floor, where the settings go in the command line, the hooks file, which
  settings decide the plugin, which hooks run Termaxa and where they are found, what a
  restart keeps, the installer and the question's words.
- **Termaxa on each turn:** a stand-in Claude Code whose stand-in Termaxa hook writes
  verdicts as Termaxa's record has them, and a stand-in `termaxa log`. The turn shows
  the floor's refusal, what enforcement would have refused (with the copy taken) and
  asked, counts the allowed calls and leaves out another session's verdict; `odnu
  show`, `odnu turns`, `odnu ran` and the review queue say so. `termaxa` was asked in
  the repository, with the program's environment. A turn that ran nothing gets
  nothing, a later read that fails keeps what was read, and the next server has it.
  Unit tests cover which lines belong to a turn, what an ask's receipt says, the
  verdicts' words, the cap, and running `termaxa log`: in the project, past a full
  pipe, failing, too slow.
- **A worktree for each agent:** `odnu run --worktree` starts a stand-in agent in a
  worktree beside the repository, on a branch of its own from the commit checked out,
  without what wasn't committed, and says so. Its turn is recorded there, and the
  checkout is left as it was. The same name again finds it as it is and names who
  works there. An agent started by name in a checkout where another works hears of
  it; one in a worktree, a shell and `sh -c` don't count. Outside a repository, or
  with a folder of that name that isn't a worktree, it is refused. The worktree is
  kept through a server restart and shown in its pane's title. `odnu merge` squashes
  what it committed and what it left uncommitted into the branch it came from as one
  commit, and refuses a second time with nothing new, the reviewer, and a terminal
  with no worktree. In the TUI, Ctrl-b `M` merges the terminal on screen, says so,
  and says why not with nothing new or no worktree; `M` on the board merges the
  picked card's, what it left uncommitted too. `odnu wrap --worktree` starts a wrapped
  agent in its worktree and says where; its turn changes the worktree, a merge brings
  it over, and where no worktree can be made nothing runs. `odnu rm` then removes the
  worktree and its branch, and keeps one holding work not committed. Unit tests cover the names, starting in the same folder
  inside it, finding one again, git hooks not running, which programs count as
  agents, a merge's message, a second merge bringing only what is new, a conflict or
  a change in the way leaving everything as it was, a checkout or worktree at no
  branch, the squash done in the checkout for a git older than 2.38, signing, and
  which worktrees go.
- **Docker Sandboxes:** a stand-in for `sbx` (`examples/fake-sbx.py`) runs the
  stand-in Claude Code with its config folder of its own, where it keeps no session
  file, sharing only the folder given for `/home/agent/.claude/projects`. `odnu run
  --sandbox -- claude` starts it with the arguments `sbx` takes, a sandbox named for
  the agent and the folder, and the folder for the logs in the state folder. A
  second run there, and a restart, go back to that sandbox by its name alone: the
  stand-in refuses to give one that exists its folders again, as `sbx` 0.57 does. The
  terminal is named `claude`, labelled with the sandbox, and said to run in it. Its
  turn has its file, and what it ran, from the log in the shared folder; with two
  sessions in the sandbox, taking turns, each turn has its own calls. With Termaxa on,
  the sandbox is made with its two folders, `termaxa` is tried in it, and only then
  does Claude Code start with the hooks; the turn says what Termaxa did, from the
  sandbox's own record, and how to put a copy back. Going back to one made before says
  why it isn't watched, as it starts and on the turn, and the agent works there. The
  stand-in clears the screen as an agent starts, since the real one does. Unit tests
  cover the names (the same each time, odd folders, long ones), which names are
  refused, the arguments for Claude Code and for another agent, the folder's mode,
  what's refused (no agent, a launcher, no `sbx`, a `:` in the path), which program
  `sbx run` counts as, and which log in a shared folder is a turn's; and for Termaxa,
  what goes in and when it doesn't, the script a terminal starts with, run against each
  answer the sandbox can give, and a record read through no link out of its folder.
- **Other machines:** a second server stands in for another machine, reached through
  a command. The TUI lists its terminals after this machine's, each marked with its
  machine; one picked from there shows in the pane as `NAME:ID`, takes what is typed,
  and Ctrl-b c there starts a shell on that machine; when its server stops, its
  terminals leave the list and the TUI says so. `odnu ls --all` lists its terminals after this machine's, as `NAME:ID`,
  and says why a machine whose command fails didn't answer; `NAME:ID` and `--machine`
  reach a terminal there, start one and read it; `odnu machines` gives each one's
  version and terminals; a machine not in the config, and two servers named at once,
  are refused. `odnu events --all` gives this machine's events, then each machine's
  snapshot and events, ids `NAME:ID`, and a line for one that can't be reached;
  `odnu turns --all` lists an agent's turn here, then one there as `NAME:ID`, and
  why a machine didn't answer. A
  machine listed that is this one is known, listed once, and not followed twice. A
  terminal there that starts needing you is notified here, once, with its machine;
  what needed you there before it answered isn't, and `machines = false` turns it
  off. Unit tests cover the names a machine can have, `NAME:ID`, and machines asked
  at once: one that answers, one whose command fails (its last words are why), one
  whose server refuses, and one too slow.
- **The one-line install:** CI runs `install.sh` on Linux and on macOS, once for a
  pinned release and once for the latest, read from standard input as `curl … | sh`
  reads it, and checks that the `odnu` it installs runs; `shellcheck` checks the
  script too. On Windows, `tests/windows-install.ps1` runs `install.ps1` as
  `irm … | iex` runs it, in Windows PowerShell 5.1 and in PowerShell 7, from a copy of
  a release served on the runner: the `odnu.exe` just built, its `SHA256SUMS`, and
  `install.ps1` sent as bytes, as GitHub Pages sends it. The `odnu.exe` it installs
  runs, and its folder comes first on the user's `PATH`, once however often it
  installs, or not at all when asked. It installs over the `odnu.exe` a running server
  was started from, the server runs on, and the next install clears the old one away
  once the server has stopped. A download that doesn't match `SHA256SUMS` installs
  nothing. PSScriptAnalyzer checks both scripts, against Windows PowerShell 5.1's
  syntax too.

Measured on a 2-vCPU Linux VM, release build: 30 MB of output passed through the
PTY, the parser and the fan-out in about 1 s. `ls` stayed at 3–8 ms during the
flood, and server memory stayed at about 21 MB with a client connected that never
reads (slow viewers get a fresh snapshot instead of a growing queue).
