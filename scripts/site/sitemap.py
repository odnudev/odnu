"""Prints a sitemap of the built site in DIR, for the given base URL."""

import os
import sys
from xml.sax.saxutils import escape

root, base = sys.argv[1], sys.argv[2].rstrip("/")
# mdBook's own extra pages, and the copy of the first chapter it makes as index.html
SKIP = {"docs/404.html", "docs/print.html", "docs/toc.html", "docs/introduction.html"}
urls = []
for dirpath, _, files in os.walk(root):
    for f in files:
        if not f.endswith(".html"):
            continue
        rel = os.path.relpath(os.path.join(dirpath, f), root).replace(os.sep, "/")
        if rel in SKIP:
            continue
        path = rel.removesuffix("index.html")
        urls.append(f"{base}/{path}")
print('<?xml version="1.0" encoding="UTF-8"?>')
print('<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">')
for u in sorted(urls, key=lambda u: (u.count("/"), u)):
    print(f"  <url><loc>{escape(u)}</loc></url>")
print("</urlset>")
