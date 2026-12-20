# odnu wrap in Herdr's core, hc 0.1.23

- when: 2026-12-20, by hand, on Linux, without Herdr's app
- Herdr's core: `hc 0.1.23`, put in the test folder by its own install script, which
  checks the download against the release's checksum
- Odnu: 0.24.0, built from main at 6995ea5
- agents: the Claude Code stand-in, `examples/fake-claude.py`, which reports its status
  over OSC 7501; and `probe.py` below, which asks for status as Claude Code does

## Checks: 7/7 passed

| | check | detail |
|---|---|---|
| ✅ | an agent's status probe is answered first, as Claude Code expects | Odnu's answer to the probe, then `hc`'s answer to the `CSI c`, `ESC [ ? 62 ; 22 c` |
| ✅ | the agent's OSC 7501 reports reach `hc` | `hc send --wait` ended with status `done`, reason `status`, turn 1 |
| ✅ | a task typed through `hc` is one turn in Odnu, with the file it wrote | turn 1, auto-kept, 1 file +1 −0, ran 1 edit (`a.txt`) |
| ✅ | `odnu send` reaches the agent inside `hc`, and both count the turn | Odnu: turn 2 done; `hc get`: turn 2 |
| ✅ | `odnu undo` undoes that turn on disk | `b.txt` deleted, `a.txt` kept |
| ✅ | `hc kill` ends the wrapper, and Odnu records the exit | Odnu: exited, code 0; `hc`: killed |
| ✅ | `hc` names each terminal by what it reports | the stand-in as `claude-stand-in`, from its reports; the probe, which reports nothing, as `odnu` |

## How it ran

In an empty folder, with `HOME` and `XDG_RUNTIME_DIR` set to folders inside it, so that
Herdr's core, Odnu and the stand-in kept everything there; `odnu` on the `PATH`; and
`probe.py` and Odnu's `examples/fake-claude.py` copied in:

```sh
curl -fsSL https://releases.herdr.dev/core/install.sh -o install.sh   # read it first
HC_INSTALL_DIR=$PWD/bin sh install.sh
export PATH=$PWD/bin:$PATH
git init -q proj && git -C proj commit -q --allow-empty -m start
odnu server start

hc run --bg --name probe --cwd proj odnu wrap -- python3 $PWD/probe.py
hc read probe

hc run --bg --name agent --cwd proj odnu wrap -- python3 $PWD/fake-claude.py
hc ls
odnu ls
hc send agent "[write a.txt: hello from a herdr pane]" --wait
odnu turns
odnu send t2 "[write b.txt: sent through odnu]" --wait
hc get agent
odnu turns t2
odnu undo t2 2
ls proj
hc kill agent
odnu ls --json
```

`probe.py`:

```python
import os, sys, termios, tty, select, time
fd = sys.stdin.fileno()
old = termios.tcgetattr(fd)
tty.setraw(fd)
try:
    os.write(1, b"\x1b]7501;?\x1b\\\x1b[c")   # the probe, then CSI c
    got, end = b"", time.time() + 3
    while time.time() < end and not got.rstrip().endswith(b"c"):
        if select.select([fd], [], [], 0.2)[0]:
            got += os.read(fd, 1024)
finally:
    termios.tcsetattr(fd, termios.TCSADRAIN, old)
first = "probe" if got.startswith(b"\x1b]7501") else "CSI c" if got.startswith(b"\x1b[") else "nothing"
print("\r\nfirst answer: %s, all: %r" % (first, got), flush=True)
time.sleep(600)
```

Herdr's core gives the programs it starts the exports of your login shell, as its
README says, rather than everything in the shell you run `hc` from. So an `ODNU_*`
variable set only in that shell doesn't reach `odnu wrap`. In one try,
`ODNU_RUNTIME_DIR` was set that way: the wrapper started a server of its own in the
usual place, and `odnu` in that shell didn't see the agent. Left at their defaults,
both sides found the same server.

## Started by a template

A template in `~/.config/herdr-core/templates/odnu-stand-in.md` ran the stand-in
through `odnu wrap`; its body was empty, so the task alone was the opening message:

```markdown
---
description: The Claude Code stand-in, its turns recorded by Odnu
command: odnu wrap -- python3 /path/to/odnu/examples/fake-claude.py
---
```

```sh
hc templates
hc run --bg --name fix --cwd proj odnu-stand-in "[write a.txt: from a template]"
odnu turns --all
```

`hc templates` listed it. `hc run` answered `first_message: {sent: true}`: Herdr sent
the task once the stand-in's first report came through the wrapper. Odnu recorded one
turn, its input the task and its one file `a.txt`, and `hc get` showed the stand-in
done after turn 1.

Not tried here: Claude Code itself (tried since, on WSL:
[report](wrap-wsl-claude-code-2.1.353.md)), Herdr's app and phone apps, resizing,
`hc update` with an agent running, and macOS and Windows.
