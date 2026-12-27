//! Turn snapshots with git plumbing. A snapshot is a tree object written from a
//! private copy of the index: your index, HEAD, branches and refs are never
//! touched. Tracked changes, deletions and untracked files are captured
//! (`.gitignore` is respected; big untracked files are skipped and listed).
//! Restoring checks that each file still matches what the turn left behind,
//! and takes a backup snapshot first, so even a forced undo can be undone.

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

/// Untracked files bigger than this are left out of snapshots (and listed).
pub const MAX_UNTRACKED_BYTES: u64 = 5 * 1024 * 1024;
/// More untracked files than this means a missing .gitignore, not source.
pub const MAX_UNTRACKED_FILES: usize = 20_000;
/// Diffs bigger than this are truncated in API answers.
pub const MAX_DIFF_BYTES: usize = 2 * 1024 * 1024;

static SCRATCH: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub root: PathBuf,
    index: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub tree: String,
    pub skipped: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FileChange {
    pub path: String,
    /// A (added), M (modified), D (deleted), T (type changed)
    pub status: String,
    /// None for binary files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    /// The agents, by terminal name, whose edit calls wrote this file while the turn
    /// was open: this turn's own, and others working in the same checkout. Empty when
    /// no call named it (a command changed it, or something outside the agents) or no
    /// session log could be read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Restored {
    pub restored: Vec<String>,
    pub deleted: Vec<String>,
    /// Files changed since the turn: left alone unless forced.
    pub conflicts: Vec<String>,
    /// Files that could not be restored (submodules, a directory in the way).
    pub skipped: Vec<String>,
    /// Snapshot taken just before restoring: `git restore --source=<backup> -- <path>`.
    pub backup: String,
    pub applied: bool,
}

fn git(dir: &Path, index: Option<&Path>) -> Command {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.quotepath=false",
            "-c",
            "color.ui=false",
        ])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("LC_ALL", "C")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .stdin(Stdio::null());
    if let Some(i) = index {
        c.env("GIT_INDEX_FILE", i);
    }
    c
}

fn run(mut c: Command, what: &str) -> Result<Vec<u8>> {
    let out = c
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .output()
        .with_context(|| format!("running git {what}"))?;
    if !out.status.success() {
        bail!(
            "git {what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn run_with_input(mut c: Command, what: &str, input: &[u8]) -> Result<Vec<u8>> {
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("running git {what}"))?;
    child.stdin.take().unwrap().write_all(input)?;
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "git {what}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).trim().to_string()
}

fn nul_fields(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    bytes
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
}

/// The repository containing `cwd`, if any.
pub fn find_repo(cwd: &Path) -> Option<Repo> {
    let mut c = git(cwd, None);
    c.args([
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-path",
        "index",
    ]);
    let out = run(c, "rev-parse").ok()?;
    let out = String::from_utf8_lossy(&out);
    let mut lines = out.lines();
    let root = PathBuf::from(lines.next()?);
    let index = PathBuf::from(lines.next()?);
    Some(Repo { root, index })
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(self.0.with_extension("index.lock"));
    }
}

/// Write the working tree as a tree object, from a private copy of the index.
pub fn snapshot(repo: &Repo, scratch_dir: &Path) -> Result<Snapshot> {
    let tmp = Scratch(scratch_dir.join(format!(
        "snap-{}-{}.index",
        std::process::id(),
        SCRATCH.fetch_add(1, Ordering::Relaxed)
    )));
    if repo.index.exists() {
        // Copying keeps git's stat cache, so only changed files get hashed.
        std::fs::copy(&repo.index, &tmp.0).context("copying the index")?;
    }
    let mut c = git(&repo.root, Some(&tmp.0));
    c.args(["add", "-u"]);
    run(c, "add -u")?;
    let mut c = git(&repo.root, Some(&tmp.0));
    c.args(["ls-files", "--others", "--exclude-standard", "-z"]);
    let untracked = run(c, "ls-files")?;
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for path in nul_fields(&untracked) {
        let size = std::fs::symlink_metadata(repo.root.join(&path))
            .map(|m| m.len())
            .unwrap_or(0);
        if size > MAX_UNTRACKED_BYTES {
            skipped.push(path);
        } else {
            keep.push(path);
        }
    }
    if keep.len() > MAX_UNTRACKED_FILES {
        bail!("{} untracked files; is a .gitignore missing?", keep.len());
    }
    if !keep.is_empty() {
        let mut c = git(&repo.root, Some(&tmp.0));
        c.args(["add", "--pathspec-from-file=-", "--pathspec-file-nul"]);
        run_with_input(c, "add untracked", keep.join("\0").as_bytes())?;
    }
    let mut c = git(&repo.root, Some(&tmp.0));
    c.arg("write-tree");
    let tree = text(run(c, "write-tree")?);
    if tree.len() < 40 {
        bail!("git write-tree returned {tree:?}");
    }
    Ok(Snapshot { tree, skipped })
}

