"""Builds odnu.dev's blog from SRC (blog/) into OUT/blog: a page for each post in
SRC/posts, the list of posts, and an Atom feed. A post is a Markdown file named
DATE-SLUG.md, served at /blog/SLUG/ and dated DATE. It starts with its facts:

    ---
    title: Undo for every agent turn
    description: One or two sentences, for the list, the feed and link cards.
    image: media/undo-for-every-agent-turn.png
    ---

`image`, a 1200x630 picture for link cards, is optional: without it a post uses the
site's own. SRC/style.css and SRC/media are copied as they are.
Needs Python-Markdown: pip install --require-hashes -r scripts/site/requirements.txt
Usage: blog.py SRC OUT BASE_URL"""

import datetime as dt
import html
import json
import os
import re
import shutil
import sys
from types import SimpleNamespace

try:
    import markdown
except ImportError:
    sys.exit(
        "blog.py: needs Python-Markdown: "
        "pip install --require-hashes -r scripts/site/requirements.txt"
    )

AUTHOR = "The Odnu team"
BYLINE = "the Odnu team"
NAME = re.compile(r"^(\d{4}-\d{2}-\d{2})-([a-z0-9]+(?:-[a-z0-9]+)*)\.md$")
FIELDS = ("title", "description", "image")
MARK = (
    '<svg class="mark" viewBox="0 0 27 14" aria-hidden="true">'
    '<rect width="6" height="14" fill="#ffb000"/>'
    '<rect x="7" width="6" height="14" fill="#a77404"/>'
    '<rect x="14" width="6" height="14" fill="#6b4c07"/>'
    '<rect x="21" width="6" height="14" fill="#46320a"/></svg>'
)
GITHUB = (
    '<svg width="20" height="20" viewBox="0 0 16 16" fill="currentColor" '
    'aria-hidden="true"><path d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07'
    ".55-.17.55-.38 0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82"
    "-1.13-.28-.15-.68-.52-.01-.53.63-.01 1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52"
    ".28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08"
    "-2.12 0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27.68 0 1.36.09 2 .27 1.53-1.04 2.2-.82"
    " 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29"
    ".25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.013 8.013 0 0016 8c0"
    '-4.42-3.58-8-8-8z"/></svg>'
)


def fail(message):
    sys.exit(f"blog.py: {message}")


def esc(text):
    return html.escape(text, quote=True)


def day(date):
    return f"{date.day} {date:%B %Y}"


def read_post(path, name):
    m = NAME.match(name)
    if not m:
        fail(f"{name}: name a post DATE-SLUG.md, like 2026-12-14-a-title.md")
    try:
        date = dt.date.fromisoformat(m[1])
    except ValueError:
        fail(f"{name}: {m[1]} isn't a date")
    # utf-8-sig: a byte-order mark, as some Windows editors write, is dropped.
    with open(path, encoding="utf-8-sig") as f:
        text = f.read()
    head = re.match(r"\A---\n(.*?)\n---\n", text, re.DOTALL)
    if not head:
        fail(f"{name}: start it with its title and description between --- lines")
    facts = {}
    for line in head[1].splitlines():
        if not line.strip():
            continue
        key, sep, value = line.partition(":")
        if not sep or key.strip() not in FIELDS:
            fail(f"{name}: {line!r} isn't one of its facts ({', '.join(FIELDS)})")
        value = value.strip()
        if len(value) > 1 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]  # quoted, as in YAML
        facts[key.strip()] = value
    for key in ("title", "description"):
        if not facts.get(key):
            fail(f"{name}: it has no {key}")
    body = markdown.markdown(
        text[head.end() :],
        extensions=["extra", "sane_lists", "toc"],
        output_format="html",
    )
    return SimpleNamespace(
        date=date,
        slug=m[2],
        body=body,
        title=facts["title"],
        description=facts["description"],
        image=facts.get("image"),
    )


def page(*, title, description, url, image, kind, main, head="", here=None):
    blog_link = (
        '<a href="/blog/"' + (' aria-current="page"' if here else "") + ">Blog</a>"
    )
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)}</title>
<meta name="description" content="{esc(description)}">
<link rel="canonical" href="{esc(url)}">
<meta property="og:type" content="{kind}">
<meta property="og:site_name" content="Odnu">
<meta property="og:title" content="{esc(title)}">
<meta property="og:description" content="{esc(description)}">
<meta property="og:url" content="{esc(url)}">
<meta property="og:image" content="{esc(image)}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta name="twitter:card" content="summary_large_image">
<meta name="color-scheme" content="dark">
<meta name="theme-color" content="#0A0C0F">
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<link rel="alternate" type="application/atom+xml" title="Odnu's blog" href="/blog/feed.xml">
<link rel="preload" href="/fonts/instrument-sans.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/blog/style.css">
{head}</head>
<body>
<header class="wrap nav">
  <a class="brand" href="/">{MARK}odnu</a>
  <nav aria-label="Site">
    <a href="/docs/">Docs</a>
    {blog_link}
    <a class="gh" href="https://github.com/odnudev/odnu" aria-label="Odnu on GitHub">{GITHUB}</a>
  </nav>
</header>
<main class="wrap">
{main}
</main>
<footer class="foot">
  <div class="wrap">
    <div class="left">
      <span class="lockup">{MARK}odnu</span>
      <span>Odnu is undo, backwards. Open source, under MIT or Apache-2.0.</span>
    </div>
    <nav aria-label="Elsewhere"><a href="/docs/">Docs</a><a href="/blog/">Blog</a><a href="https://github.com/odnudev/odnu">GitHub</a><a href="https://github.com/odnudev/odnu/releases">Releases</a><a href="https://crates.io/crates/odnu">crates.io</a><a href="/docs/privacy.html">Privacy</a></nav>
    <p class="write">Write to <a href="mailto:support@odnu.dev">support@odnu.dev</a> for help, <a href="mailto:security@odnu.dev">security@odnu.dev</a> for a vulnerability, or <a href="mailto:founder@odnu.dev">founder@odnu.dev</a> for anything else.</p>
  </div>
