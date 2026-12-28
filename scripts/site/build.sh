#!/bin/sh
# Builds odnu.dev into DIR (default _site): the page and its files, install.sh and
# install.ps1 beside them, the docs at /docs/, the blog at /blog/, a sitemap and
# robots.txt. Run from the repository's root, with mdbook on PATH or MDBOOK set to it,
# and Python-Markdown installed for the blog (pip install --require-hashes -r
# scripts/site/requirements.txt).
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
cp install.ps1 "$out/install.ps1"
# docs/theme/index.hbs is mdBook's own page with the name made a link home. Stop when
# this mdBook ships a different page, so the copy is made again from the new one.
own=$(mktemp -d)
MDBOOK_LOG=warn "$mdbook" init "$own" --theme --title Odnu --ignore none </dev/null >/dev/null
sed 's|<h1 class="menu-title"><a href="/">{{ book_title }}</a></h1>|<h1 class="menu-title">{{ book_title }}</h1>|' \
  docs/theme/index.hbs | cmp -s - "$own/theme/index.hbs" || {
  echo "build.sh: docs/theme/index.hbs is not this mdBook's own page with the name linked;" >&2
  echo "copy theme/index.hbs from 'mdbook init --theme' again and link the name" >&2
  exit 1
}
rm -rf "$own"
"$mdbook" build docs --dest-dir "$(cd "$out" && pwd)/docs"
python3 scripts/site/blog.py blog "$out" https://odnu.dev
python3 scripts/site/sitemap.py "$out" https://odnu.dev > "$out/sitemap.xml"
printf 'User-agent: *\nAllow: /\n\nSitemap: https://odnu.dev/sitemap.xml\n' > "$out/robots.txt"
