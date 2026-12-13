#!/bin/sh
# Downloads mdBook for Linux on x86_64 into DIR, checked against the checksum pinned here.
# Used by CI and by the Site workflow; to move to a new mdBook, change both lines below.
# build.sh then says whether docs/theme/index.hbs has to be copied again.
set -eu
version=v0.5.4
sha256=3f28de05dafca9d0f2eab99c662116b0e37b89b1d96a08f8f430b9eeae958cd7
dir=${1:?usage: fetch-mdbook.sh DIR}
tarball="$dir/mdbook-$version.tar.gz"
mkdir -p "$dir"
curl --proto '=https' --tlsv1.2 -fsSL -o "$tarball" \
  "https://github.com/rust-lang/mdBook/releases/download/$version/mdbook-$version-x86_64-unknown-linux-gnu.tar.gz"
echo "$sha256  $tarball" | sha256sum -c - >/dev/null
tar -xzf "$tarball" -C "$dir"
"$dir/mdbook" --version
