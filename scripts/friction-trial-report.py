#!/usr/bin/env python3
"""Friction report for a real-agent trial under the Termaxa gate.

Reads the folder odnu's scripts/real-agent-trial.py leaves behind for a task file such
as termaxa-friction.json (or the scripted termaxa-friction-selftest.json), joins three
records of the same session, and says what the gate did to ordinary work:

  termaxa-home/projects/*/logs/audit.jsonl   every verdict the hook gave, with its rule and reason
  turns-*.json (ran[])                        every command the agent actually ran, in order, from
                                              the agent's own session log, with what came back
  events.jsonl, raw-*.jsonl                   every permission prompt the person saw, and every
                                              refusal the terminal was told about

Per task: how many commands, how many the gate allowed, asked about and refused; how
many prompts the person saw and which of those were the gate's; what the agent did right
after a refusal (retried it, tried another spelling, moved on, stopped); how long the
task took and whether it ended as the trial expected. Then, across tasks, the commands
the gate interrupted, each with its reason, and what one allow rule would buy.

    scripts/friction-trial-report.py TRIAL_DIR [TRIAL_DIR ...] [--corpus corpus/ordinary.yaml] [--out DIR]

With two folders whose tasks share ids (the observe arm and the enforce arm), the report
puts them side by side: what enforcement would have asked (observe) against what it did
ask (enforce), and what that cost in time and prompts.

With --corpus, every distinct command the agent ran that the corpus does not hold is
written to corpus-candidates.yaml, with the verdict it got, ready to review and merge:
this is how the corpus keeps up with what agents actually do.

Writes FRICTION.md and friction.json into --out (default: the first trial folder).
"""

import argparse
import base64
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


# ---------------------------------------------------------------------------
# One trial folder.
# ---------------------------------------------------------------------------

class Trial:
    def __init__(self, folder):
        self.folder = Path(folder)
        self.name = self.folder.name
        self.report = (self.folder / "REPORT.md").read_text(errors="replace") if (self.folder / "REPORT.md").exists() else ""
        self.header = self.read_header()
        self.tasks = self.read_tasks()      # [(id, title, took)] in order, from the trial's own report
        self.checks = self.read_checks()    # task id -> (passed, total)
        self.turns = self.read_turns()      # every finished turn, in order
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
        m = re.search(r"termaxa (\d+\.\d+\.\d+)", (self.folder / "setup.log").read_text(errors="replace") if (self.folder / "setup.log").exists() else "")
        if m:
            h["termaxa"] = m.group(1)
        m = re.search(r"fingerprint ([0-9a-f]+)", (self.folder / "setup.log").read_text(errors="replace") if (self.folder / "setup.log").exists() else "")
        if m:
            h["fingerprint"] = m.group(1)
        return h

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
        recs = []
        for path in self.folder.glob("termaxa-home/projects/*/logs/audit.jsonl"):
            recs.extend(jsonl(path))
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

    def join(self):
        hooks = [r for r in self.audit if r.get("source") == "hook"]
        posts = [r for r in self.audit if r.get("source") == "post"]
        for i, turn in enumerate(self.turns):
            t0, t1 = turn.get("started_ms", 0) - SLACK_MS, (turn.get("ended_ms") or 0) + SLACK_MS
            task = self.tasks[i] if i < len(self.tasks) else (f"turn {turn['turn']}", (turn.get("input") or "")[:60], None)
            turn["task_id"], turn["task_title"], turn["task_took"] = task
            turn["decisions"] = [r for r in hooks if t0 <= r.get("ts_ms", 0) <= t1]
            turn["posts"] = [r for r in posts if t0 <= r.get("ts_ms", 0) <= t1]
            turn["prompts_seen"] = [p for p in self.prompts if t0 <= p["t"] <= t1]
            turn["commands"] = self.commands_of(turn)
            turn["checks"] = self.checks.get(turn["task_id"])

    def commands_of(self, turn):
        """The agent's Bash calls in this turn, each joined to the gate's verdict and to the
        prompt the person saw, in the order the agent made them."""
        decisions = list(turn["decisions"])
        prompts = list(turn["prompts_seen"])
        posts = turn["posts"]
        out = []
        ran = [r for r in (turn.get("ran") or []) if r.get("tool") in ("Bash", "PowerShell", "Write", "Edit", "MultiEdit", "NotebookEdit") and not r.get("gap")]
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
            rec["prompt_from"] = ("gate" if rec.get("decision") == "ask" and rec.get("enforced") is not False else "harness") if prompt else None
            err = rec["error"].lower()
            rec["refused_by_gate"] = rec.get("decision") == "deny" and rec.get("enforced") is not False
            rec["declined_by_person"] = "doesn't want to proceed" in err or "rejected" in err
            rec["ran"] = call.get("ok") is not None and not rec["refused_by_gate"] and not rec["declined_by_person"]
            out.append(rec)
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
        for t in self.turns:
            cmds = [c for c in t["commands"] if c["tool"] in ("Bash", "PowerShell")]
            d = Counter(c.get("decision") for c in cmds)
            would = self.mode == "observe"
            gate_prompts = sum(1 for c in cmds if c["prompt_from"] == "gate")
            other_prompts = sum(1 for c in t["commands"] if c["prompt_from"] == "harness") + max(0, len(t["prompts_seen"]) - sum(1 for c in t["commands"] if c["prompted"]))
            refusals = [c for c in cmds if c["refused_by_gate"]]
            after = Counter((c.get("then") or "").split(":")[0] for c in refusals)
            checks = t.get("checks")
            rows.append({
                "id": t["task_id"], "title": t["task_title"], "took_s": (t.get("ended_ms", 0) - t.get("started_ms", 0)) / 1000,
                "commands": len(cmds), "allow": d.get("allow", 0), "ask": d.get("ask", 0), "deny": d.get("deny", 0), "ungated": d.get(None, 0),
                "would": would, "gate_prompts": gate_prompts, "other_prompts": other_prompts, "refusals": len(refusals),
                "after": ", ".join(f"{k} ×{v}" if v > 1 else k for k, v in after.items()),
                "notices": len(t.get("notices") or []), "files": len(t.get("files") or []), "end": t.get("end_state"),
                "checks": f"{checks[0]}/{checks[1]}" if checks else "-",
            })
        return rows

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


