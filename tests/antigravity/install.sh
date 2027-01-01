#!/bin/sh
# Antigravity CLI 1.6.7 for these tests, as `agy` in the folder named: the archive its own
# installer downloads, checked against the checksum its release manifest gives. The
# installer would also change the shell's settings, which the tests don't need.
#
#   sh tests/antigravity/install.sh "$RUNNER_TEMP/agy"
set -eu
dir=$1
release=https://storage.googleapis.com/antigravity-public/antigravity-cli/1.6.7-6098544143237120
case "$(uname -s)-$(uname -m)" in
Linux-x86_64)
    url=$release/linux-x64/cli_linux_x64.tar.gz
    sum=2de21550d8eebf98b21e7c5bbb430dadece3dc66a1ae021cab3feeab2fe42b76fc5729f446f4d7158f645225034b78465dcbdbcda4b7cab20500744de58fba6b
    ;;
Darwin-arm64)
    url=$release/darwin-arm/cli_mac_arm64.tar.gz
    sum=09abca1355013b26cc7a711bd058c5a21318e4ba1a2f29dcef569bb3901e576088f3bcdcc30a0d680e43ce419aad9db336d89226582b897930c570ea68a75852
    ;;
*)
    echo "These tests have no Antigravity CLI for $(uname -sm)." >&2
    exit 1
    ;;
esac
mkdir -p "$dir"
curl -fsSL -o "$dir/agy.tar.gz" "$url"
if command -v sha512sum >/dev/null 2>&1; then
    got=$(sha512sum "$dir/agy.tar.gz" | cut -d' ' -f1)
else
    got=$(shasum -a 512 "$dir/agy.tar.gz" | cut -d' ' -f1)
fi
if [ "$got" != "$sum" ]; then
    echo "The archive isn't the one Antigravity's manifest names." >&2
    exit 1
fi
tar -xzf "$dir/agy.tar.gz" -C "$dir" antigravity
mv "$dir/antigravity" "$dir/agy"
rm "$dir/agy.tar.gz"
