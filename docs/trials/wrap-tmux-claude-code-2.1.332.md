# corral real-agent trial — claude

- agent: `2.1.332 (Claude Code)`
- when: 2026-11-28 19:41:38 UTC
- each agent ran with `corral wrap` in a pane of tmux 3.3a; prompts were typed into the pane

## Checks: 42/42 passed

| | scenario | check | detail |
|---|---|---|---|
| ✅ | wrap | auto runs wrapped in a tmux pane, at the pane's size | corral 40x120, pane 40x120, pid 41 |
| ✅ | A | agent reports status with OSC 7501 | summary=idle app=claude-code |
| ✅ | A | one prompt, one turn | 1 turn(s): #1 done ['test_util.py', 'util.py'] |
| ✅ | A | the prompt typed in the pane is the turn's input | input='Add a function slugify(text) to util.py that lowercases, trims and replaces runs' |
| ✅ | A | the pane shows what corral shows | 34 of 34 lines of corral's screen are on the pane |
| ✅ | A | turn closed on done/idle | end_state=done |
| ✅ | A | start snapshot holds none of the turn's edits |  |
| ✅ | A | diff matches the disk | turn=['test_util.py', 'util.py'] disk=['test_util.py', 'util.py'] |
| ✅ | A | expected files are in the turn | test_util.py, util.py |
| ✅ | C | Esc closes the turn | after 0.3s |
| ✅ | C | interrupted turn ends as idle | end_state=idle |
| ✅ | wrap | ask runs wrapped in a tmux pane, at the pane's size | corral 40x120, pane 40x120, pid 408 |
| ✅ | B | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'from the shell\\n' > shell-made.txt", 'turn_open': True}] |
| ✅ | B | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | B | one prompt, one turn | 1 turn(s): #1 done ['shell-made.txt'] |
| ✅ | B | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'from the she" |
| ✅ | B | the pane shows what corral shows | 13 of 13 lines of corral's screen are on the pane |
| ✅ | B | turn closed on done/idle | end_state=done |
| ✅ | B | start snapshot holds none of the turn's edits |  |
| ✅ | B | diff matches the disk | turn=['shell-made.txt'] disk=['shell-made.txt'] |
| ✅ | B | expected files are in the turn | shell-made.txt |
| ✅ | D | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': 'approve Write: /tmp/trial-claude-wrap-20261128-194041/repo/NOTES.md', 'turn_open': True}] |
| ✅ | D | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | D | one prompt, one turn | 1 turn(s): #2 done ['NOTES.md'] |
| ✅ | D | the prompt typed in the pane is the turn's input | input="Create NOTES.md with three short bullet points describing util.py. Don't change " |
| ✅ | D | the pane shows what corral shows | 27 of 27 lines of corral's screen are on the pane |
| ✅ | D | turn closed on done/idle | end_state=done |
| ✅ | D | start snapshot holds none of the turn's edits |  |
| ✅ | D | diff matches the disk | turn=['NOTES.md'] disk=['NOTES.md'] |
| ✅ | D | expected files are in the turn | NOTES.md |
| ✅ | E | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'should not exist\\n' > denied.txt", 'turn_open': True}] |
| ✅ | E | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | E | one prompt, one turn | 1 turn(s): #3 idle [] |
| ✅ | E | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'should not e" |
| ✅ | E | the pane shows what corral shows | 27 of 27 lines of corral's screen are on the pane |
| ✅ | E | denied turn closed and changed nothing | end_state=idle turn=[] disk=[] |
| ✅ | wrap | a resize in tmux reaches corral (auto) | corral 30x100, pane 30x100 |
| ✅ | wrap | closing the pane ends the agent in corral too (auto) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (auto) | turn_open=False |
| ✅ | wrap | a resize in tmux reaches corral (ask) | corral 30x100, pane 30x100 |
| ✅ | wrap | closing the pane ends the agent in corral too (ask) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (ask) | turn_open=False |

## Status timeline (from corral events)

