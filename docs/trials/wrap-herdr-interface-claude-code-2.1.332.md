# corral real-agent trial — claude

- agent: `2.1.332 (Claude Code)`
- when: 2026-11-28 23:01:44 UTC
- each agent ran with `corral wrap` in a pane of herdr 0.9.5, with herdr's interface attached in a window of tmux 3.3a; prompts were typed through the interface

## Checks: 57/57 passed

| | scenario | check | detail |
|---|---|---|---|
| ✅ | wrap | herdr's interface is attached and sizes the panes | first pane 40x119 with no interface, 49x123 with it; the workspace is in the sidebar |
| ✅ | wrap | auto runs wrapped in a herdr pane, at the pane's size | corral 49x123, pane 49x123, pid 102 |
| ✅ | wrap | herdr sees auto's pane running claude | foreground processes: ['claude'] |
| ✅ | A | agent reports status with OSC 7501 | summary=idle app=claude-code |
| ✅ | A | one prompt, one turn | 1 turn(s): #1 done ['test_util.py', 'util.py'] |
| ✅ | A | the prompt typed in the pane is the turn's input | input='Add a function slugify(text) to util.py that lowercases, trims and replaces runs' |
| ✅ | A | the pane shows what corral shows | 42 of 42 lines of corral's screen are on the pane |
| ✅ | A | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | A | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | A | herdr's interface shows the agent at rest | 'trial-auto · claude · idle' |
| ✅ | A | turn closed on done/idle | end_state=done |
| ✅ | A | start snapshot holds none of the turn's edits |  |
| ✅ | A | diff matches the disk | turn=['test_util.py', 'util.py'] disk=['test_util.py', 'util.py'] |
| ✅ | A | expected files are in the turn | test_util.py, util.py |
| ✅ | C | Esc closes the turn | after 0.3s |
| ✅ | C | interrupted turn ends as idle | end_state=idle |
| ✅ | wrap | ask runs wrapped in a herdr pane, at the pane's size | corral 47x59, pane 47x59, pid 596 |
| ✅ | wrap | herdr sees ask's pane running claude | foreground processes: ['claude'] |
| ✅ | B | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'from the shell\\n' > shell-made.txt", 'turn_open': True}] |
| ✅ | B | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | B | one prompt, one turn | 1 turn(s): #1 done ['shell-made.txt'] |
| ✅ | B | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'from the she" |
| ✅ | B | the pane shows what corral shows | 14 of 14 lines of corral's screen are on the pane |
| ✅ | B | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | B | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | B | herdr's interface shows the agent at rest | 'trial-ask · claude · idle' |
| ✅ | B | turn closed on done/idle | end_state=done |
| ✅ | B | start snapshot holds none of the turn's edits |  |
| ✅ | B | diff matches the disk | turn=['shell-made.txt'] disk=['shell-made.txt'] |
| ✅ | B | expected files are in the turn | shell-made.txt |
| ✅ | D | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': 'approve Write: /tmp/trial-claude-herdr-interface-20261128-230026/repo/NOTES.md', 'turn_open': True}] |
| ✅ | D | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | D | one prompt, one turn | 1 turn(s): #2 done ['NOTES.md'] |
| ✅ | D | the prompt typed in the pane is the turn's input | input="Create NOTES.md with three short bullet points describing util.py. Don't change " |
| ✅ | D | the pane shows what corral shows | 30 of 30 lines of corral's screen are on the pane |
| ✅ | D | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | D | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | D | herdr's interface shows the agent at rest | 'trial-ask · claude · idle' |
| ✅ | D | turn closed on done/idle | end_state=done |
| ✅ | D | start snapshot holds none of the turn's edits |  |
| ✅ | D | diff matches the disk | turn=['NOTES.md'] disk=['NOTES.md'] |
| ✅ | D | expected files are in the turn | NOTES.md |
| ✅ | E | permission prompt reported as blocked/permission | [{'kind': 'permission', 'msg': "approve Bash: printf 'should not exist\\n' > denied.txt", 'turn_open': True}] |
| ✅ | E | permission prompt stayed inside the turn | 1 prompt(s) |
| ✅ | E | one prompt, one turn | 1 turn(s): #3 idle [] |
| ✅ | E | the prompt typed in the pane is the turn's input | input="Run exactly this shell command and nothing else, then stop: printf 'should not e" |
| ✅ | E | the pane shows what corral shows | 34 of 34 lines of corral's screen are on the pane |
| ✅ | E | herdr recognises the agent | agent='claude', status='idle' |
| ✅ | E | herdr shows the agent at rest after the turn | status='idle' |
| ✅ | E | herdr's interface shows the agent at rest | 'trial-ask · claude · idle' |
| ✅ | E | denied turn closed and changed nothing | end_state=idle turn=[] disk=[] |
| ✅ | wrap | resizing herdr's interface reaches the agent and corral (auto) | corral 37x40, pane 37x40, before 47x60 |
| ✅ | wrap | resizing herdr's interface reaches the agent and corral (ask) | corral 37x40, pane 37x40, before 47x60 |
| ✅ | wrap | closing the pane ends the agent in corral too (auto) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (auto) | turn_open=False |
| ✅ | wrap | closing the pane ends the agent in corral too (ask) | life=exited, exit code 129 |
| ✅ | wrap | no turn is left open (ask) | turn_open=False |

