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

/// The repository's main checkout, for a worktree `wt` of it.
pub fn main_checkout(wt: &Path) -> Option<PathBuf> {
    let mut list = git(wt);
    list.args(["worktree", "list", "--porcelain"]);
    let text = out(list).ok()?;
    text.lines()
        .next()?
        .strip_prefix("worktree ")
        .map(PathBuf::from)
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
    let canon = |p: &str| crate::sys::real(p).unwrap_or_else(|_| PathBuf::from(p));
    Ok((canon(root), canon(common)))
}

/// The root of the checkout `dir` is in, if it is in one.
pub fn checkout_of(dir: &Path) -> Option<PathBuf> {
    repo_of(dir).ok().map(|(root, _)| root)
}

/// The repository `dir` is in, without running git: the folder holding the `.git`
/// found going up, and for a worktree (a `.git` file whose git folder names a
/// `commondir`) its repository's, so worktrees go with the repository they came from.
/// A submodule is its own. Quick enough to ask every second.
pub fn project_root(dir: &Path) -> Option<PathBuf> {
    for at in dir.ancestors() {
        let dot = at.join(".git");
        let Ok(meta) = std::fs::metadata(&dot) else {
            continue;
        };
        if meta.is_dir() {
            return Some(at.to_path_buf());
        }
        let text = std::fs::read_to_string(&dot).ok()?;
        let gitdir = at.join(text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim());
        let Ok(common) = std::fs::read_to_string(gitdir.join("commondir")) else {
            return Some(at.to_path_buf());
        };
        let common = gitdir.join(common.trim());
        let common = crate::sys::real(&common).unwrap_or(common);
        // `REPO/.git` names REPO; a bare repository is its own folder.
        return match common.file_name() {
            Some(n) if n == ".git" => common.parent().map(Path::to_path_buf),
            _ => Some(common),
        };
    }
    None
}

/// The worktree `name` of the repository `cwd` is in: made next to it, on a branch of
/// its own from the commit checked out there, or found from an earlier run. A folder
/// of that name that is something else is refused.
pub fn ensure(cwd: &Path, name: &str) -> Result<Made, String> {
    let cwd = crate::sys::real(cwd).map_err(|e| format!("{}: {e}", cwd.display()))?;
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
    let dir = crate::sys::real(&dir).unwrap_or(dir);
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

/// What `merge` did.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// The commit made on the branch merged into, short.
    pub commit: String,
    /// That branch.
    pub into: String,
    /// The branch merged: the one checked out in the worktree.
    pub from: String,
    /// The files the commit changes.
    pub files: usize,
    /// The worktree's branch as it was merged: its last commit, in full.
    pub tip: String,
    /// What wasn't committed in the worktree was committed there first.
    pub committed: bool,
}

/// Squash the work on the worktree `wt`'s branch into the branch checked out in the
/// checkout `repo`, as one commit with `message`: what isn't committed in `wt` is
/// committed there first, as `wip`. `since` is the branch's last commit as an earlier
/// merge took it in: the work after it is what this one brings. Nothing in `repo`
/// changes when the two don't merge cleanly, when there is nothing to merge, or when
/// what `repo` has uncommitted is in the way.
pub fn merge(
    wt: &Path,
    repo: &Path,
    message: &str,
    wip: &str,
    since: Option<&str>,
) -> Result<Merged, String> {
    let (wt_root, wt_common) = repo_of(wt)?;
    let (root, common) = repo_of(repo)?;
    if wt_common != common {
        return Err(format!(
            "{} isn't a worktree of {}",
            wt_root.display(),
            root.display()
        ));
    }
    if wt_root == root {
        return Err(format!("{} is the checkout itself", root.display()));
    }
    let mut branch = git(&root);
    branch.args(["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let into = out(branch).map_err(|_| {
        format!(
            "{} has no branch checked out: check one out to merge into",
            root.display()
        )
    })?;
    // A worktree at no branch (a reviewer's, at a copy Odnu made) has nothing of its own.
    let mut on = git(&wt_root);
    on.args(["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let from = out(on).map_err(|_| {
        format!(
            "{} has no branch checked out: nothing there to merge",
            wt_root.display()
        )
    })?;
    let mut status = git(&wt_root);
    status.args(["status", "--porcelain", "--untracked-files=normal"]);
    let committed = !out(status)?.is_empty();
    if committed {
        let mut add = git(&wt_root);
        add.args(["add", "-A"]);
        out(add)?;
        let mut commit = git(&wt_root);
        commit.args(["commit", "--quiet", "--no-verify", "-m", wip]);
        out(commit)?;
    }
    let tip = rev(&wt_root, "HEAD")?;
    let head = rev(&root, "HEAD")?;
    let commit =
        squash(&root, &into, &head, &tip, since, message).map_err(|e| match committed {
            true => format!("{e} (what it left uncommitted is committed on {from} now)"),
            false => e,
        })?;
    let mut changed = git(&root);
    changed.args(["diff", "--name-only", &head, &commit]);
    let files = out(changed)?.lines().filter(|l| !l.is_empty()).count();
    let mut short = git(&root);
    short.args(["rev-parse", "--short", &commit]);
    Ok(Merged {
        commit: out(short)?,
        into,
        from,
        files,
        tip,
        committed,
    })
}

