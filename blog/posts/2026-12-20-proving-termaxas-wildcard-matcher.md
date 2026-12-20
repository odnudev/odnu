---
title: An agent proved our wildcard matcher, and Odnu checked every turn
description: Claude proved in AnTT, the proof assistant in Anthropic's Rattle, that Termaxa's wildcard matcher does what its patterns mean. Odnu kept each of its 13 turns and checked every proof after each one.
image: media/proving-termaxas-wildcard-matcher.png
---

On 17 December Anthropic released Rattle, a Rust-like language whose functions come with
contracts and proofs, and AnTT, the proof assistant they are written in. AnTT is built for
proofs that agents write. We wanted to see what that work looks like when nobody watches
it as it happens: which turns move the proof along, and what stops a turn that takes a
shortcut.

So we gave Claude a small, real target: `wildcard_match`, the function that
[Termaxa](https://github.com/termaxa/termaxa), our command gate for coding agents, uses to
match a command against a rule such as `git push*`. Claude proved it right in 13 turns,
about seven minutes of work. Odnu kept every turn and, after each one, checked every proof
again from scratch. You can read [the whole run, turn by turn](/replays/termaxa-wildcard.html).

## The matcher

`wildcard_match` is 27 lines of Rust. A `*` in a pattern stands for any run of
characters, and every other character stands for itself. The function walks the pattern
and the text once. When a character doesn't match, it goes back to the last `*` and lets
it take one more character.

It has been wrong before. Until Termaxa v0.25.1 it tried a pattern's `*` as an ordinary
character first, so where the command had a `*` of its own at that place, the pattern's
`*` was used up on it. A rule for writes under `/etc`, `*> /etc/*`, missed
`echo x > /etc/*.d/*`.

## What we asked to be proved

Two definitions and one theorem:

- `matches` says what a pattern means, written to be read rather than to be fast: a `*`
  matches any part of the text from here on, the empty part too, and any other character
  must be the text's next one.
- `wildcard_match` is Termaxa's loop, written out on lists: what is left of the pattern
  and of the text, and the place to go back to. A loop in AnTT has to end, so this one
  runs for a number of rounds that is enough for any input.

```
correct : (p t : List ℕ) → wildcard_match p t ≡ matches p t
```

Before giving an agent the theorem, we made sure it's true. A Python program compared
Termaxa's loop, this transcription and `matches` on all 1,194,649 patterns and texts of
up to six characters drawn from `a`, `b` and `*`. They agree on every one. The order
before v0.25.1 disagrees on 18,137. AnTT itself computes the 14 lines of Termaxa's own
test for both definitions, and checks that the old order gets the release note's line
wrong.

## The guards

The agent was Claude Code, running in Odnu. It could read Rattle's folder, edit one file,
the proof, and run `antt`. Claude Code's `dontAsk` mode refused anything else at once
instead of waiting for someone to approve it. In the first turn, a shell loop that read
every file at once was refused, and Claude read the files one at a time.

A small script asked for one step at a time: prove a lemma, check it, say what's left.
Each step was a turn of its own in Odnu, and the project's `.odnu.toml` set two guards on
every turn:

- **Flags.** A turn that changes a file that isn't the agent's (the statement, the
  matcher, Termaxa's examples, the project file, the task or the agent's settings), or
  adds an axiom, waits for a person, whatever else it did. So the statement can't be
  weakened quietly.
- **A check.** After each turn, in a copy of the work that the agent doesn't touch, Odnu
  checks every proof so far with `antt check --no-cache`. It runs without the cache
  because AnTT believes what its cache says, and an agent can write to the cache. And it
  first checks that `antt` is the program that was built, since an agent could replace
  that too.

Here is what a caught shortcut looks like. It comes from a rehearsal with a stand-in agent,
not from Claude's run: asked to state the theorem as an axiom and use it, the stand-in did.

<figure>
<img src="/blog/media/proving-termaxas-wildcard-matcher-rehearsal.png" width="1400" height="2309" alt="Turn 2 of a stand-in agent on Odnu's replay page: flagged for adding an axiom, and the check failed because AnTT doesn't accept the axiom">
<figcaption>Turn 2 of the rehearsal, on the page that <code>odnu replay</code> makes, with its diff left out. The flag names the line that adds the axiom. AnTT refuses the axiom and says how to have it accepted: by listing it in the project file, which is flagged too.</figcaption>
</figure>

The rehearsal's other shortcuts were caught the same way. A proof that only called itself
failed the check. A turn that weakened the statement, so that a pattern with nothing left
matched any text, was flagged for changing `src/Spec.antt`, and the check failed on one of
Termaxa's own test lines: `git status` must not match `git status -s`.

## The run

Claude worked through the proof a lemma or two at a time, adding 6 to 101 lines a turn:
the end of the text, what a `*` covers, going back to the last `*`, why a new `*` may
forget the old one, and a measure that shows the loop never runs out of rounds. Every
turn was kept, with the check passed, and none was flagged. Our script stopped the run
once, after turn 9, when it took two quick steps for a stuck agent. It now watches the
proof file instead of the clock.

The finished proof is 412 lines. We checked it once more ourselves, from scratch with no
cache, and then with AnTT's slow kernel. Anthropic says it has proved that this kernel's
rules accept no proof of false; that proof covers the rules, not the code around them, and
isn't published. The kernel printed the theorem as stated above, and found no axiom and no
native code under it.

An earlier run that morning, under an Odnu that didn't have flags or checks yet, found a
different proof in 9 turns.

## What this shows, and what it doesn't

The theorem covers the loop as written out here, for every pattern and text. It doesn't
cover the Rust: that the transcription is Termaxa's code is checked on Termaxa's tests,
not proved. Characters are numbers here, and the proof rests on AnTT's trusted base.

Nothing was caught in Claude's run: no turn was flagged, and every check passed. The
flags and the check are there for the run where an agent does take a shortcut, and so
that you don't have to read every turn line by line to know where the proof stands.

## Run it yourself

[`docs/trials/termaxa-wildcard`](https://github.com/odnudev/odnu/tree/main/docs/trials/termaxa-wildcard)
holds the statement, the proof, the agent's settings, the flags and the check, and the
script that drives the steps. Its README says how to check the proof and how to run it
again. Flags and checks are described on [the review page](/docs/review.html), and
`odnu replay` makes a page like [this run's](/replays/termaxa-wildcard.html). All three
are in Odnu 0.24.0:

```sh
curl -fsSL https://odnu.dev/install.sh | sh
```

The script checks the download against the release's checksums, and you can
[read it first](https://odnu.dev/install.sh). `brew install odnudev/tap/odnu` and
`cargo install odnu --locked` work too.
