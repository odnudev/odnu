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
//! terminal finds its log. The file also says what it is doing (`status`: `idle`,
//! `busy`, `waiting` with `waitingFor`, or `shell`, idle with a command of its own still
//! running), which is how an agent in a window of its own is followed between what its
//! hooks tell of ([`doing`]).
//!
//! Codex (0.180) keeps a rollout per thread, `<home>/sessions/YYYY/MM/DD/
//! rollout-<time>-<thread>.jsonl`, `<home>` being `$CODEX_HOME` or `~/.codex`. Its
//! app-server daemon writes it, outside the terminal's process session. Each line has a
//! `timestamp`, a `type` and a `payload`: a call is a `function_call` (or
//! `custom_tool_call`, `local_shell_call`) `response_item`, a command's end an
//! `item_completed` `event_msg` with its exit code, and the prompt an
//! `item_completed` `UserMessage`; the first line, `session_meta`, has the folder. The
//! models since gpt-5.6 make their calls from code: the call in the log is `exec`, with
//! JavaScript as its input, and what the code called has its `item_completed` alone.
//! Gemini CLI (0.73) keeps a chat per session, `<home>/.gemini/tmp/<project>/chats/
//! session-<time>-<id>.jsonl`, `<home>` being `$GEMINI_CLI_HOME` or `~`, and
//! `<project>/.project_root` names the folder. Its `user` and `gemini` messages each
//! have a `timestamp`; a message's calls are in its `toolCalls`, written again each
//! time a call's status changes. Neither agent names its log anywhere a terminal could
//! look, so a turn's log is the one written while the turn ran, by the agent in the
//! terminal's process session, that holds the turn's prompt.
//! Copilot CLI (1.0.129) keeps a log per session, `<config>/session-state/<id>/events.jsonl`,
//! `<config>` being `$COPILOT_HOME` or `~/.copilot`, which its hooks name at a turn's end.
//! Each line has a `type`, a `timestamp` and its `data`: `session.start` has the folder
//! (`context.cwd`), `user.message` the prompt, and a call is a `tool.execution_start` with its
//! `toolCallId`, `toolName` and `arguments`, then a `tool.execution_complete` that says how it
//! went (`success`, and a command's `shellExecution.exitCode`).
//! Grok Build (1.0.122) keeps a log per session too, `<home>/sessions/<folder>/<id>/
//! updates.jsonl`, `<home>` being `$GROK_HOME` or `~/.grok` and `<folder>` the folder it
//! started in, percent-encoded. Its hooks name it. Each line is one of the updates it streams
//! (`params.update`), with the time in `timestamp_us`: `user_message_chunk` is the prompt, a
//! call is a `tool_call` with its `toolCallId`, the tool's name in `_meta` and its
//! `rawInput`, and a `tool_call_update` with a `status` of `completed` or `failed` says how it
//! went, a command's exit code in `rawOutput.exit_code`. A subagent has a session of its own.
//!
//! None of this is a documented interface. If it changes, turns lose the list of what
//! they ran, and nothing else.

use crate::proto::{RanInfo, TerminalInfo};
use crate::status;
use crate::term::shown;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// The most calls one turn keeps. Later ones are only counted.
pub const RAN_MAX: usize = 400;
/// How much of a call's argument is kept, in characters.
const WHAT_MAX: usize = 1000;
/// How much of a failed call's result is kept, in characters.
const ERROR_MAX: usize = 300;
/// How many calls that are code are kept to be found again by what they called.
const CODES_MAX: usize = 50;
/// How much of a log's end is read for how its latest turn stands.
const TAIL_BYTES: u64 = 256 * 1024;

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
    #[serde(default)]
    status: Option<String>,
    #[serde(default, rename = "statusUpdatedAt")]
    status_at: Option<u64>,
    #[serde(default, rename = "waitingFor")]
    waiting_for: Option<String>,
}

/// What an agent says it is doing now, in a file of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doing {
    Idle,
    Working,
    /// It waits for the person: for a permission, an answer, or something it doesn't say.
    Waiting(Option<status::Kind>),
}

/// What the agent with this pid is doing, and since when (milliseconds since the
/// epoch), by the file it keeps next to its session logs. `None` for one that keeps no
/// such file (`claude -p`), or whose file says nothing known.
pub fn doing(log: &Path, pid: u32) -> Option<(Doing, u64)> {
    // <config>/projects/<folder>/<id>.jsonl
    let sessions = log.ancestors().nth(3)?.join("sessions");
    let bytes = std::fs::read(sessions.join(format!("{pid}.json"))).ok()?;
    let s: SessionFile = serde_json::from_slice(&bytes).ok()?;
    if s.pid != pid || !in_session(pid, pid, s.proc_start.as_ref(), s.started_at) {
        return None;
    }
    let doing = match s.status.as_deref()? {
        "idle" | "shell" => Doing::Idle,
        "busy" => Doing::Working,
        "waiting" => Doing::Waiting(s.waiting_for.as_deref().and_then(|w| {
            match (w.contains("permission"), w.contains("input")) {
                (true, _) => Some(status::Kind::Permission),
                (_, true) => Some(status::Kind::Question),
                _ => None,
            }
        })),
        _ => return None,
    };
    Some((doing, s.status_at?))
}

/// How Codex's latest turn stands, by its log.
#[derive(Debug, PartialEq)]
pub struct Latest {
    pub at_ms: u64,
    /// Codex's own id for it.
    pub turn: Option<String>,
    pub stands: Stands,
}

#[derive(Debug, PartialEq)]
pub enum Stands {
    /// Under way; and where nobody asked for it, why Codex goes on by itself.
    Began(Option<&'static str>),
    /// Over, with its last words, or what went wrong.
    Over(status::State, Option<String>),
}

/// How Codex's latest turn stands, by the end of its log. `None` where a long turn began
/// before that, and for a log that isn't Codex's.
pub fn codex_latest(log: &Path) -> Option<Latest> {
    let mut file = std::fs::File::open(log).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    let last = tail
        .split(|b| *b == b'\n')
        .rev()
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .filter(|v| v["type"] == "event_msg")
        .find(|v| {
            let kind = v["payload"]["type"].as_str();
            matches!(
                kind,
                Some("task_started" | "task_complete" | "turn_aborted")
            )
        })?;
    let p = &last["payload"];
    let text = |v: &Value| v.as_str().map(str::to_string);
    let stands = match p["type"].as_str()? {
        "task_started" => Stands::Began(match p["turn_attribution"]["turn_trigger"].as_str() {
            Some("goal") => Some("it goes on with its goal"),
            Some("daemon_recovery") => Some("it goes on after a restart"),
            _ => None,
        }),
        "turn_aborted" => Stands::Over(status::State::Idle, None),
        _ if p["error"].is_null() => {
            let said = text(&p["last_agent_message"]);
            Stands::Over(status::State::Done, said.map(|said| without_paths(&said)))
        }
        _ => Stands::Over(status::State::Error, text(&p["error"]["message"])),
    };
    Some(Latest {
        at_ms: last["timestamp"].as_str().and_then(parse_time)?,
        turn: text(&p["turn_id"]),
        stands,
    })
}

/// What Grok Build waits to be allowed to do, by its log: its latest call, which hasn't
/// ended. The hook that tells of a permission only says that it asks.
pub(crate) fn grok_asks(log: &Path) -> Option<String> {
    let mut file = std::fs::File::open(log).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    let mut ended = HashSet::new();
    let lines = tail.split(|b| *b == b'\n').rev();
    for v in lines.filter_map(|l| serde_json::from_slice::<Value>(l).ok()) {
        let u = &v["params"]["update"];
        let id = u["toolCallId"].as_str().unwrap_or("");
        match u["sessionUpdate"].as_str() {
            Some("tool_call_update") if u["status"].is_string() => {
                ended.insert(id.to_string());
            }
            Some("tool_call") if !ended.contains(id) => {
                let named = u["_meta"]["x.ai/tool"]["name"].as_str();
                let tool = named.or(u["title"].as_str())?;
                return Some(asked_of(tool, &u["rawInput"]));
            }
            Some("tool_call") => return None,
            _ => {}
        }
    }
    None
}

/// The end of a log, as whole lines: what is read of a log that may be long.
fn tail_lines(log: &Path) -> Option<Vec<Value>> {
    let mut file = std::fs::File::open(log).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail).ok()?;
    let lines = tail.split(|b| *b == b'\n');
    Some(
        lines
            .filter_map(|l| serde_json::from_slice(l).ok())
            .collect(),
    )
}

/// What Antigravity CLI goes on from where a prompt of its own starts a turn, not one typed:
/// the step before its model's first call, by its transcript, `steps` long by then. None for
/// a prompt typed, or where the transcript doesn't say.
pub(crate) fn antigravity_own(log: &Path, steps: u64) -> Option<String> {
    let lines = tail_lines(log)?;
    let step = lines
        .iter()
        .find(|v| v["step_index"].as_u64() == steps.checked_sub(1))?;
    if step["type"] == "USER_INPUT" && step["source"] == "USER_EXPLICIT" {
        return None;
    }
    let content = antigravity_request(step["content"].as_str().unwrap_or(""));
    let first = content.lines().map(str::trim).find(|l| !l.is_empty());
    let about = first.map(|l| shown(l.as_bytes(), 200));
    Some(about.unwrap_or_else(|| "something it started ended".into()))
}

/// What Antigravity CLI's model said last, by its transcript.
pub(crate) fn antigravity_said(log: &Path) -> Option<String> {
    let lines = tail_lines(log)?;
    lines.iter().rev().find_map(|v| {
        let text = v["content"].as_str().map(str::trim)?;
        (v["type"] == "PLANNER_RESPONSE" && !text.is_empty()).then(|| text.to_string())
    })
}

/// What Droid's model said last, by its session log: the words of its latest message.
pub(crate) fn droid_said(log: &Path) -> Option<String> {
    let lines = tail_lines(log)?;
    lines.iter().rev().find_map(|v| {
        let m = &v["message"];
        if v["type"] != "message" || m["role"] != "assistant" {
            return None;
        }
        let words: Vec<&str> = m["content"]
            .as_array()?
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        let said = words.join("\n");
        let said = said.trim();
        (!said.is_empty()).then(|| said.to_string())
    })
}

/// What Droid waits to be allowed to do, by its session log: its latest call, which has no
/// result yet. The hook that tells of a permission only says that it asks.
pub(crate) fn droid_asks(log: &Path) -> Option<String> {
    let lines = tail_lines(log)?;
    let mut ended = HashSet::new();
    for v in lines.iter().rev().filter(|v| v["type"] == "message") {
        let Some(blocks) = v["message"]["content"].as_array() else {
            continue;
        };
        for b in blocks.iter().rev() {
            match b["type"].as_str() {
                Some("tool_result") => {
                    ended.insert(b["tool_use_id"].as_str().unwrap_or(""));
                }
                Some("tool_use") if !ended.contains(b["id"].as_str().unwrap_or("")) => {
                    let tool = b["name"].as_str()?;
                    return Some(asked_of(tool, &b["input"]));
                }
                Some("tool_use") => return None,
                _ => {}
            }
        }
    }
    None
}

/// Whether a command that an agent asked a permission for runs now, so that it was allowed:
/// nothing else says so before the command ends. `asks` is what the agent asked, such as
/// `Bash: npm publish`.
pub fn allowed(pid: u32, asks: &str) -> bool {
    // A shell takes the quotes off, and may give its place to the one command it was given.
    let packed = |s: &str| -> String {
        let skipped = |c: &char| c.is_whitespace() || "⏎'\"\\".contains(*c);
        s.chars().filter(|c| !skipped(c)).collect()
    };
    let asked = asks.split_once(": ").map_or("", |(_, what)| what);
    let start = asked.strip_suffix('…').map(packed);
    let whole = packed(asked);
    let is_it = |c: &str| match &start {
        Some(start) => !start.is_empty() && packed(c).starts_with(start),
        None => !whole.is_empty() && packed(c) == whole,
    };
    // Grok Build hands its shell the command on a channel of its own: what that shell runs
    // is part of the command.
    let part_of = |c: &str| {
        let c = packed(c);
        let asked = start.as_ref().unwrap_or(&whole);
        !c.is_empty() && asked.contains(&c)
    };
    let kids = |p: u32| {
        all_pids()
            .into_iter()
            .filter(move |c| parent(*c) == Some(p))
    };
    kids(pid).any(|kid| {
        let Some(argv) = proc_argv(kid) else {
            return false;
        };
        let grok = argv.iter().any(|a| a.contains("__grok_user_cmd"));
        argv.last().is_some_and(|c| is_it(c))
            || is_it(&argv.join(" "))
            || grok
                && kids(kid)
                    .filter_map(proc_argv)
                    .any(|a| part_of(&a.join(" ")))
    })
}

/// The id of the conversation a log is of: Claude Code and Codex name the file by it.
pub fn conversation_of(log: &Path) -> Option<String> {
    let name = log.file_stem()?.to_str()?;
    let id = name.get(name.len().checked_sub(36)?..)?;
    let fits = |(i, c): (usize, char)| match i {
        8 | 13 | 18 | 23 => c == '-',
        _ => c.is_ascii_hexdigit(),
    };
    id.chars().enumerate().all(fits).then(|| id.to_string())
}

/// Whether this process has the conversations of many windows (`codex app-server`), so
/// that where it runs and what started it say nothing of any of them.
pub(crate) fn serves_many(pid: u32) -> bool {
    proc_argv(pid).is_some_and(|argv| argv.iter().any(|a| a == "app-server"))
}

/// The terminal of the Codex window that runs this, where all windows share one process.
/// Codex tells the commands it runs which conversation they are in. It tells a server of
/// tools nothing, and Odnu may not know yet which conversation is in a terminal: then the
/// only Codex at work in this folder is the one, and with more there is no telling.
pub fn one_of_many<'a>(
    all: &'a [TerminalInfo],
    conversation: Option<&str>,
    folder: &Path,
) -> Option<&'a TerminalInfo> {
    let its =
        |t: &&TerminalInfo| conversation.is_some() && t.conversation.as_deref() == conversation;
    if let Some(own) = all.iter().find(its) {
        return Some(own);
    }
    let mut at_work = all.iter().filter(|t| {
        let codex = t.records.iter().any(|r| r.app.as_deref() == Some("codex"));
        let here = [&t.dir, &t.cwd].iter().any(|d| Path::new(d) == folder);
        let another = conversation.is_some() && t.conversation.is_some();
        codex && here && t.turn_open && !another
    });
    at_work.next().filter(|_| at_work.next().is_none())
}

/// Codex's home, by the log of a conversation in it.
fn codex_home(log: &Path) -> Option<&Path> {
    let named = |d: &&Path| d.file_name().is_some_and(|n| n == "sessions");
    log.ancestors().find(named)?.parent()
}

/// Whether a Codex has the conversation of this log open: it keeps a file by its id for as
/// long.
pub(crate) fn codex_has_open(log: &Path) -> bool {
    let home = codex_home(log);
    home.zip(conversation_of(log)).is_some_and(|(home, id)| {
        let kept = home.join("thread-writer-locks").join(format!("{id}.lock"));
        kept.exists()
    })
}

/// Codex's own background process, by a log of a conversation in the same home. All windows
/// share it, and Codex replaces it as it updates. It names it in a file.
pub(crate) fn codex_daemon(log: &Path) -> Option<u32> {
    let kept = codex_home(log)?.join("app-server-daemon");
    // Older versions had the second.
    ["daemon.pid", "app-server.pid"].iter().find_map(|name| {
        let says: Value = serde_json::from_slice(&std::fs::read(kept.join(name)).ok()?).ok()?;
        let pid = u32::try_from(says["pid"].as_u64()?).ok()?;
        serves_many(pid).then_some(pid)
    })
}

/// Whether a log has a line from `at` (RFC 3339) or later. Copilot CLI writes its log a
/// moment after the fact, and the hook at its turn's end is logged as it starts.
pub(crate) fn caught_up(log: &Path, at: &str) -> bool {
    let Some(at) = parse_time(at) else {
        return true;
    };
    let Ok(mut file) = std::fs::File::open(log) else {
        return false;
    };
    let len = file.metadata().map_or(0, |m| m.len());
    if file
        .seek(SeekFrom::Start(len.saturating_sub(64 * 1024)))
        .is_err()
    {
        return false;
    }
    let mut tail = Vec::new();
    if file.read_to_end(&mut tail).is_err() {
        return false;
    }
    #[derive(Deserialize)]
    struct Line {
        timestamp: String,
    }
    let whole = tail.rsplit(|b| *b == b'\n').skip(1);
    let mut lines = whole.filter_map(|l| serde_json::from_slice::<Line>(l).ok());
    lines
        .next()
        .and_then(|l| parse_time(&l.timestamp))
        .is_some_and(|last| last >= at)
}

