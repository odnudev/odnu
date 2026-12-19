# A worktree for each agent

Agents in one checkout share its files: each one's turns can show the other's
changes, and undoing one can take back the other's work. `--worktree` starts an agent
in a checkout of its own, a git worktree beside the repository:

```console
~/code/app$ odnu run --worktree -- claude
claude t1 works in a worktree of its own: /home/me/code/app.worktrees/claude, on the new branch odnu/claude from 1a2b3c4.
~/code/app$ odnu run --worktree=docs -- codex
codex t2 works in a worktree of its own: /home/me/code/app.worktrees/docs, on the new branch odnu/docs from 1a2b3c4.
```

`odnu wrap --worktree -- claude` does the same for an agent in a tmux or herdr pane:
the wrapper starts it in its worktree, and says where. Where no worktree can be made,
or no server reached to make it, nothing runs, rather than run in the checkout.

- **Beside the repository, on a branch of its own:** `REPO.worktrees/NAME`, on the
  branch `odnu/NAME`, from the commit checked out. What isn't committed isn't in it,
  and `odnu run` says so. NAME is the terminal's name unless you give one.
- **Found again.** A worktree of that name made before is used as it is, with its
  branch and what is in it, so an agent can come back to its work. A folder of that
  name that isn't one of the repository's worktrees is refused.
- **The same place inside it.** The agent starts in the folder you were in, inside
  the worktree (or the nearest folder above it there, as git keeps no empty folder).
  Its turns are recorded and saved there like in any checkout. Its pane's title
  shows the branch, and `odnu get` its `worktree`.
- **Nothing from the repository runs** to make it: git hooks are off for that.
- **An agent started where another works is told.** Without `--worktree`, `odnu run`
  names the agents already working in that checkout (Claude Code, Codex, Gemini CLI
  and other agents it knows by name, and any program that reports its status; a
  shell or a dev server doesn't count).

Once an agent's turns there are kept and none is open, its project's line says `1 to
merge`, and its terminal "ready to merge" under its name, until a merge takes that
work in. `odnu merge` brings an agent's work back as one commit on your branch (in the
TUI, Ctrl-b `M` on its terminal, or `M` on its card on the board):

```console
~/code/app$ odnu merge claude
What t1 left uncommitted is committed on odnu/claude first.
odnu/claude merged into main as 4d5e6f7: 3 files.
Its worktree and branch stay while it works on; odnu rm t1 removes them, once merged.
```

- **One commit, on the branch you started it from.** What the agent did on its
  branch since the last merge is squashed into one new commit on the branch checked
  out where you ran `odnu run`. What it left uncommitted is committed on its branch
  first. The message is the first prompt since the last merge, then where it came
  from and, for more than one turn, each one's prompt; `-m` gives your own. Commits
  are signed when yours are (`commit.gpgsign`), and git hooks don't run.
- **Again later, only what is new.** The agent can work on, and the next merge brings
  what came after the last one. What you changed in the meantime in its earlier work
  doesn't conflict with it, unless its new work changes the same lines.
- **Nothing changes unless it merges cleanly.** A conflict names the files, to merge
  yourself. What you have uncommitted in your checkout stays, unless the commit
  changes the same files, and then nothing moves. With a git older than 2.38 the
  squash is done in your checkout itself, so there it needs nothing uncommitted.
- **Between turns.** It is refused while the agent's turn is open: merge once it
  ends. The reviewer's worktree holds copies of other agents' turns, so it has
  nothing to merge.
- **It goes with its terminal, once merged.** `odnu rm` removes the worktree and its
  branch when nothing in them would be lost: nothing uncommitted, and its work
  merged, by `odnu merge` or by hand. Otherwise both stay, and `odnu rm` says why and
  how to remove it: `git -C PATH worktree remove .`, which refuses while anything in
  it isn't committed. So does one that another terminal is in.
