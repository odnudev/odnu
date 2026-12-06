//! A git worktree of its own for an agent, next to its repository:
//! `REPO.worktrees/NAME`, on the branch `odnu/NAME`. Two agents in one checkout mix
//! their changes; each in its own worktree, each turn is only its own.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A worktree made, or found from before.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    /// The worktree's own root.
    pub root: PathBuf,
    /// The checkout it was asked for from.
    pub repo: PathBuf,
    /// Where the agent starts: the same place inside it as it was asked to start in
    /// the checkout, or the nearest folder above it there (git keeps no empty folder).
    pub cwd: PathBuf,
    pub branch: String,
    /// Made now, rather than found from an earlier run.
    pub created: bool,
    /// The commit it started from, short; empty when found from before.
    pub from: String,
    /// The repository it came from had changes not committed: they aren't in it.
    pub dirty: bool,
}

/// A name a folder and a branch can take: letters, digits, `.`, `_` and `-`, the rest
/// as `-`; at most 64 characters, never starting or ending with `.` or `-`, and no
/// `..` or `.lock` ending, which git refuses in a branch.
pub fn name_for(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .map(
            |c| match c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                true => c,
                false => '-',
            },
        )
        .collect();
    let name: String = mapped
        .trim_start_matches(['.', '-'])
        .trim_end_matches(['.', '-'])
        .chars()
        .take(64)
        .collect();
    let mut name = name.trim_end_matches(['.', '-']).replace("..", "-");
    if let Some(stem) = name.strip_suffix(".lock") {
        name = format!("{stem}-lock");
    }
    if name.is_empty() {
        "agent".into()
    } else {
        name
    }
}

fn git(dir: &Path) -> Command {
    let mut c = Command::new("git");
    // No hooks: a worktree Odnu makes runs nothing from the repository.
    c.arg("-C")
        .arg(dir)
        .args(["-c", "core.hooksPath=/dev/null"])
        .env("GIT_TERMINAL_PROMPT", "0");
    c
}

/// Run git; its stdout trimmed, or its first line on stderr.
fn out(mut c: Command) -> Result<String, String> {
    let o = c.output().map_err(|e| format!("git: {e}"))?;
    if o.status.success() {
        return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    Err(err
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("git failed")
        .trim_start_matches("fatal: ")
        .to_string())
}

/// The checkout `dir` is in, and its repository's common git folder.
fn repo_of(dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let mut c = git(dir);
    c.args([
        "rev-parse",
        "--path-format=absolute",
        "--show-toplevel",
        "--git-common-dir",
    ]);
    let text = out(c).map_err(|_| format!("{} is not in a git repository", dir.display()))?;
    let mut lines = text.lines();
    let (Some(root), Some(common)) = (lines.next(), lines.next()) else {
        return Err(format!("{} is not in a git repository", dir.display()));
    };
    let canon = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| PathBuf::from(p));
    Ok((canon(root), canon(common)))
}

/// The root of the checkout `dir` is in, if it is in one.
pub fn checkout_of(dir: &Path) -> Option<PathBuf> {
    repo_of(dir).ok().map(|(root, _)| root)
}