/// Whether the agent went on after `since_ms`: its log, read from byte `from` on, has
/// something it said, or a call that began or ended, from after then.
pub fn went_on(log: &Path, from: u64, since_ms: u64) -> bool {
    #[derive(Deserialize)]
    struct Line {
        #[serde(rename = "type", default)]
        kind: String,
        #[serde(default)]
        timestamp: Option<Value>,
        #[serde(default)]
        payload: Payload,
        /// Grok Build's: the update, and its time in microseconds.
        #[serde(default)]
        params: Params,
        #[serde(default)]
        timestamp_us: Option<u64>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Payload {
        #[serde(rename = "type")]
        kind: String,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Params {
        update: Update,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Update {
        #[serde(rename = "sessionUpdate")]
        kind: String,
        status: Option<String>,
    }
    // Codex's: a command that ended, once it was allowed to run or refused.
    const CODEXS: [&str; 3] = [
        "item_completed",
        "function_call_output",
        "custom_tool_call_output",
    ];
    let Ok(mut file) = std::fs::File::open(log) else {
        return false;
    };
    if file.seek(SeekFrom::Start(from)).is_err() {
        return false;
    }
    BufReader::new(file)
        .split(b'\n')
        .map_while(|l| l.ok())
        .filter_map(|l| serde_json::from_slice::<Line>(&l).ok())
        .any(|l| {
            let went = match l.kind.as_str() {
                "assistant" | "user" | "call-started" => true,
                // Copilot CLI's: a call that began or ended, or what it said.
                "tool.execution_start" | "tool.execution_complete" | "assistant.message" => true,
                "event_msg" | "response_item" => CODEXS.contains(&l.payload.kind.as_str()),
                // Grok Build's: a call, how one went, or what it said. What a call is about
                // to do is written before it is allowed.
                "" => match l.params.update.kind.as_str() {
                    "tool_call" | "agent_message_chunk" => true,
                    "tool_call_update" => l.params.update.status.is_some(),
                    _ => false,
                },
                _ => false,
            };
            let at = match (&l.timestamp, l.timestamp_us) {
                (_, Some(us)) => Some(us / 1000),
                (Some(Value::String(at)), None) => parse_time(at),
                _ => None,
            };
            went && at.is_some_and(|at| at > since_ms)
        })
}

/// When a process started, in its system's own measure, so that another one given the
/// same pid later isn't taken for it. `None` once it is gone.
pub fn born(pid: u32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        proc_stat(pid)
            .filter(|(state, ..)| *state != 'Z')
            .map(|(_, _, start)| start)
    }
    #[cfg(target_os = "macos")]
    {
        crate::procs::info(pid)
            .filter(|p| !p.zombie)
            .map(|p| p.start_ms)
    }
    #[cfg(windows)]
    {
        crate::sys::born_ms(pid)
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        (unsafe { libc::kill(pid as i32, 0) } == 0).then_some(0)
    }
}

/// The process session a process is in, by its leader: a terminal's programs share one.
/// Windows has none.
pub(crate) fn session(pid: u32) -> Option<u32> {
    #[cfg(unix)]
    {
        let leader = unsafe { libc::getsid(pid as libc::pid_t) };
        u32::try_from(leader).ok().filter(|l| *l > 0)
    }
    #[cfg(windows)]
    {
        let _ = pid;
        None
    }
}

/// The process that started this one, or took it over.
pub(crate) fn parent(pid: u32) -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // After "pid (comm)": the state, then the parent.
        let rest = &stat[stat.rfind(')')? + 1..];
        rest.split_whitespace().nth(1)?.parse().ok()
    }
    #[cfg(target_os = "macos")]
    {
        crate::procs::info(pid).map(|p| p.parent)
    }
    #[cfg(windows)]
    {
        crate::sys::parent(pid)
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = pid;
        None
    }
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
        .or_else(|| crate::paths::home_in(&var).map(|h| h.join(".claude")))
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
pub(crate) fn proc_environ(pid: u32) -> Option<HashMap<String, String>> {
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

/// The session logs of a Claude Code whose `projects` folder is shared with this machine,
/// as a sandbox's is, each with when it was last written, the latest last: those of the
/// project at `cwd`, or, where it has no folder there (the sandbox sees it at another
/// path), of every project. Links are left out: the agent writes here, and one could
/// lead anywhere on this machine.
fn shared_logs(projects: &Path, cwd: &Path) -> Vec<(std::time::SystemTime, PathBuf)> {
    let list = |dir: &Path, wanted: fn(&std::fs::FileType) -> bool| -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| wanted(&t)))
            .map(|e| e.path())
            .collect()
    };
    let own = projects.join(project_dir(&cwd.to_string_lossy()));
    let mut folders = list(projects, std::fs::FileType::is_dir);
    if folders.contains(&own) {
        folders = vec![own];
    }
    let mut out: Vec<_> = folders
        .iter()
        .flat_map(|f| list(f, std::fs::FileType::is_file))
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    out.sort();
    out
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

/// On Windows, which has no sessions, the process itself, if it didn't start after its
/// session file says the session began: Windows soon gives a number to another process.
#[cfg(windows)]
fn in_session(pid: u32, leader: u32, _: Option<&Value>, started_at: Option<u64>) -> bool {
    pid == leader
        && crate::sys::born_ms(pid).is_some_and(|b| started_at.is_none_or(|at| b <= at + 1000))
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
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
    /// How many prompts the log has before it: the turn it was made in, where the log's
    /// times are too coarse to say.
    prompt: usize,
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
    /// The prompts typed at the agent, and when: how a turn finds its log where nothing
    /// names it (Codex, Gemini CLI, Claude Code in a sandbox).
    prompts: Vec<(u64, String)>,
    /// The folder the session works in, when the log says (Codex).
    cwd: Option<String>,
    /// The latest calls of Codex's that are code.
    codes: VecDeque<Code>,
    /// Antigravity CLI's calls waiting for the steps that say how they went, in order.
    waiting: VecDeque<String>,
    /// Its times are whole seconds (Antigravity CLI's), so a call may be up to a second
    /// later than it says.
    whole_seconds: bool,
}

/// A call of Codex's that is code, and makes the calls proper.
struct Code {
    id: String,
    at_ms: u64,
    /// The files its patches name.
    patches: Vec<String>,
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
    /// Who said it, where the entry's type doesn't say: Droid's are all `message`.
    #[serde(default)]
    role: Option<String>,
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
        // Most entries hold no call, result or prompt; skip them without parsing.
        let has = |needle: &[u8]| line.windows(needle.len()).any(|w| w == needle);
        // What Odnu's plugin for OpenCode keeps: each line matters.
        if has(b"\"opencode\":\"")
            && let Ok(v) = serde_json::from_slice::<Value>(line)
            && let Some(what) = v["opencode"].as_str()
        {
            return self.opencode_line(what, &v);
        }
        // Each of Antigravity CLI's steps matters, whatever it quotes.
        if has(b"\"step_index\"")
            && has(b"\"created_at\"")
            && let Ok(v) = serde_json::from_slice::<Value>(line)
            && v.get("step_index").is_some()
        {
            return self.antigravity_step(&v);
        }
        if !has(b"\"tool_use\"") && !has(b"\"tool_result\"") {
            if OTHER_NEEDLES.iter().any(|n| has(n)) {
                self.take_other(line);
            }
            return;
        }
        let Ok(e) = serde_json::from_slice::<Entry>(line) else {
            return;
        };
        let Some(Message {
            content: Value::Array(blocks),
            role,
        }) = e.message
        else {
            return;
        };
        // Droid's log is Claude Code's but for this: each entry is a `message`, whoever said it.
        let kind = match e.kind.as_str() {
            "message" => role.as_deref().unwrap_or(""),
            kind => kind,
        };
        match kind {
            "assistant" => {
                let at_ms = e.timestamp.as_deref().and_then(parse_time).unwrap_or(0);
                for b in &blocks {
                    if b["type"] != "tool_use" {
                        continue;
                    }
                    let (Some(id), Some(tool)) = (b["id"].as_str(), b["name"].as_str()) else {
                        continue;
                    };
                    // Droid's patch names the files it changes, each a call of its own.
                    if tool == "ApplyPatch"
                        && let Some(files) = patch_files(&b["input"])
                    {
                        self.patched(id, files, at_ms);
                        continue;
                    }
                    if !self.seen.insert(id.to_string()) {
                        continue;
                    }
                    self.calls.push(Call {
                        id: id.to_string(),
                        tool: shown(tool.as_bytes(), 100),
                        what: what_of(tool, &b["input"]),
                        at_ms,
                        by: e.sidechain.then(|| "a subagent".to_string()),
                        prompt: self.prompts.len(),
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
                    let error = (b["is_error"] == true).then(|| {
                        droid_failed(&b["content"]).unwrap_or_else(|| result_text(&b["content"]))
                    });
                    self.results.insert(id.to_string(), error);
                }
            }
            _ => {}
        }
    }
}

/// What a Codex, Gemini CLI, Copilot CLI, Grok Build or Droid line holds that matters here.
const OTHER_NEEDLES: [&[u8]; 14] = [
    b"\"function_call",
    b"\"custom_tool_call",
    b"\"local_shell_call\"",
    b"\"item_completed\"",
    b"\"session_meta\"",
    b"\"user_message\"",
    b"\"toolCalls\"",
    b"\"type\":\"user\"",
    b"\"type\":\"session.start\"",
    b"\"type\":\"user.message\"",
    b"\"type\":\"tool.execution_",
    b"\"sessionUpdate\":\"tool_call",
    b"\"sessionUpdate\":\"user_message_chunk\"",
    // Droid's prompts.
    b"\"type\":\"message\"",
];

impl File {
    /// A line of a Codex rollout, a Gemini CLI chat, a Copilot CLI log or a Grok Build log.
    fn take_other(&mut self, line: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if let Some(update) = v["params"].get("update") {
            let at_us = v["timestamp_us"].as_u64().unwrap_or(0);
            return self.grok_update(update, at_us / 1000);
        }
        let at_ms = v["timestamp"].as_str().and_then(parse_time).unwrap_or(0);
        match v["type"].as_str() {
            Some("session_meta") => {
                self.cwd = v["payload"]["cwd"].as_str().map(String::from);
            }
            Some("response_item") => self.codex_item(&v["payload"], at_ms),
            Some("event_msg") => self.codex_event(&v["payload"], at_ms),
            Some("gemini") => self.gemini_calls(&v["toolCalls"], at_ms),
            Some("session.start") => {
                self.cwd = v["data"]["context"]["cwd"].as_str().map(String::from);
            }
            Some("user.message") => {
                let text = v["data"]["content"].as_str().unwrap_or("").trim();
                if !text.is_empty() {
                    self.prompts.push((at_ms, text.to_string()));
                }
            }
            Some("tool.execution_start") => {
                let d = &v["data"];
                let (Some(id), Some(tool)) = (d["toolCallId"].as_str(), d["toolName"].as_str())
                else {
                    return;
                };
                let what = what_of(tool, &d["arguments"]);
                self.call(id.to_string(), id, tool, what, at_ms);
            }
            Some("tool.execution_complete") => self.copilot_done(&v["data"]),
            // Droid's prompt is a `message` of the user's that only the model doesn't see
            // the like of: what Droid tells its model, and what it tells you, is marked so.
            Some("message") => {
                let m = &v["message"];
                let Some(blocks) = m["content"].as_array() else {
                    return;
                };
                let typed = m["role"] == "user"
                    && m.get("visibility").is_none()
                    && m["systemNotice"] != true
                    && blocks.iter().all(|b| b["type"] == "text");
                let text = blocks
                    .iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let text = text.trim();
                if typed && !text.is_empty() {
                    self.prompts.push((at_ms, text.to_string()));
                }
            }
            // Claude Code's prompts are `user` entries too, with a `message`.
            Some("user") if v.get("message").is_none() => self.gemini_user(&v["content"], at_ms),
            Some("user") if v["isMeta"] != true && v["isSidechain"] != true => {
                let content = &v["message"]["content"];
                let text = match content.as_array() {
                    Some(blocks) => blocks
                        .iter()
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    None => content.as_str().unwrap_or_default().to_string(),
                };
                if !text.is_empty() {
                    self.prompts.push((at_ms, text));
                }
            }
            _ => {}
        }
    }

    /// How one of Copilot CLI's calls went. A command that ran and failed went well as a
    /// call: its exit code says it failed.
    fn copilot_done(&mut self, d: &Value) {
        let Some(id) = d["toolCallId"].as_str() else {
            return;
        };
        let out = d["result"]["content"].as_str().unwrap_or("");
        // What Copilot adds to a command's output: `<shellId: 0 completed with exit code 1>`.
        let out = out
            .rsplit_once("<shellId:")
            .map_or(out, |(printed, _)| printed);
        let out = result_text(&Value::String(out.trim().to_string()));
        let error = match (
            d["success"].as_bool(),
            d["shellExecution"]["exitCode"].as_i64(),
        ) {
            (Some(false), _) => {
                let said = d["error"]["message"].as_str().map(str::trim);
                let said = said.filter(|m| !m.is_empty()).unwrap_or(&out);
                Some(shown(said.as_bytes(), ERROR_MAX))
            }
            (_, Some(code)) if code != 0 => Some(with_output(&format!("exit code {code}"), &out)),
            _ => None,
        };
        self.results.insert(id.to_string(), error);
    }

    /// One of the updates Grok Build logs: a prompt, a call, or how a call went.
    fn grok_update(&mut self, u: &Value, at_ms: u64) {
        match u["sessionUpdate"].as_str() {
            Some("user_message_chunk") => {
                let text = u["content"]["text"].as_str().unwrap_or("").trim();
                if !text.is_empty() {
                    self.prompts.push((at_ms, text.to_string()));
                }
            }
            Some("tool_call") => {
                let Some(id) = u["toolCallId"].as_str() else {
                    return;
                };
                let named = u["_meta"]["x.ai/tool"]["name"].as_str();
                let tool = named.or(u["title"].as_str()).unwrap_or("?");
                let what = what_of(tool, &u["rawInput"]);
                self.call(id.to_string(), id, tool, what, at_ms);
            }
            Some("tool_call_update") => self.grok_done(u),
            _ => {}
        }
    }

    /// How one of Grok Build's calls went, once it has: it `failed`, with why, or it
    /// `completed`, which a command did however it ended, its exit code saying that.
    fn grok_done(&mut self, u: &Value) {
        let Some(id) = u["toolCallId"].as_str() else {
            return;
        };
        let parts = u["content"].as_array().into_iter().flatten();
        let text: Vec<&str> = parts
            .filter_map(|p| p["content"]["text"].as_str())
            .collect();
        let text = result_text(&Value::String(text.join("\n")));
        let error = match u["status"].as_str() {
            Some("failed") => Some(text),
            Some("completed") => match u["rawOutput"]["exit_code"].as_i64() {
                Some(code) if code != 0 => Some(with_output(&format!("exit code {code}"), &text)),
                _ => None,
            },
            _ => return,
        };
        self.results.insert(id.to_string(), error);
    }

    /// One of the steps Antigravity CLI's transcript has: a prompt typed, a response of its
    /// model's with the calls it made, or a step that says how one of them went. The steps
    /// name no call: those after a response with calls say how each went, in order, each
    /// written once it is over. Its times are whole seconds.
    fn antigravity_step(&mut self, v: &Value) {
        self.whole_seconds = true;
        let at_ms = v["created_at"].as_str().and_then(parse_time).unwrap_or(0);
        let step = v["step_index"].as_u64().unwrap_or(0);
        match v["type"].as_str() {
            // What a hook puts in comes as the system's: only what was typed is a prompt.
            Some("USER_INPUT") => {
                if v["source"] == "USER_EXPLICIT" {
                    let text = antigravity_request(v["content"].as_str().unwrap_or(""));
                    if !text.is_empty() {
                        self.prompts.push((at_ms, text));
                    }
                }
            }
            Some("PLANNER_RESPONSE") => {
                let calls = v["tool_calls"].as_array().into_iter().flatten();
                for (i, c) in calls.enumerate() {
                    let Some(tool) = c["name"].as_str() else {
                        continue;
                    };
                    let id = format!("{step}.{i}");
                    self.call(id.clone(), &id, tool, what_of(tool, &c["args"]), at_ms);
                    self.waiting.push_back(id);
                }
            }
            _ if v["source"] == "MODEL" => {
                let Some(id) = self.waiting.pop_front() else {
                    return;
                };
                let out = antigravity_output(v["content"].as_str().unwrap_or(""));
                let error = match (v["status"].as_str(), v["exit_code"].as_i64()) {
                    (Some("DONE"), Some(code)) if code != 0 => {
                        Some(with_output(&format!("exit code {code}"), &out))
                    }
                    (Some("DONE"), _) => None,
                    _ => {
                        let said = v["error"].as_str().map(str::trim);
                        let said = said.filter(|e| !e.is_empty()).unwrap_or(&out);
                        Some(shown(said.as_bytes(), ERROR_MAX))
                    }
                };
                self.results.insert(id, error);
            }
            _ => {}
        }
    }

    /// One line of what Odnu's plugin for OpenCode keeps of a session, OpenCode's own being
    /// in a database: a prompt typed, a call with its input, or how a call went. OpenCode's
    /// shell says a command's exit code, and none for one that was stopped before it ended.
    fn opencode_line(&mut self, what: &str, v: &Value) {
        let at_ms = v["at"].as_u64().unwrap_or(0);
        match what {
            "prompt" => {
                let text = v["text"].as_str().unwrap_or("").trim();
                if !text.is_empty() {
                    self.prompts.push((at_ms, text.to_string()));
                }
            }
            "call" => {
                let (Some(id), Some(tool)) = (v["id"].as_str(), v["tool"].as_str()) else {
                    return;
                };
                match patch_files(&v["input"]) {
                    Some(files) => self.patched(id, files, at_ms),
                    None => self.call(id.to_string(), id, tool, what_of(tool, &v["input"]), at_ms),
                }
            }
            "result" => {
                let Some(id) = v["id"].as_str() else {
                    return;
                };
                let out = opencode_output(v["output"].as_str().unwrap_or(""));
                let error = match (v["status"].as_str(), v["exit"].as_i64()) {
                    (Some("error"), _) => {
                        let said = v["error"].as_str().map(str::trim);
                        let said = said.filter(|e| !e.is_empty()).unwrap_or(&out);
                        Some(shown(said.as_bytes(), ERROR_MAX))
                    }
                    (Some("completed"), Some(code)) if code != 0 => {
                        Some(with_output(&format!("exit code {code}"), &out))
                    }
                    (Some("completed"), None) if v["tool"] == "bash" => return,
                    (Some("completed"), _) => None,
                    _ => return,
                };
                self.results.insert(id.to_string(), error);
            }
            _ => {}
        }
    }

