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

fn write_blob(repo: &Repo, sha: &str, mode: &str, dest: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut c = git(&repo.root, None);
    c.args(["cat-file", "blob", sha]);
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
    if mode == "120000" {
        use std::os::unix::ffi::OsStrExt;
        std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(&bytes), dest)?;
        return Ok(());
    }
    let tmp = dest.with_file_name(format!(
        ".{}.corral-tmp",
        dest.file_name().unwrap_or_default().to_string_lossy()
    ));
    std::fs::write(&tmp, &bytes)?;
    std::fs::set_permissions(
        &tmp,
        std::fs::Permissions::from_mode(if mode == "100755" { 0o755 } else { 0o644 }),
    )?;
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
            Some((mode, sha)) => match write_blob(repo, sha, mode, &dest) {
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
                "corral-ledger-{}-{}",
                std::process::id(),
                SCRATCH.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let scratch = dir.join(".scratch");
            fs::create_dir_all(&scratch).unwrap();
            sh(&dir, &["git", "init", "-q"]);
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
        r.write("weird [1]*.txt", "x\n");
        r.write("weird 1x.txt", "should stay\n");
        let head = r.snap();
        let paths = vec!["weird [1]*.txt".to_string()];
        restore(&r.repo(), &r.scratch, &base.tree, &head.tree, &paths, true).unwrap();
        assert!(r.read("weird [1]*.txt").is_none());
        assert_eq!(r.read("weird 1x.txt").unwrap(), "should stay\n");
    }
}