/// The worktree `name` of the repository `cwd` is in: made next to it, on a branch of
/// its own from the commit checked out there, or found from an earlier run. A folder
/// of that name that is something else is refused.
pub fn ensure(cwd: &Path, name: &str) -> Result<Made, String> {
    let cwd = std::fs::canonicalize(cwd).map_err(|e| format!("{}: {e}", cwd.display()))?;
    let (root, common) = repo_of(&cwd)?;
    let rel = cwd
        .strip_prefix(&root)
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let (Some(parent), Some(base)) = (root.parent(), root.file_name()) else {
        return Err(format!(
            "{} has no folder to put worktrees beside it",
            root.display()
        ));
    };
    let dir = parent
        .join(format!("{}.worktrees", base.to_string_lossy()))
        .join(name);
    let branch = format!("odnu/{name}");
    if dir.exists() {
        return match repo_of(&dir) {
            Ok((wt_root, wt_common)) if wt_common == common && wt_root == dir => Ok(Made {
                cwd: inside(&dir, &rel),
                root: dir,
                repo: root,
                branch,
                created: false,
                from: String::new(),
                dirty: false,
            }),
            _ => Err(format!(
                "{} is there already, and isn't a worktree of {}",
                dir.display(),
                root.display()
            )),
        };
    }
    let mut head = git(&root);
    head.args(["rev-parse", "--verify", "--quiet", "--short", "HEAD"]);
    let from = out(head).map_err(|_| {
        format!(
            "{} has no commit yet: commit once, and a worktree can start from it",
            root.display()
        )
    })?;
    let mut has_branch = git(&root);
    has_branch.args([
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("refs/heads/{branch}"),
    ]);
    let mut add = git(&root);
    add.args(["worktree", "add", "--quiet"]);
    match out(has_branch) {
        // The branch is there from before: the worktree takes it up again.
        Ok(_) => add.arg(&dir).arg(&branch),
        Err(_) => add.args(["-b", &branch]).arg(&dir).arg("HEAD"),
    };
    out(add)?;
    let mut status = git(&root);
    status.args(["status", "--porcelain", "--untracked-files=normal"]);
    let dirty = out(status).is_ok_and(|s| !s.is_empty());
    let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
    Ok(Made {
        cwd: inside(&dir, &rel),
        root: dir,
        repo: root,
        branch,
        created: true,
        from,
        dirty,
    })
}

/// The first words of a commit Odnu makes for a copy (`refresh`).
const COPY: &str = "odnu: copy of";

/// Put a snapshot's files (`tree`, taken in the checkout `from`) in the worktree `into`,
/// as a copy to run checks in: checked out at a commit Odnu makes of it, detached, with
/// `base` as its parent when there is one (so `git diff HEAD~1` is the change), and
/// what isn't in it removed. Ignored files (build output) stay, so builds stay warm.
/// Refused when `into` isn't a worktree of the same repository, is `from` itself, or
/// holds changes not committed that aren't those of a copy Odnu made.
pub fn refresh(
    into: &Path,
    from: &Path,
    tree: &str,
    base: Option<&str>,
    what: &str,
) -> Result<(), String> {
    let (root, common) = repo_of(into)?;
    let (from_root, from_common) = repo_of(from)?;
    if common != from_common {
        return Err(format!(
            "{} isn't a worktree of {}",
            root.display(),
            from_root.display()
        ));
    }
    if root == from_root {
        return Err(format!("{} is where the turn was made", root.display()));
    }
    let mut status = git(&root);
    status.args(["status", "--porcelain", "--untracked-files=normal"]);
    if !out(status)?.is_empty() && !is_copy(&root) {
        return Err(format!("{} has changes not committed", root.display()));
    }
    let commit = |tree: &str, parent: Option<&str>, message: &str| {
        let mut c = git(&root);
        c.args(["commit-tree", "--no-gpg-sign"]);
        if let Some(p) = parent {
            c.args(["-p", p]);
        }
        c.args(["-m", message, tree]);
        for (k, v) in [
            ("GIT_AUTHOR_NAME", "Odnu"),
            ("GIT_AUTHOR_EMAIL", "odnu@localhost"),
            ("GIT_COMMITTER_NAME", "Odnu"),
            ("GIT_COMMITTER_EMAIL", "odnu@localhost"),
        ] {
            c.env(k, v);
        }
        out(c)
    };
    let parent = match base {
        Some(b) => Some(commit(b, None, &format!("odnu: before {what}"))?),
        None => None,
    };
    let head = commit(tree, parent.as_deref(), &format!("{COPY} {what}"))?;
    let mut checkout = git(&root);
    checkout.args(["checkout", "--quiet", "--force", "--detach", &head]);
    out(checkout)?;
    let mut clean = git(&root);
    clean.args(["clean", "-fdq"]);
    out(clean)?;
    Ok(())
}

/// The worktree is at a copy Odnu made: its HEAD detached, at a commit of `refresh`.
fn is_copy(dir: &Path) -> bool {
    let mut branch = git(dir);
    branch.args(["symbolic-ref", "-q", "HEAD"]);
    if out(branch).is_ok() {
        return false;
    }
    let mut subject = git(dir);
    subject.args(["log", "-1", "--format=%s", "HEAD"]);
    out(subject).is_ok_and(|s| s.starts_with(COPY))
}