fn rev(dir: &Path, what: &str) -> Result<String, String> {
    let mut c = git(dir);
    c.args(["rev-parse", "--verify", "--quiet", what]);
    out(c)
}

/// `tip` squashed onto `head`, the commit checked out in `root` on the branch `into`,
/// which moves to the commit made.
fn squash(
    root: &Path,
    into: &str,
    head: &str,
    tip: &str,
    since: Option<&str>,
    message: &str,
) -> Result<String, String> {
    let nothing = || Err(format!("nothing to merge: {into} has all of it already"));
    if is_ancestor(root, tip, head) {
        return nothing();
    }
    let last = last_merged(root, head, tip, since);
    // Merged as if from a commit that has the last merge's tip as a parent too, the
    // merge starts from there. That commit is made and dropped, never signed.
    let ours = match &last {
        Some(s) => {
            let mut c = git(root);
            c.args([
                "commit-tree",
                "--no-gpg-sign",
                &format!("{head}^{{tree}}"),
                "-p",
                head,
                "-p",
                s,
                "-m",
                "odnu: the last merge",
            ]);
            out(c)?
        }
        None => head.to_string(),
    };
    let Some(tree) = merged_tree(root, &ours, tip)? else {
        return squash_in_checkout(root, tip, last.as_deref(), message);
    };
    if rev(root, &format!("{head}^{{tree}}"))? == tree {
        return nothing();
    }
    let mut c = git(root);
    c.arg("commit-tree");
    // Signed when your commits are: `git commit` reads commit.gpgsign, and
    // `commit-tree` doesn't.
    if signs(root) {
        c.arg("-S");
    }
    c.args([&tree, "-p", head, "-m", message]);
    let commit = out(c)?;
    // The branch and its files move to it; what is uncommitted stays, unless the merge
    // would overwrite it, and then nothing moves.
    let mut forward = git(root);
    forward.args(["merge", "--ff-only", "--quiet", &commit]);
    out(forward).map_err(|e| format!("{} can't take it: {e}", root.display()))?;
    Ok(commit)
}

fn is_ancestor(root: &Path, a: &str, b: &str) -> bool {
    let mut c = git(root);
    c.args(["merge-base", "--is-ancestor", a, b]);
    c.status().is_ok_and(|s| s.success())
}

/// Where a merge of `tip` into `head` starts, when not where the two branches met:
/// `since`, the tip an earlier merge took in, when `tip` goes on from it and `head`
/// doesn't have it. A squash leaves no trace of the branch in yours, so from where
/// the branches met, what you changed since in what the agent had changed then would
/// conflict.
fn last_merged(root: &Path, head: &str, tip: &str, since: Option<&str>) -> Option<String> {
    since
        .filter(|s| is_ancestor(root, s, tip) && !is_ancestor(root, s, head))
        .map(str::to_string)
}

/// Commits made in `root` are to be signed (`commit.gpgsign`).
fn signs(root: &Path) -> bool {
    let mut c = git(root);
    c.args(["config", "--bool", "commit.gpgsign"]);
    out(c).is_ok_and(|v| v == "true")
}

