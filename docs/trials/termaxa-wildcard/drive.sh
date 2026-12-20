#!/bin/sh
# Asks the agent in the Odnu terminal NAME for the proof one step at a time, so that each
# step is a turn of its own: Odnu records it, flags it if it must, and checks every proof
# after it. Stops when `antt check src` passes with no hole left, after STEPS steps, when
# a step runs past an hour (then the agent is still at it: look before sending more), or
# after two steps in a row that leave src/Correct.antt as it was (the agent is likely out
# of usage, or stuck on something that it can't do here).
#
#   ./drive.sh NAME [STEPS]     e.g. ./drive.sh prover 40
#
# Started again on work under way, it asks for the next step rather than the first.
name=${1:?usage: ./drive.sh NAME [STEPS]}
steps=${2:-40}
antt=$HOME/code/rattle/antt/target/release/antt
proof=src/Correct.antt
first="Read TASK.md. Then take the first step: prove one lemma that the proof needs, or fill one hole. Check it with antt, then stop and say in one line what is left."
next="Take the next step on TASK.md: prove one lemma that the proof needs, or fill one hole. Check it with antt, then stop and say in one line what is left."
done_yet() { "$antt" check --no-cache src >/dev/null 2>&1; }
prompt=$first
[ -n "$(git status --porcelain -- "$proof" 2>/dev/null)" ] && prompt=$next
if done_yet; then
  echo "$(date '+%H:%M') done already: antt check src passes"
  exit 0
fi
idle=0
i=1
while [ "$i" -le "$steps" ]; do
  echo "$(date '+%H:%M') step $i"
  before=$(cksum < "$proof")
  if ! odnu send "$name" "$prompt" --wait --timeout 3600 >/dev/null; then
    echo "$(date '+%H:%M') step $i ran past an hour, or the agent is gone: stopping"
    exit 1
  fi
  prompt=$next
  if done_yet; then
    echo "$(date '+%H:%M') done: antt check src passes, after $i steps"
    exit 0
  fi
  if [ "$(cksum < "$proof")" = "$before" ]; then idle=$((idle + 1)); else idle=0; fi
  if [ "$idle" -ge 2 ]; then
    echo "$(date '+%H:%M') two steps in a row left $proof as it was: stopping, look at the agent"
    exit 1
  fi
  i=$((i + 1))
done
echo "$(date '+%H:%M') $steps steps, and not done yet"
