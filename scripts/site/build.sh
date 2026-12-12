#!/bin/sh
# Builds odnu.dev into DIR (default _site): the page and its files, install.sh beside
# them, the docs at /docs/, a sitemap and robots.txt. Run from the repository's root,
# with mdbook on PATH or MDBOOK set to it.
set -eu
out=${1:-_site}
mdbook=${MDBOOK:-mdbook}
if [ -e "$out" ]; then
  echo "build.sh: $out exists; remove it first" >&2
  exit 1
fi
mkdir -p "$out"
cp -R site/. "$out/"
cp install.sh "$out/install.sh"
"$mdbook" build docs --dest-dir "$(cd "$out" && pwd)/docs"
python3 scripts/site/sitemap.py "$out" https://odnu.dev > "$out/sitemap.xml"
printf 'User-agent: *\nAllow: /\n\nSitemap: https://odnu.dev/sitemap.xml\n' > "$out/robots.txt"