</footer>
</body>
</html>
"""


def absolute(base, fragment):
    """A post's HTML with links to the site made whole, for feed readers."""
    return re.sub(r'((?:href|src|poster)=")/(?!/)', rf"\1{base}/", fragment)


def main():
    src, out, base = sys.argv[1], sys.argv[2], sys.argv[3].rstrip("/")
    blog = os.path.join(out, "blog")
    os.makedirs(blog, exist_ok=True)
    shutil.copy(os.path.join(src, "style.css"), blog)
    if os.path.isdir(os.path.join(src, "media")):
        shutil.copytree(os.path.join(src, "media"), os.path.join(blog, "media"))

    posts_dir = os.path.join(src, "posts")
    posts = [
        read_post(os.path.join(posts_dir, name), name)
        for name in sorted(os.listdir(posts_dir))
        if name.endswith(".md")
    ]
    slugs = [p.slug for p in posts]
    for slug in sorted({s for s in slugs if slugs.count(s) > 1}):
        fail(f"two posts are both {slug}: give one another name")
    posts.sort(key=lambda p: (p.date, p.slug), reverse=True)

    for p in posts:
        write_post(p, src, blog, base)
    write_index(posts, blog, base)
    write_feed(posts, blog, base)


def write_post(p, src, blog, base):
    url = f"{base}/blog/{p.slug}/"
    if p.image:
        if not os.path.isfile(os.path.join(src, p.image)):
            fail(f"{p.slug}: its image {p.image} isn't in {src}")
        image = f"{base}/blog/{p.image}"
    else:
        image = f"{base}/og.png"
    iso = p.date.isoformat()
    ld = {
        "@context": "https://schema.org",
        "@type": "BlogPosting",
        "headline": p.title,
        "description": p.description,
        "datePublished": iso,
        "author": {"@type": "Organization", "name": AUTHOR, "url": f"{base}/"},
        "publisher": {"@type": "Organization", "name": "Odnu", "url": f"{base}/"},
        "image": image,
        "url": url,
        "mainEntityOfPage": url,
    }
    data = json.dumps(ld, ensure_ascii=False).replace("</", "<\\/")
    head = (
        f'<meta property="article:published_time" content="{iso}">\n'
        f'<script type="application/ld+json">\n{data}\n</script>\n'
    )
    main = f"""<article class="col">
  <p class="meta"><time datetime="{iso}">{day(p.date)}</time>, by {BYLINE}</p>
  <h1>{esc(p.title)}</h1>
  <div class="prose">
{p.body}
  </div>
  <nav class="after" aria-label="More"><a href="/blog/">Every post</a><a href="/blog/feed.xml">The feed</a></nav>
</article>"""
    os.makedirs(os.path.join(blog, p.slug), exist_ok=True)
    with open(os.path.join(blog, p.slug, "index.html"), "w", encoding="utf-8") as f:
        f.write(
            page(
                title=f"{p.title} - Odnu",
                description=p.description,
                url=url,
                image=image,
                kind="article",
                main=main,
                head=head,
            )
        )


def write_index(posts, blog, base):
    items = "\n".join(
        f"""    <li>
      <time class="meta" datetime="{p.date.isoformat()}">{day(p.date)}</time>
      <h2><a href="/blog/{p.slug}/">{esc(p.title)}</a></h2>
      <p>{esc(p.description)}</p>
    </li>"""
        for p in posts
    )
    main = f"""<div class="col">
  <h1>Blog</h1>
  <p class="lead">What we're building into Odnu, and why.</p>
  <ol class="posts">
{items}
  </ol>
  <p class="feed">To follow it in a feed reader: <a href="/blog/feed.xml">odnu.dev/blog/feed.xml</a></p>
</div>"""
    with open(os.path.join(blog, "index.html"), "w", encoding="utf-8") as f:
        f.write(
            page(
                title="Blog - Odnu",
                description="What the people who make Odnu are building into it, and why.",
                url=f"{base}/blog/",
                image=f"{base}/og.png",
                kind="website",
                main=main,
                here=True,
            )
        )


def stamp(date):
    return f"{date.isoformat()}T00:00:00Z"


def write_feed(posts, blog, base):
    entries = "\n".join(
        f"""  <entry>
    <title>{esc(p.title)}</title>
    <link href="{base}/blog/{p.slug}/"/>
    <id>{base}/blog/{p.slug}/</id>
    <published>{stamp(p.date)}</published>
    <updated>{stamp(p.date)}</updated>
    <summary>{esc(p.description)}</summary>
    <content type="html">{esc(absolute(base, p.body))}</content>
  </entry>"""
        for p in posts
    )
    newest = posts[0].date if posts else dt.datetime.now(dt.timezone.utc).date()
    with open(os.path.join(blog, "feed.xml"), "w", encoding="utf-8") as f:
        f.write(f"""<?xml version="1.0" encoding="utf-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title>Odnu's blog</title>
  <subtitle>What we're building into Odnu, and why.</subtitle>
  <link href="{base}/blog/feed.xml" rel="self"/>
  <link href="{base}/blog/"/>
  <id>{base}/blog/</id>
  <updated>{stamp(newest)}</updated>
  <author><name>{AUTHOR}</name></author>
{entries}
</feed>
""")


if __name__ == "__main__":
    main()
