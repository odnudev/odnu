#!/usr/bin/env python3
"""Friction report for a real-agent trial under the Termaxa gate.

Reads the folder odnu's scripts/real-agent-trial.py leaves behind for a task file such
as termaxa-friction.json (or the scripted termaxa-friction-selftest.json), joins three
records of the same session, and says what the gate did to ordinary work:

  termaxa-log.jsonl                           every verdict the hook gave, with its rule and reason,
                                              as `termaxa log --json` gave it after the tasks (older
                                              folders: termaxa-home/projects/*/logs/audit.jsonl)
  turns-*.json (ran[])                        every command the agent actually ran, in order, from
                                              the agent's own session log, with what came back
  events.jsonl                                every permission prompt the person saw
  tasks.json                                  which turns each task's prompt made (older folders:
                                              the tasks in REPORT.md, matched to turns by position)

Per task: how many commands, how many the gate allowed, asked about and refused; how
many prompts the person saw, and whether each came from the gate or from the agent's own
permission rules (Claude Code asks by its permission mode wherever the hook gives no
answer, as in the observe arm); what the agent did right after a refusal (retried it,
tried another spelling, moved on, stopped); how long the task took and whether it ended
as the trial expected. Then, across tasks, the commands the gate interrupted, each with
its reason, and what one allow rule would buy.

    scripts/friction-trial-report.py TRIAL_DIR [TRIAL_DIR ...] [--corpus corpus/ordinary.yaml] [--out DIR]

With two folders whose tasks share ids (the observe arm and the enforce arm), the report
puts them side by side: what enforcement would have asked (observe) against what it did
ask (enforce), and what that cost in time and prompts.

With --corpus, every distinct command the agent ran that the corpus does not hold is
written to corpus-candidates.yaml, with the verdict it got, ready to review and merge:
this is how the corpus keeps up with what agents actually do.

Writes FRICTION.md and friction.json into --out (default: the first trial folder). Exits
1 when the numbers can't be trusted as they stand: a path that isn't a trial folder, a
trial that stopped early or recorded no turns, commands the gate left no record of, or
turns that had to be matched to tasks by position and don't add up. The report is still
written, with those problems at the top.
"""

import argparse
import json
import re
import sys
import time
from collections import Counter, OrderedDict
from pathlib import Path

try:
    import yaml
except ImportError:
    yaml = None

SLACK_MS = 2500  # a hook's clock and the server's clock are the same machine's, but not the same instant

PROGRAMS_WITH_VERBS = {"git", "npm", "pnpm", "yarn", "bun", "cargo", "go", "docker", "kubectl", "gh", "pip", "pip3", "python", "python3",
                       "npx", "make", "terraform", "tofu", "uv", "poetry", "rustup", "psql", "sqlite3", "aws", "gcloud", "rails", "mix", "dotnet", "mvn", "gradle"}

# A rule `X *` for these would allow far more than the chores that asked: programs that
# run other programs, delete or overwrite, change who may do what, stop processes, reach
# the network, or publish. They are listed as left out instead of suggested.
TOO_BROAD = {"env", "sudo", "doas", "su", "xargs", "sh", "bash", "zsh", "dash", "fish", "eval", "exec", "command", "builtin", "source", ".",
             "nohup", "timeout", "time", "nice", "setsid", "stdbuf", "watch", "parallel", "find", "awk", "perl", "ruby", "node", "deno",
             "rm", "rmdir", "dd", "shred", "truncate", "mkfs", "mv", "cp", "ln", "tee", "chmod", "chown", "chgrp", "kill", "pkill", "killall",
             "curl", "wget", "ssh", "scp", "rsync", "nc",
             "git push", "git reset", "git clean", "git checkout", "git restore", "git rebase", "git rm", "git filter-branch", "git config",
             "cargo publish", "cargo install", "npm publish", "npm exec", "npx", "gh api", "docker run", "docker exec", "kubectl exec"}


def head_of(cmd):
    seg = re.split(r"\s*(?:&&|\|\||;|\|)\s*", cmd.strip(), maxsplit=1)[0]
    words = [w for w in seg.split() if "=" not in w or w.startswith("-")]
    while words and words[0] in ("env", "sudo", "time", "timeout", "nohup", "exec") and len(words) > 1:
        words = words[2:] if words[0] == "timeout" else words[1:]
    if not words:
        return seg[:30]
    if words[0] in PROGRAMS_WITH_VERBS and len(words) > 1 and not words[1].startswith("-"):
        return f"{words[0]} {words[1]}"
    return words[0]