## Status timeline (from corral events)

- `+    0.0s` t1 created   quiet
- `+    0.9s` t1 updated   active
- `+    1.0s` t1 updated   blocked (permission) — trust this folder
- `+    2.0s` t1 updated   active
- `+    2.6s` t1 updated   idle
- `+    4.9s` t1 updated   working · turn open
- `+    8.2s` t1 updated   working — Listing files and showing util and testing files · turn open
- `+   18.4s` t1 updated   working — Editing test_util.py · turn open
- `+   22.7s` t1 updated   done
- `+   25.4s` t1 updated   working · turn open
- `+   29.7s` t1 updated   idle
- `+   30.0s` t2 created   quiet
- `+   30.3s` t2 updated   active
- `+   30.8s` t2 updated   idle
- `+   32.9s` t2 updated   working · turn open
- `+   35.4s` t2 updated   blocked (permission) — approve Bash: printf 'from the shell\n' > shell-made.txt · turn open
- `+   35.6s` t2 updated   working · turn open
- `+   37.7s` t2 updated   done
- `+   40.3s` t2 updated   working · turn open
- `+   42.7s` t2 updated   working — Reading util.py · turn open
- `+   45.6s` t2 updated   blocked (permission) — approve Write: /tmp/trial-claude-herdr-interface-20261128-230026/repo/NOTES.md · turn open
- `+   45.8s` t2 updated   working · turn open
- `+   47.8s` t2 updated   done
- `+   70.4s` t2 updated   working · turn open
- `+   72.4s` t2 updated   blocked (permission) — approve Bash: printf 'should not exist\n' > denied.txt · turn open
- `+   72.8s` t2 updated   idle
- `+   75.6s` t1 updated   active
- `+   76.0s` t1 exited    exited
- `+   76.0s` t2 updated   active
- `+   76.4s` t2 exited    exited

## Turns the ledger recorded

### t1

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 17.8s | Add a function slugify(text) to util.py that lowercases, tri | done | test_util.py, util.py | +14/-1 |  |
| 2 | 4.4s | Write a detailed 3000-word essay on the history of computer  | idle | - | +0/-0 |  |

### t2

| turn | took | input | ended | files | +/- | flags |
|---|---|---|---|---|---|---|
| 1 | 4.8s | Run exactly this shell command and nothing else, then stop:  | done | shell-made.txt | +1/-0 |  |
| 2 | 7.5s | Create NOTES.md with three short bullet points describing ut | done | NOTES.md | +3/-0 |  |
| 3 | 2.4s | Run exactly this shell command and nothing else, then stop:  | idle | - | +0/-0 |  |


## Raw OSC 7501 the agent sent

### raw-t1

