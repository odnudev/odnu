# Install

Odnu runs on Linux, WSL included, and on macOS. On Windows itself it runs too, for
agents in windows of their own, programs in terminals of its own and the phone's page:
[On Windows](#on-windows), below.

```sh
curl -fsSL https://odnu.dev/install.sh | sh   # Linux on x86_64, and macOS
brew install odnudev/tap/odnu                 # Homebrew on Linux and macOS
cargo install odnu --locked                   # from crates.io
```

The script downloads the latest release for this machine, checks it against the
release's `SHA256SUMS`, runs it once to see that it works, and only then puts it in
`~/.local/bin`. `ODNU_VERSION=v0.21.0` installs another release, and
`ODNU_INSTALL_DIR` another folder. It says when that folder isn't on your `PATH`, when
another `odnu` comes first there, and when a server of another version is running.
[Read it first](https://github.com/odnudev/odnu/blob/main/install.sh).

Or download it from [Releases](https://github.com/odnudev/odnu/releases):
`odnu-linux-x86_64`, a static build that runs on any distribution, or for a Mac
`odnu-macos-arm64` (Apple silicon) or `odnu-macos-x86_64` (Intel). Each has its
checksum in `SHA256SUMS` and is attested by GitHub (`gh release verify-asset`). macOS
won't open a file a browser downloaded until it's let out of quarantine
(`xattr -d com.apple.quarantine odnu-macos-arm64`); Homebrew and cargo need no such
step. From a clone, `cargo install --path . --locked`. It's one binary, `odnu`.

## On Windows

In PowerShell:

```powershell
irm https://odnu.dev/install.ps1 | iex
```

The script downloads the latest release's `odnu-windows-x86_64.exe`, checks it against
the release's `SHA256SUMS`, runs it once to see that it works, and only then puts it in
`%USERPROFILE%\.local\bin` as `odnu.exe`. It puts that folder on your `PATH`, for the
window it ran in and the ones you open next, and says when another `odnu` comes first
there. Nothing needs an administrator. A server running the old `odnu.exe` runs on:
Windows won't write over a program while it runs, so the old one is moved aside, and
cleared away at the next install. `$env:ODNU_VERSION = 'v0.31.0'` installs another
release, `$env:ODNU_INSTALL_DIR` another folder, and `$env:ODNU_NO_MODIFY_PATH = '1'`
leaves your `PATH` as it is. It runs in Windows PowerShell 5.1, which comes with
Windows, and in PowerShell 7.
[Read it first](https://github.com/odnudev/odnu/blob/main/install.ps1).

The build is for x86_64 PCs; Windows 11 runs it on an Arm PC too. It needs no Visual
C++ Redistributable. `cargo install odnu --locked` builds it as well. Windows asks
before it runs a file a browser downloaded from a publisher it doesn't know: choose
**More info**, then **Run anyway**, or run `Unblock-File odnu-windows-x86_64.exe`
first. The script and cargo need no such step.

What Odnu does on Windows so far: it records the turns of Claude Code and Codex in
windows of their own, through [their plugins](claude-code.md), with Undo at the end of
each turn in Claude Code, and `odnu turns`, `odnu diff`, `odnu undo` and `odnu redo` work
on them. The Claude Code plugin's hooks run in Git Bash, which comes with Git for
Windows.

It runs programs in terminals of its own too, each in a console of its own that outlives
the server, as on Linux. Run `odnu` in Windows Terminal or any console, and the [quick
start](quick-start.md) goes as it does elsewhere: `Ctrl-b c` opens a shell, PowerShell
unless the config names another (`shell`, [in the config](services.md)), and `odnu run --bg
-- claude`, `odnu read` and `odnu send` work from scripts. `odnu server stop` leaves each
program running, and the next server takes them over. [`odnu phone`](phone.md) puts them
on your phone as it does elsewhere, through Tailscale for Windows. [Not yet](not-yet.md)
has the rest.

If it won't install, write to [support@odnu.dev](mailto:support@odnu.dev) with what it
printed.
