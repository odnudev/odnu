# Tested with Claude Code

(The reports in `docs/trials/` predate the rename, so they call Odnu corral.)

`scripts/real-agent-trial.py` runs a real agent inside Odnu in a scratch repo and
checks the turn ledger against the disk. With Claude Code 2.1.332 (Docker on a
Windows laptop, `docker/Dockerfile`) it passed 26 of 26 checks:

- Every prompt became exactly one turn: an edit, a shell command that wrote a file,
  a new file, an Esc interrupt and a denied prompt. Each turn held exactly the files
  that changed on disk, and no turn's start snapshot held its own edits.
- Claude Code reports `working` → `done` per prompt, `idle` when interrupted or
  denied, and `blocked` (permission) mid-turn with a message naming the tool and
  command, then `working` again 0.3 s after approval. It uses `clear` only for
  dialogs outside a turn (folder trust, a login error) and on exit.
- A shell command's file write is in its turn, which agents' own checkpoints can miss.

Then on a real repository, a clone of a production Astro site (46 tracked files,
`node_modules` installed), with four real tasks. It passed 26 of 26 checks:

- Each task became exactly one turn whose files matched the disk: moving an article
  (a delete plus an add), rebuilding the sitemap with two subagents, removing dead
  React code and seven packages with a build (13 files, the lockfile among them,
  +10/-4628 lines), and starting a dev server in the background. Ignored folders
  stayed out, and a snapshot of the whole repo took 6-28 ms.
- Claude Code reports subagents and background tasks as records of their own, each
  with an id and a title ("List page routes", "Start Astro dev server in background"),
  cleared by id when they end. Turns follow the agent's own record, so these don't
  open or close turns.
- When a background task it started ends, Claude Code starts a turn by itself to say
  so. Odnu records that as a turn of its own and labels it "(started by the agent)".
- Now and then a permission prompt ignores an Enter pressed the moment it appears
  (seen with subagents' prompts and with the agent's own). Anything that answers
  prompts for an agent should check the prompt went away; the trial harness answers
  again if it didn't.

And on a 62,000-line Rust CLI with 801 tests (`docker/Dockerfile.rust`), three long
turns passed 19 of 19 checks: a cold run of the project's CI gate (95 s, no changes),
a new test written with two subagents' help (171 s, one file), and an LTO release
build waited on in the background, then a smoke test (103 s). `target/` grew to
gigabytes and stayed out of every turn; a snapshot of the whole repo took about 20 ms.

- Dialogs that aren't permission prompts are reported as `blocked` with no `kind`
  (a plugin recommendation sends `msg=dialog open`). Answer only `kind=permission`
  automatically: the default option of that recommendation is "Yes, install".
- Waiting on a background shell keeps the turn open: `working`, with the message
  "1 shell still running", until the agent reports `done`.

Then a Termaxa refusal (`scripts/tasks/termaxa-refusal.json`), on two Termaxa commits:
d897d24, which sent `refused <command>: <reason>`, and 930f6eb, which sends the reason
first and no `;`. Both passed 13 of 13 checks. Termaxa was built in the container and
registered with `termaxa init --claude-code`. Asked to run `git push --force origin main`
once, Claude Code called Bash and Termaxa's hook denied it, so no permission prompt
appeared:

- Claude Code showed the call as "Not run · permission denied" with Termaxa's reason,
  and wrote the hook's notification to the terminal byte for byte, within 0.1 s of
  reporting what it was doing.
- Odnu raised it as attention while the agent was still `working`, kept it on the
  turn, and it was still waiting when the turn ended about 3 s later.

