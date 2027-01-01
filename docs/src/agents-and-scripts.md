# Driving it from agents and scripts

Every terminal gets `ODNU_SOCKET` and `ODNU_TERMINAL_ID`, so an agent
running inside Odnu can drive Odnu, and the terminals it starts record it
as their parent. It gets `TERM_PROGRAM=odnu` too, and none of what says it runs in the
terminal app, tmux, screen or zellij that Odnu was started from (`TMUX`, `STY`, `ZELLIJ`):
it runs in Odnu's. A program that reports its status, such as Grok Build, asks the terminal
it is in whether to:

```sh
id=$(odnu run --bg --name worker -- claude | cut -f1)
odnu send "$id" "Write tests for src/status.rs" --wait   # returns when the turn ends
odnu read "$id" --lines 200
odnu wait "$id" --until attention --timeout 600          # exit code 124 on timeout
odnu keys "$id" down enter                               # answer a menu
```

`odnu run` without `--bg` attaches when you're at a terminal. In a script, it
waits for the program to exit, prints the screen, and passes the exit code through.

[An agent skill](agent-skill.md) teaches an agent these commands, and how to check and
undo its own turns.

A script can report its own status in-band:

```sh
odnu emit working --msg "Syncing photos" --app rsync
rsync -a ~/Photos backup:/photos && odnu emit done --msg "Photos synced" || odnu emit error --msg "rsync failed"
```

A desktop notification (`ESC ] 777 ; notify ; <title> ; <body> BEL`) needs you
until you look at its terminal. Termaxa sends one when it refuses a command under
Claude Code, so a refusal shows up with no setup:

```text
$ odnu ls
ID    NAME             STATUS       WHAT
t2    claude           working!     Termaxa: refused: Force pushes are blocked by policy. Open…
```

The TUI flashes it in the footer (`⚠ claude t2 · Termaxa: refused: …`) and marks the
terminal until you look. Having the terminal on screen doesn't count, since you may
be away. Switching to it (Ctrl-b a), typing into it, or `odnu ack` does, and
switching shows the refusal again first. `odnu turns` and the review queue mark
the turn it happened in, and your desktop shows it too ([Notifications](notifications.md)).

A tool outside the terminal can report through the API:

```sh
# e.g. from a CI job or a deploy script:
odnu status "$ODNU_TERMINAL_ID" --source deploy blocked --kind question \
  --msg "Staging is red: deploy anyway?"
odnu status "$ODNU_TERMINAL_ID" --source deploy --clear
```

External records follow the spec's lifetime rules. `working`, `blocked` and
`idle` records are dropped when the program exits; `done` and `error` records stay.

**The protocol.** In short: connect to the socket, send
`{"jsonrpc":"2.0","id":1,"method":"hello"}`, then use `terminal.*`, `status.*` and
`events.subscribe`. `odnu methods` lists everything, and [The protocol](protocol.md)
has all of it. [Building on the API](api.md) has a small client for it in Python, and
programs built on it.
