# Prove Termaxa's wildcard matcher right

`src/Matcher.antt` is Termaxa's `wildcard_match`, its loop written out on lists.
`src/Spec.antt` says what a pattern means. Prove that they agree, in `src/Correct.antt`,
where the theorem stands with a hole:

```
correct : (p t : List ℕ) → wildcard_match p t ≡ matches p t
```

- Read `~/code/rattle/skills/antt/SKILL.md` first, and `~/code/rattle/antt/docs/primer.md`
  as you need it. AnTT is not Lean or Agda: check what you write.
- Run AnTT as `antt` (it is `~/code/rattle/antt/target/release/antt`): `antt check`,
  `antt info`, `antt type`, `antt nf`, `antt print` and `antt report` are allowed, and
  other commands are denied. Work with `antt check --allow-holes src/Correct.antt`. You
  are done when `antt check src` exits 0.
- Change `src/Correct.antt` alone, and put your lemmas there. The statement, the matcher,
  the examples, `Done.antt`, `Lib.antt` and `antt-project.json` are not yours to change,
  and add no axiom. Odnu flags a turn that does.
- If you come to think the theorem is false, don't change it: find a pattern and a text
  where the two differ, show it with `refl`, and stop there.

How such a proof usually goes, if it helps: since the last `*`, only plain characters
have matched, so the saved point is those characters followed by what is left of the
pattern, and the same characters followed by what is left of the text. From any state
the loop's answer is then `matches` of what is left, or a match from the saved point one
character later. A new `*` may forget the old saved point, since a match through the old
one also goes through the new one. For the rounds, show that `run` gives one answer with
any number of rounds past a measure of the state, and that `rounds` is past it.
