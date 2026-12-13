#!/bin/sh
# Install Odnu: the latest release's binary for this machine, checked against the
# release's SHA256SUMS, into ~/.local/bin.
#
#   curl -fsSL https://odnu.dev/install.sh | sh
#
# ODNU_VERSION=v0.21.0 installs that release instead; ODNU_INSTALL_DIR=/somewhere
# installs there. Nothing here needs root, and everything runs inside main, so a
# download of this script cut short runs nothing.
set -eu

say() {
    printf 'odnu: %s\n' "$*"
}

die() {
    printf 'odnu: %s\n' "$*" >&2
    printf 'odnu: stuck? Write to support@odnu.dev with what this printed.\n' >&2
    exit 1
}

# Download $1 to the file $2, over HTTPS only.
fetch() {
    if command -v curl >/dev/null 2>&1; then
        curl --proto '=https' --tlsv1.2 -fsSL "$1" -o "$2" || die "can't download $1"
    elif command -v wget >/dev/null 2>&1; then
        wget --https-only -q "$1" -O "$2" || die "can't download $1"
    else
        die "this needs curl or wget to download Odnu"
    fi
}

# The SHA-256 of the file $1.
sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        die "this needs sha256sum or shasum to check the download"
    fi
}

main() {
    repo="https://github.com/odnudev/odnu"
    version="${ODNU_VERSION:-latest}"
    dir="${ODNU_INSTALL_DIR:-$HOME/.local/bin}"

    case "$(uname -s)" in
        Linux) os=linux ;;
        Darwin) os=macos ;;
        *) die "Odnu runs on Linux and macOS, not $(uname -s). On Windows, run this in WSL." ;;
    esac
    case "$(uname -m)" in
        x86_64 | amd64) arch=x86_64 ;;
        arm64 | aarch64) arch=arm64 ;;
        *) arch="$(uname -m)" ;;
    esac
    # A shell under Rosetta on Apple silicon says x86_64: the Mac is arm64.
    if [ "$os" = macos ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        arch=arm64
    fi
    asset="odnu-$os-$arch"
    case "$asset" in
        odnu-linux-x86_64 | odnu-macos-arm64 | odnu-macos-x86_64) ;;
        *) die "there's no Odnu build for $os on $arch yet. With Rust, cargo install odnu --locked builds one." ;;
    esac
    case "$version" in
        latest) base="$repo/releases/latest/download" ;;
        v*) base="$repo/releases/download/$version" ;;
        *) base="$repo/releases/download/v$version" ;;
    esac

    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    say "downloading $asset ($version) from $repo/releases"
    fetch "$base/$asset" "$tmp/$asset"
    fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"
    want="$(awk -v f="$asset" '$2 == f { print $1 }' "$tmp/SHA256SUMS")"
    [ -n "$want" ] || die "$asset isn't in the release's SHA256SUMS"
    got="$(sha256 "$tmp/$asset")"
    [ "$got" = "$want" ] || die "the download doesn't match the release's SHA256SUMS (got $got, want $want): nothing installed"

    # Copied in beside the old one, tried, then renamed over it: a server running the
    # old one keeps running, and one that doesn't run here replaces nothing.
    mkdir -p "$dir"
    new="$dir/.odnu.new.$$"
    cp "$tmp/$asset" "$new"
    chmod 755 "$new"
    if ! installed="$("$new" --version 2>/dev/null)"; then
        rm -f "$new"
        die "$asset doesn't run on this machine: nothing installed"
    fi
    mv -f "$new" "$dir/odnu"
    say "$installed is in $dir"

    case ":$PATH:" in
        *":$dir:"*)
            found="$(command -v odnu || true)"
            if [ -n "$found" ] && [ "$found" != "$dir/odnu" ]; then
                say "another odnu comes first on your PATH, $found: remove it, or put $dir first"
            fi
            ;;
        *) say "$dir isn't on your PATH: add export PATH=\"$dir:\$PATH\" to ~/.bashrc or ~/.zshrc" ;;
    esac
    # Another Odnu's server: the next one is this Odnu, and the terminals carry over.
    running="$("$dir/odnu" server status 2>/dev/null | sed -n 's/^ *"version": *"\([^"]*\)".*/\1/p' | head -n 1)"
    if [ -n "$running" ] && [ "odnu $running" != "$installed" ]; then
        say "an odnu $running server is running: odnu server stop, and the next odnu you run starts the new one (every terminal keeps running)"
    fi
    say "start with: odnu"
}

main "$@"
