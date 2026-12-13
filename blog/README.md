# The blog

The blog at <https://odnu.dev/blog/>. `scripts/site/blog.py` turns it into pages when
the site is built, and the site is published from `main`.

## A post

A post is a Markdown file in `posts/`, named for its date and its address:
`posts/2026-12-14-undo-for-every-agent-turn.md` is published on 14 December 2026 at
odnu.dev/blog/undo-for-every-agent-turn/. It starts with its facts between `---` lines:

```markdown
---
title: Undo for every agent turn
description: One or two sentences, for the list of posts, the feed and link previews.
image: media/undo-for-every-agent-turn.png
---

The post, in Markdown.
```

- `title` and `description` are needed. `image`, a 1200×630 picture for link
  previews, is optional: without one, a post uses the site's own.
- Every post is by the Odnu team.
- The Markdown is [Python-Markdown](https://python-markdown.github.io/)'s with its
  `extra` extensions: tables, fenced code, footnotes, and HTML where Markdown has no
  word for it, such as a video.
- Link to the site's own pages from the root, `/docs/review.html`, so the links work
  from every page and in the feed.

## Pictures and video

They go in `media/` and are served from `/blog/media/`. A video has a poster, the frame
shown before it plays, and both are kept small: the video in the first post is under
2 MB.

```html
<figure>
<video controls playsinline preload="metadata" width="1920" height="1080" poster="/blog/media/odnu-demo.jpg">
<source src="/blog/media/odnu-demo.mp4" type="video/mp4">
</video>
<figcaption>What it shows, in a sentence.</figcaption>
</figure>
```

## Before it goes out

Build the site and check its links, as `AGENTS.md` says. Then serve what was built,
with `python3 -m http.server -d /tmp/site 8000`, and read the post once more at
<http://localhost:8000/blog/>. A merge to `main` publishes it, with the list of posts,
the feed at `/blog/feed.xml` and the sitemap.