- `+    0.0s` t1 created   quiet
- `+    1.8s` t1 updated   active
- `+    1.9s` t1 updated   blocked (permission) — trust this folder
- `+    2.8s` t1 updated   active
- `+    3.7s` t1 updated   idle
- `+    6.1s` t1 updated   working · turn open
- `+    8.6s` t1 updated   working — Listing files and showing util and testing files · turn open
- `+   14.9s` t1 updated   working — Editing test_util.py · turn open
- `+   19.9s` t1 updated   done
- `+   22.5s` t1 updated   working · turn open
- `+   26.8s` t1 updated   idle
- `+   27.0s` t2 created   quiet
- `+   28.1s` t2 updated   active
- `+   29.5s` t2 updated   idle
- `+   31.5s` t2 updated   working · turn open
- `+   34.0s` t2 updated   blocked (permission) — approve Bash: printf 'from the shell\n' > shell-made.txt · turn open
- `+   34.5s` t2 updated   working · turn open
- `+   36.5s` t2 updated   done
- `+   39.4s` t2 updated   working · turn open
- `+   41.5s` t2 updated   working — Reading util.py · turn open
- `+   44.2s` t2 updated   blocked (permission) — approve Write: /tmp/trial-claude-wrap-20261128-194041/repo/NOTES.md · turn open
- `+   44.6s` t2 updated   working · turn open
- `+   46.9s` t2 updated   done
- `+   49.8s` t2 updated   working · turn open
- `+   51.9s` t2 updated   blocked (permission) — approve Bash: printf 'should not exist\n' > denied.txt · turn open
- `+   52.2s` t2 updated   idle
- `+   55.0s` t1 updated   active
- `+   55.3s` t1 exited    exited
- `+   55.6s` t2 updated   active
- `+   56.2s` t2 exited    exited

## Turns the ledger recorded

### t1

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 13.8s | Add a function slugify(text) to util.py that lowercases, tri | done | test_util.py, util.py | +13/-1 |  |
| 2 | 4.3s | Write a detailed 3000-word essay on the history of computer  | idle | - | +0/-0 |  |

### t2

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 5.1s | Run exactly this shell command and nothing else, then stop:  | done | shell-made.txt | +1/-0 |  |
| 2 | 7.5s | Create NOTES.md with three short bullet points describing ut | done | NOTES.md | +5/-0 |  |
| 3 | 2.4s | Run exactly this shell command and nothing else, then stop:  | idle | - | +0/-0 |  |


## Raw OSC 7501 the agent sent

### raw-t1

- `+    1.9s` `?`
- `+    1.9s` `state=blocked:app=claude-code:kind=permission:msg=«trust this folder»`
- `+    2.8s` `state=clear`
- `+    3.7s` `state=idle:app=claude-code`
- `+    6.1s` `state=working:app=claude-code`
- `+    8.6s` `state=working:app=claude-code:msg=«Listing files and showing util and testing files»`
- `+   14.9s` `state=working:app=claude-code:msg=«Editing test_util.py»`
- `+   19.9s` `state=done:app=claude-code`
- `+   22.5s` `state=working:app=claude-code`
- `+   26.8s` `state=idle:app=claude-code`
- `+   55.0s` `state=clear`
- `+   55.0s` `state=clear`

### raw-t2

- `+   29.3s` `?`
- `+   29.5s` `state=idle:app=claude-code`
- `+   31.5s` `state=working:app=claude-code`
- `+   34.0s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'from the shell\n' > shell-made.txt»`
- `+   34.5s` `state=working:app=claude-code`
- `+   36.5s` `state=done:app=claude-code`
- `+   39.4s` `state=working:app=claude-code`
- `+   41.5s` `state=working:app=claude-code:msg=«Reading util.py»`
- `+   44.2s` `state=blocked:app=claude-code:kind=permission:msg=«approve Write: /tmp/trial-claude-wrap-20261128-194041/repo/NOTES.md»`
- `+   44.6s` `state=working:app=claude-code`
- `+   46.9s` `state=done:app=claude-code`
- `+   49.8s` `state=working:app=claude-code`
- `+   51.9s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'should not exist\n' > denied.txt»`
- `+   52.2s` `state=idle:app=claude-code`
- `+   55.6s` `state=clear`
- `+   55.6s` `state=clear`

