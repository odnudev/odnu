//! What a turn ran: the agent's tool calls, read from its own session log.
//!
//! Claude Code (2.1) writes one log per session, `<config>/projects/<dir>/<id>.jsonl`.
//! `<config>` is `$CLAUDE_CONFIG_DIR` or `~/.claude`, and `<dir>` is the folder it
//! started in with every character but ASCII letters and digits turned into `-`. Each
//! line is one entry with a `timestamp`. A tool call is a `tool_use` block in an
//! `assistant` entry, and its result a `tool_result` block in a later `user` entry. A
//! subagent keeps its own log in `<id>/subagents/agent-*.jsonl`, with its task in the
//! `.meta.json` beside it. While it runs, Claude Code also keeps
//! `<config>/sessions/<pid>.json`, which names that process's session: that is how a
//! terminal finds its log.
//!
//! None of this is a documented interface. If it changes, turns lose the list of what
//! they ran, and nothing else.

use crate::proto::RanInfo;
use crate::term::shown;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most calls one turn keeps. Later ones are only counted.
pub const RAN_MAX: usize = 400;
/// How much of a call's argument is kept, in characters.
const WHAT_MAX: usize = 1000;
/// How much of a failed call's result is kept, in characters.
const ERROR_MAX: usize = 300;

/// `<config>/sessions/<pid>.json`, as much of it as is needed here.
#[derive(Deserialize)]
struct SessionFile {
    pid: u32,
    #[serde(rename = "sessionId")]
    session_id: String,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default, rename = "startedAt")]
    started_at: Option<u64>,
    /// The process's start time in clock ticks after boot (`/proc/<pid>/stat` field
    /// 22), so a file left behind by a process whose pid was reused doesn't count.
    #[serde(default, rename = "procStart")]
    proc_start: Option<Value>,
}

/// The session log of the Claude Code running in the process session that `leader`
/// leads: the terminal's program itself, or one it started, such as from a shell.
pub fn find_log(leader: u32) -> Option<PathBuf> {
    if leader == 0 {
        return None;
    }
    config_dirs(leader)
        .iter()
        .find_map(|dir| find_in(dir, leader))
}

fn config_dir(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    var("CLAUDE_CONFIG_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            var("HOME")
                .filter(|h| !h.is_empty())
                .map(|h| Path::new(&h).join(".claude"))
        })
}

/// Where Claude Code keeps its files for this program: as its environment says,
/// then as the server's does.
fn config_dirs(pid: u32) -> Vec<PathBuf> {
    let env = proc_environ(pid);
    let mut dirs = Vec::new();
    for dir in [
        env.as_ref().and_then(|e| config_dir(|k| e.get(k).cloned())),
        config_dir(|k| std::env::var(k).ok()),
    ]
    .into_iter()
    .flatten()
    {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// A process's environment: `/proc/<pid>/environ` on Linux, `KERN_PROCARGS2` on macOS.
fn proc_environ(pid: u32) -> Option<HashMap<String, String>> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
        Some(
            raw.split(|b| *b == 0)
                .filter_map(|kv| {
                    let (k, v) = std::str::from_utf8(kv).ok()?.split_once('=')?;
                    Some((k.to_string(), v.to_string()))
                })
                .collect(),
        )
    }
    #[cfg(target_os = "macos")]
    {
        crate::procs::environ(pid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        None
    }
}

/// The log of a live Claude Code in `leader`'s process session, from one config
/// folder. The leader itself wins over a process it started, and an earlier start
/// over a later one.
pub fn find_in(dir: &Path, leader: u32) -> Option<PathBuf> {
    let mut best: Option<((bool, u64), SessionFile)> = None;
    for entry in std::fs::read_dir(dir.join("sessions")).ok()?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(s) = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<SessionFile>(&b).ok())
        else {
            continue;
        };
        if !plain_id(&s.session_id)
            || !in_session(s.pid, leader, s.proc_start.as_ref(), s.started_at)
        {
            continue;
        }
        let key = (s.pid != leader, s.started_at.unwrap_or(u64::MAX));
        if best.as_ref().is_none_or(|(k, _)| key < *k) {
            best = Some((key, s));
        }
    }
    let (_, s) = best?;
    let name = format!("{}.jsonl", s.session_id);
    let projects = dir.join("projects");
    if let Some(cwd) = &s.cwd {
        let path = projects.join(project_dir(cwd)).join(&name);
        if path.is_file() {
            return Some(path);
        }
    }
    // Claude Code may name the folder differently (long paths, say): look for the file.
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&name))
        .find(|p| p.is_file())
}

