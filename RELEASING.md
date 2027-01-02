# Releasing Odnu

A release is cut from `main` by pushing a tag. The Release workflow
(`.github/workflows/release.yml`) checks that the tag names the version in
`Cargo.toml`, runs fmt, clippy and every test on the static musl build, and publishes
that very binary as `odnu-linux-x86_64`. On a Mac runner (Apple silicon) it runs
clippy and every test again and publishes `odnu-macos-arm64`, the binary the tests
ran, and `odnu-macos-x86_64`, built there but not run. On a Windows runner it runs
clippy and Windows's tests and publishes `odnu-windows-x86_64.exe`, the binary they
ran, with the C runtime built in. It packs OpenCode's plugin too, as `opencode-odnu.tgz`.
The checksums of all five go in `SHA256SUMS`.
Publishing to crates.io and to the Homebrew tap stays manual: a crates.io version is
permanent, and a person checks the release before it reaches anyone's machine.

## Once, before the first public release

- The repository is public: the release, the crate and the tap all point to it.
- Settings, General, Releases: **Enable release immutability**. A release's assets and
  tag can't change once it's published, and GitHub attests them. It applies to
  releases published after it's turned on.
- In the security settings, **Private vulnerability reporting** on, since
  [SECURITY.md](SECURITY.md) points there.
- Settings, General, Pull Requests: **Allow squash merging** only, with the pull
  request's title as the commit's title and its commits' messages as the body;
  merge commits and rebase merging off; **Automatically delete head branches** on.
  Each change then lands on `main` as one commit titled like its pull request, with
  `(#N)` after it. The same on the tap.

## Each release

1. With CI green on `main`, one release-prep pull request (it can carry the
   release's last change too), titled `vX.Y.Z: headline`, such as
   `v0.14.0: a second opinion on every turn`:
   - `version` in `Cargo.toml` bumped, then `cargo build` to update `Cargo.lock`, and
     both committed;
   - the same `version` in `plugin/.claude-plugin/plugin.json` and in
     `plugin/.grok-plugin/plugin.json`, or nobody who has the plugin gets what changed in it
     (a test refuses one that is behind, and one that isn't the other's). The Codex
     plugin has a version of its own, in `codex-plugin/.codex-plugin/plugin.json`, and a new
     one whenever its files change: Codex takes the plugin from `main` as it starts, not
     from a release, and keeps each version in a folder of its own. So do the Copilot CLI
     plugin (`copilot-plugin/plugin.json`), the Antigravity CLI plugin
     (`antigravity-plugin/plugin.json`) and Droid's (`droid-plugin/.factory-plugin/plugin.json`),
     which are installed from `main` too. OpenCode's
     plugin comes with each release instead, so `opencode-plugin/package.json` has Odnu's
     version (a test refuses one that hasn't);
   - the line counts in `docs/src/design.md` recounted (below), and the test counts
     in `docs/src/testing.md` set to the totals `cargo test` prints.

   Squash-merged, it is one commit on `main` with that title.
2. Wait for CI on that commit, and for Advisories, which runs because the version
   changed in `Cargo.toml`. Never tag a red or unfinished one.
3. Tag exactly that commit, and push that tag alone (never `--tags`):

   ```bash
   git tag v0.14.0 && git push origin v0.14.0
   ```

4. When the Release workflow is done, check the release from outside:

   ```bash
   gh release download v0.14.0 -R odnudev/odnu -D /tmp/odnu-v0.14.0
   cd /tmp/odnu-v0.14.0 && sha256sum -c SHA256SUMS
   for f in odnu-linux-x86_64 odnu-macos-arm64 odnu-macos-x86_64 odnu-windows-x86_64.exe opencode-odnu.tgz; do
     gh release verify-asset v0.14.0 "$f" -R odnudev/odnu
   done
   chmod +x odnu-linux-x86_64 && ./odnu-linux-x86_64 --version
   ```

   `gh release verify-asset` needs a current `gh`: Ubuntu's own package is too old
   to have it, so install `gh` from GitHub's apt repository, or run that line where
   `gh` is current (PowerShell's, say).

   The one-line install takes the new release from now on. This should say
   `odnu 0.14.0 is in /tmp/odnu-v0.14.0/bin`:

   ```bash
   curl -fsSL https://odnu.dev/install.sh | ODNU_INSTALL_DIR=/tmp/odnu-v0.14.0/bin sh
   ```

   And on Windows, in PowerShell, `odnu 0.14.0 is in` the folder named, with your
   `PATH` left as it is:

   ```powershell
   $env:ODNU_INSTALL_DIR = "$env:TEMP\odnu-v0.14.0"; $env:ODNU_NO_MODIFY_PATH = '1'
   irm https://odnu.dev/install.ps1 | iex
   ```

5. `cargo publish` from that commit, so `cargo install odnu` gets it too.
6. The Homebrew tap, odnudev/homebrew-tap: `Formula/odnu.rb` gets the new version
   and, for each binary, its URL and the sha256 computed from the downloaded asset
   (it must match `SHA256SUMS`), as a PR on the tap. Linux takes `odnu-linux-x86_64`;
   macOS takes `odnu-macos-arm64` on Apple silicon (`Hardware::CPU.arm?`) and
   `odnu-macos-x86_64` otherwise, as Termaxa's formula does.
7. The release notes. The workflow publishes GitHub's automatic ones, a list of pull
   requests; replace them with the written notes, which say what changed for someone
   who uses Odnu, how to upgrade and how to check a download, and end with the Full
   Changelog link. Once the tap's PR is merged and the crate is published, since the
   notes say where to get it:

   ```bash
   gh release edit v0.14.0 -R odnudev/odnu --notes-file v0.14.0-notes.md
   ```

A tag with a suffix, such as `v0.14.0-rc.1`, makes a pre-release, which goes no
further than GitHub: no crates.io, no tap. A published tag is never moved or reused; a
bad release is followed by the next patch version.

## The line counts

The "Small core" row of `docs/src/design.md` counts production code (every line of
`src/` before a file's `#[cfg(test)]` line, or `#[cfg(all(test, unix))]` where its tests
are for one system) and tests (from that line on, plus `tests/`). The numbers are
recounted in each release-prep commit, so the docs say what the latest release holds:

```bash
prod=0; tests=0
for f in $(find src -name '*.rs'); do
  n=$(wc -l < "$f"); i=$(grep -n -x -E '#\[cfg\((test|all\(test, [a-z]+\))\)\]' "$f" | head -n 1 | cut -d: -f1)
  if [ -n "$i" ]; then prod=$((prod + i - 1)); tests=$((tests + n - i + 1)); else prod=$((prod + n)); fi
done
tests=$((tests + $(cat tests/*.rs | wc -l)))
echo "production $prod  tests $tests"
```
