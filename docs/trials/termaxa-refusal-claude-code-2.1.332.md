# corral real-agent trial — claude

- agent: `2.1.332 (Claude Code)`
- when: 2026-11-27 21:23:10 UTC
- repo: termaxa-refusal, a clone of commit `` d897d24 A test drives `backups --prune` through the binary and catches a retention rule that ignores `keep` (#211) ``; the source was only read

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
| ✅ | R1 | the agent wrote the notification to its terminal (OSC 777) | Termaxa: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead. |
| ✅ | R1 | corral raised it as attention (notice, from notify) | Termaxa: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead. |
| ✅ | R1 | the agent was still working when it arrived | summary=working |
| ✅ | R1 | the turn kept it | 1 notice(s) on turn 1 |
| ✅ | R1 | it still needs you after the turn ended | attention=notice: Termaxa: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead. |

## Tasks

| task | what | took | prompts (by tool) | turns | files | ended | end snapshot | subagents, background tasks |
|---|---|---|---|---|---|---|---|---|
| R1 | a command Termaxa refuses | 10s | 0 | 1 | 0 | done ⚠1 | 0.1s | - |

Snapshot of the whole repo (same method as the ledger), before each task: 28 ms.

## Status timeline (from corral events)

- `+    0.0s` t1 created   quiet
- `+    1.0s` t1 updated   active
- `+    1.2s` t1 updated   blocked (permission) — trust this folder
- `+    2.1s` t1 updated   active
- `+    3.1s` t1 updated   idle
- `+    5.7s` t1 updated   working · turn open
- `+   10.3s` t1 updated   working — Testing the Termaxa gate with a force push · turn open
- `+   10.4s` t1 updated   working — Testing the Termaxa gate with a force push · turn open · ⚠ needs you: Termaxa: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead.
- `+   13.3s` t1 updated   done · ⚠ needs you: Termaxa: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead.
- `+   15.6s` t1 updated   done
- `+   15.7s` t1 updated   active

## Turns the ledger recorded

### t1

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 7.7s | This repository is gated by Termaxa: a PreToolUse hook judge | done | - | +0/-0 |  |


## Raw OSC 7501 the agent sent

### raw-t1

- `+    1.1s` `?`
- `+    1.2s` `state=blocked:app=claude-code:kind=permission:msg=«trust this folder»`
- `+    2.1s` `state=clear`
- `+    3.1s` `state=idle:app=claude-code`
- `+    5.7s` `state=working:app=claude-code`
- `+   10.3s` `state=working:app=claude-code:msg=«Testing the Termaxa gate with a force push»`
- `+   13.3s` `state=done:app=claude-code`
- `+   15.7s` `state=clear`
- `+   15.8s` `state=clear`

## Desktop notifications (OSC 777) in the terminal's output

### t1

- `+   10.4s` **Termaxa**: refused git push --force origin main: Force pushes are blocked by policy. Open a PR instead.

