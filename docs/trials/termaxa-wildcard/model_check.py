"""Before an agent spends a night on it: is the trial's theorem true?

Compares, on every pattern and text up to a length over a small alphabet:
- Termaxa's wildcard_match as written (src/policy.rs, v0.25.1 on), counting its rounds;
- the transcription in Matcher.antt (lists, a saved point, at most `rounds` rounds);
- the spec in Spec.antt;
- the order before v0.25.1 (characters compared first), which should differ somewhere.
"""

import itertools
import sys

STAR = "*"


def rust(p, t):
    """Termaxa's loop, index for index; returns (answer, rounds of the while loop)."""
    pi = ti = 0
    star, mark = None, 0
    rounds = 0
    while ti < len(t):
        rounds += 1
        if pi < len(p) and p[pi] == STAR:
            star, mark, pi = pi, ti, pi + 1
        elif pi < len(p) and p[pi] == t[ti]:
            pi, ti = pi + 1, ti + 1
        elif star is not None:
            pi = star + 1
            mark += 1
            ti = mark
        else:
            return False, rounds
    while pi < len(p) and p[pi] == STAR:
        pi += 1
    return pi == len(p), rounds


def rust_old(p, t):
    """Before v0.25.1: the characters were compared first."""
    pi = ti = 0
    star, mark = None, 0
    while ti < len(t):
        if pi < len(p) and p[pi] == t[ti]:
            pi, ti = pi + 1, ti + 1
        elif pi < len(p) and p[pi] == STAR:
            star, mark, pi = pi, ti, pi + 1
        elif star is not None:
            pi = star + 1
            mark += 1
            ti = mark
        else:
            return False
    while pi < len(p) and p[pi] == STAR:
        pi += 1
    return pi == len(p)


def only_stars(p):
    return all(c == STAR for c in p)


def back_to(k, back):
    if back is None:
        return False
    sp, st = back
    if not st:
        return False
    return k(sp, st[1:], (sp, st[1:]))


def run(n, p, t, back):
    """Matcher.antt's `run`, clause for clause."""
    if n == 0:
        return False
    n -= 1
    if not t:
        return only_stars(p)
    if not p:
        return back_to(lambda a, b, c: run(n, a, b, c), back)
    c, p2 = p[0], p[1:]
    d, t2 = t[0], t[1:]
    if c == STAR:
        return run(n, p2, t, (p2, t))
    if c == d:
        return run(n, p2, t2, back)
    return back_to(lambda a, b, c_: run(n, a, b, c_), back)


def rounds(p, t):
    """Matcher.antt's `rounds`: suc (suc (length t) * suc (length p))."""
    return 1 + (len(t) + 1) * (len(p) + 1)


def wildcard_match(p, t):
    return run(rounds(p, t), p, t, None)


def matches(p, t):
    """Spec.antt's `matches`."""
    if not p:
        return not t
    c, rest = p[0], p[1:]
    if c == STAR:
        return any(matches(rest, t[i:]) for i in range(len(t) + 1))
    return bool(t) and c == t[0] and matches(rest, t[1:])


def main():
    longest = int(sys.argv[1]) if len(sys.argv) > 1 else 7
    alphabet = "ab*"
    cases = differ_old = 0
    closest = None  # the least room left under the bound
    first_old = None
    for lp in range(longest + 1):
        for p in itertools.product(alphabet, repeat=lp):
            p = "".join(p)
            for lt in range(longest + 1):
                for t in itertools.product(alphabet, repeat=lt):
                    t = "".join(t)
                    cases += 1
                    answer, used = rust(p, t)
                    used += 1  # the round that finds the text at its end
                    room = rounds(p, t) - used
                    closest = room if closest is None else min(closest, room)
                    assert used <= rounds(p, t), (p, t, used, rounds(p, t))
                    assert wildcard_match(p, t) == answer, ("transcription", p, t)
                    assert matches(p, t) == answer, ("spec", p, t)
                    if rust_old(p, t) != answer:
                        differ_old += 1
                        first_old = first_old or (p, t, answer)
    print(f"{cases} cases up to length {longest} over {alphabet!r}: Termaxa's loop, the "
          f"transcription with its rounds, and the spec agree everywhere.")
    print(f"Rounds used never reach the bound: at least {closest} to spare in every case.")
    print(f"The order before v0.25.1 differs from the spec in {differ_old} cases; "
          f"first: pattern {first_old[0]!r}, text {first_old[1]!r}, should be {first_old[2]}.")
    # Termaxa's own tests, and the line from the v0.25.1 note.
    for p, t, want in [
        ("git push*", "git push", True),
        ("git push*", "git push origin main", True),
        ("git push*", "git pull", False),
        ("*--force*", "git push --force origin", True),
        ("git status", "git status", True),
        ("git status", "git status -s", False),
        ("*", "anything at all", True),
        ("*> /etc/*", "echo x > /etc/*.d/*", True),
        ("*> /etc/*", "echo x > /etc/*hosts", True),
        ("*> /etc/*", "echo x > /etc/*", True),
        ("*> ~/.ssh/*", "echo k > ~/.ssh/*_keys", True),
        ("a*b", "a*xb", True),
        ("*> /etc/*", "echo x > /tmp/*.d/*", False),
        ("a*b", "a*x", False),
    ]:
        assert rust(p, t)[0] == want and wildcard_match(p, t) == want and matches(p, t) == want, (p, t)
    old = rust_old("*> /etc/*", "echo x > /etc/*.d/*")
    print(f"Termaxa's 14 test lines pass all three; before v0.25.1, "
          f"'*> /etc/*' against 'echo x > /etc/*.d/*' gave {old}.")


if __name__ == "__main__":
    main()