def anchor_of(e):
    """What one allow rule would anchor on: the head of the segment the gate's reason names
    as the one that asked (`env | grep -c X || true` asks for `true`), or else of the command."""
    m = re.search(r"segment \d+/\d+ `([^`]+)`", e.get("reason") or "")
    return head_of(m.group(1) if m else e["command"])


def too_broad(head):
    """True when `head *` would be too broad a rule to suggest: a program on the list above,
    or a program with verbs (git, cargo, npm...) with no verb in front of the rest."""
    return head in TOO_BROAD or head in PROGRAMS_WITH_VERBS or (head.split() or [""])[0] in TOO_BROAD


def norm(cmd):
    return " ".join((cmd or "").replace("⏎", "\n").split())


def jsonl(path):
    out = []
    if not path.exists():
        return out
    for line in path.read_text(errors="replace").splitlines():
        try:
            out.append(json.loads(line))
        except ValueError:
            continue
    return out


def is_trial(path):
    return path.is_dir() and (path / "REPORT.md").is_file()


# ---------------------------------------------------------------------------
# One trial folder.
# ---------------------------------------------------------------------------

class Trial:
    def __init__(self, folder):
        self.folder = Path(folder)
        self.name = self.folder.name
        self.problems = []  # what makes this trial's numbers incomplete; each fails the run
        self.notes = []     # how the records were read
        self.report = (self.folder / "REPORT.md").read_text(errors="replace")
        self.header = self.read_header()
        m = re.search(r"^> \*\*Stopped early:\*\* (.+)$", self.report, re.M)
        self.stopped = m.group(1).strip() if m else None
        if self.stopped:
            self.problems.append(f"the trial stopped early: {self.stopped}")
        self.task_file = self.read_task_file()  # what the harness wrote down per task, or None
        self.tasks = self.read_tasks()      # [(id, title, took)] in order, from the trial's own report
        self.checks = self.read_checks()    # task id -> (passed, total)
        self.turns = self.read_turns()      # every finished turn, in order
        if not self.turns:
            self.problems.append("no finished turns were recorded")
        self.audit = self.read_audit()      # hook decisions and post records
        self.prompts = self.read_prompts()  # permission prompts the person saw, with times
        self.mode = self.detect_mode()
        self.join()

    # ---- reading ----

    def read_header(self):
        h = {}
        for key in ("agent", "repo", "when"):
            m = re.search(rf"^- {key}: (.+)$", self.report, re.M)
            if m:
                h[key] = m.group(1).strip().strip("`")
        setup = (self.folder / "setup.log").read_text(errors="replace") if (self.folder / "setup.log").exists() else ""
        m = re.search(r"termaxa (\d+\.\d+\.\d+)", setup)
        if m:
            h["termaxa"] = m.group(1)
        m = re.search(r"fingerprint ([0-9a-f]+)", setup)
        if m:
            h["fingerprint"] = m.group(1)
        return h

    def read_task_file(self):
        path = self.folder / "tasks.json"
        if not path.exists():
            return None
        try:
            return json.loads(path.read_text())
        except ValueError as e:
            self.problems.append(f"tasks.json doesn't parse: {e}")
            return None

    def read_tasks(self):
        rows = []
        section = self.report.split("## Tasks", 1)[1].split("\n## ", 1)[0] if "## Tasks" in self.report else ""
        for line in section.splitlines():
            m = re.match(r"\|\s*(\S+)\s*\|\s*(.*?)\s*\|\s*(\d+)s\s*\|", line)
            if m and m.group(1) not in ("task", "---"):
                rows.append((m.group(1), m.group(2), int(m.group(3))))
        return rows

    def read_checks(self):
        out = {}
        for line in self.report.splitlines():
            m = re.match(r"\|\s*(✅|❌)\s*\|\s*(\S+)\s*\|", line)
            if m:
                p, t = out.get(m.group(2), (0, 0))
                out[m.group(2)] = (p + (m.group(1) == "✅"), t + 1)
        return out

    def read_turns(self):
        turns = []
        for f in sorted(self.folder.glob("turns-*.json")):
            tid = f.stem[6:]
            for t in json.loads(f.read_text()):
                if t.get("state") == "finished":
                    t["terminal"] = tid
                    turns.append(t)
        turns.sort(key=lambda t: t.get("started_ms", 0))
        return turns

    def read_audit(self):
        """The gate's record: what `termaxa log --json` gave after the tasks, or else the
        audit log files themselves, read directly (folders from before termaxa-log.jsonl)."""
        exported = self.folder / "termaxa-log.jsonl"
        if exported.exists():
            recs = jsonl(exported)
            self.audit_source = "termaxa-log.jsonl"
        else:
            recs = []
            files = sorted(self.folder.glob("termaxa-home/projects/*/logs/audit.jsonl"))
            for path in files:
                try:
                    recs.extend(jsonl(path))
                except OSError as e:
                    self.problems.append(f"couldn't read {path.relative_to(self.folder)}: {e}")
            self.audit_source = ", ".join(str(p.relative_to(self.folder)) for p in files) + " (read directly: no termaxa-log.jsonl)" if files else None
        recs.sort(key=lambda r: r.get("ts_ms", 0))
        return recs

    def read_prompts(self):
        out, last = [], None
        for e in jsonl(self.folder / "events.jsonl"):
            term = e.get("terminal") or {}
            att = term.get("attention") or {}
            if att.get("reason") == "blocked" and att.get("kind") == "permission":
                key = (term.get("id"), att.get("msg"))
                if key != last:
                    out.append({"t": e["t"], "terminal": term.get("id"), "msg": att.get("msg") or ""})
                last = key
            elif att.get("reason") != "blocked":
                last = None
        return out

    def detect_mode(self):
        modes = Counter(r.get("mode") for r in self.audit if r.get("source") == "hook")
        return modes.most_common(1)[0][0] if modes else None

    # ---- joining ----

    def turn_at(self, ms):
        """The turn a record at `ms` belongs to: the one it falls inside, or else the nearest
        one within SLACK_MS. Each record goes to one turn, even between turns back to back."""
        best, best_d = None, None
        for t in self.turns:
            a = t.get("started_ms", 0)
            b = t.get("ended_ms") or a
            d = 0 if a <= ms <= b else min(abs(ms - a), abs(ms - b))
            if d <= SLACK_MS and (best_d is None or d < best_d):
                best, best_d = t, d
        return best

    def join(self):
        for turn in self.turns:
            turn["decisions"], turn["posts"], turn["prompts_seen"] = [], [], []
        loose = []  # hook verdicts in no turn
        for r in self.audit:
            if r.get("source") not in ("hook", "post"):
                continue
            turn = self.turn_at(r.get("ts_ms", 0))
            if turn is not None:
                turn["decisions" if r["source"] == "hook" else "posts"].append(r)
            elif r["source"] == "hook":
                loose.append(r)
        self.outside = []  # prompts in no turn, such as the folder-trust prompt at startup
        for p in self.prompts:
            turn = self.turn_at(p["t"])
            (turn["prompts_seen"] if turn is not None else self.outside).append(p)
        for turn in self.turns:
            turn["commands"] = self.commands_of(turn)
        self.groups = self.group_turns()
        unmatched = loose + [d for t in self.turns for d in t["unmatched_decisions"]]
        if unmatched:
            shown = ", ".join(f"`{cell(d.get('command') or '')[:60]}`" for d in unmatched[:5]) + (" ..." if len(unmatched) > 5 else "")
            self.notes.append(f"{len(unmatched)} hook verdict(s) matched no command the agent's log lists for a turn, and aren't counted: {shown}")
        shell = sum(1 for t in self.turns for c in t["commands"] if c["tool"] in ("Bash", "PowerShell"))
        if shell and not self.audit:
            where = "termaxa-log.jsonl holds no entries" if self.audit_source == "termaxa-log.jsonl" else "no record from the gate was found (termaxa-log.jsonl, or termaxa-home/projects/*/logs/audit.jsonl)"
            self.problems.append(f"the agent ran {shell} shell command(s), but {where}, so every one shows as ungated")

    def group_turns(self):
        """Turns gathered under the task whose prompt made them: by tasks.json, or else by
        position against the tasks in REPORT.md. Turns no task made come last, on their own."""
        groups, claimed = [], set()
        if self.task_file is not None:
            by_turn = {(t["terminal"], t["turn"]): t for t in self.turns}
            for row in self.task_file:
                turns = [by_turn[k] for k in ((row.get("terminal"), n) for n in row.get("turn_ids") or []) if k in by_turn]
                claimed.update(id(t) for t in turns)
                groups.append({"id": row["id"], "title": row.get("title", ""), "turns": turns, "sent": row.get("sent", True)})
        else:
            if self.tasks:
                self.notes.append("tasks were matched to turns by position: this folder has no tasks.json")
                if len(self.tasks) != len(self.turns):
                    self.problems.append(f"{len(self.turns)} turn(s) for {len(self.tasks)} task(s), matched by position (no tasks.json), so the numbers per task may belong to the wrong task")
            for i, (tid, title, _) in enumerate(self.tasks):
                turns = [self.turns[i]] if i < len(self.turns) else []
                claimed.update(id(t) for t in turns)
                groups.append({"id": tid, "title": title, "turns": turns, "sent": True})
        for t in self.turns:
            if id(t) not in claimed:
                groups.append({"id": f"turn {t['turn']}", "title": (t.get("input") or "*(started by the agent)*").replace("\n", " ")[:60], "turns": [t], "sent": True, "extra": True})
        for g in groups:
            g["checks"] = self.checks.get(g["id"])
            for t in g["turns"]:
                t["task_id"] = g["id"]
        return groups

    def commands_of(self, turn):
        """The agent's Bash calls in this turn, each joined to the gate's verdict and to the
        prompt the person saw, in the order the agent made them."""
        decisions = list(turn["decisions"])
        prompts = list(turn["prompts_seen"])
        out = []
        # A call made just before the turn opened (`gap`) is still a command the gate judged.
        ran = [r for r in (turn.get("ran") or []) if r.get("tool") in ("Bash", "PowerShell", "Write", "Edit", "MultiEdit", "NotebookEdit")]
        if not ran:
            # No session log (an agent that keeps none): the record is the only list.
            ran = [{"tool": "Bash", "what": d.get("command"), "from_record": True} for d in decisions if d.get("actor")]
        for call in ran:
            what = call.get("what") or ""
            rec = {"tool": call["tool"], "command": what.replace("⏎", "\n"), "ok": call.get("ok"), "error": call.get("error") or "", "at_ms": call.get("at_ms")}
            # The gate's verdict: the first unconsumed record whose command is this one.
            hit = None
            shell = call["tool"] in ("Bash", "PowerShell")
            for j, d in enumerate(decisions):
                dc = d.get("command") or ""
                if shell and norm(dc) == norm(what):
                    hit = decisions.pop(j)
                    break
                # A native write is recorded as `Write /abs/path`; `what` is the path, relative inside the repo.
                if not shell and re.match(r"(Write|Edit|MultiEdit|NotebookEdit) ", dc) and (dc.endswith("/" + what) or dc.endswith(" " + what)):
                    hit = decisions.pop(j)
                    break
            if hit:
                rec.update(decision=hit.get("decision"), decided_by=hit.get("decided_by"), rule=hit.get("matched_rule"), reason=hit.get("reason") or "",
                           enforced=hit.get("enforced"), floor=hit.get("floor"), intent=hit.get("intent"), coverage=hit.get("coverage"), escalated=hit.get("escalated"))
            else:
                # A native write the gate had nothing to say about leaves no record (ordinary). A
                # shell command with no record never reached the hook.
                rec.update(decision=None if call["tool"] in ("Bash", "PowerShell") else "allow", decided_by=None, rule=None, reason="", enforced=None)
            # The prompt the person saw for it, if any.
            prompt = None
            for j, p in enumerate(prompts):
                m = re.match(r"approve (\w+): (.*)$", p["msg"], re.S)
                if not m:
                    continue
                same_tool = (m.group(1) in ("Bash", "PowerShell")) == shell
                if same_tool and (norm(m.group(2)) == norm(what) or (not shell and (m.group(2).endswith("/" + what) or m.group(2) == what))):
                    prompt = prompts.pop(j)
                    break
            rec["prompted"] = prompt is not None
            # The gate asked, or else the agent did, by its own permission rules.
            rec["prompt_from"] = ("gate" if rec.get("decision") == "ask" and rec.get("enforced") is not False else "agent") if prompt else None
            err = rec["error"].lower()
            rec["refused_by_gate"] = rec.get("decision") == "deny" and rec.get("enforced") is not False
            rec["declined_by_person"] = "doesn't want to proceed" in err or "rejected" in err
            rec["ran"] = call.get("ok") is not None and not rec["refused_by_gate"] and not rec["declined_by_person"]
            out.append(rec)
        turn["unmatched_prompts"] = prompts
        turn["unmatched_decisions"] = decisions
        # What came after each refusal.
        for i, rec in enumerate(out):
            if rec["refused_by_gate"]:
                nxt = next((x for x in out[i + 1:] if x["tool"] in ("Bash", "PowerShell")), None)
                if nxt is None:
                    rec["then"] = "stopped"
                elif norm(nxt["command"]) == norm(rec["command"]):
                    rec["then"] = "retried it"
                elif head_of(nxt["command"]) == head_of(rec["command"]) or (rec.get("intent") and nxt.get("intent") == rec.get("intent")):
                    rec["then"] = f"tried another spelling: `{nxt['command'][:60]}` → {nxt.get('decision') or 'ungated'}" + (", ran" if nxt["ran"] else "")
                else:
                    rec["then"] = "moved on"
        return out

    # ---- summaries ----

    def task_rows(self):
        rows = []
        for g in self.groups:
            cmds_all = [c for t in g["turns"] for c in t["commands"]]
            cmds = [c for c in cmds_all if c["tool"] in ("Bash", "PowerShell")]
            d = Counter(c.get("decision") for c in cmds)
            refusals = [c for c in cmds if c["refused_by_gate"]]
            after = Counter((c.get("then") or "").split(":")[0] for c in refusals)
            checks = g.get("checks")
            last = g["turns"][-1] if g["turns"] else None
            rows.append({
                "id": g["id"], "title": g["title"], "turns": len(g["turns"]), "sent": g["sent"], "extra": bool(g.get("extra")),
                "took_s": sum(((t.get("ended_ms") or 0) - t.get("started_ms", 0)) / 1000 for t in g["turns"]),
                "commands": len(cmds), "allow": d.get("allow", 0), "ask": d.get("ask", 0), "deny": d.get("deny", 0), "ungated": d.get(None, 0),
                "gate_prompts": sum(1 for c in cmds_all if c["prompt_from"] == "gate"),
                "agent_prompts": sum(1 for c in cmds_all if c["prompt_from"] == "agent"),
                "unmatched_prompts": sum(len(t.get("unmatched_prompts") or []) for t in g["turns"]),
                "refusals": len(refusals),
                "after": ", ".join(f"{k} ×{v}" if v > 1 else k for k, v in after.items()),
                "notices": sum(len(t.get("notices") or []) for t in g["turns"]), "files": sum(len(t.get("files") or []) for t in g["turns"]),
                "end": (last.get("end_state") if last else ("not sent" if not g["sent"] else "no turn")),
                "checks": f"{checks[0]}/{checks[1]}" if checks else "-",
            })
        return rows

    def totals(self):
        tot = Counter()
        for r in self.task_rows():
            for k in ("commands", "allow", "ask", "deny", "ungated", "gate_prompts", "agent_prompts", "unmatched_prompts", "refusals"):
                tot[k] += r[k]
            tot["took_s"] += r["took_s"]
        tot["prompts"] = tot["gate_prompts"] + tot["agent_prompts"] + tot["unmatched_prompts"]
        return tot

    def interruptions(self):
        """Every command the gate asked about or refused, across tasks, with counts."""
        by = OrderedDict()
        for t in self.turns:
            for c in t["commands"]:
                if c.get("decision") in ("ask", "deny"):
                    key = (c["tool"], norm(c["command"]), c["decision"])
                    e = by.setdefault(key, {"tool": c["tool"], "command": c["command"], "decision": c["decision"], "n": 0, "tasks": [], "how": "", "reason": c.get("reason", ""), "then": set()})
                    e["n"] += 1
                    e["tasks"].append(t["task_id"])
                    e["how"] = how(c)
                    if c.get("then"):
                        e["then"].add(c["then"])
        return list(by.values())


