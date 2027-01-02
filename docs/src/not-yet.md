# Not yet

- **Persistence:** terminals survive a server restart, an upgrade and a crash, and
  come back stopped after a reboot. A crash loses what a terminal printed after its
  screen was last written down: two seconds after its output stops, or every 30
  seconds while it keeps going. Its program is asked to draw its screen again. A
  holder whose program ended waits for a server to hear it.
- **Real agents:** tested with Claude Code 2.1.332, on a scratch repo and a real one,
  and with Codex 0.180.0 and Gemini CLI 0.73.0 against a stand-in model ([Tested with Claude Code](claude-code-trials.md)). What
  a Codex turn ran has been read with a stand-in only, in the way its real models call
  their tools.
- **Platforms:** Linux and macOS. Every change is tested on both, macOS on GitHub's
  Apple silicon runners; the Intel Mac build is built but not run, and nobody has
  used Odnu on a Mac day to day yet. On macOS, `odnu wrap` can't give the pane's
  process the agent's name, which the Herdr TUI goes by on Linux. On Windows itself, without
  WSL, Odnu builds and records the turns of agents in windows of their own as their hooks
  tell it, and CI tests that on Windows; nobody has used it there yet. CI runs the Claude
  Code plugin in the real Claude Code on Windows, with a stand-in for the model, and the
  Codex plugin's hooks as Codex runs them there, not yet in the real Codex. Its install,
  `install.ps1`, is tested in CI on Windows, in Windows
  PowerShell 5.1 and PowerShell 7, from a copy of a release served on that machine, and
  it installed 0.31.0, the first release with a Windows build, on a real Windows 11 on
  Dec 29, 2026. Its own terminals and `odnu ui` run there too, a pseudo console each,
  and CI tests them on Windows, with `odnu ui` itself in one of them; nobody has used
  them there day to day yet, nor in a console other than Windows's own. The phone's page
  runs there too, and CI tests it on Windows with stand-ins for Tailscale and the phone;
  no phone has opened it from there yet. What `odnu server autostart` sets up is
  tested without a real systemd or launchd. On WSL its Windows task has started a server
  on a real Windows 11, run by hand on Dec 20, 2026; none of it has yet been seen to
  start one at a login. Clicking a notification shows its terminal on WSL only,
  tried on a real Windows 11 with Windows Terminal 1.25 on Dec 25, 2026.
- **Herdr:** Claude Code has been tried with the Herdr TUI 0.9.5 only, in Docker, and
  the stand-in with 0.9.5 and the TUI's Dec 5, 2026 preview; all on Linux, with the TUI
  in a tmux window rather than a terminal app. Herdr's core, `hc` 0.1.23, has been tried
  with Claude Code 2.1.353 on WSL and with the stand-in on Linux, without Herdr's app,
  and not yet on macOS.
- **Claude Code's plugin:** used with Claude Code in a plain terminal on WSL (Dec 26, 2026),
  and tried with 2.1.358 on Linux against a stand-in model, `claude -p` too; not yet in VS
  Code, JetBrains or the desktop app, and on macOS only by the tests. The Undo at the end of
  a turn and the pane have been tried on Linux only so far. In T3 Code it has been tried with
  0.1.18 in its web page (Dec 27, 2026), on Linux against the stand-in model and on WSL with
  a real one, not yet in its desktop and phone apps.
- **Codex's plugin:** used with Codex 0.180.0 in its own window on WSL, and tried on Linux
  against a stand-in model, with `codex exec` and in T3 Code's web page too (Dec 27, 2026); on
  macOS only by the tests, and not yet in the Codex app or in its editor extension. A question
  that Codex asks in a window of its own doesn't show as something that needs you.
- **Copilot CLI's plugin:** tried with Copilot CLI 1.0.129 on Linux against a stand-in model,
  in its own window and with `copilot -p`, and on a Mac by the tests; on Windows only its
  hooks, as PowerShell runs them. Nobody has used it with a real model yet, nor in the GitHub
  Copilot app. Copilot shows nothing a hook says but why it held a prompt back, so no line at
  the end of a turn says how to undo it. It tells no hook that a turn was stopped with Ctrl-C,
  or that an error ended it: your next message does. A question it asks you doesn't show as
  something that needs you. A permission does.
