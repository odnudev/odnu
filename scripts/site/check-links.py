"""Checks the links inside a built site: every link to a page, a file or an anchor of
the site itself must lead somewhere. Links to other sites aren't followed. It also
fails two months before .well-known/security.txt runs out, so it's moved on in time.
Usage: check-links.py DIR"""

import os
import sys
from datetime import datetime, timezone
from html.parser import HTMLParser
from urllib.parse import unquote, urlsplit


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links, self.ids = [], set()

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        for key in ("id", "name"):
            if a.get(key):
                self.ids.add(a[key])
        for key in ("href", "src", "poster"):
            if a.get(key) and not (
                tag == "link" and a.get("rel") in ("canonical", "preconnect")
            ):
                self.links.append(a[key])


root = os.path.abspath(sys.argv[1])
pages = {}


def page(path):
    if path not in pages:
        p = Page()
        with open(path, encoding="utf-8") as f:
            p.feed(f.read())
        pages[path] = p
    return pages[path]


broken = []
for dirpath, _, files in os.walk(root):
    for name in files:
        if not name.endswith(".html"):
            continue
        here = os.path.join(dirpath, name)
        for link in page(here).links:
            u = urlsplit(link)
            if (
                u.scheme
                or u.netloc
                or link.startswith(("mailto:", "javascript:", "data:"))
            ):
                continue
            if u.path:
                base = root if u.path.startswith("/") else dirpath
                target = os.path.normpath(
                    os.path.join(base, unquote(u.path).lstrip("/"))
                )
                if os.path.isdir(target):
                    target = os.path.join(target, "index.html")
            else:
                target = here
            rel = os.path.relpath(here, root)
            if not os.path.exists(target):
                broken.append(f"{rel}: {link} (no such file)")
            elif (
                u.fragment
                and target.endswith(".html")
                and unquote(u.fragment) not in page(target).ids
            ):
                broken.append(f"{rel}: {link} (no such anchor)")

# security.txt says until when it holds (RFC 9116).
stale = []
security_txt = os.path.join(root, ".well-known", "security.txt")
if os.path.exists(security_txt):
    with open(security_txt, encoding="utf-8") as f:
        expires = [
            line.split(":", 1)[1].strip() for line in f if line.startswith("Expires:")
        ]
    if not expires:
        stale.append(".well-known/security.txt: no Expires")
    else:
        when = datetime.fromisoformat(expires[0].replace("Z", "+00:00"))
        days = (when - datetime.now(timezone.utc)).days
        if days < 60:
            stale.append(
                f".well-known/security.txt: Expires {expires[0]} is {days} days away;"
                " move it a year on, in site/.well-known/security.txt"
            )

for b in sorted(set(broken)):
    print(b)
for s in stale:
    print(s)
print(f"{len(pages)} pages checked, {len(set(broken))} broken links", file=sys.stderr)
sys.exit(1 if broken or stale else 0)
