//! A terminal's turns as one HTML page (`odnu replay`): what each turn was asked, how it
//! ended, what it ran, the notes on it (Odnu's flags and checks among them), the files
//! it changed and its diff. One file with nothing to fetch, to keep or to publish, so a
//! long unattended run can be read back turn by turn.

use crate::proto::{NoteInfo, TerminalInfo, TurnInfo};

/// A turn's diff, as the server gave it, and whether it was cut.
pub type Diff = Option<(String, bool)>;

/// HTML-escaped text.
fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// A moment, in UTC: `2026-12-20 05:31`.
fn when(ms: u64) -> String {
    let secs = ms / 1000;
    let (y, m, d) = crate::agentlog::civil(secs / 86_400);
    let day = secs % 86_400;
    format!("{y}-{m:02}-{d:02} {:02}:{:02}", day / 3600, day % 3600 / 60)
}

/// A length of time: `45 s`, `12 min`, `3 h 05 min`.
fn took(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
    }
}

/// How a turn stands, as a word and the mark the review queue gives it.
fn standing(t: &TurnInfo) -> (&'static str, &'static str) {
    let flagged = crate::proto::odnu_flag(&t.notes).is_some()
        || crate::proto::leading_note(&t.notes)
            .is_some_and(|n| matches!(n.verdict.as_deref(), Some("look" | "problem")));
    match t.review.as_str() {
        _ if t.state == "open" => ("open", "…"),
        "undone" => ("undone", "↶"),
        "kept" if t.auto_kept => ("kept by Odnu", "✓"),
        "kept" => ("kept", "✓"),
        "unreviewed" if flagged => ("flagged", "⚑"),
        "unreviewed" => ("waiting", "•"),
        _ => ("changed nothing", "·"),
    }
}

fn note(n: &NoteInfo) -> String {
    let class = match n.verdict.as_deref() {
        Some("look" | "problem") => "note flag",
        Some("ok") => "note fine",
        _ => "note",
    };
    format!(
        "<div class=\"{class}\"><div class=\"by\">{} {}</div><pre>{}</pre></div>\n",
        n.mark(),
        esc(&n.by),
        esc(&n.text)
    )
}

/// A unified diff, a line at a time: what was put in, taken out, and where. Each line
/// is a block of its own, with no line end between: in a `pre`, one would show as a
/// blank line. Git's object ids (`index` lines) say nothing to a reader and are left out.
fn diff(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines().filter(|l| !l.starts_with("index ")) {
        let class =
            if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") {
                "h"
            } else if line.starts_with("@@") {
                "at"
            } else if line.starts_with('+') {
                "add"
            } else if line.starts_with('-') {
                "del"
            } else {
                "ctx"
            };
        out.push_str(&format!("<span class=\"{class}\">{}</span>", esc(line)));
    }
    out
}

fn turn(t: &TurnInfo, d: &Diff) -> String {
    let (word, mark) = standing(t);
    let mut s = format!(
        "<section id=\"turn-{n}\" class=\"turn {cls}\">\n<h2><a href=\"#turn-{n}\">Turn {n}</a> <span class=\"mark\">{mark}</span> <span class=\"standing\">{word}</span></h2>\n",
        n = t.turn,
        cls = word.split(' ').next().unwrap_or(""),
    );
    let span = match t.ended_ms {
        Some(end) => format!(
            "{} UTC, {}",
            when(t.started_ms),
            took(end.saturating_sub(t.started_ms))
        ),
        None => format!("{} UTC, still open", when(t.started_ms)),
    };
    s.push_str(&format!("<p class=\"meta\">{}", esc(&span)));
    if let Some(end) = &t.end_state {
        s.push_str(&format!(", ended {}", esc(end)));
        if let Some(msg) = t.end_msg.as_deref().filter(|m| !m.is_empty()) {
            s.push_str(&format!(": {}", esc(msg)));
        }
    }
    s.push_str("</p>\n");
    if !t.input.trim().is_empty() {
        s.push_str(&format!(
            "<h3>Asked</h3>\n<pre class=\"asked\">{}</pre>\n",
            esc(t.input.trim())
        ));
    }
    if !t.notes.is_empty() {
        s.push_str("<h3>Notes</h3>\n");
        for n in &t.notes {
            s.push_str(&note(n));
        }
    }
    if !t.ran.is_empty() {
        s.push_str(&format!(
            "<details{}><summary>Ran {} call{}{}</summary>\n<ol class=\"ran\">\n",
            if t.ran.len() <= 12 { " open" } else { "" },
            t.ran.len(),
            if t.ran.len() == 1 { "" } else { "s" },
            if t.ran_more > 0 {
                format!(", and {} more", t.ran_more)
            } else {
                String::new()
            },
        ));
        for r in &t.ran {
            let failed = r.ok == Some(false);
            s.push_str(&format!(
                "<li{}>{}{}</li>\n",
                if failed { " class=\"failed\"" } else { "" },
                esc(&r.line()),
                match (&r.error, failed) {
                    (Some(e), true) => format!(" <span class=\"err\">→ {}</span>", esc(e)),
                    _ => String::new(),
                }
            ));
        }
        s.push_str("</ol>\n</details>\n");
    }
    if !t.files.is_empty() {
        s.push_str(&format!(
            "<h3>Changed {} file{}, +{} −{}</h3>\n<ul class=\"files\">\n",
            t.files.len(),
            if t.files.len() == 1 { "" } else { "s" },
            t.added,
            t.removed
        ));
        for f in &t.files {
            let counts = match (f.added, f.removed) {
                (Some(a), Some(r)) => format!("+{a} −{r}"),
                _ => "binary".into(),
            };
            s.push_str(&format!(
                "<li><code>{}</code> <span class=\"counts\">{counts}</span></li>\n",
                esc(&f.path)
            ));
        }
        s.push_str("</ul>\n");
    }
    if let Some((text, cut)) = d
        && !text.is_empty()
    {
        s.push_str(&format!(
            "<details open><summary>Diff{}</summary>\n<pre class=\"diff\">{}</pre>\n</details>\n",
            if *cut {
                " (cut: too long to show whole)"
            } else {
                ""
            },
            diff(text)
        ));
    }
    s.push_str("</section>\n");
    s
}