/// The tree of `head` and `tip` merged, without touching the checkout (`git merge-tree
/// --write-tree`, git 2.38 or later). None from an older git.
fn merged_tree(root: &Path, head: &str, tip: &str) -> Result<Option<String>, String> {
    let mut c = git(root);
    c.args([
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        head,
        tip,
    ]);
    let o = c.output().map_err(|e| format!("git: {e}"))?;
    let stdout = String::from_utf8_lossy(&o.stdout);
    let mut lines = stdout.lines();
    match o.status.code() {
        Some(0) => Ok(lines.next().map(|t| t.trim().to_string())),
        // Conflicts: the tree, then each file with one.
        Some(1) if !stdout.trim().is_empty() => {
            let files: Vec<&str> = lines.skip(1).filter(|l| !l.trim().is_empty()).collect();
            Err(conflicts(&files))
        }
        _ => Ok(None),
    }
}

fn conflicts(files: &[&str]) -> String {
    let mut files: Vec<&str> = files.to_vec();
    files.dedup();
    let shown = match files.len() {
        0 => String::new(),
        n if n <= 5 => format!(" in {}", files.join(", ")),
        n => format!(" in {} and {} more", files[..5].join(", "), n - 5),
    };
    format!(
        "it doesn't merge cleanly: conflicts{shown}. Your checkout is as it was: merge it yourself"
    )
}

/// The squash done in the checkout itself, for a git older than 2.38: only from a
/// checkout with nothing uncommitted, so a conflict can be taken back whole. It
/// starts from `last` (see `last_merged`), else where the branches met.
fn squash_in_checkout(
    root: &Path,
    tip: &str,
    last: Option<&str>,
    message: &str,
) -> Result<String, String> {
    let mut status = git(root);
    status.args(["status", "--porcelain", "--untracked-files=no"]);
    if !out(status)?.is_empty() {
        return Err(format!(
            "{} has changes not committed: with a git older than 2.38, commit or stash them first",
            root.display()
        ));
    }
    let bases = match last {
        Some(s) => s.to_string(),
        None => {
            let mut c = git(root);
            c.args(["merge-base", "--all", "HEAD", tip]);
            out(c)?
        }
    };
    // Into the index and the files, from the bases given: no merge is recorded.
    let mut squash = git(root);
    squash
        .arg("merge-recursive")
        .args(bases.split_whitespace())
        .args(["--", "HEAD", tip]);
    if let Err(e) = out(squash) {
        let mut unmerged = git(root);
        unmerged.args(["diff", "--name-only", "--diff-filter=U"]);
        let files = out(unmerged).unwrap_or_default();
        // Nothing was uncommitted: back to the last commit, as it was.
        let mut back = git(root);
        back.args(["reset", "--hard", "--quiet", "HEAD"]);
        let _ = out(back);
        return Err(match files.is_empty() {
            true => format!("{} can't take it: {e}", root.display()),
            false => conflicts(&files.lines().collect::<Vec<_>>()),
        });
    }
    let mut commit = git(root);
    commit.args(["commit", "--quiet", "--no-verify", "-m", message]);
    out(commit)?;
    let mut head = git(root);
    head.args(["rev-parse", "HEAD"]);
    out(head)
}

