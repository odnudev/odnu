# Security

Odnu runs your coding agents and records what they do. This page says what that
protects, what it doesn't, what Odnu writes to disk, and how to report a problem.

## What Odnu is not

**Odnu is not a sandbox.** Agents run in its terminals with your user's rights, as
they would in any terminal. Odnu doesn't stop an agent from doing anything: it shows
what the agent did and lets you undo the files it changed. To limit what an agent can
do, run it in a container or a VM, or put a gate such as
[Termaxa](https://termaxa.com) in front of its commands.

**Anything that runs as you can drive Odnu.** The server listens on a Unix socket only
your user can open (0600, in a 0700 folder), and it also checks who connects: a
process of another user is refused even if those permissions are loosened. So are
other users at the socket each running terminal's holder listens on, which hands the
terminal to whoever connects. Odnu won't use a folder of another user's for its
sockets, and won't talk to a server that another user runs. Root is let in, since no
permission keeps it out anyway. Any process running as you can read every terminal's
screen, type into any terminal, start programs, and keep or undo turns. That includes the agents Odnu runs: every
terminal gets `ODNU_SOCKET` so that agents can drive Odnu on purpose. So an agent in
one terminal can type into another one, a root shell included. `--via` carries the
same protocol over a command such as `ssh`, so whoever can run that command can drive
Odnu on the other machine. The machines in the config (`[[machine]]`) are commands of
the same kind: the CLI runs one with `sh` when you name it, and every one for
`odnu ls --all`, `odnu events --all` and `odnu machines`, and the server runs every one
while it runs, to notify you of the terminals there (not with `machines = false` under
`[notify]`). So keep the config writable by you alone.

**A review is a second opinion, not a guarantee.** A review command or a reviewer
agent reads what the agent under review wrote, and that can carry text aimed at the
reviewer. Its answer is only ever a note: keeping or undoing stays yours. The review
command runs in the repository the agent changed, so pick one that can only read; [A second
opinion](https://odnu.dev/docs/second-opinion.html) says how to keep `claude -p` away from
the hooks and MCP servers an agent can write there. The reviewer agent gets its tasks typed into its terminal, so start it
with the fewest permissions that still let it read files and run `odnu`.

**Termaxa is offered, never on by itself.** Odnu asks once before it starts Claude
Code where someone can answer: at a terminal, not for `odnu run --bg`, and never inside
the terminal of an agent Odnu runs, which could answer for the person. An agent
elsewhere that runs `odnu run` at a terminal of its own could still answer, so the
question is no proof that a person said yes. Yes runs Homebrew or cargo to install
Termaxa, and from then on Odnu runs `termaxa --version` from the session's PATH before
each Claude Code session it starts, and passes it Termaxa's hooks with `--settings`.
Those hooks refuse every shell command and file write when they can't run, which is
why Odnu adds them only with a `termaxa` it has just found new enough. Whatever is
first on that PATH named `termaxa` is what the hooks run. Watched by Odnu's hooks or
not, when a Claude Code turn that ran a command or wrote a file ends, Odnu runs
`termaxa log --json` from that program's PATH, with its environment, in the turn's
repository, to show Termaxa's verdicts on the turn: the same `termaxa` it would find,
and only reading Termaxa's record.

**Notifications carry what programs say.** A notification's title and text come from
a terminal's name and what its program reported, so a program can put words of its
own in front of you. They reach the desktop, and the `command` under `[notify]` in the
config, as arguments or in the environment, never inside a script, so they can't make
either run anything. A command that passes them on, say to a phone, sends them
wherever it sends them: through a public service such as ntfy.sh, to anyone who knows
the topic. Desktops keep them in their notification history too.

**The ledger is a record, not an audit log.** It is an ordinary git ref,
`refs/odnu/ledger`, that anything with access to the repository can change, and
`odnu wrap` runs its program unrecorded when it can't reach a server. Use it to review
and undo work, not to prove what happened.

## What Odnu writes, and where

- **Snapshots.** Each turn's snapshots are git objects in the repository: the tracked
  files, and untracked files that `.gitignore` doesn't exclude, up to 5 MB each. A
  secret in an untracked file that isn't ignored (a stray `.env`, say) ends up in
  `.git`. The ref isn't pushed or cloned unless you ask, and turns reviewed more than
  30 days ago are dropped, after which `git gc` can remove their snapshots. Keep
  secrets in ignored files.
- **Notes.** What reviews find is saved with the turn in the ledger, as its prompt
  and the commands it ran are: a reviewer that quotes a secret keeps it there too.
- **Screens.** While a program runs under a holder, the server writes its terminal's
  screen and scrollback down, two seconds after its output stops and every 30 seconds
  while it keeps going, to a file only you can read in its runtime folder, so the next
  server shows it if this one crashes. A server that stops and leaves its terminals
  running writes each screen, and anything typed but not yet sent, there too. The
  next server reads them and deletes them, and a terminal's file goes when its
  program ends. On Linux the runtime folder is usually `$XDG_RUNTIME_DIR`, kept in
  memory; elsewhere it is a folder under the system's temporary folder.
- **The layout.** Each terminal's name, folder and command are kept in a file only you
  can read in Odnu's state folder (`~/.local/state/odnu`), so terminals come back after
  a reboot. With `restore_env = "saved"`, that file holds each terminal's environment
  too, API keys included; by default it doesn't.
- **Termaxa.** The answer to Odnu's question is kept in `termaxa.json` in the state
  folder, and the hooks Odnu passes Claude Code in `termaxa/claude-settings.json`
  there, written again before each session that gets them. Termaxa keeps its own
  record under `~/.termaxa`; the verdicts Odnu shows on a turn are saved with it in
  the ledger, commands and reasons as Termaxa wrote them.
- **The TUI's panes.** `odnu ui` keeps its panes, and the id and name of the terminal
  each shows, in a file only you can read in the same state folder.
- **What programs print** goes through Odnu's terminal emulator. A status report that
  carries a control character is thrown away, and notification text is shown on one
  line with control characters, and characters that reorder text, removed. The
  emulator keeps an OSC sequence until it ends, up to 64 KiB: a longer one is cut
  there and ignored, so printing one can't make Odnu hold more.

## Dependencies

Releases, and `cargo install odnu --locked`, build exactly the versions in
`Cargo.lock`. Every night, and on each change to it, a workflow checks them against
the [RustSec advisory database](https://rustsec.org/) with `cargo audit`. A
vulnerability, unsound code or a yanked version turns it red, and the update goes out
in a patch release.

## Reporting a vulnerability

Use [private vulnerability reporting](https://github.com/odnudev/odnu/security/advisories/new):
it opens a private thread with the maintainers. Without a GitHub account, write to
[security@odnu.dev](mailto:security@odnu.dev). Anything that isn't sensitive can go in
an issue.