const STYLE: &str = r#"
:root { --ink: #1b1d21; --muted: #5b6270; --line: #e3e6ea; --flag: #b45309; --flag-bg: #fff7ed;
  --add: #116329; --add-bg: #e9f7ee; --del: #a40e26; --del-bg: #fdecee; --link: #2f5fb3; }
* { box-sizing: border-box; }
body { margin: 0; color: var(--ink); background: #fff; font: 16px/1.55 system-ui, -apple-system, "Segoe UI", sans-serif; }
main { max-width: 920px; margin: 0 auto; padding: 32px 20px 64px; }
h1 { font-size: 28px; line-height: 1.25; margin: 0 0 4px; }
h2 { font-size: 20px; margin: 0 0 4px; }
h2 a { color: inherit; text-decoration: none; }
h3 { font-size: 14px; color: var(--muted); margin: 18px 0 6px; font-weight: 600; }
a { color: var(--link); }
.meta, .sub { color: var(--muted); margin: 0; }
.counts-line { margin: 12px 0 20px; }
nav.turns { display: flex; flex-wrap: wrap; gap: 6px; margin: 16px 0 28px; }
nav.turns a { display: inline-block; min-width: 44px; padding: 4px 8px; border: 1px solid var(--line); border-radius: 6px; text-align: center; color: var(--ink); text-decoration: none; font-variant-numeric: tabular-nums; }
nav.turns a.flagged { border-color: var(--flag); background: var(--flag-bg); color: var(--flag); }
nav.turns a.undone { color: var(--muted); text-decoration: line-through; }
section.turn { border-top: 1px solid var(--line); padding: 24px 0 8px; }
section.turn.flagged { border-left: 4px solid var(--flag); padding-left: 16px; }
.mark { font-weight: 400; }
.standing { font-size: 14px; font-weight: 500; color: var(--muted); margin-left: 4px; }
section.flagged .standing { color: var(--flag); }
pre { margin: 0; white-space: pre-wrap; word-break: break-word; font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
pre.asked { padding: 10px 12px; background: #f6f7f9; border-radius: 6px; }
.note { margin: 6px 0; padding: 8px 12px; border: 1px solid var(--line); border-radius: 6px; }
.note .by { font-size: 13px; color: var(--muted); margin-bottom: 2px; }
.note.flag { border-color: var(--flag); background: var(--flag-bg); }
.note.flag .by { color: var(--flag); font-weight: 600; }
details { margin: 12px 0; }
summary { cursor: pointer; font-size: 14px; color: var(--muted); font-weight: 600; }
ol.ran { margin: 6px 0; padding-left: 28px; font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
ol.ran li.failed { color: var(--del); }
ul.files { margin: 6px 0; padding-left: 20px; }
.counts { color: var(--muted); font-size: 13px; }
pre.diff { padding: 8px 0; border: 1px solid var(--line); border-radius: 6px; overflow-x: auto; white-space: pre; }
pre.diff span { display: block; padding: 0 12px; }
pre.diff .add { background: var(--add-bg); color: var(--add); }
pre.diff .del { background: var(--del-bg); color: var(--del); }
pre.diff .at { color: var(--link); }
pre.diff .h { color: var(--muted); }
footer { margin-top: 40px; color: var(--muted); font-size: 13px; }
"#;

/// The page: the terminal's turns, oldest first, each with its diff if there is one.
pub fn page(term: &TerminalInfo, turns: &[(TurnInfo, Diff)], made_ms: u64) -> String {
    let title = match &term.project {
        Some(p) if !p.name.is_empty() => format!("{} in {}", term.name, p.name),
        _ => term.name.clone(),
    };
    let count = |w: &str| turns.iter().filter(|(t, _)| standing(t).0 == w).count();
    let kept = count("kept") + count("kept by Odnu");
    let span = match (turns.first(), turns.last()) {
        (Some((a, _)), Some((b, _))) => {
            let end = b.ended_ms.unwrap_or(b.started_ms);
            format!(
                "From {} UTC, {} in all",
                when(a.started_ms),
                took(end.saturating_sub(a.started_ms))
            )
        }
        _ => "No turns yet".into(),
    };
    let mut s = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{} · turn by turn</title>\n<style>{STYLE}</style>\n</head>\n<body>\n<main>\n<h1>{}</h1>\n<p class=\"sub\">{}. Each turn is one prompt and what the agent did with it, recorded by Odnu.</p>\n",
        esc(&title),
        esc(&title),
        esc(&span)
    );
    s.push_str(&format!(
        "<p class=\"counts-line\">{} turn{}: {kept} kept, {} flagged ⚑, {} waiting, {} undone.</p>\n",
        turns.len(),
        if turns.len() == 1 { "" } else { "s" },
        count("flagged"),
        count("waiting"),
        count("undone")
    ));
    s.push_str("<nav class=\"turns\">\n");
    for (t, _) in turns {
        let (word, mark) = standing(t);
        s.push_str(&format!(
            "<a href=\"#turn-{n}\" class=\"{cls}\" title=\"Turn {n}: {word}\">{n} {mark}</a>\n",
            n = t.turn,
            cls = word.split(' ').next().unwrap_or("")
        ));
    }
    s.push_str("</nav>\n");
    for (t, d) in turns {
        s.push_str(&turn(t, d));
    }
    s.push_str(&format!(
        "<footer>Made with <code>odnu replay</code> on {} UTC. <a href=\"https://odnu.dev\">Odnu</a> runs coding agents in terminals and records each turn.</footer>\n</main>\n</body>\n</html>\n",
        when(made_ms)
    ));
    s
}

/// A file name for the page: the terminal's name and id, safe anywhere.
pub fn file_name(term: &TerminalInfo) -> String {
    named(&term.name, &term.id)
}

fn named(name: &str, id: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    match name.trim_matches('-') {
        "" => format!("odnu-replay-{id}.html"),
        name => format!("odnu-replay-{name}-{id}.html"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_lengths_read_plainly() {
        assert_eq!(when(1_797_724_260_000), "2026-12-19 23:51");
        assert_eq!(took(45_000), "45 s");
        assert_eq!(took(12 * 60_000 + 5_000), "12 min");
        assert_eq!(took(3 * 3_600_000 + 5 * 60_000), "3 h 05 min");
    }

    #[test]
    fn a_page_is_named_in_letters_any_file_name_takes() {
        assert_eq!(named("prover", "t1"), "odnu-replay-prover-t1.html");
        assert_eq!(named("../a b", "t2"), "odnu-replay-a-b-t2.html");
        assert_eq!(named("प्रूफ", "t3"), "odnu-replay-t3.html");
    }

    #[test]
    fn text_from_agents_is_escaped_and_a_diff_is_marked_by_line() {
        assert_eq!(esc("<b>&\"'"), "&lt;b&gt;&amp;&quot;&#39;");
        let d = diff(
            "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-old <x>\n+new\n same",
        );
        assert!(!d.contains("index") && !d.contains('\n'));
        assert!(d.contains("<span class=\"h\">--- a/x</span>"));
        assert!(d.contains("<span class=\"at\">@@ -1 +1 @@</span>"));
        assert!(d.contains("<span class=\"del\">-old &lt;x&gt;</span>"));
        assert!(d.contains("<span class=\"add\">+new</span>"));
        assert!(d.contains("<span class=\"ctx\"> same</span>"));
    }
}