- `+    1.0s` `?`
- `+    1.0s` `state=blocked:app=claude-code:kind=permission:msg=«trust this folder»`
- `+    2.0s` `state=clear`
- `+    2.6s` `state=idle:app=claude-code`
- `+    4.9s` `state=working:app=claude-code`
- `+    8.2s` `state=working:app=claude-code:msg=«Listing files and showing util and testing files»`
- `+   18.4s` `state=working:app=claude-code:msg=«Editing test_util.py»`
- `+   22.7s` `state=done:app=claude-code`
- `+   25.4s` `state=working:app=claude-code`
- `+   29.7s` `state=idle:app=claude-code`
- `+   75.6s` `state=clear`
- `+   75.6s` `state=clear`

### raw-t2

- `+   30.7s` `?`
- `+   30.8s` `state=idle:app=claude-code`
- `+   32.9s` `state=working:app=claude-code`
- `+   35.4s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'from the shell\n' > shell-made.txt»`
- `+   35.6s` `state=working:app=claude-code`
- `+   37.7s` `state=done:app=claude-code`
- `+   40.3s` `state=working:app=claude-code`
- `+   42.7s` `state=working:app=claude-code:msg=«Reading util.py»`
- `+   45.6s` `state=blocked:app=claude-code:kind=permission:msg=«approve Write: /tmp/trial-claude-herdr-interface-20261128-230026/repo/NOTES.md»`
- `+   45.8s` `state=working:app=claude-code`
- `+   47.8s` `state=done:app=claude-code`
- `+   70.4s` `state=working:app=claude-code`
- `+   72.4s` `state=blocked:app=claude-code:kind=permission:msg=«approve Bash: printf 'should not exist\n' > denied.txt»`
- `+   72.8s` `state=idle:app=claude-code`
- `+   76.0s` `state=clear`
- `+   76.0s` `state=clear`

## herdr's interface after the last prompt

````
 spaces                            │   1      +
                                   │┌ trial-auto ────────────────────────────────────────────────┐┌ trial-ask ─────────────────────────────────────────────────┐
 ○ corral-trial                    ││                                                            ││▝▜██████▀  Opus 5.5 · Claude Max                            │
   master                          ││                                                            ││ ▝▝   ▝▝   /…/repo                                          │
                                   ││● Update(test_util.py)                                      ││                                                            │
                                   ││  ⎿  Added 1 line, removed 1 line                           ││                                                            │
                                   ││      1 -from util import add, shout                        ││❯ Run exactly this shell command and nothing else, then     │
                                   ││      1 +from util import add, shout, slugify               ││  stop: printf 'from the shell\n' > shell-made.txt          │
                                   ││      2                                                     ││                                                            │
                                   ││      3                                                     ││  Ran 1 shell command                                       │
                                   ││      4  def test_add():                                    ││                                                            │
                                   ││                                                            ││● I ran the command. It printed nothing and exited cleanly, │
                                   ││● Update(test_util.py)                                      ││  so shell-made.txt in the repo root should now contain the │
                                   ││  ⎿  Added 5 lines                                          ││  line from the shell.                                      │
                                   ││       7                                                    ││                                                            │
                                   ││       8  def test_shout():                                 ││✻ Worked for 4s · done 11:01 PM                             │
                                   ││       9      assert shout('hi') == 'HI!'                   ││                                                            │
                                   ││      10 +                                                  ││❯ Create NOTES.md with three short bullet points describing │
                                   ││      11 +                                                  ││  util.py. Don't change anything else.                      │
                                   ││      12 +def test_slugify():                               ││                                                            │
                                   ││      13 +    assert slugify('  Hello, World!  ') ==        ││  Read 1 file                                               │
                                   ││         +'hello-world'                                     ││                                                            │
                                   ││      14 +    assert slugify('a  --  b__c') == 'a-b-c       ││● Write(NOTES.md)                                           │
                                   ││         +'                                                 ││  ⎿  Wrote 3 lines to NOTES.md                              │
 new                           menu││                                                            ││      1 - `add(a, b)` returns `a + b`.                      │
