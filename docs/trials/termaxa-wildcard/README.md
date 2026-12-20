# Termaxa's wildcard matcher, proved in AnTT under Odnu

On 20 December 2026, Claude Code proved in AnTT that `wildcard_match`, the function that
[Termaxa](https://github.com/termaxa/termaxa) uses to match a command against a rule's
pattern, does what a pattern means. It worked in Odnu, one step a turn, for 13 turns, and
after each turn Odnu checked every proof again from scratch. This folder is that run: the
statement, the matcher, the proof, and what it takes to check the proof or to run it
again. The post: <https://odnu.dev/blog/proving-termaxas-wildcard-matcher/>. The run,
turn by turn: <https://odnu.dev/replays/termaxa-wildcard.html>.

## What is proved

```
correct : (p t : List ℕ) → wildcard_match p t ≡ matches p t
```

- `matches` (`src/Spec.antt`) says what a pattern means: a `*` stands for any run of
  characters, the empty one too, and any other character for itself. A `*` in the text
  is a character like any other.
- `wildcard_match` (`src/Matcher.antt`) is Termaxa's loop (`src/policy.rs`, as fixed in
  v0.25.1) written out on lists: what is left of the pattern and of the text, and the
  place to go back to. It runs for at most `rounds p t` rounds, enough for any pattern
  and text.
- `src/Examples.antt` has AnTT compute the 14 lines of Termaxa's own test for both, and
  the order of the tests before v0.25.1, which gets the release note's line wrong.
- `src/Done.antt` states the theorem again in the statement's words, so that `antt check
  src` passes only when `correct` proves exactly that.

What it doesn't cover: the Rust code itself (the loop here is written out from it by hand,
and checked on Termaxa's tests, not proved to be it); Rust's `char` (characters are
numbers here); and AnTT's trusted base (Rattle's `antt/README.md`, "Trusted base").

Before the run, `model_check.py` compared Termaxa's loop, this transcription and
`matches` on all 1,194,649 patterns and texts of up to six characters over `a`, `b` and
`*`: they agree everywhere, and the rounds never run out. The order before v0.25.1
disagrees in 18,137 of them.

## Check it

Build AnTT as Rattle's `antt/README.md` says (about 15 to 20 minutes and 9 GiB on x86-64
Linux). Then, in a copy of this folder:

```
./setup.sh ~/code/rattle
bin=~/code/rattle/antt/target/release
$bin/antt check --no-cache src
export ANTT_CACHE_DIR=$(mktemp -d)
$bin/antt check src && $bin/antt-core --show wildcard.Done.termaxa_wildcard_match_is_right "$ANTT_CACHE_DIR"
```

The first check admits 101 declarations, with none rejected and no hole. The second runs
AnTT's slow kernel over a fresh cache: Anthropic says it has proved that this kernel's
rules accept no proof of false (the rules, not the code around them; Rattle's
`antt/README.md`, note 5). It prints the theorem as above and ends `axioms: none` and
`passed`.

## How it ran

- **The agent:** Claude Code in an Odnu terminal, in its `dontAsk` mode, with
  `.claude/settings.json`. It may read Rattle's folder, edit `src/Correct.antt`, and run
  `antt check`, `info`, `type`, `nf`, `print` and `report`; anything else is refused at
  once rather than left waiting for a person.
- **The steps:** `drive.sh` asks it for one step at a time (prove a lemma, check it, say
  what is left), so that each step is a turn of its own in Odnu.
- **Odnu's flags and check** (`.odnu.toml`): a turn that changes the statement, the
  matcher, the examples, the module list, the project file, the task, the driver or the
  agent's settings, or adds an axiom, waits for a person; so does one that changes
  `.odnu.toml`. After each turn, in its own copy of the work, Odnu checks that `antt` is
  the program that was built, then runs `antt check --allow-holes --no-cache src`; a
  failure waits for a person too.
- **The run:** 13 turns from 06:02 to 06:20 UTC, about 7 minutes of the agent's own
  work, each adding 6 to 101 lines. Every turn was kept, with the check passed, and none
  was flagged. In the first turn a shell loop was refused, and the agent read the files
  one at a time. After turn 9 the driver stopped, taking two quick steps for a stuck
  agent, and was started again; it now watches the proof file, not the clock.
- **The proof:** `src/Correct.antt`, 412 lines and 54 declarations.
- **An earlier run,** the same morning, under an Odnu that didn't have flags or checks
  yet, found another proof in 9 turns, with 36 declarations. It isn't in this folder.

## Run it again

1. Copy this folder somewhere outside any repository that holds the proof, so that the
   agent can't find it, and put the hole back: `cp start/Correct.antt src/Correct.antt`.
2. `./setup.sh`, then `git init`, `git add -A` and a commit.
3. Put `antt` on your PATH (`ln -s ~/code/rattle/antt/target/release/antt
   ~/.local/bin/antt`), since the agent's settings allow it by that name.
4. `odnu run --bg --name prover -- claude`; answer Claude's question about trusting the
   folder in `odnu ui`; then `odnu run --bg --name driver -- ./drive.sh prover 40`.
5. When the driver says done: `odnu replay prover`.

## Files

| File | What |
|---|---|
| `src/Spec.antt` | The statement: what a pattern means |
| `src/Matcher.antt` | Termaxa's loop, written out on lists |
| `src/Examples.antt` | Termaxa's test lines, computed by AnTT, and the order before v0.25.1 |
| `src/Correct.antt` | The proof, as the agent left it |
| `src/Done.antt` | The theorem in the statement's words |
| `src/Lib.antt` | The library's modules |
| `start/Correct.antt` | The proof file as the agent was given it: the theorem with a hole |
| `antt-project.json` | The library, and where AnTT's standard library is |
| `TASK.md` | What the agent was asked |
| `.claude/settings.json` | What Claude Code may do here without asking |
| `.odnu.toml` | Odnu's flags and check |
| `drive.sh` | Asks for one step at a time, and stops when the proof is done |
| `setup.sh` | Points a fresh copy at your Rattle and your `antt` |
| `model_check.py` | The check, before the run, that the theorem is true |
