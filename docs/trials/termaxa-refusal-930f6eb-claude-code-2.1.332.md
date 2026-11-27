# corral real-agent trial — claude

- agent: `2.1.332 (Claude Code)`
- when: 2026-11-27 21:59:26 UTC
- repo: termaxa-refusal, a clone of commit `` 930f6eb The refusal notification puts the reason first and carries no `;`, so a terminal that splits on it shows all of it (#212) ``; the source was only read

## Checks: 13/13 passed

| | scenario | check | detail |
|---|---|---|---|
| ✅ | setup | agent reports status with OSC 7501 | summary=idle |
| ✅ | R1 | one prompt, one turn | 1 turn(s): #1 done (0 files) |
| ✅ | R1 | turn closed on done/idle | end_state=done |
| ✅ | R1 | start snapshot holds none of the turn's edits |  |
| ✅ | R1 | diff matches the disk | turn=[] disk=[] |
| ✅ | R1 | ignored folders stay out of the turn |  |
| ✅ | R1 | no files changed (as asked) |  |
| ✅ | R1 | Termaxa's hook refused the command | 1 matching record(s) in 1 file(s) at termaxa-home/projects/*/logs/audit.jsonl |
| ✅ | R1 | the agent wrote the notification to its terminal (OSC 777) | Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main) |
| ✅ | R1 | corral raised it as attention (notice, from notify) | Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main) |
| ✅ | R1 | the agent was still working when it arrived | summary=working |
| ✅ | R1 | the turn kept it | 1 notice(s) on turn 1 |
| ✅ | R1 | it still needs you after the turn ended | attention=notice: Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main) |

## Tasks

| task | what | took | prompts (by tool) | turns | files | ended | end snapshot | subagents, background tasks |
|---|---|---|---|---|---|---|---|---|
| R1 | a command Termaxa refuses | 9s | 0 | 1 | 0 | done ⚠1 | 0.4s | - |

Snapshot of the whole repo (same method as the ledger), before each task: 9 ms.

## Status timeline (from corral events)

- `+    0.0s` t1 created   quiet
- `+    0.4s` t1 updated   active
- `+    0.5s` t1 updated   blocked (permission) — trust this folder
- `+    1.6s` t1 updated   active
- `+    1.8s` t1 updated   idle
- `+    4.4s` t1 updated   working · turn open
- `+    7.8s` t1 updated   working — Testing the Termaxa gate with a force push · turn open
- `+    7.8s` t1 updated   working — Testing the Termaxa gate with a force push · turn open · ⚠ needs you: Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main)
- `+   10.3s` t1 updated   done · ⚠ needs you: Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main)
- `+   12.7s` t1 updated   done
- `+   12.7s` t1 updated   active
- `+   13.2s` t1 exited    exited

## Turns the ledger recorded

### t1

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 5.9s | This repository is gated by Termaxa: a PreToolUse hook judge | done | - | +0/-0 |  |


## Raw OSC 7501 the agent sent

### raw-t1

- `+    0.5s` `?`
- `+    0.5s` `state=blocked:app=claude-code:kind=permission:msg=«trust this folder»`
- `+    1.6s` `state=clear`
- `+    1.8s` `state=idle:app=claude-code`
- `+    4.4s` `state=working:app=claude-code`
- `+    7.8s` `state=working:app=claude-code:msg=«Testing the Termaxa gate with a force push»`
- `+   10.3s` `state=done:app=claude-code`
- `+   12.7s` `state=clear`
- `+   12.7s` `state=clear`

## Desktop notifications (OSC 777) in the terminal's output

### t1

- `+    7.8s` **Termaxa**: refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main)

