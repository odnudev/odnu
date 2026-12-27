//! Flags and checks: what a turn mustn't change without you looking, and what must
//! still pass after it. A project lists flags in
//! `.odnu.toml` at its root, as `[[flag]]` tables: the files each one watches, and for
//! some, the lines in them a turn takes out or puts in. When a turn ends, Odnu checks
//! what it changed against them, with no agent involved, and a turn that changed
//! something listed gets a ⚑ note from Odnu: it waits for you, whatever a review says
//! of it after. A turn that changes `.odnu.toml` is flagged too, and so is every turn
//! while the file can't be read: a check that can't run says so.
//!
//! `[[check]]` tables name commands Odnu runs after a turn, in a copy of what the turn
//! left (`REPO.worktrees/odnu-checks`, kept warm between turns), never in the checkout an
//! agent works in. A failing one flags the turn the same way.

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
    #[serde(default)]
    check: Vec<Check>,
}

/// A check: a command Odnu runs after a turn, in a copy of what the turn left.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// What it checks, in a word or two: "tests".
    pub name: String,
    /// What runs, as words: no shell unless it names one.
    pub run: Vec<String>,
    /// Only after a turn that changed one of these (globs from the root); after any
    /// turn that changed files when there are none.
    #[serde(default)]
    files: Vec<String>,
    /// How long it may run, in seconds.
    #[serde(default = "default_timeout")]
    pub timeout: u64,
}

fn default_timeout() -> u64 {
    900
}

/// The worktree checks run in, beside the repository's own: `REPO.worktrees/odnu-checks`.
pub const CHECKS: &str = "odnu-checks";

/// The most a note says of what a check printed, in lines and in characters.
const TAIL_LINES: usize = 15;
const TAIL_CHARS: usize = 1500;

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
    if let Some(c) = file.check.iter().find(|c| c.run.is_empty()) {
        return Err(format!("the check \"{}\" names nothing to run", c.name));
    }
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

/// The checks a turn's change from `base` to `head` calls for, from the project at
/// `project`: each with no files named, or with a file the turn changed. None when the
/// project has no file, or it can't be read (its flags say so).
pub fn checks_for(repo: &Repo, project: &Path, base: &str, head: &str) -> Vec<Check> {
    let Ok(text) = std::fs::read_to_string(project.join(FILE)) else {
        return Vec::new();
    };
    let Ok(file) = toml::from_str::<ProjectFile>(&text) else {
        return Vec::new();
    };
    file.check
        .into_iter()
        .filter(|c| !c.run.is_empty())
        .filter(|c| {
            c.files.is_empty()
                || ledger::changed_matching(repo, base, head, &c.files)
                    .map_or(true, |paths| !paths.is_empty())
        })
        .collect()
}

/// How a check went: whether it passed, in how long, and the last of what it printed.
#[derive(Debug)]
pub struct Ran {
    pub name: String,
    pub passed: bool,
    /// How it ended, when it didn't pass: "exit 1", "didn't finish in 900 s".
    pub how: String,
    pub secs: u64,
    pub tail: String,
}