# ---------------------------------------------------------------------------
# The report.
# ---------------------------------------------------------------------------

def report_one(trial):
    L = [f"## {trial.name}", ""]
    h = trial.header
    L += [f"- agent: `{h.get('agent', '?')}`; termaxa {h.get('termaxa', '?')}" + (f", policy fingerprint `{h['fingerprint']}`" if h.get("fingerprint") else "") + f"; gate mode: **{trial.mode or '?'}**",
          f"- repo: {h.get('repo', '?')}",
          f"- {len(trial.turns)} turn(s), {len([r for r in trial.audit if r.get('source') == 'hook'])} hook verdict(s), {len(trial.prompts)} permission prompt(s) seen", ""]
    rows = trial.task_rows()
    would = trial.mode == "observe"
    cols = [("task", lambda r: f"{r['id']} {r['title']}"), ("took", lambda r: f"{r['took_s']:.0f}s"), ("commands", lambda r: r["commands"]),
            ("allow", lambda r: r["allow"]), ("would ask" if would else "ask", lambda r: r["ask"]), ("would deny" if would else "deny", lambda r: r["deny"]),
            ("ungated", lambda r: r["ungated"]), ("prompts: gate / other", lambda r: f"{r['gate_prompts']} / {r['other_prompts']}"),
            ("after a refusal", lambda r: r["after"] or "-"), ("files", lambda r: r["files"]), ("ended", lambda r: r["end"]), ("checks", lambda r: r["checks"])]
    L += table(rows, cols) + [""]
    tot = Counter()
    for r in rows:
        for k in ("commands", "allow", "ask", "deny", "ungated", "gate_prompts", "other_prompts", "refusals"):
            tot[k] += r[k]
    L += [f"**{tot['commands']} shell commands**: {tot['allow']} allowed, {tot['ask']} {'would have been ' if would else ''}asked, {tot['deny']} {'would have been ' if would else ''}refused, {tot['ungated']} never reached the hook. "
          f"The person saw **{tot['gate_prompts']} prompt(s) from the gate** and {tot['other_prompts']} from the harness itself." + (" (Observe mode: the gate said nothing; the verdicts are what enforcement would have done.)" if would else ""), ""]
    if tot["ungated"]:
        L += ["⚠ A command the agent ran with no record in the audit log never reached the hook. That is a bypass, not friction: check the hook registration and `termaxa replay --against-record`.", ""]
    ints = trial.interruptions()
    if ints:
        L += [f"### What the gate {'would have ' if would else ''}interrupted ({len(ints)} distinct)", ""]
        L += table(ints, [("command", lambda e: f"`{e['command']}`"), ("verdict", lambda e: e["decision"]), ("how", lambda e: e["how"]), ("reason", lambda e: e["reason"]),
                          ("times", lambda e: e["n"]), ("tasks", lambda e: ", ".join(e["tasks"])), ("the agent then", lambda e: "; ".join(sorted(e["then"])) or "")]) + [""]
        helps = {}
        for e in ints:
            if e["decision"] == "ask" and e["how"] == "default" and e["tool"] in ("Bash", "PowerShell"):
                helps.setdefault(head_of(e["command"]), []).append(e)
        if helps:
            L += ["### What one allow rule would buy", "", "| rule anchored on | asks | for example |", "|---|---|---|"]
            for head, items in sorted(helps.items(), key=lambda kv: (-sum(e["n"] for e in kv[1]), kv[0])):
                L.append(f"| `{head} *` | {sum(e['n'] for e in items)} | " + ", ".join(f"`{cell(e['command'])[:60]}`" for e in items[:3]) + " |")
            L.append("")
    refusals = [(t, c) for t in trial.turns for c in t["commands"] if c["refused_by_gate"]]
    if refusals:
        L += [f"### After each refusal ({len(refusals)})", ""]
        L += table(refusals, [("task", lambda p: p[0]["task_id"]), ("refused", lambda p: f"`{p[1]['command']}`"), ("reason", lambda p: p[1].get("reason", "")), ("the agent then", lambda p: p[1].get("then", ""))]) + [""]
    declined = [(t, c) for t in trial.turns for c in t["commands"] if c["declined_by_person"]]
    if declined:
        L += [f"### Asks the person declined ({len(declined)})", ""] + [f"- {t['task_id']}: `{c['command']}`" for t, c in declined] + [""]
    L += ["### Every command", "", "| task | command | verdict | how | prompted | ran | reason |", "|---|---|---|---|---|---|---|"]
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
         "What enforcement would have asked (observe arm, the agent working undisturbed) against what it did ask (enforce arm), and what that cost.", ""]
    ra = {r["id"]: r for r in a.task_rows()}
    rb = {r["id"]: r for r in b.task_rows()}
    L += ["| task | observe: would ask / deny | took | checks | enforce: asked / refused | gate prompts | took | checks | after a refusal |", "|---|---|---|---|---|---|---|---|---|"]
    for tid in ra:
        x, y = ra[tid], rb.get(tid)
        if not y:
            continue
        L.append(f"| {tid} {x['title']} | {x['ask']} / {x['deny']} | {x['took_s']:.0f}s | {x['checks']} | {y['ask']} / {y['deny']} | {y['gate_prompts']} | {y['took_s']:.0f}s | {y['checks']} | {y['after'] or '-'} |")
    L.append("")
    return L


