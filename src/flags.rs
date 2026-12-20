//! Flags: what a turn mustn't change without you looking. A project lists them in
//! `.odnu.toml` at its root, as `[[flag]]` tables: the files each one watches, and for
//! some, the lines in them a turn takes out or puts in. When a turn ends, Odnu checks
//! what it changed against them, with no agent involved, and a turn that changed
//! something listed gets a ⚑ note from Odnu: it waits for you, whatever a review says
//! of it after. A turn that changes `.odnu.toml` is flagged too, and so is every turn
//! while the file can't be read: a check that can't run says so.

use crate::ledger::{self, Repo};
use regex_lite::Regex;
use serde::Deserialize;
use std::path::Path;

/// Where a project keeps its flags: at its root.
pub const FILE: &str = ".odnu.toml";

/// The most flags one note lists; past it, how many more.
const MAX_LISTED: usize = 20;

/// The longest line a note quotes, in characters.
const MAX_QUOTED: usize = 120;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectFile {
    #[serde(default)]
    flag: Vec<Rule>,
}

/// One flag: what it says, the files it watches, and in them, the lines.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    /// What it says of a turn, as a reason: "a contract changed".
    why: String,
    /// The files it watches, as globs from the project's root (`src/**/*.rt`). With
    /// no lines given, any change to one flags the turn.
    files: Vec<String>,
    /// Lines (regexes) that flag a turn which takes one out, or changes it.
    #[serde(default)]
    removed: Vec<String>,
    /// Lines (regexes) that flag a turn which puts one in.
    #[serde(default)]
    added: Vec<String>,
}

/// A rule with its lines' regexes compiled: those for lines taken out, then put in.
type Compiled = (Rule, Vec<Regex>, Vec<Regex>);

/// The rules in a project's file, its regexes compiled: what the file says, or why it
/// can't be read.
fn rules(text: &str) -> Result<Vec<Compiled>, String> {
    let file: ProjectFile = toml::from_str(text).map_err(|e| e.message().to_string())?;
    let compile = |patterns: &[String], why: &str| {
        patterns
            .iter()
            .map(|p| Regex::new(p).map_err(|e| format!("in \"{why}\", {p:?}: {e}")))
            .collect::<Result<Vec<_>, _>>()
    };
    file.flag
        .into_iter()
        .map(|r| {
            if r.files.is_empty() {
                return Err(format!("\"{}\" names no files", r.why));
            }
            let removed = compile(&r.removed, &r.why)?;
            let added = compile(&r.added, &r.why)?;
            Ok((r, removed, added))
        })
        .collect()
}

/// A line as a note quotes it: trimmed and cut.
fn quoted(line: &str) -> String {
    let line = line.trim();
    match line.chars().count() > MAX_QUOTED {
        true => format!("{}…", line.chars().take(MAX_QUOTED).collect::<String>()),
        false => line.to_string(),
    }
}