/// A session id is only ever used as a file name, so it may hold nothing that
/// could lead out of the folder.
fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 100 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Claude Code's folder name for a working directory.
fn project_dir(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

#[cfg(target_os = "linux")]
fn in_session(pid: u32, leader: u32, proc_start: Option<&Value>, _: Option<u64>) -> bool {
    let Some((state, session, start)) = proc_stat(pid) else {
        return false;
    };
    if state == 'Z' || (pid != leader && session != leader) {
        return false;
    }
    match proc_start {
        Some(Value::String(s)) => s.trim() == start.to_string(),
        Some(Value::Number(n)) => n.as_u64() == Some(start),
        _ => true,
    }
}

/// On macOS, Claude Code's `procStart` isn't Linux's clock ticks, so the process's own
/// start stands in: a process that started after its session file says the session
/// began has only reused the pid. A second covers the two clocks' rounding.
#[cfg(target_os = "macos")]
fn in_session(pid: u32, leader: u32, _: Option<&Value>, started_at: Option<u64>) -> bool {
    let Some(p) = crate::procs::info(pid) else {
        return false;
    };
    if p.zombie || (pid != leader && crate::procs::session(pid) != Some(leader)) {
        return false;
    }
    started_at.is_none_or(|at| p.start_ms <= at + 1000)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn in_session(pid: u32, leader: u32, _: Option<&Value>, _: Option<u64>) -> bool {
    pid == leader && unsafe { libc::kill(pid as i32, 0) } == 0
}

/// State, session and start time (clock ticks after boot) from `/proc/<pid>/stat`.
#[cfg(target_os = "linux")]
fn proc_stat(pid: u32) -> Option<(char, u32, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    let f: Vec<&str> = rest.split_whitespace().collect();
    // Counting from 1 with "pid (comm)" first: state is field 3, session 6, start 22.
    Some((
        f.first()?.chars().next()?,
        f.get(3)?.parse().ok()?,
        f.get(19)?.parse().ok()?,
    ))
}

/// A tool call as a log has it.
struct Call {
    id: String,
    tool: String,
    what: String,
    at_ms: u64,
    /// Set for an old-style subagent entry in the session's own log.
    by: Option<String>,
}

/// One log file, read up to `offset`.
#[derive(Default)]
struct File {
    offset: u64,
    calls: Vec<Call>,
    seen: HashSet<String>,
    /// tool_use id → what came back when it failed, or None when it worked.
    results: HashMap<String, Option<String>>,
    /// A subagent's task, for a subagent's log.
    task: Option<String>,
}

/// The parts of a log entry that matter here.
#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default, rename = "isSidechain")]
    sidechain: bool,
    #[serde(default)]
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    content: Value,
}

impl File {
    /// Read what was added since last time. Only whole lines are taken, so a line
    /// still being written is read next time.
    fn refresh(&mut self, path: &Path) {
        let Ok(f) = std::fs::File::open(path) else {
            return;
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            // Replaced rather than added to: start over.
            *self = File {
                task: self.task.take(),
                ..File::default()
            };
        }
        if len == self.offset {
            return;
        }
        let mut r = BufReader::new(f);
        if r.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        loop {
            line.clear();
            match r.read_until(b'\n', &mut line) {
                Ok(n) if n > 0 && line.ends_with(b"\n") => {
                    self.offset += n as u64;
                    self.take(&line);
                }
                _ => break,
            }
        }
    }

    fn take(&mut self, line: &[u8]) {
        // Most entries hold neither; skip them without parsing.
        let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
        if !has(b"\"tool_use\"") && !has(b"\"tool_result\"") {
            return;
        }
        let Ok(e) = serde_json::from_slice::<Entry>(line) else {
            return;
        };
        let Some(Value::Array(blocks)) = e.message.map(|m| m.content) else {
            return;
        };
        match e.kind.as_str() {
            "assistant" => {
                let at_ms = e.timestamp.as_deref().and_then(parse_time).unwrap_or(0);
                for b in &blocks {
                    if b["type"] != "tool_use" {
                        continue;
                    }
                    let (Some(id), Some(tool)) = (b["id"].as_str(), b["name"].as_str()) else {
                        continue;
                    };
                    if !self.seen.insert(id.to_string()) {
                        continue;
                    }
                    self.calls.push(Call {
                        id: id.to_string(),
                        tool: shown(tool.as_bytes(), 100),
                        what: what_of(tool, &b["input"]),
                        at_ms,
                        by: e.sidechain.then(|| "a subagent".to_string()),
                    });
                }
            }
            "user" => {
                for b in &blocks {
                    if b["type"] != "tool_result" {
                        continue;
                    }
                    let Some(id) = b["tool_use_id"].as_str() else {
                        continue;
                    };
                    let error = (b["is_error"] == true).then(|| result_text(&b["content"]));
                    self.results.insert(id.to_string(), error);
                }
            }
            _ => {}
        }
    }
}

/// The argument that says what a call did, on one line.
fn what_of(tool: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    let text = match tool {
        // A multi-line command (a heredoc, say) stays readable on one line.
        "Bash" => s("command").trim().replace('\n', " ⏎ "),
        "Edit" | "MultiEdit" | "Write" | "Read" => s("file_path"),
        "NotebookEdit" | "NotebookRead" => s("notebook_path"),
        "Grep" | "Glob" => match input["path"].as_str().filter(|p| !p.is_empty()) {
            Some(path) => format!("{} in {path}", s("pattern")),
            None => s("pattern"),
        },
        "WebFetch" => s("url"),
        "WebSearch" => s("query"),
        "Agent" | "Task" => s("description"),
        "Skill" => ["skill", "name", "command"]
            .iter()
            .find_map(|k| input[*k].as_str())
            .unwrap_or("")
            .to_string(),
        _ => match input {
            Value::Null => String::new(),
            Value::Object(m) if m.is_empty() => String::new(),
            v => v.to_string(),
        },
    };
    shown(text.as_bytes(), WHAT_MAX)
}

/// A failed call's result on one line: its lines joined with ` · `.
fn result_text(content: &Value) -> String {
    let text = match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let text = text
        .replace("<tool_use_error>", "")
        .replace("</tool_use_error>", "");
    let joined = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    shown(joined.as_bytes(), ERROR_MAX)
}

/// A subagent's task, from the `.meta.json` beside its log.
fn subagent_task(log: &Path) -> Option<String> {
    let meta: Value =
        serde_json::from_slice(&std::fs::read(log.with_extension("meta.json")).ok()?).ok()?;
    let task = meta["description"]
        .as_str()
        .or(meta["agentType"].as_str())?;
    Some(format!("agent: {}", shown(task.as_bytes(), 80)))
}

/// A file path relative to the repository, when it is inside it.
fn shorter(what: &str, tool: &str, root: Option<&Path>) -> String {
    let file_tool = matches!(
        tool,
        "Edit" | "MultiEdit" | "Write" | "Read" | "NotebookEdit" | "NotebookRead"
    );
    if let Some(rest) = root
        .filter(|_| file_tool)
        .and_then(|r| Path::new(what).strip_prefix(r).ok())
        .filter(|rest| !rest.as_os_str().is_empty())
    {
        return rest.display().to_string();
    }
    what.to_string()
}

/// Logs read so far, so a turn reads only what was added since the turn before.
#[derive(Default)]
pub struct Logs {
    files: HashMap<PathBuf, File>,
}

impl Logs {
    /// The calls made after `from_ms` and up to `to_ms`, in a session's log and its
    /// subagents' logs, in order. Calls before `start_ms` (the turn's start) are
    /// marked as made between turns, and file paths inside `root` are shown relative
    /// to it. Returns the calls kept and how many more there were.
    pub fn ran(
        &mut self,
        log: &Path,
        from_ms: u64,
        start_ms: u64,
        to_ms: u64,
        root: Option<&Path>,
    ) -> (Vec<RanInfo>, u32) {
        let mut paths = vec![log.to_path_buf()];
        if let Ok(dir) = std::fs::read_dir(log.with_extension("").join("subagents")) {
            let mut subagents: Vec<PathBuf> = dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
                .collect();
            subagents.sort();
            paths.extend(subagents);
        }
        let mut out = Vec::new();
        for (i, path) in paths.iter().enumerate() {
            let file = self.files.entry(path.clone()).or_default();
            let subagent = i > 0;
            if subagent && file.task.is_none() {
                file.task = subagent_task(path);
            }
            file.refresh(path);
            let by = subagent.then(|| file.task.clone().unwrap_or_else(|| "a subagent".into()));
            for c in file
                .calls
                .iter()
                .filter(|c| c.at_ms > from_ms && c.at_ms <= to_ms)
            {
                let result = file.results.get(&c.id);
                out.push(RanInfo {
                    tool: c.tool.clone(),
                    what: shorter(&c.what, &c.tool, root),
                    at_ms: c.at_ms,
                    ok: result.map(|e| e.is_none()),
                    error: result.cloned().flatten(),
                    // A subagent's own entries are marked as sidechain too: its task
                    // names it better.
                    by: by.clone().or_else(|| c.by.clone()),
                    gap: c.at_ms < start_ms,
                });
            }
        }
        out.sort_by_key(|r| r.at_ms);
        let more = out.len().saturating_sub(RAN_MAX) as u32;
        out.truncate(RAN_MAX);
        (out, more)
    }
}

/// Milliseconds since the epoch from an RFC 3339 time, such as Claude Code's
/// `2026-11-29T19:48:58.651Z`.
fn parse_time(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, sec) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let mut rest = &s[19..];
    let mut ms = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        ms = format!("{:0<3}", &frac[..digits.min(3)]).parse().ok()?;
        rest = &frac[digits..];
    }
    let offset_min = match rest {
        "Z" | "z" => 0,
        o if o.len() == 6 && (o.starts_with('+') || o.starts_with('-')) && &o[3..4] == ":" => {
            let m = o[1..3].parse::<i64>().ok()? * 60 + o[4..6].parse::<i64>().ok()?;
            if o.starts_with('-') { -m } else { m }
        }
        _ => return None,
    };
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    // Days since 1970-01-01 from the civil date (Howard Hinnant's algorithm).
    let (y, m) = if mo <= 2 {
        (y - 1, mo + 9)
    } else {
        (y, mo - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + d - 1;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + sec - offset_min * 60;
    u64::try_from(secs * 1000 + ms).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "odnu-agentlog-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn at(ms: u64) -> String {
        // Only the seconds and milliseconds change in these tests.
        format!("2026-11-29T19:48:{:02}.{:03}Z", ms / 1000, ms % 1000)
    }

    const T0: u64 = 1_795_981_680_000; // 2026-11-29T19:48:00Z

    fn append(path: &Path, lines: &[Value]) {
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        for l in lines {
            writeln!(f, "{l}").unwrap();
        }
    }

    fn call(ms: u64, id: &str, tool: &str, input: Value) -> Value {
        json!({"type": "assistant", "timestamp": at(ms), "isSidechain": false,
               "message": {"role": "assistant", "content": [{"type": "tool_use", "id": id, "name": tool, "input": input}]}})
    }

    fn result(ms: u64, id: &str, error: Option<&str>) -> Value {
        let mut b =
            json!({"type": "tool_result", "tool_use_id": id, "content": error.unwrap_or("done")});
        if error.is_some() {
            b["is_error"] = json!(true);
        }
        json!({"type": "user", "timestamp": at(ms), "message": {"role": "user", "content": [b]}})
    }

    #[test]
    fn times_are_read_as_utc_milliseconds() {
        assert_eq!(parse_time("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_time("2026-11-29T19:48:00.000Z"), Some(T0));
        assert_eq!(parse_time("2026-11-29T19:48:58.651Z"), Some(T0 + 58_651));
        assert_eq!(parse_time("2026-11-29T19:48:58.6Z"), Some(T0 + 58_600));
        assert_eq!(parse_time("2026-11-29T19:48:58.651234Z"), Some(T0 + 58_651));
        assert_eq!(parse_time("2024-02-29T12:00:00Z"), Some(1_709_208_000_000));
        assert_eq!(parse_time("2026-11-30T01:18:00+05:30"), Some(T0));
        assert_eq!(parse_time("2026-11-29 19:48:00Z"), None);
        assert_eq!(parse_time("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_time("yesterday"), None);
    }

    #[test]
    fn a_turn_gets_its_calls_with_results_and_its_subagents_calls() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("s1.jsonl");
        append(
            &log,
            &[
                json!({"type": "user", "timestamp": at(1000), "promptId": "p1", "message": {"role": "user", "content": "fix it"}}),
                json!({"type": "assistant", "timestamp": at(1100), "message": {"role": "assistant", "content": [{"type": "text", "text": "On it"}]}}),
                call(
                    1200,
                    "t1",
                    "Bash",
                    json!({"command": "echo one > one.txt", "description": "Write"}),
                ),
                result(1300, "t1", None),
                call(
                    1400,
                    "t2",
                    "Write",
                    json!({"file_path": root.join("src/two.rs").to_str().unwrap(), "content": "x"}),
                ),
                // A tool that worked may carry no is_error at all.
                json!({"type": "user", "timestamp": at(1500), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": [{"type": "text", "text": "File created"}]}]}}),
                call(1600, "t3", "Bash", json!({"command": "ls /nope"})),
                result(
                    1700,
                    "t3",
                    Some("Exit code 2\nls: cannot access '/nope': No such file or directory"),
                ),
                call(
                    1800,
                    "t4",
                    "Agent",
                    json!({"description": "Look around", "prompt": "List files", "subagent_type": "general-purpose"}),
                ),
                result(1850, "t4", None),
                call(1900, "t5", "Read", json!({"file_path": "/etc/hosts"})),
                // Not an assistant or user entry: a request blob that mentions tool_use.
                json!({"type": "api-request-blob", "content": [{"type": "tool_use", "id": "x", "name": "Bash", "input": {"command": "not run"}}]}),
                call(
                    2000,
                    "t6",
                    "WebFetch",
                    json!({"url": "https://example.com"}),
                ),
                result(
                    2050,
                    "t6",
                    Some(
                        "<tool_use_error>Claude requested permissions to use WebFetch, but you haven't granted it yet.</tool_use_error>",
                    ),
                ),
            ],
        );
        let sub = d.join("s1").join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        // Claude Code marks a subagent's own entries as sidechain.
        let mut s1 = call(1950, "s1", "Bash", json!({"command": "ls -a"}));
        s1["isSidechain"] = json!(true);
        append(&sub.join("agent-a1.jsonl"), &[s1, result(1960, "s1", None)]);
        std::fs::write(
            sub.join("agent-a1.meta.json"),
            r#"{"description":"Look around","toolUseId":"t4"}"#,
        )
        .unwrap();

        let (ran, more) = Logs::default().ran(&log, T0, T0 + 900, T0 + 3000, Some(&root));
        assert_eq!(more, 0);
        let lines: Vec<String> = ran.iter().map(RanInfo::line).collect();
        assert_eq!(
            lines,
            [
                "$ echo one > one.txt",
                "write src/two.rs",
                "✗ $ ls /nope",
                "agent Look around",
                "read /etc/hosts",
                "$ ls -a  (agent: Look around)",
                "✗ fetch https://example.com",
            ]
        );
        assert_eq!(ran[0].ok, Some(true));
        assert_eq!(ran[1].ok, Some(true));
        assert_eq!(
            ran[2].error.as_deref(),
            Some("Exit code 2 · ls: cannot access '/nope': No such file or directory")
        );
        assert_eq!(ran[4].ok, None, "no result logged yet");
        assert_eq!(
            ran[6].error.as_deref(),
            Some("Claude requested permissions to use WebFetch, but you haven't granted it yet.")
        );
        assert_eq!(ran[0].at_ms, T0 + 1200);
        assert!(ran.iter().all(|r| !r.gap));
    }

    #[test]
    fn only_calls_in_the_window_count_and_those_before_the_turn_are_marked() {
        let d = dir();
        let log = d.join("s.jsonl");
        append(
            &log,
            &[
                call(1000, "a", "Bash", json!({"command": "previous turn"})),
                call(2000, "b", "Bash", json!({"command": "between turns"})),
                call(3000, "c", "Bash", json!({"command": "this turn"})),
                call(5000, "d", "Bash", json!({"command": "next turn"})),
            ],
        );
        let (ran, _) = Logs::default().ran(&log, T0 + 1000, T0 + 2500, T0 + 4000, None);
        let got: Vec<(&str, bool)> = ran.iter().map(|r| (r.what.as_str(), r.gap)).collect();
        assert_eq!(got, [("between turns", true), ("this turn", false)]);
        assert_eq!(ran[0].line(), "$ between turns  (before the turn)");
    }

    #[test]
    fn a_line_still_being_written_is_read_once_it_is_whole() {
        let d = dir();
        let log = d.join("s.jsonl");
        let mut logs = Logs::default();
        append(
            &log,
            &[call(1000, "a", "Bash", json!({"command": "first"}))],
        );
        let whole = call(2000, "b", "Bash", json!({"command": "second"})).to_string();
        let (head, tail) = whole.split_at(whole.len() / 2);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&log)
            .unwrap()
            .write_all(head.as_bytes())
            .unwrap();
        let (ran, _) = logs.ran(&log, T0, T0, T0 + 9000, None);
        assert_eq!(ran.len(), 1);
        let mut f = std::fs::OpenOptions::new().append(true).open(&log).unwrap();
        writeln!(f, "{tail}").unwrap();
        append(&log, &[result(2500, "b", Some("Exit code 1"))]);
        let (ran, _) = logs.ran(&log, T0, T0, T0 + 9000, None);
        let got: Vec<(&str, Option<bool>)> = ran.iter().map(|r| (r.what.as_str(), r.ok)).collect();
        assert_eq!(got, [("first", None), ("second", Some(false))]);
    }

    #[test]
    fn a_turn_keeps_at_most_ran_max_calls_and_counts_the_rest() {
        let d = dir();
        let log = d.join("s.jsonl");
        let lines: Vec<Value> = (0..RAN_MAX as u64 + 7)
            .map(|i| {
                call(
                    1000 + i,
                    &format!("c{i}"),
                    "Read",
                    json!({"file_path": format!("/f{i}")}),
                )
            })
            .collect();
        append(&log, &lines);
        let (ran, more) = Logs::default().ran(&log, T0, T0, T0 + 9000, None);
        assert_eq!((ran.len(), more), (RAN_MAX, 7));
        assert_eq!(ran[0].what, "/f0");
    }

    #[test]
    fn what_a_call_shows_is_one_line_with_nothing_that_could_act_on_a_terminal() {
        let input = json!({"command": "cat > x <<'EOF'\n\x1b[31mred\u{202e}\nEOF"});
        assert_eq!(what_of("Bash", &input), "cat > x <<'EOF' ⏎ [31mred ⏎ EOF");
        let long = json!({"command": "x".repeat(WHAT_MAX + 50)});
        let w = what_of("Bash", &long);
        assert_eq!(w.chars().count(), WHAT_MAX + 1);
        assert!(w.ends_with('…'));
        assert_eq!(
            what_of("Grep", &json!({"pattern": "fn main", "path": "src"})),
            "fn main in src"
        );
        assert_eq!(
            what_of("mcp__gh__issue", &json!({"title": "Bug"})),
            r#"{"title":"Bug"}"#
        );
        assert_eq!(what_of("TodoWrite", &json!({})), "");
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_log_is_found_through_the_session_file_of_a_live_process() {
        let d = dir();
        let me = std::process::id();
        // (startedAt, procStart) in a file an earlier process with this pid left, and in
        // this process's own: Linux tells them apart by procStart, macOS by startedAt.
        #[cfg(target_os = "linux")]
        let (stale, live) = {
            let (_, _, start) = proc_stat(me).unwrap();
            ((1, (start + 1).to_string()), (1, start.to_string()))
        };
        #[cfg(target_os = "macos")]
        let (stale, live) = {
            let start = crate::procs::info(me).unwrap().start_ms;
            (
                (start - 60_000, String::new()),
                (crate::proto::now_ms(), String::new()),
            )
        };
        let cwd = "/home/someone/my_proj.v2";
        let project = d.join("projects").join("-home-someone-my-proj-v2");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let log = project.join("146d0029-2d07-437c-93c4-10251634962e.jsonl");
        std::fs::write(&log, "").unwrap();
        let session = |pid: u32, id: &str, (started, start): &(u64, String)| {
            std::fs::write(
                d.join("sessions").join(format!("{pid}.json")),
                json!({"pid": pid, "sessionId": id, "cwd": cwd, "startedAt": started, "procStart": start, "kind": "interactive"}).to_string(),
            )
            .unwrap();
        };

        // A file left by an earlier process with this pid doesn't count.
        session(me, "146d0029-2d07-437c-93c4-10251634962e", &stale);
        assert_eq!(find_in(&d, me), None);

        session(me, "146d0029-2d07-437c-93c4-10251634962e", &live);
        assert_eq!(find_in(&d, me), Some(log.clone()));

        // Not this terminal's when it runs in another process session.
        assert_eq!(find_in(&d, u32::MAX - 1), None);

        // Found by its name when the folder is named some other way.
        let elsewhere = d.join("projects").join("renamed");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::rename(
            &log,
            elsewhere.join("146d0029-2d07-437c-93c4-10251634962e.jsonl"),
        )
        .unwrap();
        assert_eq!(
            find_in(&d, me),
            Some(elsewhere.join("146d0029-2d07-437c-93c4-10251634962e.jsonl"))
        );

        // A session id is a file name, never a path.
        session(me, "../../etc/passwd", &live);
        assert_eq!(find_in(&d, me), None);
    }
}