/// What changed between two snapshots.
pub fn diff_files(repo: &Repo, a: &str, b: &str) -> Result<Vec<FileChange>> {
    let mut c = git(&repo.root, None);
    c.args([
        "diff-tree",
        "-r",
        "-z",
        "--no-renames",
        "--name-status",
        a,
        b,
    ]);
    let names = run(c, "diff-tree --name-status")?;
    let mut c = git(&repo.root, None);
    c.args(["diff-tree", "-r", "-z", "--no-renames", "--numstat", a, b]);
    let nums = run(c, "diff-tree --numstat")?;
    let mut counts: BTreeMap<String, (Option<u64>, Option<u64>)> = BTreeMap::new();
    for field in nul_fields(&nums) {
        let mut parts = field.splitn(3, '\t');
        let (Some(add), Some(del), Some(path)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        counts.insert(path.to_string(), (add.parse().ok(), del.parse().ok()));
    }
    let fields: Vec<String> = nul_fields(&names).collect();
    let mut out = Vec::new();
    for pair in fields.chunks(2) {
        if let [status, path] = pair {
            let (added, removed) = counts.get(path).copied().unwrap_or((None, None));
            out.push(FileChange {
                path: path.clone(),
                status: status.chars().next().unwrap_or('M').to_string(),
                added,
                removed,
                by: Vec::new(),
            });
        }
    }
    Ok(out)
}

/// A unified diff between two snapshots, optionally for one path. Returns (diff, truncated).
pub fn diff_text(repo: &Repo, a: &str, b: &str, path: Option<&str>) -> Result<(String, bool)> {
    let mut c = git(&repo.root, None);
    c.args([
        "diff-tree",
        "-r",
        "-p",
        "--no-renames",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        a,
        b,
    ]);
    if let Some(p) = path {
        c.args(["--", p]);
    }
    let mut out = run(c, "diff-tree -p")?;
    let truncated = out.len() > MAX_DIFF_BYTES;
    out.truncate(MAX_DIFF_BYTES);
    Ok((String::from_utf8_lossy(&out).into_owned(), truncated))
}

/// The paths that changed between two snapshots and match one of `globs`, from the
/// root, as git reads a glob (`*` within a folder, `**` across folders).
pub fn changed_matching(repo: &Repo, a: &str, b: &str, globs: &[String]) -> Result<Vec<String>> {
    if globs.is_empty() {
        return Ok(Vec::new());
    }
    let mut c = git(&repo.root, None);
    // Globs here, where every other path is read as itself.
    c.env("GIT_LITERAL_PATHSPECS", "0")
        .args([
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--name-only",
            a,
            b,
            "--",
        ])
        .args(globs.iter().map(|g| format!(":(top,glob){g}")));
    Ok(nul_fields(&run(c, "diff-tree --name-only")?).collect())
}

/// The lines a change between two snapshots took out of `path` (a changed line is
/// taken out and put in again) and put in, as text. Nothing for a binary file.
pub fn changed_lines(
    repo: &Repo,
    a: &str,
    b: &str,
    path: &str,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut c = git(&repo.root, None);
    c.args([
        "diff-tree",
        "-r",
        "-p",
        "-U0",
        "--no-renames",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        a,
        b,
        "--",
        path,
    ]);
    let out = run(c, "diff-tree -p")?;
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    // Past each file's header, at its first hunk, every line is one taken out (-), put
    // in (+), or git's note that a file ends with no line end (\).
    let mut in_hunk = false;
    for line in String::from_utf8_lossy(&out).lines() {
        if line.starts_with("diff --git ") {
            in_hunk = false;
        } else if line.starts_with("@@") {
            in_hunk = true;
        } else if in_hunk && let Some(rest) = line.strip_prefix('-') {
            removed.push(rest.to_string());
        } else if in_hunk && let Some(rest) = line.strip_prefix('+') {
            added.push(rest.to_string());
        }
    }
    Ok((removed, added))
}

fn changed_paths(repo: &Repo, a: &str, b: &str) -> Result<HashSet<String>> {
    let mut c = git(&repo.root, None);
    c.args(["diff-tree", "-r", "-z", "--no-renames", "--name-only", a, b]);
    Ok(nul_fields(&run(c, "diff-tree --name-only")?).collect())
}

fn ls_tree(
    repo: &Repo,
    tree: &str,
    paths: &[String],
) -> Result<BTreeMap<String, (String, String)>> {
    let mut found = BTreeMap::new();
    for chunk in paths.chunks(200) {
        let mut c = git(&repo.root, None);
        c.args(["ls-tree", "-r", "-z", "--full-tree", tree, "--"])
            .args(chunk);
        for entry in nul_fields(&run(c, "ls-tree")?) {
            // "<mode> <type> <sha>\t<path>"
            let Some((meta, path)) = entry.split_once('\t') else {
                continue;
            };
            let mut m = meta.split(' ');
            let (Some(mode), Some(_kind), Some(sha)) = (m.next(), m.next(), m.next()) else {
                continue;
            };
            found.insert(path.to_string(), (mode.to_string(), sha.to_string()));
        }
    }
    Ok(found)
}

/// Which of `paths` differ between two trees: in content, in mode, or there in only
/// one of them.
pub fn differ(repo: &Repo, a: &str, b: &str, paths: &[String]) -> Result<Vec<String>> {
    let (x, y) = (ls_tree(repo, a, paths)?, ls_tree(repo, b, paths)?);
    Ok(paths
        .iter()
        .filter(|p| x.get(*p) != y.get(*p))
        .cloned()
        .collect())
}

/// Write `path` as `sha` has it, the way a checkout writes it: with the line endings and
/// filters the repository asks for there. A snapshot took those away, as `git add` does:
/// a file with Windows's line endings, in a repository that keeps them so, gets them back.
fn write_blob(repo: &Repo, path: &str, sha: &str, mode: &str, dest: &Path) -> Result<()> {
    let mut c = git(&repo.root, None);
    match mode {
        "120000" => c.args(["cat-file", "blob", sha]),
        _ => c.args(["cat-file", "--filters", &format!("--path={path}"), sha]),
    };
    let bytes = run(c, "cat-file")?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Ok(meta) = std::fs::symlink_metadata(dest) {
        if meta.is_dir() {
            bail!("a directory is in the way");
        }
        std::fs::remove_file(dest)?;
    }
    // A link. Windows makes links only with a setting most people don't have, so there
    // it is a file that holds where the link pointed, as git itself leaves it there.
    #[cfg(unix)]
    if mode == "120000" {
        std::os::unix::fs::symlink(crate::sys::path_from_bytes(&bytes), dest)?;
        return Ok(());
    }
    let tmp = dest.with_file_name(format!(
        ".{}.odnu-tmp",
        dest.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::write(&tmp, &bytes)?;
    crate::sys::set_mode(&tmp, if mode == "100755" { 0o755 } else { 0o644 })?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

/// Put `paths` back to how they are in `from`, provided each still matches `expect`
/// (what the turn left). Conflicting paths stop the whole restore unless `force`.
pub fn restore(
    repo: &Repo,
    scratch_dir: &Path,
    from: &str,
    expect: &str,
    paths: &[String],
    force: bool,
) -> Result<Restored> {
    let now = snapshot(repo, scratch_dir)?;
    let moved = changed_paths(repo, expect, &now.tree)?;
    let mut out = Restored {
        backup: now.tree.clone(),
        ..Default::default()
    };
    out.conflicts = paths
        .iter()
        .filter(|p| moved.contains(*p))
        .cloned()
        .collect();
    if !out.conflicts.is_empty() && !force {
        return Ok(out);
    }
    let entries = ls_tree(repo, from, paths)?;
    for path in paths {
        let dest = repo.root.join(path);
        match entries.get(path) {
            Some((mode, _)) if mode == "160000" => out.skipped.push(format!("{path} (submodule)")),
            Some((mode, sha)) => match write_blob(repo, path, sha, mode, &dest) {
                Ok(()) => out.restored.push(path.clone()),
                Err(e) => out.skipped.push(format!("{path} ({e})")),
            },
            None => match std::fs::symlink_metadata(&dest) {
                Ok(m) if m.is_dir() => out
                    .skipped
                    .push(format!("{path} (a directory is in the way)")),
                Ok(_) => {
                    std::fs::remove_file(&dest).map_err(|e| anyhow!("removing {path}: {e}"))?;
                    out.deleted.push(path.clone());
                    // Tidy directories the turn created and we just emptied.
                    let mut dir = dest.parent();
                    while let Some(d) = dir {
                        if d == repo.root || std::fs::remove_dir(d).is_err() {
                            break;
                        }
                        dir = d.parent();
                    }
                }
                Err(_) => {} // already gone
            },
        }
    }
    out.applied = true;
    Ok(out)
}

/// The one ref Odnu keeps in a repository. It points at a tree holding
/// `turns.jsonl`, one record per turn, and every snapshot those records name, so
/// `git gc` keeps them. It sits outside branches and tags, so it isn't pushed or
/// cloned unless asked for, and `git log --all` doesn't show it.
pub const LEDGER_REF: &str = "refs/odnu/ledger";
/// Where corral, Odnu's name before 0.12, kept the ledger. It is read while
/// `LEDGER_REF` doesn't exist; the first save writes `LEDGER_REF` and leaves this
/// one as it was.
pub const OLD_LEDGER_REF: &str = "refs/corral/ledger";
const LEDGER_FILE: &str = "turns.jsonl";

/// The ledger as saved: the tree the ref pointed at (none before the first save),
/// and its records.
#[derive(Debug, Default)]
pub struct Saved {
    pub tree: Option<String>,
    pub records: Vec<serde_json::Value>,
}

pub fn read_ledger(repo: &Repo) -> Result<Saved> {
    if let Some(saved) = read_ref(repo, LEDGER_REF)? {
        return Ok(saved);
    }
    // corral's records, as if nothing were saved yet: the first save writes them
    // under LEDGER_REF.
    Ok(read_ref(repo, OLD_LEDGER_REF)?
        .map(|old| Saved {
            tree: None,
            records: old.records,
        })
        .unwrap_or_default())
}

fn read_ref(repo: &Repo, name: &str) -> Result<Option<Saved>> {
    let mut c = git(&repo.root, None);
    c.args(["rev-parse", "-q", "--verify", name]);
    let out = c.output().context("running git rev-parse")?;
    if !out.status.success() {
        return Ok(None);
    }
    let tree = text(out.stdout);
    let mut c = git(&repo.root, None);
    c.args(["cat-file", "blob", &format!("{tree}:{LEDGER_FILE}")]);
    let lines = run(c, "cat-file")?;
    let records = lines
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_slice(l).ok())
        .collect();
    Ok(Some(Saved {
        tree: Some(tree),
        records,
    }))
}

/// Save `records` and the snapshot `trees` they name under `LEDGER_REF`, if the ref
/// still points at `expect`, the tree read before. `Ok(false)`: it moved, because
/// another server saved in between, and nothing was written. A snapshot that no
/// longer exists is left out.
pub fn write_ledger(
    repo: &Repo,
    expect: Option<&str>,
    records: &[serde_json::Value],
    trees: &std::collections::BTreeSet<String>,
) -> Result<bool> {
    let mut lines = Vec::new();
    for r in records {
        serde_json::to_writer(&mut lines, r)?;
        lines.push(b'\n');
    }
    let mut c = git(&repo.root, None);
    c.args(["hash-object", "-w", "--stdin"]);
    let blob = text(run_with_input(c, "hash-object", &lines)?);
    let mut spec = format!("100644 blob {blob}\t{LEDGER_FILE}\n");
    if !trees.is_empty() {
        let mut c = git(&repo.root, None);
        c.args(["cat-file", "--batch-check"]);
        let asked: String = trees.iter().map(|t| format!("{t}\n")).collect();
        let found = run_with_input(c, "cat-file", asked.as_bytes())?;
        for line in String::from_utf8_lossy(&found).lines() {
            if let Some((sha, "tree")) = line
                .split_once(' ')
                .map(|(s, rest)| (s, rest.split(' ').next().unwrap_or_default()))
            {
                spec.push_str(&format!("040000 tree {sha}\t{sha}\n"));
            }
        }
    }
    let mut c = git(&repo.root, None);
    c.arg("mktree");
    let tree = text(run_with_input(c, "mktree", spec.as_bytes())?);
    let mut c = git(&repo.root, None);
    // An empty old value means the ref must not exist yet.
    c.args(["update-ref", LEDGER_REF, &tree, expect.unwrap_or("")]);
    Ok(run(c, "update-ref").is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TempRepo {
        dir: PathBuf,
        scratch: PathBuf,
    }

    impl TempRepo {
        fn new(commit: bool) -> TempRepo {
            let dir = std::env::temp_dir().join(format!(
                "odnu-ledger-{}-{}",
                std::process::id(),
                SCRATCH.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let scratch = dir.join(".scratch");
            fs::create_dir_all(&scratch).unwrap();
            sh(&dir, &["git", "init", "-q"]);
            // Files as they were written, whatever line endings this system's git gives
            // them (Git for Windows writes `\r\n` where it was set up to).
            sh(&dir, &["git", "config", "core.autocrlf", "false"]);
            fs::write(dir.join(".gitignore"), ".scratch/\ntarget/\n").unwrap();
            fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
            if commit {
                sh(&dir, &["git", "add", "-A"]);
                sh(
                    &dir,
                    &[
                        "git",
                        "-c",
                        "user.name=t",
                        "-c",
                        "user.email=t@t",
                        "commit",
                        "-qm",
                        "init",
                    ],
                );
            }
            TempRepo { dir, scratch }
        }
        fn repo(&self) -> Repo {
            find_repo(&self.dir).unwrap()
        }
        fn snap(&self) -> Snapshot {
            snapshot(&self.repo(), &self.scratch).unwrap()
        }
        fn write(&self, p: &str, s: &str) {
            let path = self.dir.join(p);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, s).unwrap();
        }
        fn read(&self, p: &str) -> Option<String> {
            fs::read_to_string(self.dir.join(p)).ok()
        }
        fn git_state(&self) -> (String, String) {
            (
                sh(&self.dir, &["git", "status", "--porcelain"]),
                sh(&self.dir, &["git", "for-each-ref"]),
            )
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new(args[0])
            .args(&args[1..])
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    #[test]
    fn a_turn_diff_shows_exactly_what_changed_including_new_and_deleted_files() {
        let r = TempRepo::new(true);
        r.write("doomed.txt", "bye\n");
        let base = r.snap();
        r.write("a.txt", "one\nTWO\nthree\nfour\n");
        r.write("src/new.rs", "fn main() {}\n");
        fs::remove_file(r.dir.join("doomed.txt")).unwrap();
        let head = r.snap();
        let files = diff_files(&r.repo(), &base.tree, &head.tree).unwrap();
        let summary: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str(), f.added, f.removed))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("a.txt", "M", Some(2), Some(1)),
                ("doomed.txt", "D", Some(0), Some(1)),
                ("src/new.rs", "A", Some(1), Some(0))
            ]
        );
        let (diff, truncated) =
            diff_text(&r.repo(), &base.tree, &head.tree, Some("a.txt")).unwrap();
        assert!(!truncated);
        assert!(
            diff.contains("-two") && diff.contains("+TWO") && diff.contains("+four"),
            "{diff}"
        );
    }

    #[test]
    fn snapshots_never_touch_the_index_head_or_refs() {
        let r = TempRepo::new(true);
        r.write("staged.txt", "staged\n");
        sh(&r.dir, &["git", "add", "staged.txt"]);
        r.write("a.txt", "changed\n");
        r.write("untracked.txt", "u\n");
        let before = r.git_state();
        let index_before = fs::read(r.dir.join(".git/index")).unwrap();
        r.snap();
        r.snap();
        assert_eq!(r.git_state(), before);
        assert_eq!(fs::read(r.dir.join(".git/index")).unwrap(), index_before);
    }

    #[test]
    fn ignored_files_are_left_out_and_big_untracked_files_are_listed() {
        let r = TempRepo::new(true);
        let base = r.snap();
        r.write("target/build.o", "ignored\n");
        r.write("big.bin", &"x".repeat(MAX_UNTRACKED_BYTES as usize + 1));
        r.write("small.txt", "hi\n");
        let head = r.snap();
        assert_eq!(head.skipped, vec!["big.bin"]);
        let paths: Vec<_> = diff_files(&r.repo(), &base.tree, &head.tree)
            .unwrap()
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(paths, vec!["small.txt"]);
    }

    #[test]
    fn works_in_a_repo_with_no_commits() {
        let r = TempRepo::new(false);
        let base = r.snap();
        r.write("a.txt", "edited\n");
        let head = r.snap();
        let files = diff_files(&r.repo(), &base.tree, &head.tree).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "a.txt");
    }

    #[test]
    #[cfg(unix)]
    fn undo_puts_files_back_and_redo_reapplies_them() {
        use std::os::unix::fs::PermissionsExt;
        let r = TempRepo::new(true);
        r.write("doomed.txt", "keep me\n");
        r.write("tool.sh", "#!/bin/sh\n");
        fs::set_permissions(r.dir.join("tool.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        let base = r.snap();
        r.write("a.txt", "rewritten\n");
        r.write("new/dir/file.txt", "added\n");
        fs::remove_file(r.dir.join("doomed.txt")).unwrap();
        r.write("tool.sh", "#!/bin/sh\necho changed\n");
        let head = r.snap();
        let paths: Vec<String> = diff_files(&r.repo(), &base.tree, &head.tree)
            .unwrap()
            .into_iter()
            .map(|f| f.path)
            .collect();

        let undo = restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, false).unwrap();
        assert!(undo.applied && undo.conflicts.is_empty());
        assert_eq!(r.read("a.txt").unwrap(), "one\ntwo\nthree\n");
        assert_eq!(r.read("doomed.txt").unwrap(), "keep me\n");
        assert!(r.read("new/dir/file.txt").is_none());
        assert!(
            !r.dir.join("new").exists(),
            "directories the turn created are tidied"
        );
        assert_eq!(
            fs::metadata(r.dir.join("tool.sh"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );

        let redo = restore(&r.repo(), &r.scratch, &head.tree, &base.tree, &paths, false).unwrap();
        assert!(redo.applied);
        assert_eq!(r.read("a.txt").unwrap(), "rewritten\n");
        assert_eq!(r.read("new/dir/file.txt").unwrap(), "added\n");
        assert!(r.read("doomed.txt").is_none());
    }

    #[test]
    fn undo_refuses_files_changed_since_unless_forced_and_keeps_a_backup() {
        let r = TempRepo::new(true);
        let base = r.snap();
        r.write("a.txt", "agent wrote this\n");
        r.write("b.txt", "agent added this\n");
        let head = r.snap();
        let paths = vec!["a.txt".to_string(), "b.txt".to_string()];
        r.write("a.txt", "then you edited it\n");

        let refused =
            restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, false).unwrap();
        assert!(!refused.applied);
        assert_eq!(refused.conflicts, vec!["a.txt"]);
        assert_eq!(
            r.read("a.txt").unwrap(),
            "then you edited it\n",
            "nothing was touched"
        );
        assert!(
            r.read("b.txt").is_some(),
            "not even the non-conflicting file"
        );

        let forced = restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, true).unwrap();
        assert!(forced.applied);
        assert_eq!(r.read("a.txt").unwrap(), "one\ntwo\nthree\n");
        // The backup still has your edit.
        let (diff, _) = diff_text(&r.repo(), &base.tree, &forced.backup, Some("a.txt")).unwrap();
        assert!(diff.contains("+then you edited it"), "{diff}");
    }

    #[test]
    fn a_file_comes_back_with_the_line_endings_a_checkout_gives_it() {
        let r = TempRepo::new(true);
        sh(&r.dir, &["git", "config", "core.autocrlf", "true"]);
        r.write("notes.txt", "one\r\ntwo\r\n");
        let base = r.snap();
        r.write("notes.txt", "changed\r\n");
        let head = r.snap();
        let paths = vec!["notes.txt".to_string()];
        restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, false).unwrap();
        assert_eq!(r.read("notes.txt").unwrap(), "one\r\ntwo\r\n");
        // A file kept as it is comes back as it is.
        sh(&r.dir, &["git", "config", "core.autocrlf", "false"]);
        r.write("lf.txt", "one\ntwo\n");
        let base = r.snap();
        r.write("lf.txt", "changed\n");
        let head = r.snap();
        let paths = vec!["lf.txt".to_string()];
        restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, false).unwrap();
        assert_eq!(r.read("lf.txt").unwrap(), "one\ntwo\n");
    }

    #[test]
    #[cfg(unix)]
    fn symlinks_round_trip() {
        let r = TempRepo::new(true);
        let base = r.snap();
        std::os::unix::fs::symlink("a.txt", r.dir.join("link")).unwrap();
        let head = r.snap();
        let paths = vec!["link".to_string()];
        restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, false).unwrap();
        assert!(fs::symlink_metadata(r.dir.join("link")).is_err());
        restore(&r.repo(), &r.scratch, &head.tree, &base.tree, &paths, false).unwrap();
        assert_eq!(
            fs::read_link(r.dir.join("link")).unwrap(),
            PathBuf::from("a.txt")
        );
    }

    #[test]
    fn paths_with_glob_characters_are_literal() {
        let r = TempRepo::new(true);
        let base = r.snap();
        // Windows takes no `*` in a name; `[1]` alone is a pattern that matches too.
        let weird = if cfg!(windows) {
            "weird [1]x.txt"
        } else {
            "weird [1]*.txt"
        };
        r.write(weird, "x\n");
        r.write("weird 1x.txt", "should stay\n");
        let head = r.snap();
        let paths = vec![weird.to_string()];
        restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, true).unwrap();
        assert!(r.read(weird).is_none());
        assert_eq!(r.read("weird 1x.txt").unwrap(), "should stay\n");
    }

    fn object_type(r: &TempRepo, sha: &str) -> Option<String> {
        let out = Command::new("git")
            .args(["cat-file", "-t", sha])
            .current_dir(&r.dir)
            .output()
            .unwrap();
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    #[test]
    fn the_ledger_keeps_its_snapshots_through_gc() {
        let r = TempRepo::new(true);
        let base = r.snap();
        r.write("new.txt", "a file only the snapshot has\n");
        let head = r.snap();
        fs::remove_file(r.dir.join("new.txt")).unwrap();
        // A snapshot that nothing points at is what `git gc` prunes.
        r.write("other.txt", "never saved\n");
        let loose = r.snap();
        fs::remove_file(r.dir.join("other.txt")).unwrap();
        let record = serde_json::json!({"base": base.tree, "head": head.tree});
        let trees = [base.tree.clone(), head.tree.clone()].into();
        assert!(write_ledger(&r.repo(), None, std::slice::from_ref(&record), &trees).unwrap());

        sh(&r.dir, &["git", "gc", "-q", "--prune=now"]);
        assert_eq!(object_type(&r, &head.tree).as_deref(), Some("tree"));
        let saved = read_ledger(&r.repo()).unwrap();
        assert_eq!(saved.records, vec![record]);
        // The file only the snapshot had can still be put back.
        let blob = sh(
            &r.dir,
            &["git", "rev-parse", &format!("{}:new.txt", head.tree)],
        );
        assert_eq!(object_type(&r, blob.trim()).as_deref(), Some("blob"));
        assert_eq!(
            object_type(&r, &loose.tree),
            None,
            "an unsaved snapshot is pruned"
        );
        // Branches and the log don't show it.
        assert_eq!(sh(&r.dir, &["git", "branch", "--all"]).lines().count(), 1);
        assert_eq!(
            sh(&r.dir, &["git", "log", "--all", "--oneline"])
                .lines()
                .count(),
            1
        );
    }

    #[test]
    fn a_ledger_saved_by_someone_else_in_between_is_not_overwritten() {
        let r = TempRepo::new(true);
        let none = std::collections::BTreeSet::new();
        let first = [serde_json::json!({"n": 1})];
        assert!(write_ledger(&r.repo(), None, &first, &none).unwrap());
        let saved = read_ledger(&r.repo()).unwrap();

        // Written as if the ref were still missing, or still at an older tree: refused.
        let second = [serde_json::json!({"n": 2})];
        assert!(!write_ledger(&r.repo(), None, &second, &none).unwrap());
        assert_eq!(read_ledger(&r.repo()).unwrap().records, first);
        assert!(write_ledger(&r.repo(), saved.tree.as_deref(), &second, &none).unwrap());
        assert!(!write_ledger(&r.repo(), saved.tree.as_deref(), &first, &none).unwrap());
        assert_eq!(read_ledger(&r.repo()).unwrap().records, second);
    }

    #[test]
    fn corrals_ledger_is_read_until_the_first_save_writes_odnus() {
        let r = TempRepo::new(true);
        let base = r.snap();
        let trees: std::collections::BTreeSet<String> = [base.tree.clone()].into();
        let first = [serde_json::json!({"n": 1, "base": base.tree})];
        assert!(write_ledger(&r.repo(), None, &first, &trees).unwrap());
        // As corral left it: its ref, and none of Odnu's.
        sh(&r.dir, &["git", "update-ref", OLD_LEDGER_REF, LEDGER_REF]);
        sh(&r.dir, &["git", "update-ref", "-d", LEDGER_REF]);
        let corrals = sh(&r.dir, &["git", "rev-parse", OLD_LEDGER_REF]);

        let saved = read_ledger(&r.repo()).unwrap();
        assert_eq!(saved.records, first);
        assert_eq!(saved.tree, None, "Odnu's ref isn't there yet");
        // The first save writes Odnu's ref, once.
        let second = [first[0].clone(), serde_json::json!({"n": 2})];
        assert!(write_ledger(&r.repo(), saved.tree.as_deref(), &second, &trees).unwrap());
        assert!(!write_ledger(&r.repo(), None, &first, &trees).unwrap());
        let saved = read_ledger(&r.repo()).unwrap();
        assert_eq!(saved.records, second);
        assert!(saved.tree.is_some());
        // corral's stays as it was, and its snapshot is in Odnu's ledger too.
        assert_eq!(sh(&r.dir, &["git", "rev-parse", OLD_LEDGER_REF]), corrals);
        sh(&r.dir, &["git", "update-ref", "-d", OLD_LEDGER_REF]);
        sh(&r.dir, &["git", "gc", "-q", "--prune=now"]);
        assert_eq!(object_type(&r, &base.tree).as_deref(), Some("tree"));
    }

    #[test]
    fn a_snapshot_that_no_longer_exists_is_left_out() {
        let r = TempRepo::new(true);
        let base = r.snap();
        let gone = "0123456789012345678901234567890123456789".to_string();
        let trees = [base.tree.clone(), gone].into();
        assert!(write_ledger(&r.repo(), None, &[], &trees).unwrap());
        let saved = read_ledger(&r.repo()).unwrap();
        let listed = sh(
            &r.dir,
            &[
                "git",
                "ls-tree",
                "--name-only",
                saved.tree.as_deref().unwrap(),
            ],
        );
        assert_eq!(
            listed.lines().collect::<Vec<_>>(),
            vec![base.tree.as_str(), "turns.jsonl"]
        );
    }

    #[test]
    fn differ_names_the_paths_whose_content_differs_or_that_one_tree_lacks() {
        let r = TempRepo::new(true);
        let a = r.snap().tree;
        fs::write(r.dir.join("a.txt"), "changed\n").unwrap();
        fs::write(r.dir.join("b.txt"), "new\n").unwrap();
        let b = r.snap().tree;
        let paths: Vec<String> = ["a.txt", "b.txt", ".gitignore"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        assert_eq!(
            differ(&r.repo(), &a, &b, &paths).unwrap(),
            ["a.txt", "b.txt"]
        );
        assert!(differ(&r.repo(), &b, &b, &paths).unwrap().is_empty());
    }
}