/// `rel` inside `dir`, or the nearest folder above it that is there.
fn inside(dir: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        return dir.to_path_buf();
    }
    let mut at = dir.join(rel);
    while !at.is_dir() && at != dir {
        if !at.pop() {
            return dir.to_path_buf();
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new(args[0])
            .args(&args[1..])
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "{args:?}");
    }

    /// A tree of what is in `dir` now, as a snapshot would be (not ignored files).
    fn tree_of(dir: &Path) -> String {
        let index = dir.join(".git/odnu-test-index");
        let run = |args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_INDEX_FILE", &index)
                .output()
                .unwrap();
            assert!(o.status.success(), "{args:?}");
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        run(&["add", "-A"]);
        let tree = run(&["write-tree"]);
        let _ = fs::remove_file(&index);
        tree
    }

    #[test]
    fn a_copy_gets_a_turns_files_and_loses_what_its_checks_wrote_but_not_build_output() {
        let base = std::env::temp_dir().join(format!("odnu-copy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("app");
        fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["git", "init", "-q"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        fs::write(repo.join(".gitignore"), "target/\n").unwrap();
        sh(&repo, &["git", "add", "-A"]);
        sh(
            &repo,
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
        let before = tree_of(&repo);
        // The turn: a.txt changed, new.txt added, neither committed.
        fs::write(repo.join("a.txt"), "two\n").unwrap();
        fs::write(repo.join("new.txt"), "new\n").unwrap();
        let after = tree_of(&repo);
        let rev = ensure(&repo, "rev").unwrap().root;
        refresh(&rev, &repo, &after, Some(&before), "alpha t1 turn 1").unwrap();
        assert_eq!(fs::read_to_string(rev.join("a.txt")).unwrap(), "two\n");
        assert_eq!(fs::read_to_string(rev.join("new.txt")).unwrap(), "new\n");
        let git_out = |dir: &Path, args: &[&str]| {
            let o = Command::new("git")
                .args(args)
                .current_dir(dir)
                .output()
                .unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        assert_eq!(git_out(&rev, &["status", "--porcelain"]), "");
        assert_eq!(
            git_out(&rev, &["diff", "--name-only", "HEAD~1"]),
            "a.txt\nnew.txt",
            "HEAD~1 is the turn's start"
        );
        assert_eq!(
            git_out(&rev, &["log", "-1", "--format=%an %s"]),
            "Odnu odnu: copy of alpha t1 turn 1"
        );
        // Its checks wrote a log and some build output; the next copy keeps only the
        // build output.
        fs::write(rev.join("check.log"), "ran\n").unwrap();
        fs::create_dir_all(rev.join("target")).unwrap();
        fs::write(rev.join("target/built"), "x\n").unwrap();
        fs::write(rev.join("a.txt"), "edited by the reviewer\n").unwrap();
        fs::write(repo.join("a.txt"), "three\n").unwrap();
        let later = tree_of(&repo);
        refresh(&rev, &repo, &later, None, "alpha t1 turn 2").unwrap();
        assert_eq!(fs::read_to_string(rev.join("a.txt")).unwrap(), "three\n");
        assert!(!rev.join("check.log").exists());
        assert!(rev.join("target/built").exists());
        // The repository's own branches and the checkout are untouched.
        assert_eq!(
            git_out(&repo, &["status", "--porcelain"]),
            "M a.txt\n?? new.txt"
        );
        assert_eq!(
            git_out(
                &repo,
                &["branch", "--list", "odnu/rev", "--format=%(objectname)"]
            ),
            git_out(&repo, &["rev-parse", "HEAD"])
        );
        // A worktree with someone's work not committed: refused, and left as it was.
        let work = ensure(&repo, "work").unwrap().root;
        fs::write(work.join("mine.txt"), "not committed\n").unwrap();
        let err = refresh(&work, &repo, &later, None, "x").unwrap_err();
        assert!(err.ends_with("has changes not committed"), "{err}");
        assert!(work.join("mine.txt").exists());
        // The checkout the turn was made in, and another repository's checkout: refused.
        let err = refresh(&repo, &repo, &later, None, "x").unwrap_err();
        assert!(err.ends_with("is where the turn was made"), "{err}");
        let other = base.join("other");
        fs::create_dir_all(&other).unwrap();
        sh(&other, &["git", "init", "-q"]);
        let err = refresh(&other, &repo, &later, None, "x").unwrap_err();
        assert!(err.contains("isn't a worktree of"), "{err}");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_name_is_one_a_folder_and_a_branch_can_take() {
        assert_eq!(name_for("claude"), "claude");
        assert_eq!(name_for("my agent/2"), "my-agent-2");
        assert_eq!(name_for("..hidden.."), "hidden");
        assert_eq!(name_for("a..b"), "a-b");
        assert_eq!(name_for("old.lock"), "old-lock");
        assert_eq!(name_for("--"), "agent");
        assert_eq!(name_for(&"x".repeat(100)).len(), 64);
    }

    #[test]
    fn a_worktree_is_made_beside_the_repository_and_found_again() {
        let base = std::env::temp_dir().join(format!("odnu-wt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("app");
        fs::create_dir_all(repo.join("src")).unwrap();
        sh(&repo, &["git", "init", "-q"]);
        // No commit yet: nothing to start from.
        let err = ensure(&repo, "alpha").unwrap_err();
        assert!(
            err.ends_with("has no commit yet: commit once, and a worktree can start from it"),
            "{err}"
        );
        fs::write(repo.join("src/a.txt"), "one\n").unwrap();
        sh(&repo, &["git", "add", "-A"]);
        sh(
            &repo,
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
        fs::write(repo.join("src/a.txt"), "changed, not committed\n").unwrap();
        // The repository's hooks don't run.
        let hook = repo.join(".git/hooks/post-checkout");
        fs::write(
            &hook,
            format!("#!/bin/sh\ntouch {}\n", base.join("ran").display()),
        )
        .unwrap();
        sh(&repo, &["chmod", "+x", hook.to_str().unwrap()]);
        let made = ensure(&repo.join("src"), "alpha").unwrap();
        assert!(!base.join("ran").exists(), "a hook ran");
        let base = fs::canonicalize(&base).unwrap();
        assert_eq!(made.root, base.join("app.worktrees/alpha"));
        assert_eq!(made.cwd, base.join("app.worktrees/alpha/src"));
        assert_eq!(made.branch, "odnu/alpha");
        assert_eq!(made.repo, base.join("app"));
        assert_eq!(checkout_of(&made.cwd), Some(made.root.clone()));
        assert_eq!(checkout_of(&repo.join("src")), Some(base.join("app")));
        assert!(made.created && made.dirty && !made.from.is_empty());
        // The commit, not what wasn't committed.
        assert_eq!(fs::read_to_string(made.cwd.join("a.txt")).unwrap(), "one\n");
        // A folder git doesn't keep (nothing in it is committed): the nearest one above.
        fs::create_dir_all(repo.join("src/empty/deeper")).unwrap();
        let up = ensure(&repo.join("src/empty/deeper"), "alpha").unwrap();
        assert_eq!(up.cwd, base.join("app.worktrees/alpha/src"));
        // Asked again: the same one, found.
        let again = ensure(&repo, "alpha").unwrap();
        assert_eq!(
            (again.root.clone(), again.created),
            (made.root.clone(), false)
        );
        assert_eq!(
            again.cwd.as_os_str(),
            made.root.as_os_str(),
            "no / at its end"
        );
        // A folder of that name that is something else: refused.
        fs::create_dir_all(base.join("app.worktrees/beta")).unwrap();
        let err = ensure(&repo, "beta").unwrap_err();
        assert!(
            err.contains("is there already, and isn't a worktree of"),
            "{err}"
        );
        // Not in a repository at all.
        let err = ensure(&base, "gamma").unwrap_err();
        assert!(err.ends_with("is not in a git repository"), "{err}");
        assert_eq!(checkout_of(&base), None);
        let _ = fs::remove_dir_all(&base);
    }
}