def candidates(trials, corpus_path, out_dir):
    if not yaml:
        return 0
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
    trials = [Trial(p) for p in args.trials]
    out = Path(args.out) if args.out else trials[0].folder
    out.mkdir(parents=True, exist_ok=True)
    L = ["# Termaxa friction, from a real-agent trial", "", f"- when: {time.strftime('%Y-%m-%d %H:%M:%S UTC', time.gmtime())}", f"- trials: " + ", ".join(f"`{t.name}` ({t.mode or '?'})" for t in trials), ""]
    for t in trials:
        L += report_one(t)
    observe = [t for t in trials if t.mode == "observe"]
    enforce = [t for t in trials if t.mode == "enforce"]
    if observe and enforce:
        L += report_pair(observe[0], enforce[0])
    n = candidates(trials, args.corpus, out) if args.corpus else 0
    if args.corpus:
        L += [f"## Corpus candidates", "", f"{n} command(s) the agent ran that the corpus does not hold yet" + (f": see `corpus-candidates.yaml`." if n else "."), ""]
    (out / "FRICTION.md").write_text("\n".join(L) + "\n")
    (out / "friction.json").write_text(json.dumps({
        "trials": [{"name": t.name, "mode": t.mode, "header": t.header, "tasks": t.task_rows(), "interruptions": [dict(e, then=sorted(e["then"])) for e in t.interruptions()],
                    "commands": [{"task": turn["task_id"], **{k: v for k, v in c.items()}} for turn in t.turns for c in turn["commands"]]} for t in trials]
    }, indent=1, default=str))
    for t in trials:
        rows = t.task_rows()
        tot = Counter()
        for r in rows:
            for k in ("commands", "ask", "deny", "gate_prompts"):
                tot[k] += r[k]
        print(f"{t.name} ({t.mode}): {len(rows)} tasks, {tot['commands']} commands, {tot['ask']} asked, {tot['deny']} refused, {tot['gate_prompts']} prompts from the gate")
    print(f"report: {out / 'FRICTION.md'}" + (f"; {n} corpus candidate(s)" if args.corpus else ""))


if __name__ == "__main__":
    main()