/// What a turn that changed `changed` (paths from the checkout's root) in `repo`, from
/// snapshot `base` to `head`, set off among the flags of the project at `project`: one
/// line each. Nothing when the project has no `.odnu.toml`.
pub fn check(
    repo: &Repo,
    project: &Path,
    base: &str,
    head: &str,
    changed: &[String],
) -> Vec<String> {
    let mut hits = Vec::new();
    if changed.iter().any(|p| p == FILE) {
        hits.push(format!("the flags in {FILE} changed"));
    }
    let text = match std::fs::read_to_string(project.join(FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return hits,
        Err(e) => {
            hits.push(format!("{FILE} can't be read, so nothing was checked: {e}"));
            return hits;
        }
    };
    let rules = match rules(&text) {
        Ok(rules) => rules,
        Err(why) => {
            hits.push(format!(
                "{FILE} can't be read, so nothing was checked: {why}"
            ));
            return hits;
        }
    };
    for (rule, removed, added) in rules {
        let paths = match ledger::changed_matching(repo, base, head, &rule.files) {
            Ok(paths) => paths,
            Err(e) => {
                hits.push(format!("{}: not checked: {e:#}", rule.why));
                continue;
            }
        };
        for path in paths {
            if removed.is_empty() && added.is_empty() {
                hits.push(format!("{}: {path}", rule.why));
                continue;
            }
            let (out, put) = match ledger::changed_lines(repo, base, head, &path) {
                Ok(lines) => lines,
                Err(e) => {
                    hits.push(format!("{}: {path}: not checked: {e:#}", rule.why));
                    continue;
                }
            };
            let found = out
                .iter()
                .find(|l| removed.iter().any(|r| r.is_match(l)))
                .map(|l| format!("- {}", quoted(l)))
                .or_else(|| {
                    put.iter()
                        .find(|l| added.iter().any(|r| r.is_match(l)))
                        .map(|l| format!("+ {}", quoted(l)))
                });
            if let Some(line) = found {
                hits.push(format!("{}: {path}: {line}", rule.why));
            }
        }
    }
    hits
}

/// The note a flagged turn gets: each flag on a line of its own.
pub fn note(hits: &[String]) -> String {
    let mut text =
        format!("Flagged by {FILE}: this turn waits for you, whatever a review says of it.");
    for hit in hits.iter().take(MAX_LISTED) {
        text.push_str("\n- ");
        text.push_str(hit);
    }
    if hits.len() > MAX_LISTED {
        text.push_str(&format!("\n- and {} more", hits.len() - MAX_LISTED));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_projects_flags_are_read_with_their_lines_compiled() {
        let text = r#"
[[flag]]
why = "a contract changed"
files = ["src/**/*.rt"]
removed = ['^\s*(requires|ensures)\b']

[[flag]]
why = "the axioms changed"
files = ["antt-project.json"]
"#;
        let read = rules(text).unwrap();
        assert_eq!(read.len(), 2);
        assert!(read[0].1[0].is_match("    ensures { result > 0 }"));
        assert!(!read[0].1[0].is_match("// it ensures nothing"));
        assert!(read[1].1.is_empty() && read[1].2.is_empty());
        // What can't be read says why, and where.
        let bad = rules("[[flag]]\nwhy = \"x\"\nfiles = [\"a\"]\nadded = [\"(\"]\n").unwrap_err();
        assert!(bad.starts_with("in \"x\", \"(\""), "{bad}");
        assert!(
            rules("[[flag]]\nwhy = \"x\"\nfiles = []\n")
                .unwrap_err()
                .contains("names no files")
        );
        assert!(rules("[[flag]]\nwhy = \"x\"\nfile = [\"a\"]\n").is_err());
        assert!(rules("").unwrap().is_empty());
    }

    /// A repository in a folder of its own, with `files` committed, and the tree of
    /// what's there now after `then` runs in it: the trees before and after.
    fn changed(name: &str, files: &[(&str, &str)], then: &str) -> (PathBuf, String, String) {
        let dir = std::env::temp_dir().join(format!("odnu-flags-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |cmd: &str| {
            let out = std::process::Command::new("sh")
                .args(["-c", cmd])
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{cmd}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        sh("git init -q");
        for (path, text) in files {
            let at = dir.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        sh("git add -A");
        let a = sh("git write-tree");
        sh(then);
        sh("git add -A");
        let b = sh("git write-tree");
        (dir, a, b)
    }

    const CONTRACT: &str = "pub fn at(v: &Vec, i: usize) -> u8\n    ensures { result == get v i }\n{\n    v.data[i]\n}\n";
    const FLAGS: &str = r#"
[[flag]]
why = "a contract changed"
files = ["src/**/*.rt"]
removed = ['^\s*(requires|ensures)\b']

[[flag]]
why = "the axioms changed"
files = ["antt-project.json"]
"#;

    #[test]
    fn a_turn_is_checked_against_the_lines_and_files_the_flags_watch() {
        let files = [
            ("src/vec.rt", CONTRACT),
            ("antt-project.json", "{}\n"),
            (FILE, FLAGS),
        ];
        let check_in = |name: &str, then: &str, paths: &[&str]| {
            let (dir, a, b) = changed(name, &files, then);
            let repo = ledger::find_repo(&dir).unwrap();
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            let hits = check(&repo, &dir, &a, &b, &paths);
            std::fs::remove_dir_all(&dir).unwrap();
            hits
        };
        // The body changes, the contract doesn't. (Not `sed -i`: macOS's sed takes the
        // word after it as a suffix for a backup.)
        assert!(
            check_in(
                "body",
                "sed 's/data\\[i\\]/data[i + 0]/' src/vec.rt > vec.new && mv vec.new src/vec.rt",
                &["src/vec.rt"]
            )
            .is_empty()
        );
        assert_eq!(
            check_in(
                "weaker",
                "sed 's/ensures { result == get v i }/ensures { true }/' src/vec.rt > vec.new && mv vec.new src/vec.rt",
                &["src/vec.rt"]
            ),
            ["a contract changed: src/vec.rt: - ensures { result == get v i }"]
        );
        assert_eq!(
            check_in(
                "axioms",
                "echo '{\"axioms\": [\"x\"]}' > antt-project.json",
                &["antt-project.json"]
            ),
            ["the axioms changed: antt-project.json"]
        );
        let hits = check_in("rules", "echo '[' >> .odnu.toml", &[FILE]);
        assert_eq!(hits[0], "the flags in .odnu.toml changed");
        assert!(
            hits[1].starts_with(".odnu.toml can't be read, so nothing was checked: "),
            "{hits:?}"
        );
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn the_flags_the_docs_show_are_read() {
        let page = include_str!("../docs/src/review.md");
        let blocks: Vec<&str> = page
            .split("```toml\n")
            .skip(1)
            .filter_map(|b| b.split("```").next())
            .filter(|b| b.contains("[[flag]]"))
            .collect();
        assert_eq!(blocks.len(), 2);
        for block in blocks {
            let read = rules(block).unwrap_or_else(|e| panic!("{e}\n{block}"));
            assert!(read.len() >= 3, "{block}");
        }
    }

    #[test]
    fn a_note_lists_each_flag_and_cuts_a_long_list_and_line() {
        let hits: Vec<String> = (1..=22).map(|i| format!("flag {i}")).collect();
        let text = note(&hits);
        assert!(text.starts_with("Flagged by .odnu.toml: this turn waits for you"));
        assert!(text.contains("\n- flag 20\n- and 2 more"), "{text}");
        assert!(!text.contains("flag 21"));
        let long = "x".repeat(200);
        assert_eq!(
            quoted(&format!("  {long}  ")).chars().count(),
            MAX_QUOTED + 1
        );
        assert_eq!(quoted("  ensures { a }  "), "ensures { a }");
    }
}