    fn call(&mut self, key: String, id: &str, tool: &str, what: String, at_ms: u64) {
        if self.seen.insert(key) {
            self.calls.push(Call {
                id: id.to_string(),
                tool: shown(tool.as_bytes(), 100),
                what,
                at_ms,
                by: None,
                prompt: self.prompts.len(),
            });
        }
    }

    fn codex_item(&mut self, p: &Value, at_ms: u64) {
        let id = p["call_id"].as_str().unwrap_or("");
        let name = p["name"].as_str().unwrap_or("?");
        let input = match p["type"].as_str() {
            Some("function_call") => p["arguments"]
                .as_str()
                .and_then(|a| serde_json::from_str::<Value>(a).ok())
                .unwrap_or(Value::Null),
            Some("custom_tool_call") => serde_json::json!({ "input": p["input"] }),
            Some("local_shell_call") => serde_json::json!({ "command": p["action"]["command"] }),
            Some("function_call_output" | "custom_tool_call_output") => {
                let out = match &p["output"] {
                    Value::String(s) => s.clone(),
                    Value::Array(parts) => parts
                        .iter()
                        .filter_map(|part| part["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    v => v["output"].as_str().unwrap_or("").to_string(),
                };
                // The command's own end (`item_completed`) comes first and says it better.
                if !self.code_over(id, &out) && !self.results.contains_key(id) {
                    let error = exit_error(&out).or_else(|| unfit(&out));
                    self.results.insert(id.to_string(), error);
                }
                return;
            }
            _ => return,
        };
        // To wait for code that runs is no call of its own.
        if id.is_empty() || name == "wait" && input.get("cell_id").is_some() {
            return;
        }
        let name = if p["type"] == "local_shell_call" {
            "shell"
        } else {
            name
        };
        if p["type"] == "custom_tool_call" && name == "exec" {
            let code = p["input"].as_str().unwrap_or("");
            // In quotes, a line ends with a backslash and an n.
            let lines = serde_json::json!({ "patch": code.replace("\\n", "\n") });
            self.codes.push_back(Code {
                id: id.to_string(),
                at_ms,
                patches: patch_files(&lines).unwrap_or_default(),
            });
            if self.codes.len() > CODES_MAX {
                self.codes.pop_front();
            }
            let what = shown(code.trim().replace('\n', " ⏎ ").as_bytes(), WHAT_MAX);
            self.call(id.to_string(), id, name, what, at_ms);
            return;
        }
        self.codex_call(id, name, &input, at_ms);
    }

    /// A call of a tool. A patch, as a tool or through the shell, is one call per file it
    /// writes.
    fn codex_call(&mut self, id: &str, name: &str, input: &Value, at_ms: u64) {
        match patch_files(input) {
            Some(files) => self.patched(id, files, at_ms),
            None => self.call(id.to_string(), id, name, what_of(name, input), at_ms),
        }
    }

    fn patched(&mut self, id: &str, files: Vec<String>, at_ms: u64) {
        for f in files {
            self.call(format!("{id}\0{f}"), id, "apply_patch", f, at_ms);
        }
    }

    /// Whether a call that has ended was code, and what is known of it then.
    fn code_over(&mut self, id: &str, out: &str) -> bool {
        let Some(code) = self.codes.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        // It goes on, and the model waits for it with other calls.
        if out.starts_with("Script running") {
            return true;
        }
        let (at_ms, patches) = (code.at_ms, std::mem::take(&mut code.patches));
        // A patch that doesn't fit has no entry of its own: only what the code got back
        // tells of it.
        if let Some(why) = unfit(out) {
            let wrote = |f: &String| {
                let after = |c: &Call| c.tool == "apply_patch" && c.at_ms >= at_ms;
                let same = |c: &Call| Path::new(&c.what).ends_with(f);
                self.calls.iter().any(|c| after(c) && same(c))
            };
            let files: Vec<String> = patches.into_iter().filter(|f| !wrote(f)).collect();
            if !files.is_empty() {
                self.calls.retain(|c| c.id != id);
                self.patched(&format!("{id}\0"), files, at_ms);
                self.results.insert(format!("{id}\0"), Some(why));
                return true;
            }
        }
        let error = out.strip_prefix("Script failed").map(|rest| {
            let said = rest.split_once("Output:").map_or(rest, |(_, said)| said);
            result_text(&Value::String(said.to_string()))
        });
        self.results.insert(id.to_string(), error);
        true
    }

    /// What was called from code says more than the code, which goes from the list. A
    /// command may end long after the code that started it.
    fn code_called(&mut self, id: &str, began_ms: u64) {
        let before = |c: &&Code| id.starts_with("exec-") && c.at_ms <= began_ms;
        if let Some(code) = self.codes.iter().rev().find(before) {
            self.calls.retain(|c| c.id != code.id);
        }
    }

    fn codex_event(&mut self, p: &Value, at_ms: u64) {
        match p["type"].as_str() {
            Some("item_completed") => {
                let item = &p["item"];
                let id = item["id"].as_str().unwrap_or("");
                // One that the model called itself is there already, by what it asked for.
                let new = !self.calls.iter().any(|c| c.id == id);
                let began_ms = p["started_at_ms"].as_u64().unwrap_or(at_ms);
                let status = item["status"].as_str().unwrap_or("");
                match item["type"].as_str() {
                    Some("CommandExecution") => {
                        let code = item["exit_code"].as_i64();
                        let failed =
                            matches!(status, "failed" | "declined") || code.is_some_and(|c| c != 0);
                        let error = failed.then(|| {
                            let head = match code {
                                Some(c) if c != 0 => format!("exit code {c}"),
                                _ => status.to_string(),
                            };
                            with_output(&head, &result_text(&item["aggregated_output"]))
                        });
                        self.results.insert(id.to_string(), error);
                        // A command of the person's own, and more of one that runs, are none
                        // of these.
                        let source = item["source"].as_str().unwrap_or("");
                        if new && !["user_shell", "unified_exec_interaction"].contains(&source) {
                            self.code_called(id, began_ms);
                            let input = serde_json::json!({ "command": item["command"] });
                            self.codex_call(id, "exec_command", &input, began_ms);
                        }
                    }
                    Some("FileChange") => {
                        let error = matches!(status, "failed" | "declined")
                            .then(|| with_output(status, &result_text(&item["stderr"])));
                        self.results.insert(id.to_string(), error);
                        if new && let Some(changes) = item["changes"].as_object() {
                            self.code_called(id, began_ms);
                            let moved = changes.values().filter_map(|c| c["move_path"].as_str());
                            let files = changes.keys().map(String::as_str).chain(moved);
                            let mut files: Vec<String> =
                                files.map(|f| shown(f.as_bytes(), WHAT_MAX)).collect();
                            files.sort();
                            self.patched(id, files, began_ms);
                        }
                    }
                    Some("McpToolCall") => {
                        let error =
                            (status == "failed" || item["result"]["isError"] == true).then(|| {
                                match item["error"]["message"].as_str() {
                                    Some(why) => result_text(&Value::String(why.to_string())),
                                    None => result_text(&item["result"]["content"]),
                                }
                            });
                        self.results.insert(id.to_string(), error);
                        if new {
                            self.code_called(id, began_ms);
                            let named = |k: &str| item[k].as_str().unwrap_or("?").to_string();
                            let tool = format!("mcp__{}__{}", named("server"), named("tool"));
                            let what = what_of(&tool, &item["arguments"]);
                            self.call(id.to_string(), id, &tool, what, began_ms);
                        }
                    }
                    // A search has no other entry, whoever called it.
                    Some("WebSearch" | "Extension") if new && item["query"].is_string() => {
                        self.code_called(id, began_ms);
                        let (tool, what) = match item["action"]["url"].as_str() {
                            Some(url) => ("web_fetch", url),
                            None => ("web_search", item["query"].as_str().unwrap_or("")),
                        };
                        let what = shown(what.as_bytes(), WHAT_MAX);
                        self.call(id.to_string(), id, tool, what, began_ms);
                        self.results.insert(id.to_string(), None);
                    }
                    Some("UserMessage") => {
                        if let Some(text) = first_text(&item["content"]) {
                            self.prompts.push((at_ms, text));
                        }
                    }
                    _ => {}
                }
            }
            // Before `UserMessage` items, Codex logged a prompt this way.
            Some("user_message") => {
                if let Some(text) = p["message"].as_str() {
                    self.prompts.push((at_ms, text.to_string()));
                }
            }
            _ => {}
        }
    }

    /// A Gemini CLI message's calls. The message is written again each time a call's
    /// status changes: the first time adds the call, the last says how it ended.
    fn gemini_calls(&mut self, calls: &Value, at_ms: u64) {
        let Some(calls) = calls.as_array() else {
            return;
        };
        for c in calls {
            let (Some(id), Some(name)) = (c["id"].as_str(), c["name"].as_str()) else {
                continue;
            };
            let at = c["timestamp"]
                .as_str()
                .and_then(parse_time)
                .unwrap_or(at_ms);
            self.call(id.to_string(), id, name, what_of(name, &c["args"]), at);
            let response = &c["result"][0]["functionResponse"]["response"];
            match c["status"].as_str() {
                Some("success") => {
                    let error = match name {
                        "run_shell_command" => {
                            exit_error(response["output"].as_str().unwrap_or(""))
                        }
                        _ => None,
                    };
                    self.results.insert(id.to_string(), error);
                }
                Some("error" | "cancelled") => {
                    let why = response["error"]
                        .as_str()
                        .or(response["output"].as_str())
                        .map(|t| result_text(&Value::String(t.to_string())))
                        .filter(|t| !t.is_empty())
                        .unwrap_or_else(|| c["status"].as_str().unwrap_or("").to_string());
                    self.results.insert(id.to_string(), Some(why));
                }
                _ => {}
            }
        }
    }

    /// A Gemini CLI `user` message: a prompt, or what calls gave back.
    fn gemini_user(&mut self, content: &Value, at_ms: u64) {
        let Some(parts) = content.as_array() else {
            return;
        };
        for part in parts {
            if let Some(r) = part.get("functionResponse") {
                // Calls whose message never said how they ended.
                if let Some(id) = r["id"].as_str()
                    && !self.results.contains_key(id)
                {
                    let response = &r["response"];
                    let error = match response["error"].as_str() {
                        Some(e) => Some(result_text(&Value::String(e.to_string()))),
                        None if r["name"] == "run_shell_command" => {
                            exit_error(response["output"].as_str().unwrap_or(""))
                        }
                        None => None,
                    };
                    self.results.insert(id.to_string(), error);
                }
            }
        }
        if let Some(text) = parts.iter().find_map(|p| p["text"].as_str())
            && !text.starts_with("<session_context>")
        {
            self.prompts.push((at_ms, text.to_string()));
        }
    }
}

/// The first text in a list of content parts.
fn first_text(content: &Value) -> Option<String> {
    content
        .as_array()?
        .iter()
        .find_map(|p| p["text"].as_str())
        .map(String::from)
}

/// A shell command's failure, from what a tool gave back: Codex's "Process exited with
/// code N" or Gemini CLI's "Exit Code: N", other than 0.
fn exit_error(out: &str) -> Option<String> {
    let code = out.lines().find_map(|l| {
        let l = l.trim();
        l.strip_prefix("Process exited with code ")
            .or_else(|| l.strip_prefix("Exit Code: "))
            .and_then(|c| c.trim().parse::<i64>().ok())
    })?;
    if code == 0 {
        return None;
    }
    // What the command printed, without the lines about how it ran. Gemini CLI puts
    // the first printed line after "Output: ".
    const ABOUT: [&str; 6] = [
        "Chunk ID:",
        "Wall time:",
        "Process exited with code",
        "Original token count:",
        "Exit Code:",
        "Process Group PGID:",
    ];
    let printed: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter_map(|l| match l.strip_prefix("Output:").map(str::trim) {
            Some(rest) => (!rest.is_empty() && rest != "(empty)").then_some(rest),
            None => {
                let about =
                    l.is_empty() || l.starts_with('<') || ABOUT.iter().any(|p| l.starts_with(p));
                (!about).then_some(l)
            }
        })
        .collect();
    let text = result_text(&Value::String(printed.join("\n")));
    Some(with_output(&format!("exit code {code}"), &text))
}

/// How a command ended, then what it printed, if anything, within the length an error
/// keeps.
/// A command of Droid's that failed, as the other agents' are shown: `exit code 1 · …`. Droid
/// says `Error: Command failed (exit code: 1)` before what the command printed, and
/// `[Process exited with code 1]` after it.
fn droid_failed(content: &Value) -> Option<String> {
    let rest = content
        .as_str()?
        .strip_prefix("Error: Command failed (exit code: ")?;
    let (code, printed) = rest.split_once(')')?;
    let printed = printed
        .rsplit_once("[Process exited with code")
        .map_or(printed, |(printed, _)| printed);
    let printed = result_text(&Value::String(printed.trim().to_string()));
    Some(with_output(&format!("exit code {}", code.trim()), &printed))
}

fn with_output(head: &str, out: &str) -> String {
    match out.is_empty() {
        true => head.to_string(),
        false => shown(format!("{head} · {out}").as_bytes(), ERROR_MAX),
    }
}

/// Why Codex didn't take a patch, from what the call gave back.
fn unfit(out: &str) -> Option<String> {
    let said = out
        .lines()
        .find(|l| l.contains("apply_patch verification failed"))?;
    Some(shown(said.trim().as_bytes(), ERROR_MAX))
}

/// What an agent said, with the names of files alone where it made links of them, as Codex
/// does: `[a.html](/home/you/app/a.html)`. A web address stays.
pub(crate) fn without_paths(said: &str) -> String {
    let mut out = String::with_capacity(said.len());
    let mut rest = said;
    while let Some(open) = rest.find('[') {
        let (before, from) = rest.split_at(open);
        out.push_str(before);
        let link = from[1..].split_once("](").and_then(|(name, to)| {
            // A path with a space in it is in `<` and `>`.
            let (to, after, spaces) = match to.strip_prefix('<') {
                Some(to) => to.split_once(">)").map(|(to, after)| (to, after, true))?,
                None => to.split_once(')').map(|(to, after)| (to, after, false))?,
            };
            let file = !to.contains("://") && (spaces || !to.contains(char::is_whitespace));
            let named = !name.is_empty() && !name.contains(['[', '\n']);
            (file && named).then_some((name, after))
        });
        (out, rest) = match link {
            Some((name, after)) => (out + name, after),
            None => (out + "[", &from[1..]),
        };
    }
    out + rest
}

/// The files a Codex patch writes, when a call carries one: as `apply_patch`'s input,
/// or in a command that runs `apply_patch`.
fn patch_files(input: &Value) -> Option<Vec<String>> {
    let text = ["input", "cmd", "command", "patch", "patchText"]
        .iter()
        .find_map(|k| match &input[*k] {
            Value::String(s) => Some(s.clone()),
            Value::Array(a) => Some(
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            _ => None,
        })?;
    if !text.contains("*** Begin Patch") {
        return None;
    }
    let mut files = Vec::new();
    for l in text.lines() {
        for head in [
            "*** Add File: ",
            "*** Update File: ",
            "*** Delete File: ",
            "*** Move to: ",
        ] {
            if let Some(f) = l.strip_prefix(head) {
                let f = shown(f.trim().as_bytes(), WHAT_MAX);
                if !f.is_empty() && !files.contains(&f) {
                    files.push(f);
                }
            }
        }
    }
    (!files.is_empty()).then_some(files)
}

/// What Codex asks a permission for, by its hook's words: a command, the files a patch
/// writes, or another tool.
pub(crate) fn asked_of(tool: &str, input: &Value) -> String {
    let what = match patch_files(input) {
        Some(files) => files.join(", "),
        None => what_of(tool, input),
    };
    match what.is_empty() {
        true => tool.to_string(),
        false => format!("{tool}: {what}"),
    }
}

/// The argument that says what a call did, on one line.
pub(crate) fn what_of(tool: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    let text = match tool {
        // A multi-line command (a heredoc, say) stays readable on one line. Droid's is
        // `Execute`.
        "Bash" | "Execute" => s("command").trim().replace('\n', " ⏎ "),
        // Droid's `Create` writes a file, as Claude Code's `Write` does.
        "Edit" | "MultiEdit" | "Write" | "Read" | "Create" => s("file_path"),
        // Claude Code's once, and Droid's, which names the folder otherwise.
        "LS" => ["directory_path", "path"]
            .iter()
            .find_map(|k| input[*k].as_str())
            .unwrap_or("")
            .to_string(),
        "NotebookEdit" | "NotebookRead" => s("notebook_path"),
        "Grep" | "Glob" => {
            // Droid's `Glob` takes patterns, in a folder.
            let pattern = match &input["patterns"] {
                Value::Array(p) => p
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", "),
                _ => s("pattern"),
            };
            let place = ["path", "folder"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .filter(|p| !p.is_empty());
            match place {
                Some(path) => format!("{pattern} in {path}"),
                None => pattern,
            }
        }
        // Droid's is `FetchUrl`.
        "WebFetch" | "FetchUrl" => s("url"),
        "WebSearch" => s("query"),
        // Codex: a command as one string, or as the words to run.
        "exec_command" | "shell" | "shell_command" | "local_shell" => {
            let command = match (&input["cmd"], &input["command"]) {
                (Value::String(c), _) | (_, Value::String(c)) => c.clone(),
                (_, Value::Array(words)) => {
                    let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
                    // `bash -lc "…"`: the "…" is the command.
                    match words.as_slice() {
                        [sh, flag, c]
                            if sh.ends_with("sh")
                                && flag.starts_with('-')
                                && flag.ends_with('c') =>
                        {
                            c.to_string()
                        }
                        w => w.join(" "),
                    }
                }
                _ => String::new(),
            };
            command.trim().replace('\n', " ⏎ ")
        }
        // Gemini CLI, Copilot CLI's shells and Grok Build's.
        "run_shell_command" | "bash" | "powershell" | "run_terminal_command" => {
            s("command").trim().replace('\n', " ⏎ ")
        }
        // Antigravity CLI's.
        "run_command" => s("CommandLine").trim().replace('\n', " ⏎ "),
        // Copilot CLI's files, and OpenCode's (`filePath`).
        "view" | "create" | "edit" | "read" => ["path", "filePath"]
            .iter()
            .find_map(|k| input[*k].as_str())
            .unwrap_or("")
            .to_string(),
        // Gemini CLI's files, Grok Build's (`read_file` names its file `target_file`), and
        // Antigravity CLI's (`Path`).
        "write_file" | "replace" | "read_file" | "write" | "search_replace" | "edit_file" => [
            "file_path",
            "absolute_path",
            "path",
            "target_file",
            "Path",
            "filePath",
        ]
        .iter()
        .find_map(|k| input[*k].as_str())
        .unwrap_or("")
        .to_string(),
        "list_directory" | "list_dir" | "list" => ["dir_path", "path", "target_directory"]
            .iter()
            .find_map(|k| input[*k].as_str())
            .unwrap_or("")
            .to_string(),
        "glob" | "grep" | "grep_search" | "search_file_content" => {
            match ["dir_path", "path"]
                .iter()
                .find_map(|k| input[*k].as_str())
                .filter(|p| !p.is_empty())
            {
                Some(path) => format!("{} in {path}", s("pattern")),
                None => s("pattern"),
            }
        }
        // Gemini CLI's asks a question of a page, Copilot CLI's and OpenCode's name it.
        "web_fetch" | "webfetch" => match input["url"].as_str() {
            Some(url) => url.to_string(),
            None => s("prompt"),
        },
        "google_web_search" | "web_search" | "search_web" | "websearch" => s("query"),
        "Agent" | "Task" | "task" | "spawn_subagent" => s("description"),
        "invoke_subagent" => ["Role", "TypeName"]
            .iter()
            .find_map(|k| input[*k].as_str())
            .unwrap_or("")
            .to_string(),
        "Skill" | "skill" => ["skill", "name", "command"]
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

/// What was typed at Antigravity CLI: its prompt step holds it between `<USER_REQUEST>` and
/// `</USER_REQUEST>`, with what the CLI adds after it.
fn antigravity_request(content: &str) -> String {
    let asked = content
        .split_once("<USER_REQUEST>")
        .and_then(|(_, rest)| rest.split_once("</USER_REQUEST>"))
        .map_or(content, |(asked, _)| asked);
    asked.trim().to_string()
}

/// What one of Antigravity CLI's calls printed, on one line: a command's output, after the
/// times its step begins with.
fn antigravity_output(content: &str) -> String {
    let printed = match content.split_once("Command output:\n") {
        Some((_, printed)) => printed.to_string(),
        None => content
            .lines()
            .filter(|l| !l.starts_with("Created At:") && !l.starts_with("Completed At:"))
            .collect::<Vec<_>>()
            .join("\n"),
    };
    result_text(&Value::String(printed.trim().to_string()))
}

/// What one of OpenCode's calls gave back, on one line: without what its shell adds to a
/// command's output (`<shell_metadata>` and the lines in it) or says when there was none.
fn opencode_output(content: &str) -> String {
    let mut printed = String::new();
    let mut rest = content;
    while let Some((before, after)) = rest.split_once("<shell_metadata>") {
        printed.push_str(before);
        rest = after
            .split_once("</shell_metadata>")
            .map_or("", |(_, tail)| tail);
    }
    printed.push_str(rest);
    let printed = printed.trim();
    let printed = if printed == "(no output)" {
        ""
    } else {
        printed
    };
    result_text(&Value::String(printed.to_string()))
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

/// A file path relative to the repository, when it is inside it. A path that names the
/// repository another way than `root` does, through a link or by Windows's short names
/// (`C:\Users\RUNNER~1`, where `root` has the long ones), is compared as the file system
/// resolves it.
fn shorter(what: &str, tool: &str, root: Option<&Path>) -> String {
    let file_tool = matches!(
        tool,
        "Edit"
            | "MultiEdit"
            | "Write"
            | "Create"
            | "LS"
            | "Read"
            | "NotebookEdit"
            | "NotebookRead"
            | "write_file"
            | "replace"
            | "read_file"
            | "apply_patch"
            | "view"
            | "create"
            | "edit"
            | "write"
            | "search_replace"
            | "edit_file"
            | "read"
    );
    let Some(root) = root.filter(|_| file_tool) else {
        return what.to_string();
    };
    let inside = |path: &Path, root: &Path| {
        path.strip_prefix(root)
            .ok()
            .filter(|rest| !rest.as_os_str().is_empty())
            .map(|rest| rest.display().to_string())
    };
    let path = Path::new(what);
    if let Some(rest) = inside(path, root) {
        return rest;
    }
    if path.is_absolute()
        && let (Some(path), Ok(root)) = (resolved(path), std::fs::canonicalize(root))
        && let Some(rest) = inside(&path, &root)
    {
        return rest;
    }
    what.to_string()
}

/// A path as the file system resolves it, links and short names included. A file that is
/// gone (a turn deleted it, or it was undone) is resolved through the nearest folder above
/// it that is still there.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(mut found) = std::fs::canonicalize(at) {
            found.extend(rest.iter().rev());
            return Some(found);
        }
        rest.push(at.file_name()?);
        at = at.parent()?;
    }
}

/// The agent CLIs that keep a log Odnu can read but name it nowhere a terminal could look.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Codex,
    Gemini,
    Grok,
    Antigravity,
}

/// Which of them a process runs: by the program's name, or when the program is an
/// interpreter (Codex's and Gemini CLI's npm launchers run under node), its script's.
/// macOS's framework Python runs as `…/Python.app/Contents/MacOS/Python`.
fn kind_of(argv: &[String]) -> Option<Kind> {
    let base = |a: &String| {
        let name = Path::new(a).file_name()?.to_str()?;
        Some(
            [".js", ".mjs", ".cjs", ".py"]
                .iter()
                .find_map(|ext| name.strip_suffix(ext))
                .unwrap_or(name)
                .to_string(),
        )
    };
    let mut name = base(argv.first()?)?;
    let interpreter = ["node", "bun", "deno"].contains(&name.as_str())
        || name.to_ascii_lowercase().starts_with("python");
    if interpreter {
        name = argv
            .iter()
            .skip(1)
            .find(|a| !a.starts_with('-'))
            .and_then(base)?;
    }
    match name.as_str() {
        "codex" => Some(Kind::Codex),
        "gemini" => Some(Kind::Gemini),
        "grok" => Some(Kind::Grok),
        // Antigravity CLI's installer names it `agy`; its archive, `antigravity`.
        "agy" | "antigravity" => Some(Kind::Antigravity),
        _ => None,
    }
}

/// A Codex, Gemini CLI, Grok Build or Antigravity CLI running in a terminal's process
/// session: where it keeps its files, and the folder it works in.
#[derive(Debug, PartialEq)]
struct Agent {
    kind: Kind,
    home: PathBuf,
    cwd: Option<String>,
}

fn agent(argv: &[String], env: &HashMap<String, String>, cwd: Option<String>) -> Option<Agent> {
    let kind = kind_of(argv)?;
    let var = |k: &str| env.get(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let user = || crate::paths::home_in(|k| env.get(k).cloned());
    let home = match kind {
        Kind::Codex => var("CODEX_HOME").or_else(|| Some(user()?.join(".codex")))?,
        Kind::Gemini => var("GEMINI_CLI_HOME").or_else(user)?.join(".gemini"),
        Kind::Grok => var("GROK_HOME").or_else(|| Some(user()?.join(".grok")))?,
        Kind::Antigravity => user()?.join(".gemini").join("antigravity-cli"),
    };
    Some(Agent { kind, home, cwd })
}

/// The Codex, Gemini, Grok Build and Antigravity CLIs running in `leader`'s process session.
fn session_agents(leader: u32) -> Vec<Agent> {
    let mut agents: Vec<Agent> = Vec::new();
    for pid in session_pids(leader) {
        let Some(argv) = proc_argv(pid).filter(|a| kind_of(a).is_some()) else {
            continue;
        };
        let Some(a) = agent(&argv, &proc_environ(pid).unwrap_or_default(), proc_cwd(pid)) else {
            continue;
        };
        // Gemini CLI starts itself again as a child: one agent all the same.
        if !agents.contains(&a) {
            agents.push(a);
        }
    }
    agents
}

/// The arguments of each Codex running in `leader`'s process session.
pub(crate) fn codex_in(leader: u32) -> Vec<Vec<String>> {
    let argvs = session_pids(leader).into_iter().filter_map(proc_argv);
    argvs
        .filter(|argv| kind_of(argv) == Some(Kind::Codex))
        .collect()
}

/// Every process there is, as far as the system tells.
fn all_pids() -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        let dir = std::fs::read_dir("/proc").into_iter().flatten().flatten();
        dir.filter_map(|e| e.file_name().to_str()?.parse().ok())
            .collect()
    }
    #[cfg(target_os = "macos")]
    {
        crate::procs::all()
    }
    #[cfg(windows)]
    {
        crate::sys::all_pids()
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        Vec::new()
    }
}

/// The live processes in `leader`'s process session, the leader too.
#[cfg(target_os = "linux")]
fn session_pids(leader: u32) -> Vec<u32> {
    all_pids()
        .into_iter()
        .filter(|pid| {
            proc_stat(*pid).is_some_and(|(state, session, _)| {
                state != 'Z' && (*pid == leader || session == leader)
            })
        })
        .collect()
}

#[cfg(target_os = "macos")]
fn session_pids(leader: u32) -> Vec<u32> {
    all_pids()
        .into_iter()
        .filter(|pid| *pid == leader || crate::procs::session(*pid) == Some(leader))
        .filter(|pid| crate::procs::info(*pid).is_some_and(|p| !p.zombie))
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn session_pids(_: u32) -> Vec<u32> {
    Vec::new()
}

/// A process's arguments.
pub(crate) fn proc_argv(pid: u32) -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        Some(
            raw.split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect(),
        )
    }
    #[cfg(target_os = "macos")]
    {
        crate::procs::argv(pid)
    }
    #[cfg(windows)]
    {
        crate::sys::argv(pid)
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = pid;
        None
    }
}

/// The folder a process works in, when it is one that is there.
pub(crate) fn proc_cwd(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    let cwd = std::fs::read_link(format!("/proc/{pid}/cwd"))
        .ok()
        .map(|p| p.display().to_string());
    #[cfg(target_os = "macos")]
    let cwd = crate::procs::cwd(pid);
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let cwd: Option<String> = {
        let _ = pid;
        None
    };
    cwd.filter(|c| c.starts_with('/') && Path::new(c).is_dir())
}

/// Two names for one folder: the same text, or the same folder once links are followed
/// (macOS's `/tmp` is `/private/tmp`).
fn same_folder(a: &str, b: &str) -> bool {
    a == b
        || crate::sys::real(a)
            .ok()
            .is_some_and(|a| crate::sys::real(b).ok() == Some(a))
}

/// How long before the turn before ended a log may have been written and still count:
/// clocks and flushes are not exact.
const FIND_SLACK_MS: u64 = 2000;
const DAY_MS: u64 = 86_400_000;
const SECOND_MS: u64 = 1000;

/// Codex's rollouts written since `since_ms`, in the day folders they can be in up to
/// `to_ms`: a day either side, since Codex names them by its own clock and zone.
fn codex_logs(home: &Path, since_ms: u64, to_ms: u64) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut day = since_ms.saturating_sub(DAY_MS) / DAY_MS;
    while day <= to_ms / DAY_MS + 1 {
        let (y, m, d) = civil(day);
        let dir = home
            .join("sessions")
            .join(format!("{y:04}"))
            .join(format!("{m:02}"))
            .join(format!("{d:02}"));
        out.extend(written_since(&dir, "rollout-", since_ms));
        day += 1;
    }
    out
}