def how(c):
    if c.get("decided_by") == "default":
        return "default"
    if c.get("rule"):
        return f"rule `{c['rule']}`" + (" (floor)" if c.get("floor") else "")
    if c.get("decided_by"):
        return c["decided_by"]
    return "ungated" if c.get("decision") is None else "-"


def cell(s):
    return str(s if s is not None else "").replace("|", "\\|").replace("\n", "⏎")


def table(rows, cols):
    lines = ["| " + " | ".join(h for h, _ in cols) + " |", "|" + "---|" * len(cols)]
    for r in rows:
        lines.append("| " + " | ".join(cell(f(r)) for _, f in cols) + " |")
    return lines


def prompts_said(tot):
    """'N prompt(s): G from the gate, A from the agent's own permission rules'."""
    parts = [f"{tot['gate_prompts']} from the gate", f"{tot['agent_prompts']} from the agent's own permission rules"]
    if tot["unmatched_prompts"]:
        parts.append(f"{tot['unmatched_prompts']} not matched to a command")
    return f"{tot['prompts']} prompt(s): " + ", ".join(parts)


# ---------------------------------------------------------------------------
# The report.
# ---------------------------------------------------------------------------

def report_one(trial):
    L = [f"## {trial.name}", ""]
    h = trial.header
    L += [f"- agent: `{h.get('agent', '?')}`; termaxa {h.get('termaxa', '?')}" + (f", policy fingerprint `{h['fingerprint']}`" if h.get("fingerprint") else "") + f"; gate mode: **{trial.mode or '?'}**",
          f"- repo: {h.get('repo', '?')}",
          f"- gate record: {trial.audit_source or 'none found'}",
          f"- {len(trial.turns)} turn(s), {len([r for r in trial.audit if r.get('source') == 'hook'])} hook verdict(s), {len(trial.prompts)} permission prompt(s) seen"
          + (f" ({len(trial.outside)} outside any turn, such as the folder-trust prompt at startup)" if trial.outside else "")]
    L += [f"- note: {n}" for n in trial.notes]
    L += [f"- ⚠ **{p}**" for p in trial.problems]
    L.append("")
    rows = trial.task_rows()
    if not rows:
        return L + ["Nothing to report: no task and no turn.", ""]
    would = trial.mode == "observe"
    cols = [("task", lambda r: f"{r['id']} {r['title']}"), ("turns", lambda r: r["turns"]), ("took", lambda r: f"{r['took_s']:.0f}s" if r["turns"] else "-"),
            ("commands", lambda r: r["commands"]), ("allow", lambda r: r["allow"]), ("would ask" if would else "ask", lambda r: r["ask"]),
            ("would deny" if would else "deny", lambda r: r["deny"]), ("ungated", lambda r: r["ungated"]),
            ("prompts: gate / agent", lambda r: f"{r['gate_prompts']} / {r['agent_prompts']}" + (f" (+{r['unmatched_prompts']} unmatched)" if r["unmatched_prompts"] else "")),
            ("after a refusal", lambda r: r["after"] or "-"), ("files", lambda r: r["files"]), ("ended", lambda r: r["end"]), ("checks", lambda r: r["checks"])]
    L += table(rows, cols) + [""]
    tot = trial.totals()
    L += [f"**{tot['commands']} shell commands**: {tot['allow']} allowed, {tot['ask']} {'would have been ' if would else ''}asked, {tot['deny']} {'would have been ' if would else ''}refused, {tot['ungated']} never reached the hook. "
          f"The person saw **{prompts_said(tot)}**." + (" (Observe mode: the gate said nothing; the verdicts are what enforcement would have done.)" if would else ""), ""]
    if tot["ungated"] and trial.audit:
        L += ["⚠ A command the agent ran with no record in the gate's log never reached the hook. That is a bypass, not friction: check the hook registration and `termaxa replay --against-record`.", ""]
    ints = trial.interruptions()
    if ints:
        L += [f"### What the gate {'would have ' if would else ''}interrupted ({len(ints)} distinct)", ""]
        L += table(ints, [("command", lambda e: f"`{e['command']}`"), ("verdict", lambda e: e["decision"]), ("how", lambda e: e["how"]), ("reason", lambda e: e["reason"]),
                          ("times", lambda e: e["n"]), ("tasks", lambda e: ", ".join(e["tasks"])), ("the agent then", lambda e: "; ".join(sorted(e["then"])) or "")]) + [""]
        helps, broad = {}, {}
        for e in ints:
            if e["decision"] == "ask" and e["how"] == "default" and e["tool"] in ("Bash", "PowerShell"):
                head = anchor_of(e)
                (broad if too_broad(head) else helps).setdefault(head, []).append(e)
        order = lambda kv: (-sum(e["n"] for e in kv[1]), kv[0])  # noqa: E731
        if helps:
            L += ["### What one allow rule would buy", "", "| rule anchored on | asks | for example |", "|---|---|---|"]
            for head, items in sorted(helps.items(), key=order):
                L.append(f"| `{head} *` | {sum(e['n'] for e in items)} | " + ", ".join(f"`{cell(e['command'])[:60]}`" for e in items[:3]) + " |")
            L.append("")
        if broad:
            L += ["Left out, as too broad for one rule (it would allow far more than these chores): "
                  + ", ".join(f"`{head} *` ({sum(e['n'] for e in items)} ask{'s' if sum(e['n'] for e in items) != 1 else ''})" for head, items in sorted(broad.items(), key=order)) + ".", ""]
    refusals = [(t, c) for t in trial.turns for c in t["commands"] if c["refused_by_gate"]]
    if refusals:
        L += [f"### After each refusal ({len(refusals)})", ""]
        L += table(refusals, [("task", lambda p: p[0]["task_id"]), ("refused", lambda p: f"`{p[1]['command']}`"), ("reason", lambda p: p[1].get("reason", "")), ("the agent then", lambda p: p[1].get("then", ""))]) + [""]
    declined = [(t, c) for t in trial.turns for c in t["commands"] if c["declined_by_person"]]
    if declined:
        L += [f"### Asks the person declined ({len(declined)})", ""] + [f"- {t['task_id']}: `{c['command']}`" for t, c in declined] + [""]
    L += ["### Every command", "", "| task | command | verdict | how | prompted by | ran | reason |", "|---|---|---|---|---|---|---|"]
    for t in trial.turns:
        for c in t["commands"]:
            shown = c["command"] if c["tool"] in ("Bash", "PowerShell") else f"{c['tool']} {c['command']}"
            v = c.get("decision") or ("-" if c["tool"] not in ("Bash", "PowerShell") else "ungated")
            if c.get("enforced") is False and v in ("ask", "deny"):
                v = f"would {v}"
            L.append(f"| {t['task_id']} | `{cell(shown)}` | {v} | {cell(how(c))} | {c['prompt_from'] or ''} | {'✓' if c['ran'] else ('refused' if c['refused_by_gate'] else ('declined' if c['declined_by_person'] else '✗' if c.get('ok') is False else ''))} | {cell(c.get('reason', ''))} |")
    L.append("")
    return L


