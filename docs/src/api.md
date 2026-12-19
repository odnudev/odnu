# Building on the API

The TUI and the CLI do everything through one public protocol, so a program of yours
can do anything they do: JSON-RPC 2.0, one JSON object per line, on a Unix socket.
[The protocol](protocol.md) has every method and field. In the repository,
`examples/api/` has a small client for it, in Python with the standard library alone,
and three programs built on it.

## Seven lines

Give an agent a task in a repository, wait for the turn to end, print what it
changed, and keep it:

```python
{{#include ../../examples/api/seven_lines.py}}
```

```sh
python3 examples/api/seven_lines.py ~/code/app "Add a test for parse()"
```

## The client

`odnu_client.py` is one class, to copy into a project of yours:

- `Odnu()` connects to this machine's server, and starts it if it isn't running.
  `Odnu(session="work")` connects to another session's, and
  `Odnu(command=["ssh", "box", "odnu", "connect"])` to whatever server that command
  reaches through its input and output, here another machine's.
- `call(method, **params)` returns the result, or raises `OdnuError` with the
  protocol's error code.
- `notifications()` gives what the server sends unasked, one at a time as it comes:
  the events after `events.subscribe`, for one.

It says `hello` first, and stops if the server speaks another protocol. That, and
checking for a feature before relying on it, are the protocol's
[compatibility rules](protocol.md#compatibility-rules) in practice: new fields and
features come without breaking clients, and a breaking change would bump the
protocol's number.

## Two programs

- **`run_and_review.py`** does what the seven lines do, with the care a real program
  needs. It checks the server has the features it relies on, waits for the agent to
  start before typing, says so when the agent stops to ask you something, and keeps
  or undoes the turn as `--keep` or `--undo` says, else as you answer.

  ```sh
  python3 examples/api/run_and_review.py ~/code/app "Fix the failing test" --undo
  ```

- **`needs_you.py`** prints a line each time an agent needs you or a turn waits for
  review, from the server's events. Given a command, it runs it with each line too:

  ```sh
  python3 examples/api/needs_you.py -- notify-send Odnu
  ```

## Good to know

- **A wait ends once the turn is recorded.** After `terminal.wait` with `after_turn`,
  the turn's files and review are known (feature `wait.recorded`). Before it, a
  client could read them a moment too early.
- **Odnu keeps a turn itself** when no review is coming for it (`keep = "auto"`, the
  default, in [Review](review.md)). The turn says `auto_kept`, and an undo still takes
  it back.
- **The agent gets the environment** in `terminal.run`'s `env`, else the login
  environment. The examples pass their own, as `odnu run` does.
- **The examples are tested** against a real server with a stand-in agent, so they
  keep working as Odnu changes ([What is tested](testing.md)).
