#!/bin/sh
# A stand-in review command for the tests. It reads a turn on stdin, as Odnu sends
# it, and answers with a verdict: a problem when the diff adds a TODO, else fine,
# naming what the agent was asked.
input=$(cat)
asked=$(printf '%s\n' "$input" | sed -n '/^## What it was asked$/{n;p;q;}')
if printf '%s\n' "$input" | grep -q '^+.*TODO'; then
    echo "VERDICT: problem"
    echo "a TODO was left in, for: $asked"
else
    echo "**VERDICT: ok**"
    echo "looks right for: $asked"
fi
