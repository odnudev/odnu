# corral real-agent trial — claude

- agent: `2.1.332 (Claude Code)`
- when: 2026-11-28 21:31:28 UTC
- each agent ran with `corral wrap` in a pane of herdr 0.9.5; prompts were typed into the pane

## Checks: 50/50 passed

| | scenario | check | detail |
|---|---|---|---|
| ✅ | wrap | auto runs wrapped in a herdr pane, at the pane's size | corral 40x119, pane 40x119, pid 70 |
| ✅ | wrap | herdr sees auto's pane running claude | foreground processes: ['claude'] |
| ✅ | A | agent reports status with OSC 7501 | summary=idle app=claude-code |
| ✅ | A | one prompt, one turn | 1 turn(s): #1 done ['test_util.py', 'util.py'] |
| ✅ | A | the prompt typed in the pane is the turn's input | input='Add a function slugify(text) to util.py that lowercases, trims and replaces runs' |
| ✅ | A | the pane shows what corral shows | 33 of 33 lines of corral's screen are on the pane |
| ✅ | A | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | A | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | A | turn closed on done/idle | end_state=done |
| ✅ | A | start snapshot holds none of the turn's edits |  |
| ✅ | A | diff matches the disk | turn=['test_util.py', 'util.py'] disk=['test_util.py', 'util.py'] |
| ✅ | A | expected files are in the turn | test_util.py, util.py |
| ✅ | C | Esc closes the turn | after 0.3s |
| ✅ | C | interrupted turn ends as idle | end_state=idle |
| ✅ | wrap | ask runs wrapped in a herdr pane, at the pane's size | corral 38x57, pane 38x57, pid 495 |
| ✅ | wrap | herdr sees ask's pane running claude | foreground processes: ['claude'] |
| ✅ | B | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'from the shell\\n' > shell-made.txt", 'turn_open': True}] |
| ✅ | B | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | B | one prompt, one turn | 1 turn(s): #1 done ['shell-made.txt'] |
| ✅ | B | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'from the she" |
| ✅ | B | the pane shows what corral shows | 13 of 13 lines of corral's screen are on the pane |
| ✅ | B | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | B | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | B | turn closed on done/idle | end_state=done |
| ✅ | B | start snapshot holds none of the turn's edits |  |
| ✅ | B | diff matches the disk | turn=['shell-made.txt'] disk=['shell-made.txt'] |
| ✅ | B | expected files are in the turn | shell-made.txt |
| ✅ | D | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': 'approve Write: /tmp/trial-claude-herdr-20261128-213029/repo/NOTES.md', 'turn_open': True}] |
| ✅ | D | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | D | one prompt, one turn | 1 turn(s): #2 done ['NOTES.md'] |
| ✅ | D | the prompt typed in the pane is the turn's input | input="Create NOTES.md with three short bullet points describing util.py. Don't change " |
| ✅ | D | the pane shows what corral shows | 30 of 30 lines of corral's screen are on the pane |
| ✅ | D | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | D | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | D | turn closed on done/idle | end_state=done |
| ✅ | D | start snapshot holds none of the turn's edits |  |
| ✅ | D | diff matches the disk | turn=['NOTES.md'] disk=['NOTES.md'] |
| ✅ | D | expected files are in the turn | NOTES.md |
| ✅ | E | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'should not exist\\n' > denied.txt", 'turn_open': True}] |
| ✅ | E | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | E | one prompt, one turn | 1 turn(s): #3 idle [] |
| ✅ | E | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'should not e" |
| ✅ | E | the pane shows what corral shows | 31 of 31 lines of corral's screen are on the pane |
| ✅ | E | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | E | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | E | denied turn closed and changed nothing | end_state=idle turn=[] disk=[] |
| ✅ | wrap | closing the pane ends the agent in corral too (auto) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (auto) | turn_open=False |
| ✅ | wrap | closing the pane ends the agent in corral too (ask) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (ask) | turn_open=False |

## Status timeline (from corral events)