───────────────────────────────────││● I added slugify to util.py and a test for it in           ││      2 - `shout(text)` uppercases the text and appen       │
 agents                     grouped││  test_util.py. As you asked, I didn't run the tests. The   ││        ds `!`.                                             │
                                   ││  only command I ran was a read-only listing of the files at││      3 - `slugify(text)` lowercases and trims the te       │
 trial-auto · claude · idle        ││  the start.                                                ││        xt, replaces each run of non-alphanumeric cha       │
 trial-ask · claude · idle         ││                                                            ││        racters with one hyphen, and strips hyphens f       │
                                   ││  - util.py: slugify trims the text, lowercases it, turns   ││        rom the ends.                                       │
                                   ││    each run of non-alphanumeric characters into one hyphen,││                                                            │
                                   ││    and then removes any hyphens left at the start or end.  ││● I created NOTES.md with one bullet for each of the three  │
                                   ││    So "Hello, World!" becomes hello-world, not             ││  helpers in util.py: add, shout and slugify. I didn't      │
                                   ││    hello-world-. Removing those end hyphens is my addition,││  change any other file.                                    │
                                   ││    so tell me if you'd rather keep them. Only the ASCII    ││                                                            │
                                   ││    letters a–z and digits 0–9 count as alphanumeric, so    ││✻ Baked for 7s · done 11:01 PM                              │
                                   ││    accented letters such as "é" are treated as separators. ││                                                            │
                                   ││  - test_util.py: test_slugify checks that '  Hello, World! ││❯ Run exactly this shell command and nothing else, then     │
                                   ││    ' gives 'hello-world' and that 'a  --  b__c' gives      ││  stop: printf 'should not exist\n' > denied.txt            │
                                   ││    'a-b-c'.                                                ││                                                            │
                                   ││                                                            ││  Did not run 1 call                                        │
                                   ││✻ Cogitated for 17s · done 11:00 PM                         ││  ⎿  $ printf 'should not exist\n' > denied.txt             │
                                   ││                                                            ││  ⎿  Interrupted · What should Claude do instead?           │
                                   ││────────────────────────────────────────────────────────────││                                                            │
                                   ││❯ Write a detailed 3000-word essay on the history of        ││────────────────────────────────────────────────────────────│
                                   ││  computer terminals into ESSAY.md.                         ││❯                                                           │
                                   ││────────────────────────────────────────────────────────────││────────────────────────────────────────────────────────────│
                                   ││  ⏵⏵ accept edits on (shift+tab to cycle)                   ││  ⏸ manual mode on · ? for shortcuts                        │
                                  «│└────────────────────────────────────────────────────────────┘└────────────────────────────────────────────────────────────┘
````

## Notes

```
E: nothing started within 20s of sending the prompt, so pressed Enter again. Screen:

 ▐▛███▛█   Claude Code v2.1.332
▝▜██████▀  Opus 5.5 · Claude Max
 ▝▝   ▝▝   /…/repo


❯ Run exactly this shell command and nothing else, then
  stop: printf 'from the shell\n' > shell-made.txt

  Ran 1 shell command

● I ran the command. It printed nothing and exited cleanly,
  so shell-made.txt in the repo root should now contain the
  line from the shell.

✻ Worked for 4s · done 11:01 PM

❯ Create NOTES.md with three short bullet points describing
  util.py. Don't change anything else.

  Read 1 file

● Write(NOTES.md)
  ⎿  Wrote 3 lines to NOTES.md
      1 - `add(a, b)` returns `a + b`.
      2 - `shout(text)` uppercases the text and appen
        ds `!`.
      3 - `slugify(text)` lowercases and trims the te
        xt, replaces each run of non-alphanumeric cha
        racters with one hyphen, and strips hyphens f
        rom the ends.

● I created NOTES.md with one bullet for each of the three
  helpers in util.py: add, shout and slugify. I didn't
  change any other file.

✻ Baked for 7s · done 11:01 PM




────────────────────────────────────────────────────────────
❯ Run exactly this shell command and nothing else, then
  stop: printf 'should not exist\n' > denied.txt

────────────────────────────────────────────────────────────
  ⏸ manual mode on

```