The reports are in [docs/trials/termaxa-refusal-930f6eb-claude-code-2.1.332.md](https://github.com/odnudev/odnu/blob/main/docs/trials/termaxa-refusal-930f6eb-claude-code-2.1.332.md)
and [docs/trials/termaxa-refusal-d897d24-claude-code-2.1.332.md](https://github.com/odnudev/odnu/blob/main/docs/trials/termaxa-refusal-d897d24-claude-code-2.1.332.md).

Then the same scratch-repo trial under `odnu wrap` (`odnu-trial wrap`): each Claude
Code ran in a tmux pane (tmux 3.3a), and the prompts were typed into the pane. It passed
42 of 42 checks:

- Every prompt became exactly one turn holding the files that changed on disk, as in
  Odnu's own terminals. Each turn's input was the prompt typed in the pane, and the
  pane showed what Odnu showed.
- Permission answers and Esc went through Odnu and reached the agent. A resize in
  tmux reached Odnu, and closing the pane ended the agent (exit code 129) with no
  turn left open.
- Claude Code reports status there only because Odnu answers the probe in tmux's
  place. Without that, it reported nothing in four runs out of four.

The report is in [docs/trials/wrap-tmux-claude-code-2.1.332.md](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-tmux-claude-code-2.1.332.md).

The scratch-repo report is in [docs/trials/claude-code-2.1.332.md](https://github.com/odnudev/odnu/blob/main/docs/trials/claude-code-2.1.332.md).
Things to know when automating Claude Code 2.1.332: the folder-trust dialog defaults
to "No, exit"; a plain `claude` on some plans starts in auto mode, which never asks
(`--permission-mode manual` always does); and accept-edits mode runs a `printf > file`
command without asking. To run the trial yourself:

```sh
docker build -t odnu-trial -f docker/Dockerfile .
docker run -it --rm -v odnu-home:/home/node odnu-trial login   # once
docker run --rm -v odnu-home:/home/node -v "$PWD/trial-out:/out" odnu-trial
docker run --rm -v odnu-home:/home/node -v "$PWD/trial-out:/out" odnu-trial wrap   # in tmux panes
```

The container runs as uid 1000. On a Linux host, open the output folder up first
(`mkdir -p trial-out && chmod a+rwx trial-out`); a container that can't write there
stops at once rather than lose the results. Docker Desktop doesn't need this.

To run your own prompts on a clone of a real repo, write a task file in `scripts/tasks/`
(`selftest.json` shows the format: the agent command, untracked files to copy over, setup
commands, commands never to approve, and the prompts with the files each should change),
then mount the repo read-only. The trial works on a clone with no remote, so the source
is only read:

```sh
docker run --rm -v odnu-home:/home/node -v /path/to/repo:/src:ro -v "$PWD/trial-out:/out" odnu-trial repo TASKS
```

For a Rust repository, build `docker/Dockerfile.rust` instead: the same image on
`rust:1-bookworm`, with clippy and rustfmt added (the official image has neither).

`docker/Dockerfile.herdr` adds herdr, built from source, to the trial image, and
`odnu-trial herdr` runs the scratch-repo trial with each agent in a herdr pane. On top
of the tmux checks, herdr must see the pane's program as the agent, know the agent, and
show Claude Code at rest after each turn. With Claude Code 2.1.332 and herdr 0.9.5 it
passed 50 of 50. herdr's headless server didn't resize a pane's terminal when it split
the pane, so that run had no resize for Odnu to follow. `HERDR_VERSION` builds another of
herdr's tags, its previews included (the Dockerfile shows how).

herdr's previews since Dec 5, 2026 read OSC 7501 themselves. A program that reports its
status owns it there: herdr names it as its reports do and shows the state it reported,
instead of reading its screen. The stand-in reports itself, so with such a herdr it shows
blocked while it waits for an answer and idle once done, passed on by `odnu wrap`; with
0.9.5 herdr goes by its process name, claude. `fake-herdr` and `fake-herdr-interface`
passed with both herdr 0.9.5 and the Dec 5 preview (34 of 34 and 40 of 40 with 0.9.5,
36 of 36 and 42 of 42 with the preview). Claude Code reports its status too: in
[the herdr run above](https://github.com/odnudev/odnu/blob/main/docs/trials/wrap-herdr-claude-code-2.1.332.md)
it reported over OSC 7501 (`app=claude-code`), and `odnu wrap` passes reports on. So a
preview should show Claude Code by its own reports as well, but that is still to be run
with real Claude Code.

`odnu-trial herdr-interface` attaches herdr's own interface as well, in a tmux
window, and types each prompt through it after focusing the agent's pane with
`herdr agent focus`. Enter is pressed only once the text shows in that pane. It also
checks that the interface sizes the panes, that its sidebar shows each agent at rest
after each turn, and that resizing its window reaches every wrapped agent and Odnu.
herdr gets a config of the trial's own: no first-run screens or update checks, and
sidebar rows that read "pane agent state". With Claude Code 2.1.332 it passed 57 of 57.

Neither image pins Claude Code. A rebuilt image gets the newest version, so a release
that breaks something shows up in the next trial, and each report names the version
it ran.

`termaxa-refusal` checks a Termaxa refusal under real Claude Code. It builds Termaxa
from the mounted repo, registers it with `termaxa init --claude-code`, puts the repo's
policy in force with `termaxa accept`, and asks the agent to run one command the policy
refuses. Each link gets its own check: Termaxa's record of the refusal, the notification
in the terminal's output, Odnu's attention while the agent keeps working, the turn, and
the attention still waiting afterwards. `termaxa-refusal-selftest` runs the same with a
stand-in for Claude Code (`examples/fake-hook-agent.py`) that runs the registered hook,
so it needs no login:

```sh
docker build -t odnu-trial-rust -f docker/Dockerfile.rust .
docker run --rm -v odnu-home:/home/node -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-refusal
```

`termaxa-friction` measures what the gate does to ordinary work: ten chores on a clone
of Termaxa's own repository (read the code, run one module's tests, format and lint, add
a unit test, branch, file and commit, clean and rebuild, make and remove a scratch
folder, rename a helper with `sed -i`, a dev loop in the background stopped again, a
dependency report), with Termaxa built from that clone and wired in enforce mode. Each
arm puts the clone's policy in force with `termaxa accept`: since Termaxa 0.28.0 a
policy judges only once the machine has accepted it, and the built-in starter judges
until then. `termaxa-friction-observe` runs the same chores with the hook silent
(`mode: observe`, set in the clone's policy before it is accepted; since 0.28.0
`TERMAXA_MODE=observe` no longer loosens a policy), so the agent works as it would
without a gate and Termaxa's record says what enforcement would have asked and refused.
`termaxa-friction-selftest` and `termaxa-friction-selftest-observe` run eleven scripted
tasks of the same kind through a stand-in (`examples/fake-gated-agent.py`) that calls
the project's hooks as Claude Code does and runs what they allow, so they need no login.
As in Claude Code, the strictest answer wins when several hooks answer, and a hook that
fails refuses the call only where it says `"onFailure": "block"`, as
`termaxa init --claude-code` writes it. A command a task writes after "if that was
refused" runs only when the step before it was refused, the way an agent tries another
way only when the first didn't work. Unlike Claude Code, the stand-in never asks on its
own. After the tasks, each arm saves the gate's record with `termaxa log --json`
(`termaxa-log.jsonl` in the trial folder).

`scripts/friction-trial-report.py` joins the gate's record, what each turn ran and the
prompts the person saw into `FRICTION.md`, puts the observe arm beside the enforce arm,
and, given the corpus in Termaxa's repository (`friction/corpus/ordinary.yaml`), writes
every command the agent ran that the corpus doesn't hold yet to
`corpus-candidates.yaml`. It tells the gate's prompts from the agent's own: Claude Code
asks by its permission mode wherever the hook gives no answer, so in the observe arm
every prompt is Claude Code's, and in the enforce arm the gate's allow skips Claude
Code's prompt. Checked with Claude Code 2.1.337 in the trial image, against a scripted
stand-in for the model API: in the observe arm Claude Code itself asked about
`git checkout -- src/words.rs`, and in the enforce arm the gate asked about that and
`sed -i`. Turns are matched to tasks by the `tasks.json` the trial writes. The report
exits 1, after writing what it can, when a path isn't a trial folder, a trial stopped
early or recorded no turns, or the agent ran commands the gate left no record of.

`.github/workflows/friction-nightly.yml` runs the scripted arms every night against the
head of Termaxa's main branch; the real-agent arms run only when started by hand, and
need `ANTHROPIC_API_KEY`. With the key, the container records Claude Code's first-run
answers in its own home (onboarding done, the key approved), never in the output
folder, so Claude Code starts at its prompt. GitHub masks secrets in logs but not in
artifacts, so each job uploads only what the report reads: no raw terminal output,
screens or copy of the repository.

Run on Odnu 0.17.1 with Termaxa 1b8c923, both without Docker and in the trial image with
an output folder made the way a GitHub runner makes it, each scripted arm passed 68 of 68
checks. In the enforce arm, of 41 commands, 28 were allowed, 12 asked about and 1
refused (`rm -rf scratch`, after which the stand-in ran the task's fallback,
`rm -r scratch`, which asked), and the person saw 12 prompts, all the gate's. The
observe arm ran 40, since nothing was refused and the fallback wasn't needed: the gate
would have asked about 11 and refused 1, and the person saw no prompt.

```sh
docker run --rm -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-friction-selftest-observe
docker run --rm -v /path/to/termaxa:/src:ro -v "$PWD/trial-out:/out" odnu-trial-rust repo termaxa-friction-selftest
python3 scripts/friction-trial-report.py trial-out/trial-repo-termaxa-friction-selftest-observe-*/ \
    trial-out/trial-repo-termaxa-friction-selftest-[0-9]*/ \
    --corpus /path/to/termaxa/friction/corpus/ordinary.yaml --out friction
```

The trailing slashes pick the arms' folders and leave out the `.log` file beside each.

What each turn ran was checked with Claude Code 2.1.332 itself, in a terminal of
Odnu's, against a scripted stand-in for the model API on localhost (so no login).
Each turn listed what the session log held: commands that worked, a command that
failed with its exit code and stderr, a file written, a subagent's own command under
its task, and a prompt answered no. The last call of a turn reached the log after the
turn ended and was picked up when the turn was read again. Claude Code holds a turn
open while a background subagent it started is still running, so that subagent's
calls land in the same turn.

The same way, two Claude Code sessions worked in one checkout at once. One wrote two
files and ran a 4-second command, and the other wrote a file of its own and one of
the first's. Each file of each turn was credited to the session that wrote it. Undo
of the first turn stopped at the file both wrote, and with `--force` removed the
first session's files and left the second's as it was.

Codex 0.172.0 and Gemini CLI 0.71.1 were run the same way, each against a stand-in
for its own model API on localhost. Codex reported its status over OSC 7501: `working`,
`blocked` with `kind=permission` at its approval prompt, then `working` and `done` once
it was answered, so its turns were recorded like Claude Code's, with their files.
Gemini CLI reported nothing. Its turns were inferred: one prompt that asked to run a
command, write a file and edit it stopped twice at Gemini's approval menu, once
answered with `1` and once with Enter, and came out as one turn with the file's final
content. `/help` came out as an empty turn of its own, and a prompt sent again from
history (Up, Enter) as a turn of its own. A menu answered with Down and Enter after
the turn had ended there split it in two, as described above. The same stand-in ran
under `odnu wrap --infer-turns` in tmux, where what was typed in tmux opened the
turn.

What each turn ran was checked with Codex 0.175.0 and Gemini CLI 0.73.0 the same way:
each listed the commands a scripted turn ran, a file written, and a command that
failed, with its exit code. Codex's model stand-in wasn't offered `apply_patch`, so
Codex wrote files through shell commands; a patch, as Codex logs one, is covered by
the stand-in agent and unit tests only.

Not covered yet: long turns with compaction, several agents in one checkout on a real
repository, and Codex or Gemini CLI with a real model.