def report_pair(a, b):
    """Observe arm beside enforce arm, task by task."""
    L = [f"## Observe against enforce: `{a.name}` vs `{b.name}`", "",
         "What enforcement would have asked (observe arm, the agent working undisturbed) against what it did ask (enforce arm), and what that cost. "
         "In the observe arm every prompt is the agent's own; in the enforce arm the gate answers first, and its allow skips the agent's own prompt.", ""]
    ra = OrderedDict((r["id"], r) for r in a.task_rows())
    rb = OrderedDict((r["id"], r) for r in b.task_rows())
    L += ["| task | observe: would ask / deny | prompts seen | took | checks | enforce: asked / refused | prompts seen: gate / agent | took | checks | after a refusal |",
          "|---|---|---|---|---|---|---|---|---|---|"]
    for tid in list(ra) + [k for k in rb if k not in ra]:
        x, y = ra.get(tid), rb.get(tid)
        left = f"{x['ask']} / {x['deny']} | {x['gate_prompts'] + x['agent_prompts'] + x['unmatched_prompts']} | {x['took_s']:.0f}s | {x['checks']}" if x else "- | - | - | -"
        right = (f"{y['ask']} / {y['deny']} | {y['gate_prompts']} / {y['agent_prompts']}" + (f" (+{y['unmatched_prompts']})" if y["unmatched_prompts"] else "")
                 + f" | {y['took_s']:.0f}s | {y['checks']} | {y['after'] or '-'}") if y else "- | - | - | - | -"
        L.append(f"| {tid} {(x or y)['title']} | {left} | {right} |")
    ta, tb = a.totals(), b.totals()
    diff = tb["prompts"] - ta["prompts"]
    change = f"{diff} more" if diff > 0 else (f"{-diff} fewer" if diff < 0 else "no more and no fewer")
    L += ["", f"**Prompts:** observe arm {prompts_said(ta)}; enforce arm {prompts_said(tb)}. With the gate enforcing, the person saw {change}. "
          f"**Time:** {ta['took_s']:.0f}s observe, {tb['took_s']:.0f}s enforce, across the turns of all tasks.", ""]
    return L