/// Gemini CLI's chats written since `since_ms`, in the project for `cwd` when it is
/// known.
fn gemini_logs(home: &Path, cwd: Option<&str>, since_ms: u64) -> Vec<PathBuf> {
    let Ok(projects) = std::fs::read_dir(home.join("tmp")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in projects.flatten() {
        let dir = p.path();
        if let Some(cwd) = cwd {
            let root = std::fs::read_to_string(dir.join(".project_root")).unwrap_or_default();
            if !same_folder(root.trim(), cwd) {
                continue;
            }
        }
        out.extend(written_since(&dir.join("chats"), "session-", since_ms));
    }
    out
}

/// Grok Build's session logs written since `since_ms`, in the folder it was started in or
/// one above it, when the folder is known. Its folders are named by the path, percent-encoded.
fn grok_logs(home: &Path, cwd: Option<&str>, since_ms: u64) -> Vec<PathBuf> {
    let Ok(folders) = std::fs::read_dir(home.join("sessions")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for f in folders.flatten() {
        let name = f.file_name();
        let folder = percent_decoded(&name.to_string_lossy());
        if cwd.is_some_and(|cwd| !Path::new(cwd).starts_with(&folder) && !same_folder(&folder, cwd))
        {
            continue;
        }
        let Ok(sessions) = std::fs::read_dir(f.path()) else {
            continue;
        };
        for s in sessions.flatten() {
            let log = s.path().join("updates.jsonl");
            let at = log.metadata().and_then(|m| m.modified()).ok();
            let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            if at.is_some_and(|d| d.as_millis() as u64 >= since_ms) {
                out.push(log);
            }
        }
    }
    out.sort();
    out
}

/// Antigravity CLI's transcripts written since `since_ms`, one for each conversation:
/// `<home>/brain/<id>/.system_generated/logs/transcript_full.jsonl`. None names the folder
/// it was in: a turn's prompt says which is its own.
fn antigravity_logs(home: &Path, since_ms: u64) -> Vec<PathBuf> {
    let Ok(conversations) = std::fs::read_dir(home.join("brain")) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = conversations
        .flatten()
        .map(|c| antigravity_transcript(&c.path()))
        .filter(|log| {
            let at = log.metadata().and_then(|m| m.modified()).ok();
            let at = at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
            at.is_some_and(|d| d.as_millis() as u64 >= since_ms)
        })
        .collect();
    out.sort();
    out
}

/// Where Antigravity CLI keeps a conversation's transcript, by the conversation's folder.
pub(crate) fn antigravity_transcript(conversation: &Path) -> PathBuf {
    conversation
        .join(".system_generated")
        .join("logs")
        .join("transcript_full.jsonl")
}

/// A name with `%2F` and the like turned back into what they stand for.
fn percent_decoded(name: &str) -> String {
    let b = name.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = b
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (b[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The `.jsonl` files in `dir` named `<prefix>…` and changed since `since_ms`.
fn written_since(dir: &Path, prefix: &str, since_ms: u64) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(prefix) && name.ends_with(".jsonl")
        })
        .filter(|e| {
            e.metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|d| d.as_millis() as u64 >= since_ms)
        })
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

/// The year, month and day of a day counted from 1970-01-01 (Howard Hinnant's
/// algorithm, the other way from `parse_time`).
pub(crate) fn civil(day: u64) -> (i64, u32, u32) {
    let z = day as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// The prompt a turn was typed with and the one its agent logged are the same: equal
/// but for spacing, or the agent's ending with what Odnu kept of a long one, which
/// starts with `…` where it was cut.
pub(crate) fn same_prompt(typed: &str, logged: &str) -> bool {
    let squeeze = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (typed, logged) = (squeeze(typed), squeeze(logged));
    if typed.is_empty() {
        return false;
    }
    typed == logged
        || typed
            .strip_prefix('…')
            .map(str::trim)
            .is_some_and(|end| !end.is_empty() && logged.ends_with(end))
}

/// Of the logs written during a turn, each with the prompts it took then: the one that
/// took the turn's prompt, closest to the turn's start if several did. If none did and
/// the terminal's agent has no log yet, the only one that took a prompt at all. None
/// leaves the terminal on the log it had.
fn pick(
    written: &[(PathBuf, Vec<(u64, String)>)],
    input: &str,
    start_ms: u64,
    current: Option<&Path>,
) -> Option<PathBuf> {
    let matched = written
        .iter()
        .filter_map(|(path, prompts)| {
            let at = prompts
                .iter()
                .filter(|(_, text)| same_prompt(input, text))
                .map(|(at, _)| at.abs_diff(start_ms))
                .min()?;
            Some((at, path))
        })
        .min_by_key(|(gap, _)| *gap);
    if let Some((_, path)) = matched {
        return Some(path.clone());
    }
    if current.is_some() {
        return None;
    }
    let mut prompted = written.iter().filter(|(_, prompts)| !prompts.is_empty());
    match (prompted.next(), prompted.next()) {
        (Some((path, _)), None) => Some(path.clone()),
        _ => None,
    }
}

/// Logs read so far, so a turn reads only what was added since the turn before.
#[derive(Default)]
pub struct Logs {
    files: HashMap<PathBuf, File>,
}

impl Logs {
    /// The log of a Codex or Gemini CLI in `leader`'s process session, for a turn
    /// that started at `start_ms` and ended at `to_ms`, the turn before it having ended
    /// at `from_ms`, typed as `input`. `current` is the log its turns came from so far.
    /// None when no such agent runs there or no log can be told for the turn; the
    /// terminal keeps its log then.
    pub fn find_other(
        &mut self,
        leader: u32,
        (from_ms, start_ms, to_ms): (u64, u64, u64),
        input: &str,
        current: Option<&Path>,
    ) -> Option<PathBuf> {
        if leader == 0 {
            return None;
        }
        let since = from_ms.saturating_sub(FIND_SLACK_MS);
        let mut written: Vec<(PathBuf, Vec<(u64, String)>)> = Vec::new();
        for a in session_agents(leader) {
            let paths = match a.kind {
                Kind::Codex => codex_logs(&a.home, since, to_ms),
                Kind::Gemini => gemini_logs(&a.home, a.cwd.as_deref(), since),
                Kind::Grok => grok_logs(&a.home, a.cwd.as_deref(), since),
                Kind::Antigravity => antigravity_logs(&a.home, since),
            };
            for path in paths {
                if written.iter().any(|(p, _)| *p == path) {
                    continue;
                }
                let file = self.files.entry(path.clone()).or_default();
                file.refresh(&path);
                // A Codex thread in another folder belongs to another terminal.
                if let (Some(theirs), Some(ours)) = (&file.cwd, &a.cwd)
                    && !same_folder(theirs, ours)
                {
                    continue;
                }
                let prompts = file
                    .prompts
                    .iter()
                    .filter(|(at, _)| *at >= since && *at <= to_ms)
                    .cloned()
                    .collect();
                written.push((path, prompts));
            }
        }
        pick(&written, input, start_ms, current)
    }

    /// The log of a Claude Code in a sandbox that shares its `projects` folder, for such
    /// a turn (as for `find_other`): the one that took its prompt, since a sandbox keeps
    /// the logs of sessions before and beside this one. With none that did, as for a
    /// slash command, the only one that took any, else the one written last since the
    /// turn before ended.
    pub fn find_shared(
        &mut self,
        projects: &Path,
        cwd: &Path,
        (from_ms, start_ms, to_ms): (u64, u64, u64),
        input: &str,
    ) -> Option<PathBuf> {
        let since = from_ms.saturating_sub(FIND_SLACK_MS);
        let mut written: Vec<(PathBuf, Vec<(u64, String)>)> = Vec::new();
        for (at, path) in shared_logs(projects, cwd) {
            let at = at.duration_since(std::time::UNIX_EPOCH).ok();
            if at.is_none_or(|d| (d.as_millis() as u64) < since) {
                continue;
            }
            let file = self.files.entry(path.clone()).or_default();
            file.refresh(&path);
            let prompts = file
                .prompts
                .iter()
                .filter(|(at, _)| *at >= since && *at <= to_ms)
                .cloned()
                .collect();
            written.push((path, prompts));
        }
        pick(&written, input, start_ms, None).or_else(|| written.pop().map(|(path, _)| path))
    }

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
            // A time in whole seconds is the start of the second the call was made in, and
            // the second a turn ends in may be the next one's too. Such a log's prompts say
            // which turn a call was made in: the one after the latest prompt by the turn's
            // start.
            let late = if file.whole_seconds { SECOND_MS - 1 } else { 0 };
            let prompt = file
                .whole_seconds
                .then(|| {
                    file.prompts
                        .iter()
                        .filter(|(at, _)| *at <= start_ms)
                        .count()
                })
                .filter(|n| *n > 0);
            let made_in = |c: &&Call| match prompt {
                Some(n) => c.prompt == n && c.at_ms <= to_ms,
                None => c.at_ms + late > from_ms && c.at_ms <= to_ms,
            };
            for c in file.calls.iter().filter(made_in) {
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
                    gap: prompt.is_none() && c.at_ms + late < start_ms,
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
    fn what_an_agent_does_is_read_from_its_session_file_and_only_its_own() {
        let d = dir();
        let log = d.join("projects/app/talk.jsonl");
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        let pid = std::process::id();
        let file = d.join("sessions").join(format!("{pid}.json"));
        let says = |status: &str, more: Value| {
            let mut s = json!({
                "pid": pid, "sessionId": "talk", "startedAt": crate::proto::now_ms(),
                "status": status, "statusUpdatedAt": 7,
            });
            for (k, v) in more.as_object().unwrap() {
                s[k.as_str()] = v.clone();
            }
            std::fs::write(&file, s.to_string()).unwrap();
            doing(&log, pid)
        };
        assert_eq!(doing(&log, pid), None, "no file");
        assert_eq!(says("idle", json!({})), Some((Doing::Idle, 7)));
        assert_eq!(says("shell", json!({})), Some((Doing::Idle, 7)));
        assert_eq!(says("busy", json!({})), Some((Doing::Working, 7)));
        for (waits, kind) in [
            ("permission prompt", Some(status::Kind::Permission)),
            ("input needed", Some(status::Kind::Question)),
            ("something else", None),
        ] {
            let said = says("waiting", json!({"waitingFor": waits}));
            assert_eq!(said, Some((Doing::Waiting(kind), 7)), "{waits}");
        }
        assert_eq!(says("new in some later version", json!({})), None);
        // Left behind by another process that had the pid before.
        #[cfg(target_os = "linux")]
        assert_eq!(says("busy", json!({"procStart": "1"})), None);
        assert_eq!(says("busy", json!({"pid": 1})), None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_agent_went_on_once_its_log_has_something_said_or_done_since() {
        let d = dir();
        let log = d.join("talk.jsonl");
        let line = |kind: &str, ms: u64| json!({"type": kind, "timestamp": at(ms)});
        let since = parse_time(&at(2_000)).unwrap();
        assert!(!went_on(&log, 0, since), "no log");
        append(&log, &[line("assistant", 1_000), line("system", 3_000)]);
        // Written late, or no doing of its own.
        assert!(!went_on(&log, 0, since));
        let from = log.metadata().unwrap().len();
        append(&log, &[json!({"type": "last-prompt"}), line("user", 3_000)]);
        assert!(went_on(&log, from, since));
        assert!(!went_on(&log, log.metadata().unwrap().len(), since));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn codexs_log_says_how_its_latest_turn_stands() {
        let d = dir();
        let log = d.join("rollout.jsonl");
        let time = |ms: u64| parse_time(&at(ms)).unwrap();
        assert_eq!(codex_latest(&log), None, "no log");
        let turn = |ms: u64, kind: &str, id: &str, more: Value| {
            let mut p = json!({"type": kind, "turn_id": id});
            for (k, v) in more.as_object().unwrap() {
                p[k.as_str()] = v.clone();
            }
            codex(ms, p, "event_msg")
        };
        let latest = |lines: &[Value]| {
            append(&log, lines);
            let l = codex_latest(&log).unwrap();
            (l.at_ms, l.turn.unwrap(), l.stands)
        };
        let by = |who: &str| json!({"turn_attribution": {"turn_trigger": who}});
        append(&log, &[codex_call(500, "c0", "ls")]);
        assert_eq!(codex_latest(&log), None, "it says nothing of a turn");
        assert_eq!(
            latest(&[turn(1000, "task_started", "a", by("user"))]),
            (time(1000), "a".into(), Stands::Began(None))
        );
        // What comes in the turn changes nothing.
        append(&log, &[codex_ended(1100, "c1", 0, "")]);
        let done = json!({"last_agent_message": "Done."});
        assert_eq!(
            latest(&[turn(1200, "task_complete", "a", done)]).2,
            Stands::Over(status::State::Done, Some("Done.".into()))
        );
        // Nobody asked for these.
        for (who, why) in [("goal", "its goal"), ("daemon_recovery", "a restart")] {
            let Stands::Began(Some(said)) = latest(&[turn(1300, "task_started", "b", by(who))]).2
            else {
                panic!("{who}");
            };
            assert!(said.contains(why), "{said}");
        }
        let failed = json!({"last_agent_message": null, "error": {"message": "No credits."}});
        assert_eq!(
            latest(&[turn(1400, "task_complete", "b", failed)]).2,
            Stands::Over(status::State::Error, Some("No credits.".into()))
        );
        assert_eq!(
            latest(&[
                turn(1500, "task_started", "c", by("user")),
                turn(1600, "turn_aborted", "c", json!({})),
            ]),
            (
                time(1600),
                "c".into(),
                Stands::Over(status::State::Idle, None)
            )
        );
        // Only the end of a long log is read, and its first line is likely cut there.
        let long = "x".repeat(TAIL_BYTES as usize / 2);
        append(&log, &[turn(1700, "task_started", "d", by("user"))]);
        for ms in 1701..1704 {
            append(&log, &[codex_ended(ms, "c2", 0, &long)]);
        }
        assert_eq!(codex_latest(&log), None);
        assert_eq!(
            latest(&[turn(1800, "turn_aborted", "d", json!({}))]).0,
            time(1800)
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn codex_went_on_once_what_it_asked_for_ended() {
        let d = dir();
        let log = d.join("rollout.jsonl");
        let since = |ms: u64| parse_time(&at(ms)).unwrap();
        append(&log, &[codex_call(1000, "c1", "npm publish")]);
        let from = log.metadata().unwrap().len();
        append(
            &log,
            &[codex(1200, json!({"type": "token_count"}), "event_msg")],
        );
        assert!(!went_on(&log, from, since(1100)));
        append(&log, &[codex_ended(1300, "c1", 0, "")]);
        assert!(went_on(&log, from, since(1100)));
        assert!(!went_on(&log, from, since(1300)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    #[cfg(unix)]
    fn a_command_that_runs_was_allowed() {
        let mut shell = std::process::Command::new("sh")
            .args(["-c", "read x; : \"a  b\""])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut alone = std::process::Command::new("sleep").arg("31").spawn();
        // As Grok Build runs a command: its shell reads it elsewhere, and runs what it says.
        let mut grok = std::process::Command::new("sh")
            .args(["-c", ": __grok_user_cmd; sleep 32; :"])
            .spawn()
            .unwrap();
        let me = std::process::id();
        // What was started may not have its own name yet.
        let runs = |asks: &str| {
            (0..100).any(|_| {
                let it = allowed(me, asks);
                std::thread::sleep(std::time::Duration::from_millis(if it { 0 } else { 20 }));
                it
            })
        };
        assert!(runs("Bash: read x; : \"a b\""));
        assert!(runs("Bash: read x;…"), "one that was cut");
        assert!(runs("Bash: sleep 31"), "without its shell");
        let asked = "run_terminal_command: echo '<p>Soon</p>' > soon.html && sleep 32";
        assert!(runs(asked), "Grok's");
        for not in [
            "Bash: sleep 3",
            "Bash: ",
            "Bash",
            "Bash: …",
            "mcp__x: sleep",
            "run_terminal_command: npm publish",
        ] {
            assert!(!allowed(me, not), "{not}");
        }
        assert!(!allowed(shell.id(), "Bash: sleep 31"), "another's");
        for child in [Some(&mut shell), alone.as_mut().ok(), Some(&mut grok)]
            .into_iter()
            .flatten()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    #[test]
    fn a_conversation_is_known_by_its_logs_name() {
        let id = "01a2b65c-56e0-7f60-864d-bbb0d2dc2124";
        for name in [
            format!("rollout-2026-12-27T07-17-14-{id}.jsonl"),
            format!("{id}.jsonl"),
        ] {
            let log = Path::new("/h/.codex/sessions/2026/12/27").join(name);
            assert_eq!(conversation_of(&log).as_deref(), Some(id));
        }
        for name in [
            "talk.jsonl",
            "rollout-2026-12-27T07-17-14-not-an-id-at-all-but-as-long.jsonl",
        ] {
            assert_eq!(conversation_of(Path::new(name)), None, "{name}");
        }
        let home = dir();
        let log = home.join(format!(
            "sessions/2026/12/27/rollout-2026-12-27T07-17-14-{id}.jsonl"
        ));
        assert!(!codex_has_open(&log));
        let locks = home.join("thread-writer-locks");
        std::fs::create_dir_all(&locks).unwrap();
        std::fs::write(locks.join(format!("{id}.lock")), "").unwrap();
        assert!(codex_has_open(&log));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    #[cfg(unix)]
    fn codexs_background_process_is_the_one_its_file_names_while_it_runs() {
        let home = dir();
        let log = home.join("sessions/2026/12/27/rollout-1.jsonl");
        let kept = home.join("app-server-daemon");
        std::fs::create_dir_all(&kept).unwrap();
        assert_eq!(codex_daemon(&log), None);
        let mut process = std::process::Command::new("sh")
            .args(["-c", "read x; :", "codex", "app-server"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // It may not have its arguments yet.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !serves_many(process.id()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let names = |file: &str, pid: u32| {
            std::fs::write(kept.join(file), json!({"pid": pid}).to_string()).unwrap();
        };
        // One that is gone, or that is something else by now.
        names("daemon.pid", std::process::id());
        assert_eq!(codex_daemon(&log), None);
        names("app-server.pid", process.id());
        assert_eq!(codex_daemon(&log), Some(process.id()));
        std::fs::remove_file(kept.join("app-server.pid")).unwrap();
        names("daemon.pid", process.id());
        assert_eq!(codex_daemon(&log), Some(process.id()));
        assert_eq!(codex_daemon(Path::new("talk.jsonl")), None, "no home");
        let _ = process.kill();
        let _ = process.wait();
        assert_eq!(codex_daemon(&log), None);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn where_windows_share_a_process_the_conversation_or_the_folder_says_which() {
        let t = |id: &str, conversation: Option<&str>, app: &str, dir: &str, open: bool| {
            let t = json!({
                "id": id, "name": id, "life": "running", "summary": "", "cwd": dir,
                "conversation": conversation, "turn_open": open,
                "records": [{"id": "", "state": "working", "app": app, "via": "osc", "at_ms": 1}],
            });
            serde_json::from_value::<TerminalInfo>(t).unwrap()
        };
        let one = |all: &[TerminalInfo], told: Option<&str>| {
            one_of_many(all, told, Path::new("/app")).map(|t| t.id.clone())
        };
        let all = [
            t("t1", Some("a"), "codex", "/app", true),
            t("t2", Some("b"), "codex", "/app", false),
            t("t3", None, "claude-code", "/app", true),
            t("t4", None, "codex", "/other", true),
        ];
        assert_eq!(one(&all, Some("b")).as_deref(), Some("t2"));
        // Not told, only one is at work here.
        assert_eq!(one(&all, None).as_deref(), Some("t1"));
        // Told of one that none is known to have, it isn't one that has another.
        assert_eq!(one(&all, Some("c")), None);
        let more = [all[0].clone(), t("t5", None, "codex", "/app", true)];
        assert_eq!(one(&more, Some("c")).as_deref(), Some("t5"));
        assert_eq!(one(&more, None), None, "either");
    }

    #[test]
    fn what_codex_asks_for_is_named() {
        assert_eq!(
            asked_of(
                "Bash",
                &json!({"command": "npm publish", "description": "Ship it"})
            ),
            "Bash: npm publish"
        );
        let patch = "*** Begin Patch\n*** Update File: a.css\n-x\n+y\n*** Add File: b.md\n+z\n*** End Patch";
        assert_eq!(
            asked_of("apply_patch", &json!({"command": patch})),
            "apply_patch: a.css, b.md"
        );
        assert_eq!(asked_of("mcp__shop__buy", &json!({})), "mcp__shop__buy");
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

    fn codex(ms: u64, payload: Value, kind: &str) -> Value {
        json!({"timestamp": at(ms), "type": kind, "payload": payload})
    }

    fn codex_call(ms: u64, id: &str, cmd: &str) -> Value {
        let args = json!({ "cmd": cmd }).to_string();
        codex(
            ms,
            json!({"type": "function_call", "name": "exec_command", "arguments": args, "call_id": id}),
            "response_item",
        )
    }

    fn codex_ended(ms: u64, id: &str, code: i64, out: &str) -> Value {
        let status = if code == 0 { "completed" } else { "failed" };
        codex(
            ms,
            json!({"type": "item_completed", "item": {"type": "CommandExecution", "id": id,
                   "status": status, "exit_code": code, "aggregated_output": out}}),
            "event_msg",
        )
    }

    /// The calls a turn shows: `✗ tool what` for one that failed.
    fn shown_calls(calls: &[RanInfo]) -> Vec<String> {
        calls
            .iter()
            .map(|c| {
                format!(
                    "{}{} {}",
                    if c.ok == Some(false) { "✗ " } else { "" },
                    c.tool,
                    c.what
                )
            })
            .collect()
    }

    #[test]
    fn a_codex_rollout_gives_calls_results_prompts_and_its_folder() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("rollout-2026-11-29T19-48-00-thread.jsonl");
        let patch = "*** Begin Patch\n*** Update File: src/main.rs\n@@\n-a\n+b\n*** Add File: notes.md\n+hi\n*** End Patch\n";
        append(
            &log,
            &[
                codex(
                    0,
                    json!({"id": "thread", "cwd": root.display().to_string()}),
                    "session_meta",
                ),
                codex(
                    1000,
                    json!({"type": "item_completed", "item": {"type": "UserMessage", "content": [{"type": "text", "text": "fix the build"}]}}),
                    "event_msg",
                ),
                // Codex's own context, sent as user messages, isn't a prompt.
                codex(
                    1001,
                    json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>…"}]}),
                    "response_item",
                ),
                codex_call(1100, "c1", "cargo build"),
                codex_ended(1200, "c1", 101, "error[E0425]: cannot find value\n"),
                // The output that follows says the same, and doesn't undo it.
                codex(
                    1201,
                    json!({"type": "function_call_output", "call_id": "c1", "output": "Process exited with code 101\nOutput:\nerror"}),
                    "response_item",
                ),
                codex(
                    1300,
                    json!({"type": "custom_tool_call", "name": "apply_patch", "input": patch, "call_id": "c2"}),
                    "response_item",
                ),
                codex(
                    1301,
                    json!({"type": "custom_tool_call_output", "call_id": "c2", "output": "Success."}),
                    "response_item",
                ),
                // A patch through the shell, and a command as words.
                codex_call(1400, "c3", &format!("apply_patch <<'EOF'\n{patch}EOF")),
                codex(
                    1500,
                    json!({"type": "local_shell_call", "call_id": "c4", "action": {"type": "exec", "command": ["bash", "-lc", "ls -a"]}}),
                    "response_item",
                ),
                // A command with no `item_completed`: its output says how it ended.
                codex_call(1600, "c5", "false"),
                codex(
                    1601,
                    json!({"type": "function_call_output", "call_id": "c5", "output": "Chunk ID: 1\nWall time: 0.0 seconds\nProcess exited with code 1\nOriginal token count: 0\nOutput:\n"}),
                    "response_item",
                ),
                codex(
                    1700,
                    json!({"type": "user_message", "message": "and test it"}),
                    "event_msg",
                ),
            ],
        );
        let mut logs = Logs::default();
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            [
                "✗ exec_command cargo build",
                "apply_patch src/main.rs",
                "apply_patch notes.md",
                "apply_patch src/main.rs",
                "apply_patch notes.md",
                "shell ls -a",
                "✗ exec_command false",
            ]
        );
        assert_eq!(
            calls[0].error.as_deref(),
            Some("exit code 101 · error[E0425]: cannot find value")
        );
        assert_eq!(calls[6].error.as_deref(), Some("exit code 1"));
        assert_eq!(calls[1].ok, Some(true));
        let file = &logs.files[&log];
        assert_eq!(file.cwd.as_deref(), Some(root.to_str().unwrap()));
        assert_eq!(
            file.prompts,
            [
                (T0 + 1000, "fix the build".to_string()),
                (T0 + 1700, "and test it".to_string())
            ]
        );
    }

    /// A line of Grok Build's log, as 1.0.122 writes it: an update of its session.
    fn grok(ms: u64, update: Value) -> Value {
        json!({
            "timestamp": ms / 1000, "timestamp_us": ms * 1000, "method": "session/update",
            "params": {"sessionId": "01a2ce93", "update": update},
        })
    }

    #[test]
    fn a_grok_log_gives_calls_results_and_prompts() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("updates.jsonl");
        let called = |ms, id: &str, tool: &str, input: Value| {
            let meta = json!({"x.ai/tool": {"version": 1, "name": tool, "kind": "execute"}});
            let call = json!({"sessionUpdate": "tool_call", "toolCallId": id, "title": tool,
                "rawInput": input, "_meta": meta});
            grok(T0 + ms, call)
        };
        let went = |ms, id: &str, status: &str, text: &str, out: Value| {
            let content = [json!({"type": "content", "content": {"type": "text", "text": text}})];
            let update = json!({"sessionUpdate": "tool_call_update", "toolCallId": id,
                "status": status, "content": content, "rawOutput": out});
            grok(T0 + ms, update)
        };
        let said = |ms, kind: &str, text: &str| {
            let said = json!({"sessionUpdate": kind, "content": {"type": "text", "text": text}});
            grok(T0 + ms, said)
        };
        let file = root.join("notes.md").display().to_string();
        append(
            &log,
            &[
                grok(
                    T0 + 900,
                    json!({"sessionUpdate": "hook_execution", "event_name": "session_start"}),
                ),
                said(1000, "user_message_chunk", "Use the file tools"),
                called(
                    1100,
                    "c1",
                    "write",
                    json!({"file_path": file, "content": "one\n"}),
                ),
                went(
                    1150,
                    "c1",
                    "completed",
                    "",
                    json!({"type": "SearchReplace"}),
                ),
                called(
                    1200,
                    "c2",
                    "search_replace",
                    json!({"file_path": "notes.md", "old_string": "one", "new_string": "two"}),
                ),
                // What the call is about to do, before it does it: no status yet.
                grok(
                    T0 + 1201,
                    json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2", "kind": "edit", "title": "Edit `notes.md`"}),
                ),
                went(
                    1250,
                    "c2",
                    "completed",
                    "",
                    json!({"type": "SearchReplace"}),
                ),
                called(
                    1300,
                    "c3",
                    "read_file",
                    json!({"target_file": "missing.md"}),
                ),
                went(
                    1350,
                    "c3",
                    "failed",
                    "Error: /repo/missing.md does not exist.",
                    json!({"type": "ReadFile"}),
                ),
                called(
                    1400,
                    "c4",
                    "run_terminal_command",
                    json!({"command": "cat old-gone.txt", "description": "Read it"}),
                ),
                went(
                    1450,
                    "c4",
                    "completed",
                    "cat: old-gone.txt: No such file or directory\n",
                    json!({"type": "Bash", "exit_code": 1}),
                ),
                called(
                    1500,
                    "c5",
                    "run_terminal_command",
                    json!({"command": "echo open > sign.txt"}),
                ),
                went(
                    1550,
                    "c5",
                    "completed",
                    "",
                    json!({"type": "Bash", "exit_code": 0}),
                ),
                called(1600, "c6", "list_dir", json!({"target_directory": "."})),
                called(
                    1700,
                    "c7",
                    "spawn_subagent",
                    json!({"description": "Look around", "prompt": "Add a footer"}),
                ),
                said(1800, "agent_message_chunk", "Done."),
                said(2000, "user_message_chunk", "and the footer"),
            ],
        );
        let mut logs = Logs::default();
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            [
                "write notes.md",
                "search_replace notes.md",
                "✗ read_file missing.md",
                "✗ run_terminal_command cat old-gone.txt",
                "run_terminal_command echo open > sign.txt",
                "list_dir .",
                "spawn_subagent Look around",
            ]
        );
        assert_eq!(
            calls[2].error.as_deref(),
            Some("Error: /repo/missing.md does not exist.")
        );
        assert_eq!(
            calls[3].error.as_deref(),
            Some("exit code 1 · cat: old-gone.txt: No such file or directory")
        );
        assert_eq!(calls[4].ok, Some(true));
        // Not ended when the turn did.
        assert_eq!(calls[5].ok, None);
        let file = &logs.files[&log];
        let prompts = [
            (T0 + 1000, "Use the file tools"),
            (T0 + 2000, "and the footer"),
        ];
        let prompts = prompts.map(|(at, p)| (at, p.to_string()));
        assert_eq!(file.prompts, prompts);
        assert!(went_on(&log, 0, T0 + 1200));
        // A prompt isn't the agent going on, nor what a call would do while it may not yet.
        assert!(!went_on(&log, 0, T0 + 1800));
        let asks = d.join("asks.jsonl");
        let about =
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c8", "kind": "execute"});
        append(&asks, &[grok(T0 + 3000, about)]);
        assert!(!went_on(&asks, 0, T0 + 2500));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn groks_logs_are_the_ones_in_its_folder_written_since_the_turn_before() {
        let d = dir();
        let home = d.join("grok");
        let here = d.join("app");
        let folder = |path: &Path| {
            let name: String = path
                .display()
                .to_string()
                .bytes()
                .map(|b| match b {
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' => {
                        (b as char).to_string()
                    }
                    b => format!("%{b:02X}"),
                })
                .collect();
            home.join("sessions").join(name)
        };
        let ours = folder(&here).join("01a2ce93-d11c").join("updates.jsonl");
        let below = folder(&here.join("src"))
            .join("01a2ce93-d209")
            .join("updates.jsonl");
        let elsewhere = folder(&d.join("other"))
            .join("01a2ce93-d247")
            .join("updates.jsonl");
        for log in [&ours, &below, &elsewhere] {
            std::fs::create_dir_all(log.parent().unwrap()).unwrap();
            std::fs::write(log, "").unwrap();
        }
        assert_eq!(
            percent_decoded(&folder(&here).file_name().unwrap().to_string_lossy()),
            here.display().to_string()
        );
        assert_eq!(percent_decoded("a%2"), "a%2");
        let cwd = here.join("src").display().to_string();
        // Grok keeps a session by the folder it started in: this one, or one above it.
        assert_eq!(
            grok_logs(&home, Some(&cwd), 0),
            [ours.clone(), below.clone()]
        );
        let mut all = grok_logs(&home, None, 0);
        all.sort();
        let mut wanted = vec![ours, below, elsewhere];
        wanted.sort();
        assert_eq!(all, wanted);
        assert_eq!(grok_logs(&home, None, u64::MAX), Vec::<PathBuf>::new());
        let _ = std::fs::remove_dir_all(d);
    }

    /// A line of Copilot CLI's log, as 1.0.129 writes it.
    fn copilot(ms: u64, kind: &str, data: Value) -> Value {
        json!({"type": kind, "data": data, "id": "e1", "timestamp": at(ms), "parentId": null})
    }

    #[test]
    fn a_copilot_log_gives_calls_results_prompts_and_its_folder() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("events.jsonl");
        let started = |ms, id: &str, tool: &str, arguments: Value| {
            let data =
                json!({"toolCallId": id, "toolName": tool, "arguments": arguments, "turnId": "0"});
            copilot(ms, "tool.execution_start", data)
        };
        let ran = |ms, id: &str, code: i64, out: &str| {
            let out = format!("{out}\n<shellId: 0 completed with exit code {code}>");
            let data = json!({
                "toolCallId": id, "success": true, "shellExecution": {"exitCode": code},
                "result": {"content": out, "structuredContent": {"shellId": "0"}},
            });
            copilot(ms, "tool.execution_complete", data)
        };
        let context = json!({"context": {"cwd": root.display().to_string()}});
        append(
            &log,
            &[
                copilot(0, "session.start", context),
                copilot(1000, "user.message", json!({"content": "Add a header"})),
                started(
                    1100,
                    "c1",
                    "bash",
                    json!({"command": "cat old.txt", "description": "Read"}),
                ),
                ran(1200, "c1", 1, "cat: old.txt: No such file or directory"),
                started(
                    1300,
                    "c2",
                    "create",
                    json!({"path": root.join("header.html"), "file_text": "<h1>Tea</h1>"}),
                ),
                copilot(
                    1301,
                    "tool.execution_complete",
                    json!({"toolCallId": "c2", "success": true, "result": {"content": "Created file"}}),
                ),
                started(
                    1400,
                    "c3",
                    "edit",
                    json!({"path": root.join("header.html"), "old_str": "Tea", "new_str": "Tea house"}),
                ),
                copilot(
                    1401,
                    "tool.execution_complete",
                    json!({"toolCallId": "c3", "success": false, "error": {"message": "No match found"}}),
                ),
                copilot(1500, "user.message", json!({"content": "and the footer"})),
            ],
        );
        let mut logs = Logs::default();
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            [
                "✗ bash cat old.txt",
                "create header.html",
                "✗ edit header.html"
            ]
        );
        assert_eq!(
            calls[0].error.as_deref(),
            Some("exit code 1 · cat: old.txt: No such file or directory")
        );
        assert_eq!(calls[1].ok, Some(true));
        assert_eq!(calls[2].error.as_deref(), Some("No match found"));
        let file = &logs.files[&log];
        assert_eq!(file.cwd.as_deref(), Some(root.to_str().unwrap()));
        let prompts = [(T0 + 1000, "Add a header"), (T0 + 1500, "and the footer")];
        let prompts = prompts.map(|(at, p)| (at, p.to_string()));
        assert_eq!(file.prompts, prompts);
        assert!(went_on(&log, 0, T0 + 1300));
        assert!(!went_on(&log, 0, T0 + 1401));
    }

    #[test]
    fn what_a_codex_model_calls_from_code_is_listed_in_place_of_the_code() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("rollout-2026-12-27T14-49-16-thread.jsonl");
        let code = |ms: u64, id: &str, code: &str| {
            let call =
                json!({"type": "custom_tool_call", "name": "exec", "input": code, "call_id": id});
            codex(ms, call, "response_item")
        };
        let gave = |ms: u64, id: &str, head: &str, said: &str| {
            let head = format!("Script {head}\nWall time 0.1 seconds\nOutput:\n");
            let parts = [head.as_str(), said].map(|t| json!({"type": "input_text", "text": t}));
            let gave = json!({"type": "custom_tool_call_output", "call_id": id, "output": parts});
            codex(ms, gave, "response_item")
        };
        let item = |ms: u64, began: u64, item: Value| {
            let done = json!({"type": "item_completed", "item": item, "started_at_ms": T0 + began});
            codex(ms, done, "event_msg")
        };
        let ran = |id: &str, command: &str, code: i64, source: &str| {
            let status = if code == 0 { "completed" } else { "failed" };
            json!({"type": "CommandExecution", "id": id, "command": ["/bin/bash", "-lc", command],
                "source": source, "status": status, "exit_code": code, "aggregated_output": "no\n"})
        };
        let agents = "unified_exec_startup";
        let file = |name: &str| root.join(name).display().to_string();
        append(
            &log,
            &[
                code(
                    1000,
                    "c1",
                    "const r = await tools.exec_command({cmd: \"make\"});",
                ),
                item(1300, 1100, ran("exec-1", "make", 0, agents)),
                gave(1301, "c1", "completed", "no"),
                // Two in one, one of which fails.
                code(2000, "c2", "await Promise.all([…]);"),
                item(2200, 2100, ran("exec-2", "cat a", 0, agents)),
                item(2201, 2101, ran("exec-3", "ls b", 2, agents)),
                gave(2202, "c2", "completed", ""),
                // A patch, and one that doesn't fit, which has no entry of its own.
                code(
                    3000,
                    "c3",
                    "await tools.apply_patch(`*** Begin Patch\n*** Add File: a.rs\n…",
                ),
                item(
                    3100,
                    3050,
                    json!({"type": "FileChange", "id": "exec-4", "status": "completed", "changes": {
                        file("b.rs"): {"type": "update", "move_path": file("c.rs")},
                        file("a.rs"): {"type": "add", "content": ""}}}),
                ),
                gave(3101, "c3", "completed", "{}"),
                code(
                    3200,
                    "c4",
                    r#"for (const patch of [
                        "*** Begin Patch\n*** Update File: e.rs\n@@\n",
                        "*** Begin Patch\n*** Update File: d.rs\n@@\n",
                    ]) text(await tools.apply_patch(patch));"#,
                ),
                item(
                    3200,
                    3200,
                    json!({"type": "FileChange", "id": "exec-8", "status": "completed",
                        "changes": {file("e.rs"): {"type": "update"}}}),
                ),
                gave(
                    3201,
                    "c4",
                    "failed",
                    "apply_patch verification failed: no d.rs",
                ),
                // A command that ends long after its code, and after the model called more.
                code(4000, "c5", "await tools.exec_command({cmd: \"serve\"});"),
                gave(4100, "c5", "running with cell ID 7", ""),
                codex(
                    4101,
                    json!({"type": "function_call", "name": "wait", "arguments": "{\"cell_id\":\"7\"}", "call_id": "w"}),
                    "response_item",
                ),
                code(4200, "c6", "text(\n  ALL_TOOLS);"),
                gave(4201, "c6", "completed", ""),
                item(4300, 4050, ran("exec-5", "serve", 0, agents)),
                item(
                    4301,
                    4060,
                    ran("exec-6", "serve", 0, "unified_exec_interaction"),
                ),
                code(5000, "c7", "throw new Error();"),
                gave(5001, "c7", "failed", "Script error:\nError"),
                code(5100, "c8", "await tools.mcp__odnu__turns({});"),
                item(
                    5200,
                    5150,
                    json!({"type": "McpToolCall", "id": "exec-7", "server": "odnu", "tool": "turns",
                        "arguments": {}, "status": "failed",
                        "result": {"isError": true, "content": [{"type": "text", "text": "No."}]}}),
                ),
                gave(5201, "c8", "completed", ""),
                // A search, which has only this, and a command of the person's own.
                item(
                    6000,
                    6000,
                    json!({"type": "WebSearch", "id": "ws_1", "query": "tea"}),
                ),
                item(6100, 6100, ran("u1", "top", 0, "user_shell")),
            ],
        );
        let mut logs = Logs::default();
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            [
                "exec_command make",
                "exec_command cat a",
                "✗ exec_command ls b",
                "apply_patch a.rs",
                "apply_patch b.rs",
                "apply_patch c.rs",
                "apply_patch e.rs",
                "✗ apply_patch d.rs",
                "exec_command serve",
                "exec text( ⏎ ALL_TOOLS);",
                "✗ exec throw new Error();",
                "✗ mcp__odnu__turns ",
                "web_search tea",
            ]
        );
        let whys: Vec<&str> = calls.iter().filter_map(|c| c.error.as_deref()).collect();
        assert_eq!(
            whys,
            [
                "exit code 2 · no",
                "apply_patch verification failed: no d.rs",
                "Script error: · Error",
                "No.",
            ]
        );
        assert_eq!(calls[0].at_ms, T0 + 1100);

        // Before the command has ended, its code stands for it.
        let log = d.join("rollout-2026-12-27T14-50-00-thread.jsonl");
        append(
            &log,
            &[code(
                1000,
                "c1",
                "await tools.exec_command({cmd: \"make\"});",
            )],
        );
        append(&log, &[gave(1100, "c1", "running with cell ID 1", "")]);
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(calls.len(), 1);
        assert_eq!((calls[0].tool.as_str(), calls[0].ok), ("exec", None));
        append(&log, &[item(1300, 1100, ran("exec-1", "make", 0, agents))]);
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(shown_calls(&calls), ["exec_command make"]);

        // A patch the model made itself is there once, and says so when it didn't fit.
        let log = d.join("rollout-2026-12-27T14-51-00-thread.jsonl");
        let patch = |ms: u64, id: &str, file: &str| {
            let patch = format!("*** Begin Patch\n*** Update File: {file}\n*** End Patch");
            let call = json!({"type": "custom_tool_call", "name": "apply_patch", "input": patch, "call_id": id});
            codex(ms, call, "response_item")
        };
        let output = |ms: u64, id: &str, said: &str| {
            let gave = json!({"type": "custom_tool_call_output", "call_id": id, "output": said});
            codex(ms, gave, "response_item")
        };
        append(
            &log,
            &[
                patch(1000, "p1", "a.rs"),
                item(
                    1100,
                    1050,
                    json!({"type": "FileChange", "id": "p1", "status": "completed",
                        "changes": {file("a.rs"): {"type": "update"}}}),
                ),
                output(1101, "p1", "Success."),
                patch(1200, "p2", "b.rs"),
                output(1201, "p2", "apply_patch verification failed: no b.rs"),
            ],
        );
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            ["apply_patch a.rs", "✗ apply_patch b.rs"]
        );
    }

    #[test]
    fn what_an_agent_said_has_the_names_of_files_without_their_paths() {
        for (said, plain) in [
            (
                "Created [a.html](/home/you/app/a.html), a page.",
                "Created a.html, a page.",
            ),
            ("[a](/x/a) and [b.rs:3](/x/b.rs#L3)", "a and b.rs:3"),
            ("See [tea and co](</x/tea and co>).", "See tea and co."),
            // What isn't a file stays as it is.
            (
                "See [the docs](https://odnu.dev/docs).",
                "See [the docs](https://odnu.dev/docs).",
            ),
            ("list[0](x y) [ ] [done", "list[0](x y) [ ] [done"),
            ("[](/x) [ ] [[a](/x/a)", "[](/x) [ ] [a"),
            ("Ça [é](/x/é) ◆", "Ça é ◆"),
            ("", ""),
        ] {
            assert_eq!(without_paths(said), plain, "{said}");
        }
    }

    #[test]
    fn a_gemini_chat_gives_each_call_once_with_how_it_ended() {
        let d = dir();
        let root = d.join("repo");
        let log = d.join("session-2026-11-29T19-48-abcd1234.jsonl");
        let tool = |ms: u64,
                    id: &str,
                    name: &str,
                    args: Value,
                    status: &str,
                    output: Option<&str>| {
            let mut c = json!({"id": id, "name": name, "args": args, "status": status, "timestamp": at(ms)});
            if let Some(o) = output {
                c["result"] = json!([{"functionResponse": {"id": id, "name": name, "response": {"output": o}}}]);
            }
            json!({"id": format!("m-{id}"), "timestamp": at(ms), "type": "gemini", "content": "", "toolCalls": [c]})
        };
        let file = root.join("notes.txt").display().to_string();
        append(
            &log,
            &[
                json!({"sessionId": "s1", "projectHash": "h", "startTime": at(0), "kind": "main"}),
                json!({"id": "u0", "timestamp": at(500), "type": "user", "content": [{"text": "<session_context>\nset up\n</session_context>"}]}),
                json!({"id": "u1", "timestamp": at(1000), "type": "user", "content": [{"text": "write the notes"}]}),
                tool(
                    1100,
                    "g1",
                    "run_shell_command",
                    json!({"command": "echo hi"}),
                    "scheduled",
                    None,
                ),
                tool(
                    1150,
                    "g1",
                    "run_shell_command",
                    json!({"command": "echo hi"}),
                    "success",
                    Some(
                        "<untrusted_context>\nOutput: hi\nProcess Group PGID: 7\n</untrusted_context>",
                    ),
                ),
                tool(
                    1200,
                    "g2",
                    "write_file",
                    json!({"file_path": file, "content": "x"}),
                    "scheduled",
                    None,
                ),
                tool(
                    1250,
                    "g2",
                    "write_file",
                    json!({"file_path": file, "content": "x"}),
                    "success",
                    Some("Successfully wrote"),
                ),
                tool(
                    1300,
                    "g3",
                    "run_shell_command",
                    json!({"command": "exit 3"}),
                    "scheduled",
                    None,
                ),
                tool(
                    1350,
                    "g3",
                    "run_shell_command",
                    json!({"command": "exit 3"}),
                    "success",
                    Some(
                        "<untrusted_context>\nOutput: (empty)\nExit Code: 3\nProcess Group PGID: 8\n</untrusted_context>",
                    ),
                ),
                tool(
                    1400,
                    "g4",
                    "replace",
                    json!({"file_path": file}),
                    "error",
                    None,
                ),
                json!({"$set": {"lastUpdated": at(1400)}}),
                // A call its message never ended: what came back says.
                tool(
                    1500,
                    "g5",
                    "read_file",
                    json!({"file_path": "missing.txt"}),
                    "scheduled",
                    None,
                ),
                json!({"id": "u2", "timestamp": at(1550), "type": "user", "content": [{"functionResponse": {"id": "g5", "name": "read_file", "response": {"error": "File not found: missing.txt"}}}]}),
            ],
        );
        let mut logs = Logs::default();
        let (calls, _) = logs.ran(&log, T0, T0, T0 + 10_000, Some(&root));
        assert_eq!(
            shown_calls(&calls),
            [
                "run_shell_command echo hi",
                "write_file notes.txt",
                "✗ run_shell_command exit 3",
                "✗ replace notes.txt",
                "✗ read_file missing.txt",
            ]
        );
        assert_eq!(calls[0].at_ms, T0 + 1100, "when it was first written");
        assert_eq!(calls[2].error.as_deref(), Some("exit code 3"));
        assert_eq!(calls[3].error.as_deref(), Some("error"));
        assert_eq!(
            calls[4].error.as_deref(),
            Some("File not found: missing.txt")
        );
        assert_eq!(
            logs.files[&log].prompts,
            [(T0 + 1000, "write the notes".to_string())]
        );
    }

    #[test]
    fn codex_and_gemini_are_told_by_their_program_or_their_script() {
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for (a, kind) in [
            (
                &["/usr/lib/node_modules/@openai/codex/vendor/bin/codex"][..],
                Some(Kind::Codex),
            ),
            (
                &["node", "/usr/lib/node_modules/@openai/codex/bin/codex.js"],
                Some(Kind::Codex),
            ),
            (
                &["node", "/home/me/.npm-global/bin/gemini"],
                Some(Kind::Gemini),
            ),
            (
                &[
                    "/usr/bin/node",
                    "--max-old-space-size=4011",
                    "/usr/bin/gemini",
                ],
                Some(Kind::Gemini),
            ),
            (&["python3", "/tmp/stand-in/codex"], Some(Kind::Codex)),
            // Python on macOS, as it runs a script.
            (
                &[
                    "/opt/homebrew/Frameworks/Python.framework/Versions/3.13/Resources/Python.app/Contents/MacOS/Python",
                    "/tmp/stand-in/gemini",
                ],
                Some(Kind::Gemini),
            ),
            // A file named after one, opened by something else, is not the agent.
            (&["vim", "gemini"], None),
            // Grok Build, from its installer or its npm package's link to the program.
            (&["/home/me/.grok/bin/grok"], Some(Kind::Grok)),
            (
                &["/usr/lib/node_modules/.bin/grok", "--trust"],
                Some(Kind::Grok),
            ),
            // Antigravity CLI, as its installer names it and as its archive does.
            (&["/home/me/.local/bin/agy"], Some(Kind::Antigravity)),
            (&["antigravity", "--continue"], Some(Kind::Antigravity)),
            (&["/bin/codex-helper"], None),
            (&["node", "server.js"], None),
            (&[], None),
        ] {
            assert_eq!(kind_of(&argv(a)), kind, "{a:?}");
        }
        let env: HashMap<String, String> = [("HOME", "/home/me"), ("CODEX_HOME", "")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let a = agent(&argv(&["codex"]), &env, Some("/w".into())).unwrap();
        assert_eq!(a.home, Path::new("/home/me/.codex"));
        let a = agent(&argv(&["gemini"]), &env, None).unwrap();
        assert_eq!(a.home, Path::new("/home/me/.gemini"));
        let mut env = env;
        env.insert("CODEX_HOME".into(), "/codex".into());
        env.insert("GEMINI_CLI_HOME".into(), "/g".into());
        assert_eq!(
            agent(&argv(&["codex"]), &env, None).unwrap().home,
            Path::new("/codex")
        );
        assert_eq!(
            agent(&argv(&["gemini"]), &env, None).unwrap().home,
            Path::new("/g/.gemini")
        );
        let a = agent(&argv(&["grok"]), &env, None).unwrap();
        assert_eq!(a.home, Path::new("/home/me/.grok"));
        env.insert("GROK_HOME".into(), "/gk".into());
        assert_eq!(
            agent(&argv(&["grok"]), &env, None).unwrap().home,
            Path::new("/gk")
        );
        let a = agent(&argv(&["agy"]), &env, None).unwrap();
        assert_eq!(a.home, Path::new("/home/me/.gemini/antigravity-cli"));
    }

    #[test]
    fn a_turn_finds_the_log_that_took_its_prompt() {
        let p = |s: &str| PathBuf::from(s);
        let log = |path: &str, prompts: &[(u64, &str)]| {
            (
                p(path),
                prompts
                    .iter()
                    .map(|(at, t)| (*at, t.to_string()))
                    .collect::<Vec<_>>(),
            )
        };
        let written = [
            log("a", &[(1000, "fix the build")]),
            log("b", &[(1100, "write the docs")]),
            log("c", &[]),
        ];
        assert_eq!(
            pick(&written, "write  the docs\n", 1000, None),
            Some(p("b"))
        );
        assert_eq!(
            pick(&written, "fix the build", 1000, Some(&p("b"))),
            Some(p("a"))
        );
        // The same prompt twice: the one nearer the turn's start.
        let twice = [log("a", &[(900, "go")]), log("b", &[(5000, "go")])];
        assert_eq!(pick(&twice, "go", 4800, None), Some(p("b")));
        // What Odnu kept of a long prompt: its end.
        let long = [log("a", &[(1000, "a long preamble, then: ship it")])];
        assert_eq!(pick(&long, "…then: ship it", 1000, None), Some(p("a")));
        // No prompt matches: the only log that took one, unless the terminal has a log.
        assert_eq!(
            pick(&written[..1], "something else", 1000, None),
            Some(p("a"))
        );
        assert_eq!(
            pick(&written[..1], "something else", 1000, Some(&p("z"))),
            None
        );
        assert_eq!(pick(&written, "something else", 1000, None), None);
        assert_eq!(pick(&[], "fix the build", 1000, None), None);
        assert!(!same_prompt("", "anything"));
        assert!(!same_prompt("…", "anything"));
    }

    #[test]
    fn codex_rollouts_are_looked_for_in_the_days_around_the_turn() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(T0 / DAY_MS), (2026, 11, 29));
        assert_eq!(
            civil(parse_time("2024-02-29T12:00:00Z").unwrap() / DAY_MS),
            (2024, 2, 29)
        );
        assert_eq!(
            civil(parse_time("2027-01-01T00:00:00Z").unwrap() / DAY_MS),
            (2027, 1, 1)
        );
        let d = dir();
        let day = |name: &str| d.join("sessions").join(name);
        for (folder, file) in [
            ("2026/11/28", "rollout-2026-11-28T23-59-00-a.jsonl"),
            ("2026/11/29", "rollout-2026-11-29T19-48-00-b.jsonl"),
            ("2026/11/29", "notes.jsonl"),
            ("2026/11/26", "rollout-2026-11-26T10-00-00-c.jsonl"),
        ] {
            std::fs::create_dir_all(day(folder)).unwrap();
            std::fs::write(day(folder).join(file), "{}\n").unwrap();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        // Written now, so all are new enough: the days either side of the turn count,
        // a day further off doesn't, and only rollouts do.
        let found = codex_logs(&d, T0.min(now - 60_000), T0);
        assert_eq!(
            found,
            [
                day("2026/11/28").join("rollout-2026-11-28T23-59-00-a.jsonl"),
                day("2026/11/29").join("rollout-2026-11-29T19-48-00-b.jsonl"),
            ]
        );
        // None written since the turn before ended.
        assert!(codex_logs(&d, now + 60_000, now + 60_000).is_empty() || T0 > now);
    }

    #[test]
    #[cfg(unix)]
    fn gemini_chats_are_looked_for_in_the_project_of_the_agents_folder() {
        let d = dir();
        for (project, root) in [("app", "/work/app"), ("other", "/work/other")] {
            let chats = d.join("tmp").join(project).join("chats");
            std::fs::create_dir_all(&chats).unwrap();
            std::fs::write(d.join("tmp").join(project).join(".project_root"), root).unwrap();
            std::fs::write(chats.join("session-2026-11-29T19-48-x.jsonl"), "{}\n").unwrap();
        }
        let found = gemini_logs(&d, Some("/work/app"), 0);
        assert_eq!(
            found,
            [d.join("tmp/app/chats/session-2026-11-29T19-48-x.jsonl")]
        );
        assert_eq!(gemini_logs(&d, None, 0).len(), 2);
        assert!(gemini_logs(&d, Some("/elsewhere"), 0).is_empty());
        // A folder by another name, through a link, is the same folder.
        let real = d.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = d.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(same_folder(link.to_str().unwrap(), real.to_str().unwrap()));
        assert!(!same_folder(link.to_str().unwrap(), d.to_str().unwrap()));
        assert!(!same_folder("/no/such/folder", "/no/such/other"));
        assert!(same_folder("/no/such/folder", "/no/such/folder"));
    }

    #[test]
    fn a_failed_command_says_its_exit_code_and_what_it_printed() {
        assert_eq!(
            exit_error("Process exited with code 0\nOutput:\nfine"),
            None
        );
        assert_eq!(
            exit_error(
                "Chunk ID: 1\nWall time: 0.1 seconds\nProcess exited with code 2\nOutput:\nno such file\n"
            ),
            Some("exit code 2 · no such file".to_string())
        );
        assert_eq!(
            exit_error("<untrusted_context>\nOutput: (empty)\nExit Code: 1\n</untrusted_context>"),
            Some("exit code 1".to_string())
        );
        assert_eq!(
            exit_error(
                "<untrusted_context>\nOutput: boom\nand more\nExit Code: 2\nProcess Group PGID: 9\n</untrusted_context>"
            ),
            Some("exit code 2 · boom · and more".to_string())
        );
        assert_eq!(exit_error("no code here"), None);
    }

    #[test]
    #[cfg(unix)]
    fn a_shared_folder_gives_the_log_that_took_the_turns_prompt() {
        let projects = dir();
        let cwd = Path::new("/home/me/code/app");
        let mut logs = Logs::default();
        let window = (0, 10_000, 20_000);
        assert_eq!(logs.find_shared(&projects, cwd, window, "go"), None);
        let own = projects.join(project_dir("/home/me/code/app"));
        let other = projects.join(project_dir("/home/me/code/other"));
        std::fs::create_dir_all(own.join("old").join("subagents")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let prompt = |s: u32, text: &str| {
            format!(
                r#"{{"type":"user","message":{{"role":"user","content":"{text}"}},"timestamp":"1970-01-01T00:00:{s:02}.000Z"}}"#
            ) + "\n"
        };
        // Written so many seconds ago.
        let write = |p: PathBuf, text: &str, ago: u64| {
            std::fs::write(&p, text).unwrap();
            let when = std::time::SystemTime::now() - std::time::Duration::from_secs(ago);
            let file = std::fs::File::options().write(true).open(&p).unwrap();
            file.set_modified(when).unwrap();
            p
        };
        // A session from before, still open and written to since; and this turn's.
        let old = prompt(1, "add a flag") + &prompt(15, "fix the docs");
        let old = write(own.join("old.jsonl"), &old, 0);
        let new = write(own.join("new.jsonl"), &prompt(10, "add a test"), 5);
        write(own.join("notes.txt"), "", 0);
        write(own.join("old/subagents/agent-1.jsonl"), "{}\n", 0);
        let elsewhere = write(other.join("elsewhere.jsonl"), &prompt(10, "add a test"), 0);
        // Links the agent made to one outside, and to a folder of them.
        let outside = dir();
        let theirs = write(outside.join("theirs.jsonl"), &prompt(10, "add a test"), 0);
        std::os::unix::fs::symlink(&theirs, own.join("link.jsonl")).unwrap();
        std::os::unix::fs::symlink(&outside, projects.join("folder")).unwrap();
        let mut find = |window, input: &str| logs.find_shared(&projects, cwd, window, input);
        assert_eq!(find(window, "add  a test\n"), Some(new.clone()));
        assert_eq!(find(window, "fix the docs"), Some(old.clone()));
        // A prompt no log took: the log written last, or, with one alone prompted in
        // that time, that one.
        assert_eq!(find(window, "/review"), Some(old));
        assert_eq!(find((5000, 10_000, 12_000), "/review"), Some(new));
        // A folder seen at another path inside the sandbox: every project's.
        let every = Path::new("/workspace/app");
        let found = logs.find_shared(&projects, every, window, "nothing like it");
        assert_eq!(found, Some(elsewhere));
        // None written since the turn before ended: not one from an earlier session.
        let later = u64::MAX / 2;
        let window = (later, later, later);
        assert_eq!(logs.find_shared(&projects, cwd, window, "add a test"), None);
        std::fs::remove_dir_all(&projects).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn claude_codes_prompts_are_read_and_what_it_writes_itself_isnt() {
        let dir = dir();
        let log = dir.join("s.jsonl");
        let user = |extra: &str, content: &str| {
            format!(
                r#"{{"type":"user",{extra}"message":{{"role":"user","content":{content}}},"timestamp":"1970-01-01T00:00:01.000Z"}}"#
            ) + "\n"
        };
        let text = [
            user("", r#""fix it""#),
            user(
                "",
                r#"[{"type":"text","text":"look at"},{"type":"image"},{"type":"text","text":"this"}]"#,
            ),
            user(r#""isMeta":true,"#, r#""a caveat""#),
            user(r#""isSidechain":true,"#, r#""a subagent's task""#),
            user(
                "",
                r#"[{"type":"tool_result","tool_use_id":"t","content":"ok"}]"#,
            ),
        ];
        std::fs::write(&log, text.concat()).unwrap();
        let mut file = File::default();
        file.refresh(&log);
        assert_eq!(
            file.prompts,
            vec![(1000, "fix it".into()), (1000, "look at\nthis".into())]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file an agent names through a link to the repository is still inside it, as is
    /// one that is gone since. Windows's short names do the same as the link: an agent
    /// started in `C:\Users\RUNNER~1\…` names files there, and the repository is
    /// `C:/Users/runneradmin/…` to git.
    #[cfg(unix)]
    #[test]
    fn a_file_named_through_a_link_to_the_repository_is_shown_inside_it() {
        let d = dir();
        let repo = d.join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("src").join("main.rs"), "").unwrap();
        let link = d.join("link");
        std::os::unix::fs::symlink(&repo, &link).unwrap();
        let named = |p: &Path, tool: &str| shorter(p.to_str().unwrap(), tool, Some(&repo));
        let there = link.join("src").join("main.rs");
        assert_eq!(named(&there, "Edit"), "src/main.rs");
        assert_eq!(
            named(&link.join("src").join("gone.rs"), "Write"),
            "src/gone.rs"
        );
        // A file outside it, or a call that isn't a file tool's, stays as it was named.
        let outside = d.join("notes.txt");
        assert_eq!(named(&outside, "Edit"), outside.to_str().unwrap());
        assert_eq!(named(&there, "Bash"), there.to_str().unwrap());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// One of Antigravity CLI's steps, at `ms` as it writes it: whole seconds.
    fn step(ms: u64, index: u64, source: &str, kind: &str, more: Value) -> Value {
        let second = (ms / 1000) % 60;
        let mut v = json!({
            "step_index": index, "source": source, "type": kind, "status": "DONE",
            "created_at": format!("2026-11-29T19:48:{second:02}Z"),
        });
        for (k, x) in more.as_object().into_iter().flatten() {
            v[k.as_str()] = x.clone();
        }
        v
    }

    fn typed(ms: u64, index: u64, prompt: &str) -> Value {
        let content = format!(
            "<USER_REQUEST>\n{prompt}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe time.\n</ADDITIONAL_METADATA>"
        );
        step(
            ms,
            index,
            "USER_EXPLICIT",
            "USER_INPUT",
            json!({"content": content}),
        )
    }

    fn calls(ms: u64, index: u64, calls: Value) -> Value {
        step(
            ms,
            index,
            "MODEL",
            "PLANNER_RESPONSE",
            json!({"tool_calls": calls}),
        )
    }

    fn ended(ms: u64, index: u64, more: Value) -> Value {
        step(ms, index, "MODEL", "GENERIC", more)
    }

    #[test]
    fn an_antigravity_transcript_gives_calls_results_and_prompts() {
        let d = dir();
        let log = d.join("transcript_full.jsonl");
        let root = d.join("app");
        let file = root.join("notes.txt");
        let out = |printed: &str| {
            format!(
                "Created At: now\nCompleted At: now\nCommand exited with code 1.\n\nCommand output:\n{printed}\n"
            )
        };
        append(
            &log,
            &[
                typed(T0, 0, "Write the notes"),
                calls(
                    T0,
                    1,
                    json!([
                        {"name": "run_command", "args": {"CommandLine": "cat old.txt", "WaitMsBeforeAsync": 5000}},
                        {"name": "write_file", "args": {"Path": file, "Content": "hello\n"}},
                    ]),
                ),
                // What a command printed can be anything, Claude Code's words included.
                ended(
                    T0,
                    2,
                    json!({"exit_code": 1, "content": out("\"tool_result\": no such file")}),
                ),
                ended(T0, 3, json!({"content": "Created file."})),
                // What a hook put in comes as the system's, not as a prompt.
                step(
                    T0 + 1000,
                    4,
                    "SYSTEM_SDK",
                    "USER_INPUT",
                    json!({"content": "<USER_REQUEST>\nOdnu: Undone\n</USER_REQUEST>"}),
                ),
                typed(T0 + 1000, 5, "Edit them"),
                calls(
                    T0 + 1000,
                    6,
                    json!([{"name": "edit_file", "args": {"Path": "/elsewhere/notes.txt", "Target": "a", "Replacement": "b"}}]),
                ),
                step(
                    T0 + 1000,
                    7,
                    "MODEL",
                    "GENERIC",
                    json!({"status": "ERROR", "error": "path is not absolute", "content": "Encountered error"}),
                ),
                step(
                    T0 + 1000,
                    8,
                    "MODEL",
                    "PLANNER_RESPONSE",
                    json!({"content": "Done."}),
                ),
            ],
        );
        let mut f = File::default();
        f.refresh(&log);
        assert_eq!(
            f.prompts,
            vec![
                (T0, "Write the notes".into()),
                (T0 + 1000, "Edit them".into())
            ]
        );
        let (ran, _) = Logs::default().ran(&log, T0, T0, T0 + 9000, Some(&root));
        let shown: Vec<_> = ran
            .iter()
            .map(|r| (r.tool.as_str(), r.what.as_str(), r.ok, r.error.as_deref()))
            .collect();
        let failed = "exit code 1 · \"tool_result\": no such file";
        assert_eq!(
            shown,
            [
                ("run_command", "cat old.txt", Some(false), Some(failed)),
                ("write_file", "notes.txt", Some(true), None),
            ]
        );
        let (ran, _) = Logs::default().ran(&log, T0 + 500, T0 + 1200, T0 + 9000, Some(&root));
        let shown: Vec<_> = ran
            .iter()
            .map(|r| (r.what.as_str(), r.error.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [("/elsewhere/notes.txt", Some("path is not absolute"))]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What Odnu's plugin for OpenCode keeps of a session: the prompts typed, each call once
    /// it has its input, and how it went once it is over.
    #[test]
    fn what_the_opencode_plugin_keeps_gives_calls_results_and_prompts() {
        let d = dir();
        let log = d.join("ses_1.jsonl");
        let root = d.join("app");
        let file = root.join("notes.txt");
        let call = |at: u64, id: &str, tool: &str, input: Value| json!({"opencode": "call", "at": at, "id": id, "tool": tool, "input": input});
        let result = |at: u64, id: &str, tool: &str, more: Value| {
            let mut v = json!({"opencode": "result", "at": at, "id": id, "tool": tool});
            for (k, x) in more.as_object().into_iter().flatten() {
                v[k.as_str()] = x.clone();
            }
            v
        };
        let patch = "*** Begin Patch\n*** Update File: a.css\n*** Add File: b.md\n*** End Patch";
        append(
            &log,
            &[
                json!({"opencode": "prompt", "at": T0, "text": "Write the notes"}),
                call(T0 + 10, "c1", "bash", json!({"command": "cat old.txt"})),
                // What its shell adds to what a command printed isn't what it printed.
                result(
                    T0 + 20,
                    "c1",
                    "bash",
                    json!({"status": "completed", "exit": 1, "output": "cat: old.txt: No such file\n\n<shell_metadata>\nexit code 1\n</shell_metadata>"}),
                ),
                call(
                    T0 + 30,
                    "c2",
                    "write",
                    json!({"filePath": file, "content": "hello\n"}),
                ),
                result(
                    T0 + 40,
                    "c2",
                    "write",
                    json!({"status": "completed", "exit": null, "output": "Wrote file successfully."}),
                ),
                call(
                    T0 + 50,
                    "c3",
                    "read",
                    json!({"filePath": "/elsewhere/x.txt"}),
                ),
                result(
                    T0 + 60,
                    "c3",
                    "read",
                    json!({"status": "error", "error": "File not found: /elsewhere/x.txt"}),
                ),
                call(T0 + 70, "c4", "apply_patch", json!({"patchText": patch})),
                result(
                    T0 + 80,
                    "c4",
                    "apply_patch",
                    json!({"status": "completed", "output": "Done"}),
                ),
                call(
                    T0 + 90,
                    "c5",
                    "task",
                    json!({"description": "Look around", "prompt": "…"}),
                ),
                result(
                    T0 + 95,
                    "c5",
                    "task",
                    json!({"status": "completed", "output": "Nothing"}),
                ),
                // Stopped before it ended, a command has no exit code: nobody knows how it went.
                call(T0 + 100, "c6", "bash", json!({"command": "sleep 60"})),
                result(
                    T0 + 110,
                    "c6",
                    "bash",
                    json!({"status": "completed", "exit": null, "output": "(no output)\n\n<shell_metadata>\nUser aborted the command\n</shell_metadata>"}),
                ),
                json!({"opencode": "prompt", "at": T0 + 1000, "text": "Check them"}),
            ],
        );
        let mut f = File::default();
        f.refresh(&log);
        assert_eq!(
            f.prompts,
            vec![
                (T0, "Write the notes".into()),
                (T0 + 1000, "Check them".into())
            ]
        );
        let (ran, _) = Logs::default().ran(&log, T0, T0, T0 + 900, Some(&root));
        let shown: Vec<_> = ran
            .iter()
            .map(|r| (r.tool.as_str(), r.what.as_str(), r.ok, r.error.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "bash",
                    "cat old.txt",
                    Some(false),
                    Some("exit code 1 · cat: old.txt: No such file")
                ),
                ("write", "notes.txt", Some(true), None),
                (
                    "read",
                    "/elsewhere/x.txt",
                    Some(false),
                    Some("File not found: /elsewhere/x.txt")
                ),
                ("apply_patch", "a.css", Some(true), None),
                ("apply_patch", "b.md", Some(true), None),
                ("task", "Look around", Some(true), None),
                ("bash", "sleep 60", None, None),
            ]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Droid's session log, as Droid 1.44.1 wrote it: Claude Code's calls and results, in
    /// entries that are all `message`, with what only its model or only you see marked so.
    #[test]
    fn droids_log_gives_its_calls_results_prompts_and_last_words() {
        let d = dir();
        let log = d.join("2d782da8.jsonl");
        let root = d.join("app");
        let message = |ms: u64, role: &str, content: Value| json!({"type": "message", "id": format!("m{ms}"), "timestamp": at(ms), "message": {"role": role, "content": content}});
        let mut notice = message(0, "user", json!([{"type": "text", "text": "Custom model"}]));
        notice["message"]["visibility"] = json!("user_only");
        notice["message"]["systemNotice"] = json!(true);
        let mut reminder = message(
            0,
            "user",
            json!([{"type": "text", "text": "<system-reminder>Tools</system-reminder>"}]),
        );
        reminder["message"]["visibility"] = json!("llm_only");
        let call = |ms, id: &str, tool: &str, input: Value| {
            message(
                ms,
                "assistant",
                json!([{"type": "tool_use", "id": id, "name": tool, "input": input}]),
            )
        };
        let result = |ms, id: &str, error: bool, content: &str| {
            message(
                ms,
                "user",
                json!([{"type": "tool_result", "tool_use_id": id, "is_error": error, "content": content}]),
            )
        };
        let patch = "*** Begin Patch\n*** Update File: a.css\n*** End Patch";
        append(
            &log,
            &[
                json!({"type": "session_start", "id": "2d782da8", "title": "Add a header", "cwd": root}),
                notice,
                reminder,
                message(5, "user", json!([{"type": "text", "text": "Add a header"}])),
                call(
                    10,
                    "c1",
                    "Execute",
                    json!({"summary": "Write the header", "command": "echo hi > header.html", "riskLevel": "low"}),
                ),
                result(
                    20,
                    "c1",
                    false,
                    "Command completed successfully\n\n[Process exited with code 0]",
                ),
                call(
                    30,
                    "c2",
                    "Create",
                    json!({"file_path": root.join("menu.html"), "content": "<ul>Tea</ul>\n"}),
                ),
                result(40, "c2", false, "{\"success\":true}"),
                call(
                    50,
                    "c3",
                    "Glob",
                    json!({"patterns": ["*.html", "*.css"], "folder": "site"}),
                ),
                result(55, "c3", false, "menu.html"),
                call(60, "c4", "ApplyPatch", json!({"input": patch})),
                result(65, "c4", false, "Done"),
                call(
                    70,
                    "c5",
                    "Execute",
                    json!({"summary": "Read a file", "command": "cat missing.txt", "riskLevel": "low"}),
                ),
                result(
                    80,
                    "c5",
                    true,
                    "Error: Command failed (exit code: 1)\ncat: missing.txt: No such file or directory\n\n\n[Process exited with code 1]",
                ),
                message(90, "assistant", json!([{"type": "text", "text": "Done."}])),
                json!({"type": "agent_turn_outcome", "turnId": "t1", "reason": "completed"}),
                message(1000, "user", json!([{"type": "text", "text": "Check it"}])),
            ],
        );
        let mut f = File::default();
        f.refresh(&log);
        assert_eq!(
            f.prompts,
            vec![
                (T0 + 5, "Add a header".into()),
                (T0 + 1000, "Check it".into())
            ]
        );
        let (ran, _) = Logs::default().ran(&log, T0, T0, T0 + 900, Some(&root));
        let shown: Vec<_> = ran
            .iter()
            .map(|r| (r.tool.as_str(), r.what.as_str(), r.ok, r.error.as_deref()))
            .collect();
        assert_eq!(
            shown,
            [
                ("Execute", "echo hi > header.html", Some(true), None),
                ("Create", "menu.html", Some(true), None),
                ("Glob", "*.html, *.css in site", Some(true), None),
                ("apply_patch", "a.css", Some(true), None),
                (
                    "Execute",
                    "cat missing.txt",
                    Some(false),
                    Some("exit code 1 · cat: missing.txt: No such file or directory")
                ),
            ]
        );
        assert_eq!(droid_said(&log).as_deref(), Some("Done."));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What Droid waits to be allowed to do is its latest call, which has no result yet.
    #[test]
    fn droid_asks_for_its_latest_call_with_no_result() {
        let d = dir();
        let log = d.join("s.jsonl");
        let message = |role: &str, content: Value| json!({"type": "message", "timestamp": at(T0), "message": {"role": role, "content": content}});
        let call = |id: &str, command: &str| {
            message(
                "assistant",
                json!([{"type": "tool_use", "id": id, "name": "Execute", "input": {"command": command}}]),
            )
        };
        append(
            &log,
            &[
                call("c1", "ls"),
                message(
                    "user",
                    json!([{"type": "tool_result", "tool_use_id": "c1", "content": "a"}]),
                ),
                call("c2", "rm -rf build"),
            ],
        );
        assert_eq!(droid_asks(&log).as_deref(), Some("Execute: rm -rf build"));
        append(
            &log,
            &[message(
                "user",
                json!([{"type": "tool_result", "tool_use_id": "c2", "content": "gone"}]),
            )],
        );
        assert_eq!(droid_asks(&log), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A call logged in whole seconds goes with the turn whose prompt it follows: the
    /// second a turn ended in is the next one's too, and so may be the second it began in.
    #[test]
    fn calls_logged_in_whole_seconds_go_with_the_prompt_before_them() {
        let d = dir();
        let log = d.join("transcript_full.jsonl");
        let run = |ms, index, command: &str| {
            calls(
                ms,
                index,
                json!([{"name": "run_command", "args": {"CommandLine": command}}]),
            )
        };
        append(
            &log,
            &[
                typed(T0 + 1000, 0, "first"),
                run(T0 + 1000, 1, "echo one"),
                ended(T0 + 1000, 2, json!({"exit_code": 0, "content": ""})),
                typed(T0 + 2000, 3, "second"),
                run(T0 + 2000, 4, "echo two"),
                ended(T0 + 2000, 5, json!({"exit_code": 0, "content": ""})),
            ],
        );
        let whats = |from, start, to| {
            let (ran, _) = Logs::default().ran(&log, from, start, to, None);
            ran.iter()
                .map(|r| (r.what.clone(), r.gap))
                .collect::<Vec<_>>()
        };
        // The first turn began at .300 and ended at 1.800, the second began at 2.100.
        assert_eq!(
            whats(T0, T0 + 1300, T0 + 1800),
            [("echo one".to_string(), false)]
        );
        assert_eq!(
            whats(T0 + 1800, T0 + 2100, T0 + 2900),
            [("echo two".to_string(), false)]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn what_antigravity_went_on_from_and_said_last_is_read_from_its_transcript() {
        let d = dir();
        let log = d.join("transcript_full.jsonl");
        append(
            &log,
            &[
                typed(T0, 0, "Write the notes"),
                step(
                    T0,
                    1,
                    "MODEL",
                    "PLANNER_RESPONSE",
                    json!({"content": "Written: notes.txt"}),
                ),
                step(
                    T0,
                    2,
                    "SYSTEM_SDK",
                    "SYSTEM_MESSAGE",
                    json!({"content": "The reviewer you started has finished.\nIts findings:"}),
                ),
                step(
                    T0,
                    3,
                    "MODEL",
                    "PLANNER_RESPONSE",
                    json!({"tool_calls": []}),
                ),
            ],
        );
        // A prompt typed, where the model's first call is made with one step logged.
        assert_eq!(antigravity_own(&log, 1), None);
        assert_eq!(
            antigravity_own(&log, 3).as_deref(),
            Some("The reviewer you started has finished.")
        );
        assert_eq!(antigravity_own(&log, 9), None);
        assert_eq!(
            antigravity_said(&log).as_deref(),
            Some("Written: notes.txt")
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn antigravitys_transcripts_are_the_ones_written_since_the_turn_before() {
        let d = dir();
        let home = d.join("antigravity-cli");
        for id in ["3a1f", "9c2e"] {
            let log = antigravity_transcript(&home.join("brain").join(id));
            std::fs::create_dir_all(log.parent().unwrap()).unwrap();
            std::fs::write(&log, "").unwrap();
        }
        // A conversation with no transcript yet has nothing to give.
        std::fs::create_dir_all(home.join("brain").join("7d4b")).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let found = antigravity_logs(&home, now - 60_000);
        let ids: Vec<_> = found
            .iter()
            .map(|l| {
                l.ancestors()
                    .nth(3)
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(ids, ["3a1f", "9c2e"]);
        assert!(antigravity_logs(&home, now + 60_000).is_empty());
        assert!(antigravity_logs(&d.join("nowhere"), 0).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
