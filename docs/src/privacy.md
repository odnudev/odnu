# Privacy

Odnu runs on your own computer. There is no account and no server of ours, and it reports
nothing to us: no analytics, no crash reports, no check for updates.

## What it keeps

All of this stays on your computer:

- **Turns.** For each: what you asked, what the agent said last, the commands it ran, any
  review of it, and snapshots of the repository's files before and after. They are in the
  repository's own `.git` folder, under a ref that `git push` leaves alone. A snapshot
  holds the files git tracks, and others that `.gitignore` doesn't exclude, up to 5 MB each,
  so keep secrets in ignored files. A turn you kept or undid is dropped after 30 days; one
  that waits for you stays.
- **Its own state,** in `~/.local/state/odnu`: each terminal's name, folder and command,
  which repositories have turns, and the phones you paired. What is on a running terminal's
  screen is kept until its program ends.
- **The Claude Code plugin's.** Which line of a conversation ends which turn, by their ids,
  in Claude Code's own folder.

To forget a repository's turns, stop Odnu and run `git update-ref -d refs/odnu/ledger`
there. [What Odnu writes, and
where](https://github.com/odnudev/odnu/blob/main/SECURITY.md#what-odnu-writes-and-where)
has every file.

## What it reads

The repository's files, for the snapshots. And the session files and logs that Claude Code,
Codex and Gemini CLI keep on your disk, for the turns it records: whether the agent is at
work, which commands it ran and which files it wrote.

## What leaves your computer

Only what you set up:

- **Your agents** talk to the companies that make them, as they do without Odnu. After an
  undo, the plugin for [Claude Code](claude-code.md), [Codex](codex.md),
  [Copilot CLI](copilot.md), [Grok Build](grok.md), [Antigravity CLI](antigravity.md),
  [OpenCode](opencode.md) or [Droid](droid.md) tells the agent
  which turn is gone. What an agent looks up with [Odnu's tools](mcp.md), such as a turn's
  diff, becomes part of its conversation.
- **A [review command](second-opinion.md) or a [reviewer agent](reviewer-agent.md)** is
  given the turns it reviews, and may send them to the model it uses.
- **Notifications on a [paired phone](phone.md)** go through the push service of its
  browser's maker: Google, Apple or Mozilla. Each is encrypted for that phone: the service
  sees that there is one, when, and whether it takes the place of an earlier one, but not
  what it says. A [command of your own](notifications.md) sends what you have it send.
- **The phone's page and [other machines](other-machines.md)** are reached over what you put
  in between, such as Tailscale or `ssh`.

## This website

odnu.dev has no analytics, ads or cookies. GitHub Pages serves it, and [logs visitors' IP
addresses](https://docs.github.com/en/pages/getting-started-with-github-pages/what-is-github-pages#data-collection)
for security. If you write to us, we use your message and your address to answer you.

Questions: [support@odnu.dev](mailto:support@odnu.dev). Every change to this page is in [its
history](https://github.com/odnudev/odnu/commits/main/docs/src/privacy.md).