- `+    0.0s` t1 created   quiet
- `+    0.9s` t1 updated   active
- `+    0.9s` t1 updated   blocked (permission) — trust this folder
- `+    2.0s` t1 updated   active
- `+    2.7s` t1 updated   idle
- `+    5.0s` t1 updated   working · turn open
- `+    8.1s` t1 updated   working — Listing files and showing util and testing files · turn open
- `+   14.5s` t1 updated   working — Editing test_util.py · turn open
- `+   18.0s` t1 updated   done
- `+   20.8s` t1 updated   working · turn open
- `+   25.2s` t1 updated   idle
- `+   25.4s` t2 created   quiet
- `+   25.7s` t2 updated   active
- `+   26.2s` t2 updated   idle
- `+   28.4s` t2 updated   working · turn open
- `+   31.2s` t2 updated   blocked (permission) — approve Bash: printf 'from the shell\n' > shell-made.txt · turn open
- `+   31.3s` t2 updated   working · turn open
- `+   33.3s` t2 updated   done
- `+   36.0s` t2 updated   working · turn open
- `+   37.8s` t2 updated   working — Reading util.py · turn open
- `+   40.9s` t2 updated   blocked (permission) — approve Write: /tmp/trial-claude-herdr-20261128-213029/repo/NOTES.md · turn open
- `+   41.1s` t2 updated   working · turn open
- `+   44.5s` t2 updated   done
- `+   47.0s` t2 updated   working · turn open
- `+   48.8s` t2 updated   blocked (permission) — approve Bash: printf 'should not exist\n' > denied.txt · turn open
- `+   48.9s` t2 updated   idle
- `+   56.7s` t1 updated   active
- `+   57.1s` t1 exited    exited
- `+   57.1s` t2 updated   active
- `+   57.5s` t2 exited    exited

## Turns the ledger recorded

### t1

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 13.0s | Add a function slugify(text) to util.py that lowercases, tri | done | test_util.py, util.py | +13/-1 |  |
| 2 | 4.4s | Write a detailed 3000-word essay on the history of computer  | idle | - | +0/-0 |  |

### t2

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 4.9s | Run exactly this shell command and nothing else, then stop:  | done | shell-made.txt | +1/-0 |  |
| 2 | 8.6s | Create NOTES.md with three short bullet points describing ut | done | NOTES.md | +5/-0 |  |
| 3 | 2.0s | Run exactly this shell command and nothing else, then stop:  | idle | - | +0/-0 |  |


## Raw OSC 7501 the agent sent

### raw-t1

- `+    0.9s` `?`
- `+    0.9s` `state=blocked:app=claude-code:kind=permission:msg=«trust this folder»`
- `+    2.0s` `state=clear`
- `+    2.7s` `state=idle:app=claude-code`
- `+    5.0s` `state=working:app=claude-code`
- `+    8.1s` `state=working:app=claude-code:msg=«Listing files and showing util and testing files»`
- `+   14.5s` `state=working:app=claude-code:msg=«Editing test_util.py»`
- `+   18.0s` `state=done:app=claude-code`
- `+   20.8s` `state=working:app=claude-code`
- `+   25.2s` `state=idle:app=claude-code`
- `+   56.7s` `state=clear`
- `+   56.8s` `state=clear`

### raw-t2

- `+   26.1s` `?`
- `+   26.2s` `state=idle:app=claude-code`
- `+   28.4s` `state=working:app=claude-code`
- `+   31.2s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'from the shell\n' > shell-made.txt»`
- `+   31.3s` `state=working:app=claude-code`
- `+   33.3s` `state=done:app=claude-code`
- `+   36.0s` `state=working:app=claude-code`
- `+   37.8s` `state=working:app=claude-code:msg=«Reading util.py»`
- `+   40.9s` `state=blocked:app=claude-code:kind=permission:msg=«approve Write: /tmp/trial-claude-herdr-20261128-213029/repo/NOTES.md»`
- `+   41.1s` `state=working:app=claude-code`
- `+   44.5s` `state=done:app=claude-code`
- `+   47.0s` `state=working:app=claude-code`
- `+   48.8s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'should not exist\n' > denied.txt»`
- `+   48.9s` `state=idle:app=claude-code`
- `+   57.1s` `state=clear`
- `+   57.1s` `state=clear`

## Notes

```
herdr didn't resize the pane's terminal when it split the pane (still 40x119), so there was no resize for corral to follow. Following a resize is checked in tmux.
```
