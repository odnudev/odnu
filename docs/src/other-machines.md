# Other machines

The protocol runs over any byte stream, so a command that reaches another machine's
server will do:

```sh
odnu --via "ssh box odnu connect" ls
odnu --via "ssh box odnu connect"        # the TUI, for box's terminals
```

The machines you use go in `~/.config/odnu/config.toml`, each with a name. The CLI
reads them there each time, so no server needs a restart for them:

```toml
[[machine]]
name = "box"
via = "ssh -o BatchMode=yes box odnu connect"
```

```console
$ odnu ls --all
ID     NAME             STATUS       WHAT
t1     claude           working      Fixing the parser
box:t1 codex            idle         codex
box:t2 build            exited       cargo build --release
lab    can't reach it: ssh: Could not resolve hostname lab: Name or service not known
$ odnu send box:t1 "and the tests"
```

- **`odnu ls --all`** lists this machine's terminals, then every machine's, asked at
  once, as `NAME:ID`. One that doesn't answer within 10 seconds, or whose command
  fails, gets a line saying why. `--json` adds each one's `machine`.
- **`odnu events --all`** gives every machine's events in one stream: this machine's
  as `odnu events` does, then each machine's as it answers, a snapshot with its
  `machine`, ids `NAME:ID`, and each event after saying its `machine` too. One that
  can't be reached, or goes away, gets a line, `{"type": "down", "machine": "box",
  "why": "..."}`, and is tried again as the TUI does: its next snapshot says it is
  back. A service that follows it sees every machine's terminals.
- **`odnu turns --all`** lists every turn here, reviewed or not, then every machine's,
  their terminals `NAME:ID`, and a line for one that didn't answer. `--json` adds each
  one's `machine`. Without `--all` it lists this machine's turns waiting for review,
  then the latest kept; the TUI's review queue has every machine's.
- **`NAME:ID` names a terminal there** for any command that takes one: `odnu diff
  box:t1`, `odnu attach box:t2`. An id whose part before the `:` isn't a machine's
  name is this machine's.
- **`--machine box`** is `--via` with box's command: `odnu --machine box run -- claude`
  starts one there, `odnu --machine box` opens the TUI on box's terminals.
- **`odnu machines`** checks them: each one's Odnu version and how many terminals it
  has, or why it didn't answer.
- **A machine that is this one**, as a config shared between machines lists it, is
  known by its server and left out: `odnu ls --all` and `odnu machines` say "this
  machine", and its terminals show once, in the TUI and everywhere else.
- **The TUI shows them all.** `odnu ui` lists every machine's terminals after this
  machine's, each marked with its machine. Picking one shows it, what you type goes to
  it, and Ctrl-b c starts a shell on the machine of the terminal you're on. The board
  and the review queue have every machine's too. A machine that goes away takes its
  terminals out of the list, says so, and is tried again: after 15 seconds, then less
  and less often, at most every 5 minutes.

The command must not ask for anything, so with ssh use a key (`BatchMode` makes ssh
fail instead of asking for a password). The other machine needs Odnu, and if ssh
doesn't find it there, give its path: `ssh box ~/.cargo/bin/odnu connect`.