/// Remove the worktree `wt` and its branch when nothing in them would be lost: nothing
/// in it uncommitted, and its branch's last commit either `merged` (what `merge` took
/// in) or already in the branch checked out in `repo`. Ok(None) when removed, Ok(Some)
/// with why it stays otherwise.
pub fn remove_if_merged(
    wt: &Path,
    repo: &Path,
    branch: &str,
    merged: Option<&str>,
) -> Result<Option<String>, String> {
    let (wt_root, wt_common) = repo_of(wt)?;
    let (root, common) = repo_of(repo)?;
    if wt_common != common || wt_root == root {
        return Ok(Some(format!(
            "{} isn't a worktree of {}",
            wt_root.display(),
            root.display()
        )));
    }
    let copy = is_copy(&wt_root);
    let mut status = git(&wt_root);
    status.args(["status", "--porcelain", "--untracked-files=normal"]);
    if !out(status)?.is_empty() && !copy {
        return Ok(Some("it has changes not committed".into()));
    }
    let mut tip = git(&root);
    tip.args([
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("refs/heads/{branch}"),
    ]);
    let tip = out(tip).ok();
    let mut head = git(&wt_root);
    head.args(["rev-parse", "HEAD"]);
    let wt_head = out(head)?;
    // On its branch, the worktree's last commit is the branch's; at a copy Odnu made
    // (a reviewer's), the branch is what counts.
    let last = match copy {
        true => tip.clone().unwrap_or(wt_head),
        false => wt_head,
    };
    let mut ancestor = git(&root);
    ancestor.args(["merge-base", "--is-ancestor", &last, "HEAD"]);
    let taken = merged == Some(last.as_str()) || ancestor.status().is_ok_and(|s| s.success());
    if !taken {
        return Ok(Some(format!("{branch} has work not merged")));
    }
    // Forced only for a copy: in any other, what was written since it was looked at
    // makes git refuse, and it stays.
    let mut remove = git(&root);
    remove.args(["worktree", "remove"]);
    if copy {
        remove.arg("--force");
    }
    remove.arg(&wt_root);
    out(remove)?;
    // REPO.worktrees goes too once it holds none.
    if let Some(parent) = wt_root.parent().filter(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with(".worktrees"))
    }) {
        let _ = std::fs::remove_dir(parent);
    }
    if tip.as_deref() == Some(last.as_str()) {
        let mut delete = git(&root);
        delete.args(["branch", "--quiet", "-D", branch]);
        out(delete)?;
    }
    Ok(None)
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
        // Files as they were written, whatever line endings this system's git gives them
        // (Git for Windows writes `\r\n` where it was set up to).
        if args.starts_with(&["git", "init"]) {
            sh(dir, &["git", "config", "core.autocrlf", "false"]);
        }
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
    fn a_folder_s_project_is_its_repository_and_a_worktree_s_the_one_it_came_from() {
        let base = std::env::temp_dir().join(format!("odnu-project-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("app");
        fs::create_dir_all(repo.join("src/deep")).unwrap();
        sh(&repo, &["git", "init", "-q"]);
        fs::write(repo.join("a.txt"), "one\n").unwrap();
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
        let repo = crate::sys::real(&repo).unwrap();
        assert_eq!(project_root(&repo), Some(repo.clone()));
        assert_eq!(project_root(&repo.join("src/deep")), Some(repo.clone()));
        // A worktree Odnu makes beside it, and a folder in it.
        let helper = ensure(&repo, "helper").unwrap().root;
        fs::create_dir_all(helper.join("src/deep")).unwrap();
        assert_eq!(project_root(&helper), Some(repo.clone()));
        assert_eq!(project_root(&helper.join("src/deep")), Some(repo.clone()));
        // A folder in no repository has none.
        let loose = base.join("loose");
        fs::create_dir_all(&loose).unwrap();
        assert_eq!(project_root(&loose), None);
        let _ = fs::remove_dir_all(&base);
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
        // The copy goes with what its checks wrote: nothing in it is anyone's work. The
        // worktree with work not committed stays.
        fs::write(rev.join("check.log"), "ran again\n").unwrap();
        assert_eq!(remove_if_merged(&rev, &repo, "odnu/rev", None), Ok(None));
        assert!(!rev.exists());
        assert_eq!(git_out(&repo, &["branch", "--list", "odnu/rev"]), "");
        assert_eq!(
            remove_if_merged(&work, &repo, "odnu/work", None),
            Ok(Some("it has changes not committed".into()))
        );
        assert!(work.join("mine.txt").exists());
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
    #[cfg(unix)]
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
        let base = crate::sys::real(&base).unwrap();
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

    /// A repository with one commit on `main`, its own git identity, and nothing else.
    fn repo_in(name: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("odnu-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let repo = base.join("app");
        fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["git", "init", "-q", "-b", "main"]);
        sh(&repo, &["git", "config", "user.name", "Me"]);
        sh(&repo, &["git", "config", "user.email", "me@example.com"]);
        sh(&repo, &["git", "config", "commit.gpgsign", "false"]);
        fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        sh(&repo, &["git", "add", "-A"]);
        sh(&repo, &["git", "commit", "-qm", "init"]);
        (base, repo)
    }

    fn git_out(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    #[test]
    fn a_merge_squashes_an_agents_work_into_one_commit_with_what_it_left_uncommitted() {
        let (base, repo) = repo_in("merge");
        let wt = ensure(&repo, "agent").unwrap().root;
        // The agent committed one change, and left another, and a new file, uncommitted.
        fs::write(wt.join("a.txt"), "one\nTWO\n").unwrap();
        sh(&wt, &["git", "commit", "-qam", "agent: two"]);
        fs::write(wt.join("b.txt"), "new\n").unwrap();
        fs::write(wt.join("a.txt"), "ONE\nTWO\n").unwrap();
        // Your own change in the checkout, not committed and not in the way, stays.
        fs::write(repo.join("mine.txt"), "mine\n").unwrap();
        let before = git_out(&repo, &["rev-parse", "HEAD"]);
        let m = merge(&wt, &repo, "fix the numbers\n\nFrom agent.", "wip", None).unwrap();
        assert_eq!((m.into.as_str(), m.files, m.committed), ("main", 2, true));
        assert_eq!(m.from, "odnu/agent");
        assert_eq!(
            git_out(&repo, &["rev-parse", "HEAD~1"]),
            before,
            "one commit"
        );
        assert_eq!(
            git_out(&repo, &["log", "-1", "--format=%s"]),
            "fix the numbers"
        );
        assert_eq!(git_out(&repo, &["log", "-1", "--format=%an"]), "Me");
        assert_eq!(
            fs::read_to_string(repo.join("a.txt")).unwrap(),
            "ONE\nTWO\n"
        );
        assert_eq!(fs::read_to_string(repo.join("b.txt")).unwrap(), "new\n");
        assert_eq!(fs::read_to_string(repo.join("mine.txt")).unwrap(), "mine\n");
        assert_eq!(git_out(&wt, &["log", "-1", "--format=%s"]), "wip");
        assert_eq!(m.tip, git_out(&wt, &["rev-parse", "HEAD"]));
        // Again, with nothing new: nothing to merge.
        let err = merge(&wt, &repo, "again", "wip", Some(&m.tip)).unwrap_err();
        assert!(err.starts_with("nothing to merge"), "{err}");
        // Its worktree and branch go, everything in them merged.
        assert_eq!(
            remove_if_merged(&wt, &repo, "odnu/agent", Some(&m.tip)),
            Ok(None)
        );
        assert!(!wt.exists());
        assert!(!base.join("app.worktrees").exists(), "none left in it");
        assert_eq!(git_out(&repo, &["branch", "--list", "odnu/agent"]), "");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_merge_that_conflicts_or_is_in_the_way_changes_nothing() {
        let (base, repo) = repo_in("conflict");
        let wt = ensure(&repo, "agent").unwrap().root;
        fs::write(wt.join("a.txt"), "one\nagent\n").unwrap();
        sh(&wt, &["git", "commit", "-qam", "agent"]);
        // What you committed meanwhile changes the same line.
        fs::write(repo.join("a.txt"), "one\nmine\n").unwrap();
        sh(&repo, &["git", "commit", "-qam", "mine"]);
        let head = git_out(&repo, &["rev-parse", "HEAD"]);
        fs::write(wt.join("extra.txt"), "extra\n").unwrap();
        let err = merge(&wt, &repo, "m", "wip", None).unwrap_err();
        assert!(err.contains("conflicts in a.txt"), "{err}");
        assert!(
            err.ends_with("(what it left uncommitted is committed on odnu/agent now)"),
            "{err}"
        );
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(git_out(&repo, &["status", "--porcelain"]), "");
        // The same, done in the checkout as with a git older than 2.38.
        let tip = git_out(&wt, &["rev-parse", "HEAD"]);
        let err = squash_in_checkout(&repo, &tip, None, "m").unwrap_err();
        assert!(err.contains("conflicts in a.txt"), "{err}");
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(git_out(&repo, &["status", "--porcelain"]), "");
        // Not merged: the worktree and its branch stay.
        let kept = remove_if_merged(&wt, &repo, "odnu/agent", None).unwrap();
        assert_eq!(kept.as_deref(), Some("odnu/agent has work not merged"));
        assert!(wt.exists());

        // Another agent's change to b.txt, while you have b.txt uncommitted: in the way.
        let wt2 = ensure(&repo, "other").unwrap().root;
        fs::write(wt2.join("b.txt"), "theirs\n").unwrap();
        sh(&wt2, &["git", "add", "b.txt"]);
        sh(&wt2, &["git", "commit", "-qm", "b"]);
        fs::write(repo.join("b.txt"), "mine\n").unwrap();
        let err = merge(&wt2, &repo, "m", "wip", None).unwrap_err();
        assert!(err.contains("can't take it"), "{err}");
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), head);
        assert_eq!(fs::read_to_string(repo.join("b.txt")).unwrap(), "mine\n");
        // With a git older than 2.38, anything uncommitted is in the way.
        let tip2 = git_out(&wt2, &["rev-parse", "HEAD"]);
        fs::write(repo.join("a.txt"), "changed\n").unwrap();
        let err = squash_in_checkout(&repo, &tip2, None, "m").unwrap_err();
        assert!(err.contains("has changes not committed"), "{err}");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_merge_needs_a_branch_to_go_on_and_an_older_git_squashes_in_the_checkout() {
        let (base, repo) = repo_in("detached");
        let wt = ensure(&repo, "agent").unwrap().root;
        fs::write(wt.join("c.txt"), "c\n").unwrap();
        let head = git_out(&repo, &["rev-parse", "HEAD"]);
        sh(&repo, &["git", "checkout", "-q", "--detach"]);
        let err = merge(&wt, &repo, "m", "wip", None).unwrap_err();
        assert!(
            err.ends_with("has no branch checked out: check one out to merge into"),
            "{err}"
        );
        sh(&repo, &["git", "checkout", "-q", "main"]);
        // A worktree at no branch has nothing of its own: nothing is committed there.
        sh(&wt, &["git", "checkout", "-q", "--detach"]);
        let err = merge(&wt, &repo, "m", "wip", None).unwrap_err();
        assert!(
            err.ends_with("has no branch checked out: nothing there to merge"),
            "{err}"
        );
        assert_eq!(git_out(&wt, &["rev-parse", "HEAD"]), head);
        sh(&wt, &["git", "checkout", "-q", "odnu/agent"]);
        // In the checkout itself, from a clean one: one commit, the agent's files in it.
        sh(&wt, &["git", "add", "-A"]);
        sh(&wt, &["git", "commit", "-qm", "c"]);
        let tip = git_out(&wt, &["rev-parse", "HEAD"]);
        let made = squash_in_checkout(&repo, &tip, None, "squashed").unwrap();
        assert_eq!(made, git_out(&repo, &["rev-parse", "HEAD"]));
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD~1"]), head);
        assert_eq!(fs::read_to_string(repo.join("c.txt")).unwrap(), "c\n");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_second_merge_brings_only_what_came_after_the_first() {
        let (base, repo) = repo_in("again");
        let lines = "1\n2\n3\n4\n5\n6\n7\n8\n";
        fs::write(repo.join("n.txt"), lines).unwrap();
        sh(&repo, &["git", "add", "-A"]);
        sh(&repo, &["git", "commit", "-qm", "numbers"]);
        let wt = ensure(&repo, "agent").unwrap().root;
        fs::write(wt.join("n.txt"), lines.replace("1\n", "one\n")).unwrap();
        let first = merge(&wt, &repo, "first", "wip", None).unwrap();
        // You change what it changed; it changes something else.
        fs::write(repo.join("n.txt"), lines.replace("1\n", "ONE\n")).unwrap();
        sh(&repo, &["git", "commit", "-qam", "mine"]);
        fs::write(
            wt.join("n.txt"),
            lines.replace("1\n", "one\n").replace("8\n", "eight\n"),
        )
        .unwrap();
        let head = git_out(&repo, &["rev-parse", "HEAD"]);
        // From the first merge, only the last line is new: yours stays.
        let second = merge(&wt, &repo, "second", "wip", Some(&first.tip)).unwrap();
        assert_eq!(second.files, 1);
        assert_eq!(
            fs::read_to_string(repo.join("n.txt")).unwrap(),
            lines.replace("1\n", "ONE\n").replace("8\n", "eight\n")
        );
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD~1"]), head, "one commit");
        assert_eq!(
            git_out(&repo, &["rev-list", "--parents", "-n", "1", "HEAD"])
                .split(' ')
                .count(),
            2,
            "one parent"
        );
        // The same from where the branch began: the first line conflicts, and nothing
        // changes.
        sh(&repo, &["git", "reset", "-q", "--hard", &head]);
        let err = merge(&wt, &repo, "second", "wip", None).unwrap_err();
        assert!(err.contains("conflicts in n.txt"), "{err}");
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD"]), head);
        // A tip it doesn't lead to (its branch was rewritten) is left out.
        let err = merge(&wt, &repo, "second", "wip", Some(&head)).unwrap_err();
        assert!(err.contains("conflicts in n.txt"), "{err}");
        // The same in the checkout itself, as with a git older than 2.38.
        let tip = git_out(&wt, &["rev-parse", "HEAD"]);
        let err = squash_in_checkout(&repo, &tip, None, "second").unwrap_err();
        assert!(err.contains("conflicts in n.txt"), "{err}");
        assert_eq!(git_out(&repo, &["status", "--porcelain"]), "");
        let last = last_merged(&repo, &head, &tip, Some(&first.tip));
        assert_eq!(last.as_deref(), Some(first.tip.as_str()));
        squash_in_checkout(&repo, &tip, last.as_deref(), "second").unwrap();
        assert_eq!(
            fs::read_to_string(repo.join("n.txt")).unwrap(),
            lines.replace("1\n", "ONE\n").replace("8\n", "eight\n")
        );
        assert_eq!(git_out(&repo, &["rev-parse", "HEAD~1"]), head, "one commit");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn a_merge_signs_its_commits_when_yours_are_signed() {
        use std::os::unix::fs::PermissionsExt;
        let (base, repo) = repo_in("sign");
        let wt = ensure(&repo, "agent").unwrap().root;
        // A stand-in for gpg that signs anything.
        let gpg = base.join("gpg.sh");
        fs::write(
            &gpg,
            "#!/bin/sh\ncat >/dev/null\necho '[GNUPG:] BEGIN_SIGNING' >&2\n\
             echo '[GNUPG:] SIG_CREATED D 1 8 00 0 X' >&2\n\
             printf -- '-----BEGIN PGP SIGNATURE-----\\n\\nZmFrZQ==\\n-----END PGP SIGNATURE-----\\n'\n",
        )
        .unwrap();
        fs::set_permissions(&gpg, fs::Permissions::from_mode(0o755)).unwrap();
        sh(&repo, &["git", "config", "gpg.format", "openpgp"]);
        sh(
            &repo,
            &["git", "config", "gpg.program", gpg.to_str().unwrap()],
        );
        sh(&repo, &["git", "config", "commit.gpgsign", "true"]);
        fs::write(wt.join("e.txt"), "e\n").unwrap();
        merge(&wt, &repo, "signed", "wip", None).unwrap();
        for (dir, what) in [(&repo, "the squash"), (&wt, "what it left uncommitted")] {
            let raw = git_out(dir, &["cat-file", "commit", "HEAD"]);
            assert!(raw.contains("gpgsig "), "{what} isn't signed:\n{raw}");
        }
        assert_eq!(git_out(&repo, &["log", "-1", "--format=%s"]), "signed");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_worktree_with_work_not_committed_or_merged_stays_and_a_plain_merge_counts() {
        let (base, repo) = repo_in("remove");
        let wt = ensure(&repo, "agent").unwrap().root;
        fs::write(wt.join("d.txt"), "d\n").unwrap();
        let kept = remove_if_merged(&wt, &repo, "odnu/agent", None).unwrap();
        assert_eq!(kept.as_deref(), Some("it has changes not committed"));
        sh(&wt, &["git", "add", "-A"]);
        sh(&wt, &["git", "commit", "-qm", "d"]);
        // Merged into main by hand, the usual way: nothing is lost.
        sh(&repo, &["git", "merge", "-q", "--ff-only", "odnu/agent"]);
        let idle = ensure(&repo, "idle").unwrap().root;
        assert_eq!(remove_if_merged(&wt, &repo, "odnu/agent", None), Ok(None));
        assert!(!wt.exists());
        assert!(idle.exists(), "another one is left as it was");
        assert_eq!(git_out(&repo, &["branch", "--list", "odnu/agent"]), "");
        // A worktree that never changed anything goes too.
        assert_eq!(remove_if_merged(&idle, &repo, "odnu/idle", None), Ok(None));
        assert!(!base.join("app.worktrees").exists());
        assert_eq!(main_checkout(&repo), Some(crate::sys::real(&repo).unwrap()));
        let _ = fs::remove_dir_all(&base);
    }
}