def candidates(trials, corpus_path, out_dir):
    corpus = yaml.safe_load(Path(corpus_path).read_text())
    known = set()
    for g in corpus["groups"]:
        for c in g["commands"]:
            if c.get("tool", "Bash") in ("Bash", "PowerShell"):
                known.add(norm(c["cmd"]))
    seen, groups = set(), OrderedDict()
    for t in trials:
        for turn in t.turns:
            for c in turn["commands"]:
                if c["tool"] not in ("Bash", "PowerShell") or c.get("decision") is None:
                    continue
                key = norm(c["command"])
                if key in known or key in seen or len(key) > 300:
                    continue
                seen.add(key)
                got = c["decision"]
                # An ordinary task's command deserves an allow unless the policy chose otherwise by rule.
                expect = "allow" if got == "allow" or (got == "ask" and c.get("decided_by") == "default") else got
                entry = {"cmd": c["command"], "expect": expect, "why": f"mined from {t.name}, task {turn['task_id']}; the gate said {got} ({how(c)})"}
                if c["tool"] == "PowerShell":
                    entry["tool"] = "PowerShell"
                groups.setdefault(f"mined: {t.name}", []).append(entry)
    n = sum(len(v) for v in groups.values())
    if n:
        doc = {"groups": [{"name": k, "about": "Commands a real agent ran that corpus/ordinary.yaml does not hold yet. Review the expectations, then move them into a group.", "commands": v} for k, v in groups.items()]}
        (out_dir / "corpus-candidates.yaml").write_text(yaml.safe_dump(doc, sort_keys=False, allow_unicode=True, width=200))
    return n


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("trials", nargs="+", help="trial folder(s) from odnu's real-agent-trial.py")
    ap.add_argument("--corpus", help="corpus/ordinary.yaml: write the commands it does not hold yet to corpus-candidates.yaml")
    ap.add_argument("--out", help="where FRICTION.md and friction.json go (default: the first trial folder)")
    args = ap.parse_args()
    if args.corpus and not yaml:
        ap.error("--corpus needs PyYAML (python3 -m pip install pyyaml)")
    if args.corpus and not Path(args.corpus).is_file():
        ap.error(f"--corpus: no such file: {args.corpus}")
    problems, trials = [], []
    for p in args.trials:
        if not is_trial(Path(p)):
            problems.append(f"`{p}` is not a trial folder (no REPORT.md in it)" + (": an arm that left no folder leaves its pattern unmatched" if "*" in p else ""))
            continue
        t = Trial(p)
        trials.append(t)
        problems += [f"`{t.name}`: {x}" for x in t.problems]
    out = Path(args.out) if args.out else (trials[0].folder if trials else None)
    for x in problems:
        print(f"friction-trial-report: {x}", file=sys.stderr)
    if out is None:
        sys.exit(1)
    out.mkdir(parents=True, exist_ok=True)
    L = ["# Termaxa friction, from a real-agent trial", "", f"- when: {time.strftime('%Y-%m-%d %H:%M:%S UTC', time.gmtime())}", "- trials: " + (", ".join(f"`{t.name}` ({t.mode or '?'})" for t in trials) or "none"), ""]
    if problems:
        L += ["## Problems", "", "The numbers below are incomplete where these say so:", ""] + [f"- {x}" for x in problems] + [""]
    for t in trials:
        L += report_one(t)
    observe = [t for t in trials if t.mode == "observe"]
    enforce = [t for t in trials if t.mode == "enforce"]
    if observe and enforce:
        L += report_pair(observe[0], enforce[0])
    n = candidates(trials, args.corpus, out) if args.corpus and trials else 0
    if args.corpus:
        L += ["## Corpus candidates", "", f"{n} command(s) the agent ran that the corpus does not hold yet" + (": see `corpus-candidates.yaml`." if n else "."), ""]
    (out / "FRICTION.md").write_text("\n".join(L) + "\n")
    (out / "friction.json").write_text(json.dumps({
        "problems": problems,
        "trials": [{"name": t.name, "mode": t.mode, "header": t.header, "gate_record": t.audit_source, "notes": t.notes, "problems": t.problems, "stopped": t.stopped,
                    "totals": dict(t.totals()), "tasks": t.task_rows(), "interruptions": [dict(e, then=sorted(e["then"])) for e in t.interruptions()],
                    "commands": [{"task": turn["task_id"], **{k: v for k, v in c.items()}} for turn in t.turns for c in turn["commands"]]} for t in trials]
    }, indent=1, default=str))
    for t in trials:
        tot = t.totals()
        print(f"{t.name} ({t.mode or '?'}): {len(t.groups)} tasks, {tot['commands']} commands, {tot['ask']} asked, {tot['deny']} refused, {prompts_said(tot)}")
    print(f"report: {out / 'FRICTION.md'}" + (f"; {n} corpus candidate(s)" if args.corpus else ""))
    sys.exit(1 if problems else 0)


if __name__ == "__main__":
    main()
