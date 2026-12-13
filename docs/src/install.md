# Install

Odnu runs on Linux, WSL included, and on macOS.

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

If it won't install, write to [support@odnu.dev](mailto:support@odnu.dev) with what it
printed.