/// Runs `check` in `dir`, with only `env`, for at most its timeout: what was printed
/// goes to a file, of which the end is kept.
pub fn run(check: &Check, dir: &Path, env: &[(String, String)]) -> Ran {
    let started = std::time::Instant::now();
    let ran = |passed: bool, how: String, tail: String| Ran {
        name: check.name.clone(),
        passed,
        how,
        secs: started.elapsed().as_secs(),
        tail,
    };
    let out_path = std::env::temp_dir().join(format!(
        "odnu-check-{}-{}.log",
        std::process::id(),
        crate::proto::now_ms()
    ));
    let out = match std::fs::File::create(&out_path) {
        Ok(f) => f,
        Err(e) => return ran(false, format!("not run: {e}"), String::new()),
    };
    let err = match out.try_clone() {
        Ok(f) => f,
        Err(e) => return ran(false, format!("not run: {e}"), String::new()),
    };
    let child = crate::sys::own_group(
        std::process::Command::new(&check.run[0])
            .args(&check.run[1..])
            .current_dir(dir)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(std::process::Stdio::null())
            .stdout(out)
            .stderr(err),
    )
    .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            return ran(
                false,
                format!("not run: {}: {e}", check.run[0]),
                String::new(),
            );
        }
    };
    let limit = std::time::Duration::from_secs(check.timeout);
    let how = loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break None,
            Ok(Some(status)) => {
                break Some(match status.code() {
                    Some(code) => format!("exit {code}"),
                    None => "killed".to_string(),
                });
            }
            Ok(None) if started.elapsed() > limit => {
                // It, and all it started.
                crate::sys::kill_group(child.id());
                let _ = child.wait();
                break Some(format!("didn't finish in {} s", check.timeout));
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(e) => break Some(format!("not waited for: {e}")),
        }
    };
    let printed = std::fs::read(&out_path).unwrap_or_default();
    let _ = std::fs::remove_file(&out_path);
    let text = String::from_utf8_lossy(&printed);
    let lines: Vec<&str> = text.lines().collect();
    let tail = lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n");
    let tail = match tail.chars().count() > TAIL_CHARS {
        true => {
            let skip = tail.chars().count() - TAIL_CHARS;
            format!("…{}", tail.chars().skip(skip).collect::<String>())
        }
        false => tail,
    };
    match how {
        None => ran(true, String::new(), tail),
        Some(how) => ran(false, how, tail),
    }
}

/// The note on a turn whose checks ran: a ⚑ when one didn't pass, with how it ended and
/// the last of what it printed; else that they passed, with no verdict, so a review still
/// decides.
pub fn checked(results: &[Ran]) -> (Option<&'static str>, String) {
    let failed: Vec<&Ran> = results.iter().filter(|r| !r.passed).collect();
    if failed.is_empty() {
        let each: Vec<String> = results
            .iter()
            .map(|r| format!("{} ({} s)", r.name, r.secs))
            .collect();
        return (None, format!("Checks passed: {}.", each.join(", ")));
    }
    let mut text = String::from(
        "Check failed, in a copy of what this turn left: it waits for you, whatever a review says of it.",
    );
    for r in failed {
        text.push_str(&format!("\n- {}: {} ({} s)", r.name, r.how, r.secs));
        for line in r.tail.lines() {
            text.push_str(&format!("\n    {line}"));
        }
    }
    (Some("look"), text)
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
    #[cfg(unix)]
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
    #[cfg(unix)]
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

    #[cfg(unix)]
    const CONTRACT: &str = "pub fn at(v: &Vec, i: usize) -> u8\n    ensures { result == get v i }\n{\n    v.data[i]\n}\n";
    #[cfg(unix)]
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
    #[cfg(unix)]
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
    fn checks_are_read_and_say_how_they_went() {
        assert!(
            rules("[[check]]\nname = \"tests\"\nrun = []\n")
                .unwrap_err()
                .contains("names nothing to run")
        );
        let file: ProjectFile =
            toml::from_str("[[check]]\nname = \"tests\"\nrun = [\"cargo\", \"test\"]\n").unwrap();
        assert_eq!(file.check[0].timeout, 900);
        let ran = |name: &str, passed: bool, how: &str, tail: &str| Ran {
            name: name.into(),
            passed,
            how: how.into(),
            secs: 3,
            tail: tail.into(),
        };
        assert_eq!(
            checked(&[ran("tests", true, "", "ok"), ran("lint", true, "", "")]),
            (None, "Checks passed: tests (3 s), lint (3 s).".to_string())
        );
        let (verdict, text) = checked(&[
            ran("tests", false, "exit 1", "a\nb"),
            ran("lint", true, "", ""),
        ]);
        assert_eq!(verdict, Some("look"));
        assert!(
            text.ends_with("\n- tests: exit 1 (3 s)\n    a\n    b"),
            "{text}"
        );
        assert!(!text.contains("lint"));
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