- **Grok Build's plugin:** tried with Grok Build 1.0.122 on Linux against a stand-in model, in
  its own window, with `grok -p` and in a terminal of Odnu's own, and on a Mac by the tests;
  on Windows only its hooks, run as Grok runs them. Nobody has used it with a real model yet,
  nor in the Grok Build desktop app, nor with Cursor's old command-line agent. Grok gives its
  model nothing a hook says with a prompt, so it hears of an undo only with the result of its
  next tool call, and a turn with no tool call doesn't hear of it at all. A question it asks
  you doesn't show as something that needs you. A permission does.
- **Antigravity CLI's plugin:** tried with Antigravity CLI 1.6.7 on Linux against a stand-in
  for the Gemini API, in its own window, with `agy -p` and in a terminal of Odnu's own, and on
  a Mac by the tests; on Windows only its hooks, run in `cmd` as Antigravity runs them. Nobody
  has used it with a real model yet, nor in the Antigravity app. No hook of Antigravity's
  says that it asks for a permission, or that a turn was stopped with Esc: in its own window a
  permission doesn't show as needing you, and a stopped turn ends with the next message. In a
  terminal of Odnu's own, it tells the terminal both.
- **OpenCode's plugin:** tried with OpenCode 1.19.6 on Linux against a stand-in for the
  model, in its own window and with `opencode run`, and on a Mac by the tests; on Windows only
  `odnu hook opencode`, as the plugin runs it. Nobody has used it with a real model yet, nor
  with `opencode attach`, `serve` or `web`, nor in OpenCode's desktop app. Its commands take no
  number in OpenCode's menu, so `/odnu:turns` picks a turn. OpenCode tells a terminal of
  Odnu's own nothing, and Odnu doesn't take its turns from the plugin there yet: they are
  recorded there only when inferred, with `odnu run --infer-turns`.
- **Droid's plugin:** tried with Droid 1.44.1's `droid exec` on Linux against a stand-in for
  the model, and on a Mac by the tests; on Windows only `odnu hook droid`, as Droid runs it.
  Droid's own window asks for a Factory account, so nobody has tried the plugin there: what
  it does with a permission Droid asks for, or a turn stopped with Esc, is tested only with
  Droid's hooks as Factory documents them. Nobody has used it with a real model yet. A
  subagent works in the background: what it changes once the turn that started it has ended
  is in no turn, and neither is the turn Droid starts with its report. In a terminal of
  Odnu's own, Odnu doesn't take Droid's turns from the plugin yet. Other agents have no such
  plugin yet: they run in Odnu or through `odnu wrap`.
- **Security:** Odnu's sockets refuse other users, and an OSC past 64 KiB is cut and
  ignored, but nothing stands between your own processes: anything running as you,
  the agents included, can drive every terminal. [SECURITY.md](https://github.com/odnudev/odnu/blob/main/SECURITY.md) says what
  Odnu protects and what it doesn't, and how to report a problem.
- **Notifications:** clicking one shows its terminal on WSL only, not yet on Linux
  or macOS desktops. The real notify-send has been tried against a stand-in desktop,
  and Windows' notifications from WSL on a real Windows machine; osascript only with
  a stand-in so far. A machine added to the config is followed for notifications
  once the server restarts.
- **The phone's page:** in use on an Android phone, in Chrome, from WSL through Windows'
  Tailscale (Dec 25, 2026). For an iPhone, tried only in WebKit, Safari's engine, at a
  phone's size. Its notifications reach that Android phone through Google's service
  (Dec 26, 2026), and have gone through Mozilla's, not yet through Apple's.
- **Reviews:** Claude Code has reviewed another's turns by itself in a real project, as
  the reviewer agent (Dec 16, 2026). The review command is tested with stand-ins, not
  yet with Claude Code itself (`claude -p`). A review it hasn't finished when the server
  stops is lost: ask again with `odnu ask`.
- **Docker Sandboxes:** tried with `sbx` 0.57.0 and Claude Code on WSL only, by hand
  and with `odnu run --sandbox`: status, turns, undo and what each turn ran work.
  What each turn ran comes through for Claude Code only. Termaxa watches there from
  Linux and WSL, not from a Mac, whose `termaxa` doesn't run in a sandbox.
- **Worktrees:** `odnu merge` only squashes: a merge commit or a rebase is yours to
  make, and so is a conflict to resolve.
- **Termaxa:** only Claude Code that Odnu starts itself gets its hooks; a `claude`
  typed into an Odnu shell doesn't, and Codex can't be watched this way yet. Odnu
  holds a copy of the plugin's hooks, so a new hook in Termaxa's plugin reaches Odnu's
  sessions with a new Odnu. Termaxa's verdicts show on Claude Code's turns only.
