//! `odnu hook AGENT`: what an agent's own hooks run, so that an agent in a window of its
//! own (a terminal, an editor, an app) has its turns recorded as one in Odnu's terminals
//! has (`agent.event`). The plugins for Claude Code and Grok Build (`plugin/`), Codex
//! (`codex-plugin/`), Copilot CLI (`copilot-plugin/`), Antigravity CLI
//! (`antigravity-plugin/`) and OpenCode (`opencode-plugin/`) run it.
//!
//! It never gets in the agent's way. Whatever goes wrong, it exits with 0 and says
//! nothing, and a prompt waits for it a few seconds at most.

use crate::agentlog;
use crate::client::{self, Client, RpcError};
use crate::ledger;
use crate::paths;
use crate::proto::{BRIEF_MAX, TerminalInfo, TurnInfo, code, first_line};
use crate::term::shown;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long all of it may take. Most of that is only ever needed when a server has to be
/// started first; the snapshot a prompt waits for has a limit of its own in the server.
const WITHIN: Duration = Duration::from_secs(6);
/// The most of an event that is read.
const READ_MAX: u64 = 16 * 1024 * 1024;
/// The files named of one turn, when its undo is told.
const FILES_MAX: usize = 10;
/// The most of a file's path that an answer has.
const PATH_MAX: usize = 1_000;
/// The turns `/odnu:turns` lists.
const TURNS_MAX: usize = 12;
/// How the variables begin that Claude Code, Codex, Copilot CLI, Grok Build, Antigravity CLI,
/// OpenCode and Droid set for a hook. Droid also gives a hook its event's fields, in their
/// own names.
const HOOKS_OWN: [&str; 33] = [
    "AI_AGENT",
    "ANTIGRAVITY_CONVERSATION_ID",
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_MESSAGING_",
    "CLAUDE_CODE_SESSION_",
    "CLAUDE_CODE_STARTER_",
    "CLAUDE_ENV_FILE",
    "CLAUDE_PID",
    "CLAUDE_PLUGIN_",
    "CLAUDE_PROJECT_DIR",
    "COLUMNS",
    "COPILOT_CLI",
    "COPILOT_HOOK_",
    "COPILOT_PLUGIN_",
    "COPILOT_PROJECT_DIR",
    "DROID_",
    "FACTORY_DISABLE_SETTINGS_PERSISTENCE",
    "FACTORY_PROJECT_DIR",
    "GROK_HOOK_",
    "GROK_PLUGIN_",
    "GROK_SESSION_ID",
    "GROK_WORKSPACE_ROOT",
    "LINES",
    "OPENCODE_PID",
    "PLUGIN_",
    "cwd",
    "hook_event_name",
    "message_id",
    "permission_mode",
    "session_id",
    "transcript_path",
];

/// An agent whose hooks run this, as Odnu's answers speak of it.
struct Agent {
    /// Its name in `agent.event`.
    app: &'static str,
    /// Its terminal's.
    name: &'static str,
    /// The program, and what is asked for in it.
    program: &'static str,
    called: &'static str,
    /// What goes before `undo`, `redo` and `turns` in its window.
    command: &'static str,
    /// When it hears that one of its turns was undone or brought back.
    hears: &'static str,
    /// Whether its commands take a turn's number: OpenCode's are picked in its menu, where
    /// `/odnu:turns` lists the turns to pick from.
    numbered: bool,
}

static CLAUDE: Agent = Agent {
    app: "claude-code",
    name: "claude",
    program: "Claude Code",
    called: "Claude",
    command: "/odnu:",
    hears: "with your next message",
    numbered: true,
};

/// Codex knows no slash commands but its own.
static CODEX: Agent = Agent {
    app: "codex",
    name: "codex",
    program: "Codex",
    called: "Codex",
    command: "odnu ",
    hears: "with your next message",
    numbered: true,
};

/// Copilot CLI has each of a plugin's skills as a slash command, `/odnu:undo`.
static COPILOT: Agent = Agent {
    app: "copilot",
    name: "copilot",
    program: "Copilot CLI",
    called: "Copilot",
    command: "/odnu:",
    hears: "with your next message",
    numbered: true,
};

/// Grok Build has each of a plugin's skills as a slash command too. Its own `/undo` takes
/// that name, so it lists ours as `/odnu:undo`, and the others also as `/redo` and `/turns`.
/// It gives its model what a hook says only with what a tool gave back.
static GROK: Agent = Agent {
    app: "grok",
    name: "grok",
    program: "Grok Build",
    called: "Grok",
    command: "/odnu:",
    hears: "once it next uses a tool",
    numbered: true,
};

/// Antigravity CLI has each of a plugin's skills as a slash command, `/odnu:undo`; its own
/// `/undo` rewinds its conversation. Its model hears what a hook adds when it is next called.
static ANTIGRAVITY: Agent = Agent {
    app: "antigravity",
    name: "antigravity",
    program: "Antigravity CLI",
    called: "Antigravity",
    command: "/odnu:",
    hears: "with your next message",
    numbered: true,
};

/// OpenCode has the plugin's commands in its menu, picked there: `/odnu:undo`, with no number.
/// Its own `/undo` takes back its latest message. Its model hears what the plugin adds to the
/// next message.
static OPENCODE: Agent = Agent {
    app: "opencode",
    name: "opencode",
    program: "OpenCode",
    called: "OpenCode",
    command: "/odnu:",
    hears: "with your next message",
    numbered: false,
};

/// Droid has each of a plugin's skills as a slash command, with no plugin's name before it:
/// this one's are `/odnu-undo`, `/odnu-redo` and `/odnu-turns`, and `/odnu:undo` typed goes to
/// its hooks as it is. Its own `/rewind` takes its conversation back. Its model hears what a
/// hook adds to the prompt.
static DROID: Agent = Agent {
    app: "droid",
    name: "droid",
    program: "Droid",
    called: "Droid",
    command: "/odnu-",
    hears: "with your next message",
    numbered: true,
};

/// The hook's command: the event on standard input, the answer on standard output.
pub async fn run(agent: &str, session: &str) {
    let mut text = String::new();
    let read = std::io::stdin().take(READ_MAX).read_to_string(&mut text);
    let Some(event) = read.ok().and_then(|_| serde_json::from_str(&text).ok()) else {
        return;
    };
    let answered = async {
        match agent {
            // Grok Build takes plugins made for Claude Code too, this one's included, and so
            // does Droid.
            "claude-code" if groks(&event) => grok(&event, session).await,
            "claude-code" if droids(&event) => droid(&event, session).await,
            "claude-code" if !codexs(&event) => claude_code(&event, session).await,
            "codex" => codex(&event, session).await,
            "copilot" => copilot(&event, session).await,
            "grok" => grok(&event, session).await,
            "antigravity" => antigravity(&event, session).await,
            "opencode" => opencode(&event, session).await,
            "droid" => droid(&event, session).await,
            _ => None,
        }
    };
    let answer = tokio::time::timeout(within(&event), answered).await;
    // Codex's plugin takes no answer to a first event for an Odnu too old to know Codex.
    let first = agent == "codex" && event["hook_event_name"] == "SessionStart";
    if let Some(answer) = answer.ok().flatten().or(first.then(|| json!({}))) {
        match agent {
            "copilot" | "grok" | "antigravity" | "droid" => outln!("{}", ascii(&answer)),
            _ => outln!("{answer}"),
        }
    }
}

/// JSON with each character past ASCII written as an escape. On Windows, Copilot CLI's hooks
/// run in PowerShell, which passes a program's output on in a code page of its own, and so
/// may Grok Build's, Antigravity CLI's and Droid's, which run in `cmd`.
fn ascii(v: &Value) -> String {
    let mut out = String::new();
    for c in v.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }
        let mut units = [0u16; 2];
        for unit in c.encode_utf16(&mut units) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }
    out
}

/// Codex waits for three seconds at most when a turn is interrupted or a conversation ends,
/// and says that a hook failed when it takes longer.
fn within(e: &Value) -> Duration {
    match e["hook_event_name"].as_str() {
        Some("Interrupt" | "SessionEnd") if codexs(e) => Duration::from_secs(2),
        _ => WITHIN,
    }
}

/// Whether an event is one of Codex's. It takes plugins made for Claude Code too: this one's
/// hooks would have it answer in words that Codex refuses.
fn codexs(e: &Value) -> bool {
    let log = Path::new(e["transcript_path"].as_str().unwrap_or(""));
    let log = log.file_name().and_then(|n| n.to_str()).unwrap_or("");
    e["turn_id"].is_string() || log.starts_with("rollout-")
}

/// Whether an event is one of Grok Build's: it names each in its own words beside Claude
/// Code's, and tells its hooks which.
fn groks(e: &Value) -> bool {
    e["hookEventName"].is_string() || std::env::var_os("GROK_HOOK_EVENT").is_some()
}

/// Whether an event is one of Droid's: each has its permission mode, in Droid's words.
fn droids(e: &Value) -> bool {
    matches!(
        e["permission_mode"].as_str(),
        Some("off" | "spec" | "auto-low" | "auto-medium" | "auto-high")
    )
}

/// What an event of an agent's says, in Odnu's words.
#[derive(Debug, Default, PartialEq)]
struct Said {
    event: &'static str,
    text: Option<String>,
    kind: Option<&'static str>,
    /// Its prompt is the agent's own, not a person's.
    own: bool,
}

/// One of Claude Code's events, and what to tell it back, if anything.
async fn claude_code(e: &Value, session: &str) -> Option<Value> {
    let own = std::env::var("CLAUDE_PID").ok();
    let pid = own
        .and_then(|p| p.parse().ok())
        .filter(|p| agentlog::born(*p).is_some())
        .or_else(agent_above)?;
    let place = Place {
        agent: &CLAUDE,
        pid,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let prompt = e["prompt"].as_str().unwrap_or("").trim();
    let started_by = std::env::var("CLAUDE_CODE_ENTRYPOINT").ok();
    let how = How {
        agent: &CLAUDE,
        shown: Shown::of(e, started_by.as_deref()),
    };
    if e["hook_event_name"] == "UserPromptSubmit"
        && let Some(asked) = prompt.strip_prefix("/odnu:")
        && let Some(reason) = command(&place, asked, e, how).await
    {
        return Some(json!({
            "decision": "block",
            "reason": reason,
            "hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit", "suppressOriginalPrompt": true,
            },
        }));
    }
    let said = claude_code_says(e)?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    let asked = json!({
        "app": "claude-code", "name": "claude", "pid": pid, "terminal": place.terminal,
        "event": said.event, "text": said.text, "kind": said.kind, "own": said.own,
        "turn": e["prompt_id"], "cwd": e["cwd"], "log": e["transcript_path"],
    });
    match client.call("agent.event", asked).await {
        Ok(answer) if said.event == "start" => answer["terminal"]
            .as_str()
            .and_then(|_| hello(cwd, &CLAUDE)),
        Ok(answer) => {
            let news = news(&answer)?;
            Some(json!({"hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit", "additionalContext": news,
            }}))
        }
        Err(err) => {
            let old = err
                .downcast_ref::<RpcError>()
                .is_some_and(|x| x.code == code::NO_METHOD);
            (old && said.event == "start").then(old_server)
        }
    }
}

/// What a first event says where the server is older than this command.
fn old_server() -> Value {
    json!({"systemMessage": "Odnu was updated, and its server is still the one from before. Run `odnu server stop` once: what runs in Odnu keeps running, and your turns here are recorded again."})
}

/// One of Codex's events, and what to tell it back, if anything. It refuses an answer with
/// anything in it that it doesn't know.
async fn codex(e: &Value, session: &str) -> Option<Value> {
    let event = e["hook_event_name"].as_str()?;
    // What a subagent does is part of the turn that started it. What it asks for, you
    // are asked.
    let subagent = e["agent_id"].is_string();
    if subagent && event != "PermissionRequest" {
        return None;
    }
    let place = Place {
        agent: &CODEX,
        pid: agent_above()?,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &CODEX,
        shown: Shown::Plain,
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let shared = agentlog::serves_many(place.pid);
    if event == "UserPromptSubmit"
        && let Some(asked) = codex_asks(e["prompt"].as_str().unwrap_or(""))
        && let Some(answer) = command(&place, &asked, e, how).await
    {
        // An app that runs Codex, such as T3 Code, may show a hook's message and nothing of
        // why it held a prompt back. Codex's own window shows both.
        let log = Path::new(e["transcript_path"].as_str().unwrap_or(""));
        let app = shared && agentlog::codex_daemon(log) != Some(place.pid);
        return Some(match app {
            true => json!({
                "decision": "block", "systemMessage": answer,
                "reason": "Odnu answered this. Codex didn't get it.",
            }),
            false => json!({"decision": "block", "reason": answer}),
        });
    }
    // A conversation beside another that nothing is kept of: `/side`, or T3 Code having
    // Codex guess what you will ask next.
    if shared && e["transcript_path"].is_null() {
        return None;
    }
    let starts = matches!(event, "SessionStart" | "UserPromptSubmit");
    let client = place.server(starts).await?;
    let server = client.call("hello", json!({"client": "odnu-hook"})).await;
    let features = &server.ok()?["features"];
    let knows = features
        .as_array()
        .is_some_and(|f| f.iter().any(|x| x == "agent.conversation"));
    // Its first prompt comes right after this, and says which conversation it is in.
    if event == "SessionStart" {
        return match knows {
            true => hello(cwd, &CODEX),
            false => Some(old_server()),
        };
    }
    let said = codex_says(e).filter(|_| knows)?;
    let asked = json!({
        "app": CODEX.app, "name": CODEX.name, "pid": place.pid, "terminal": place.terminal,
        "conversation": e["session_id"], "event": said.event, "text": said.text,
        "kind": said.kind, "turn": e["turn_id"], "cwd": e["cwd"],
        "log": if subagent { &Value::Null } else { &e["transcript_path"] },
    });
    let answer = client.call("agent.event", asked).await.ok()?;
    match event {
        "UserPromptSubmit" => news(&answer).map(|news| {
            json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": news}})
        }),
        "Stop" | "Interrupt" if answer["recorded"] == true => {
            let id = answer["terminal"].as_str()?;
            let turn = json!({"id": id, "turn": answer["turn"]});
            let turns = client.call("turns.list", turn).await.ok()?;
            let turns: Vec<TurnInfo> = serde_json::from_value(turns).ok()?;
            Some(json!({"systemMessage": changed(turns.last()?, how)?}))
        }
        _ => None,
    }
}

/// One of Copilot CLI's events, and what to tell it back, if anything. The plugin takes them
/// by Claude Code's names, which come with Claude Code's fields, but for `Notification`, which
/// keeps its own. Of what a hook answers, Copilot shows why it held a prompt back, and gives
/// its model `additionalContext`. Nothing else shows.
async fn copilot(e: &Value, session: &str) -> Option<Value> {
    let place = Place {
        agent: &COPILOT,
        pid: agent_above()?,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &COPILOT,
        shown: Shown::Plain,
    };
    let log = copilot_log(e, copilot_config().as_deref());
    let asks = match e["hook_event_name"] == "UserPromptSubmit" {
        true => copilot_asks(e["prompt"].as_str().unwrap_or("")),
        false => None,
    };
    if let Some(asked) = asks {
        // Copilot tells no hook of a turn stopped with Ctrl-C. One still open when a message
        // can be sent was stopped, and is the one meant.
        if let Some(client) = place.server(false).await {
            let stopped = json!({
                "app": COPILOT.app, "name": COPILOT.name, "pid": place.pid,
                "terminal": place.terminal, "event": "idle", "cwd": e["cwd"], "log": log,
            });
            let _ = client.call("agent.event", stopped).await;
        }
        if let Some(reason) = command(&place, &asked, e, how).await {
            return Some(json!({"decision": "block", "reason": reason}));
        }
    }
    let said = copilot_says(e)?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    // What the turn ran is read from the log as it ends.
    if let (Some(log), Some(at), "done") = (&log, e["timestamp"].as_str(), said.event) {
        let until = tokio::time::Instant::now() + Duration::from_secs(2);
        while !agentlog::caught_up(log, at) && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    let asked = json!({
        "app": COPILOT.app, "name": COPILOT.name, "pid": place.pid, "terminal": place.terminal,
        "event": said.event, "text": said.text, "kind": said.kind, "cwd": e["cwd"], "log": log,
    });
    let answer = client.call("agent.event", asked).await.ok()?;
    match said.event {
        "prompt" => news(&answer).map(|news| json!({ "additionalContext": news })),
        _ => None,
    }
}

/// What Copilot CLI's prompt asks of Odnu: `/odnu:undo 2` as it was typed, or one of the
/// plugin's skills as Copilot hands it to its model, in a window of its own: the skill's text
/// after a line that names it, the first line of the text `/odnu:undo 2` in backticks.
fn copilot_asks(prompt: &str) -> Option<String> {
    if let Some(asked) = prompt.trim().strip_prefix(COPILOT.command) {
        return Some(asked.trim().to_string());
    }
    let named = prompt
        .lines()
        .next()?
        .contains(&format!("\"{}", COPILOT.command));
    if !named || !prompt.contains("<skill-context name=") {
        return None;
    }
    let asked = prompt.lines().find_map(|line| {
        let line = line.trim().strip_prefix('`')?.strip_suffix('`')?;
        line.strip_prefix(COPILOT.command)
    })?;
    Some(asked.trim().to_string())
}

/// Copilot CLI's events, as `agent.event` takes them. It tells a hook of a permission before
/// it asks for one, and asks nobody where all is allowed: the notification that it asks is the
/// one that says it waits. An error says nothing of the turn: Copilot tries again, and where it
/// gives up, the next prompt ends the turn.
fn copilot_says(e: &Value) -> Option<Said> {
    let said = |event, text: Option<&str>| Said {
        event,
        text: text
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from),
        ..Said::default()
    };
    Some(match e["hook_event_name"].as_str()? {
        "SessionStart" => said("start", None),
        "UserPromptSubmit" => said("prompt", e["prompt"].as_str()),
        "Notification" if e["notification_type"] == "permission_prompt" => Said {
            kind: Some("permission"),
            ..said("blocked", e["message"].as_str())
        },
        "Stop" => said("done", None),
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// Copilot CLI's log of a session, `<config>/session-state/<id>/events.jsonl`. Only the end of
/// a turn names it, and when its first prompt comes the file may not be written yet: the
/// session's folder is there.
fn copilot_log(e: &Value, config: Option<&Path>) -> Option<PathBuf> {
    if let Some(named) = e["transcript_path"].as_str() {
        return Some(PathBuf::from(named));
    }
    let id = e["session_id"].as_str().filter(|id| plain_id(id))?;
    let session = config?.join("session-state").join(id);
    session.is_dir().then(|| session.join("events.jsonl"))
}

/// Where Copilot CLI keeps its files: `$COPILOT_HOME`, or `~/.copilot`.
fn copilot_config() -> Option<PathBuf> {
    let own = std::env::var_os("COPILOT_HOME").filter(|h| !h.is_empty());
    own.map(PathBuf::from)
        .or_else(|| Some(home()?.join(".copilot")))
}

/// One of Grok Build's events, and what to tell it back, if anything. Its hooks take Claude
/// Code's names and fields, with its own beside them. Of what a hook answers, Grok shows why
/// it held a prompt back and what a first event says, and gives its model
/// `additionalContext` with what a tool gave back, never with a prompt: what the prompt
/// would have told it waits for its next call.
async fn grok(e: &Value, session: &str) -> Option<Value> {
    // A subagent's events are part of the turn that started it.
    if e["agent_type"].is_string() || e["subagentType"].is_string() {
        return None;
    }
    let event = e["hook_event_name"].as_str()?;
    let waits = grok_news_file(e);
    if event == "PostToolUse" {
        let news = waits.as_deref().and_then(taken)?;
        return Some(json!({"hookSpecificOutput": {
            "hookEventName": "PostToolUse", "additionalContext": news,
        }}));
    }
    let place = Place {
        agent: &GROK,
        pid: agent_above()?,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &GROK,
        shown: Shown::Plain,
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let log = grok_log(e, grok_home().as_deref());
    if event == "UserPromptSubmit"
        && let Some(asked) = grok_asks(e["prompt"].as_str().unwrap_or(""))
    {
        // The log says which turns are this session's, when it goes on in another process.
        let mut e = e.clone();
        e["transcript_path"] = json!(log);
        if let Some(reason) = command(&place, &asked, &e, how).await {
            return Some(json!({"decision": "block", "reason": reason}));
        }
    }
    if event == "SessionEnd"
        && let Some(waits) = &waits
    {
        let _ = std::fs::remove_file(waits);
    }
    let said = grok_says(e, log.as_deref())?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    let asked = json!({
        "app": GROK.app, "name": GROK.name, "pid": place.pid, "terminal": place.terminal,
        "event": said.event, "text": said.text, "kind": said.kind, "own": said.own,
        "turn": e["promptId"], "cwd": e["cwd"], "log": log,
    });
    match client.call("agent.event", asked).await {
        Ok(answer) if said.event == "start" => {
            answer["terminal"].as_str().and_then(|_| hello(cwd, &GROK))
        }
        Ok(answer) => {
            if let (Some(news), Some(waits)) = (news(&answer), waits) {
                keep(&waits, &news);
            }
            None
        }
        Err(err) => {
            let old = err
                .downcast_ref::<RpcError>()
                .is_some_and(|x| x.code == code::NO_METHOD);
            (old && said.event == "start").then(old_server)
        }
    }
}

/// What Grok Build's prompt asks of Odnu: `/odnu:undo 2`, or `/redo` or `/turns` as Grok
/// lists them. A plain `/undo` is Grok's own and never comes here.
fn grok_asks(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    if let Some(asked) = prompt.strip_prefix(GROK.command) {
        return Some(asked.trim().to_string());
    }
    let asked = prompt.strip_prefix('/')?;
    let word = asked.split_whitespace().next()?;
    matches!(word, "redo" | "turns").then(|| asked.to_string())
}

/// Grok Build's events, as `agent.event` takes them. A turn that ends without finishing
/// (stopped, refused, or held back by a hook) ends with `StopCancelled`, one that failed with
/// `StopFailure`. Its permission notification says only that it asks: its log says what for.
/// A `Stop` comes again as a session ends, beside `SessionEnd`.
fn grok_says(e: &Value, log: Option<&Path>) -> Option<Said> {
    let text = |k: &str| {
        e[k].as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
    };
    let said = |event, text| Said {
        event,
        text,
        ..Said::default()
    };
    Some(match e["hook_event_name"].as_str()? {
        "SessionStart" => said("start", None),
        "UserPromptSubmit" => {
            let prompt = text("prompt").unwrap_or_default();
            match grok_own(&prompt) {
                Some(about) => Said {
                    event: "prompt",
                    text: Some(about),
                    own: true,
                    ..Said::default()
                },
                None => said("prompt", Some(prompt)),
            }
        }
        "Notification" if e["notification_type"] == "permission_prompt" => Said {
            kind: Some("permission"),
            ..said(
                "blocked",
                log.and_then(agentlog::grok_asks).or(text("message")),
            )
        },
        "Stop" if matches!(e["reason"].as_str(), Some("shutdown" | "channel_closed")) => {
            return None;
        }
        "Stop" => {
            let last = text("last_assistant_message");
            said("done", last.map(|last| agentlog::without_paths(&last)))
        }
        "StopCancelled" => said("idle", None),
        "StopFailure" => said(
            "error",
            text("last_assistant_message")
                .or(text("errorDetails"))
                .or(text("error")),
        ),
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// What a prompt that Grok Build gives itself is about, such as a subagent that finished
/// while it waited: the first line of the reminder it sends.
fn grok_own(prompt: &str) -> Option<String> {
    let rest = prompt.trim_start().strip_prefix("<system-reminder>")?;
    let first = rest.lines().map(str::trim).find(|l| !l.is_empty());
    let about = first.map(|l| l.trim_end_matches(':').to_string());
    Some(about.unwrap_or_else(|| "something it started ended".into()))
}

/// Grok Build's log of a session, `<home>/sessions/<folder>/<id>/updates.jsonl`. Its prompt
/// doesn't name it, and when its first comes the file may not be written yet: the session's
/// folder is there.
fn grok_log(e: &Value, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(named) = e["transcript_path"].as_str() {
        return Some(PathBuf::from(named));
    }
    let id = e["session_id"].as_str().filter(|id| plain_id(id))?;
    let folders = std::fs::read_dir(home?.join("sessions")).ok()?;
    let session = folders
        .flatten()
        .map(|f| f.path().join(id))
        .find(|s| s.is_dir())?;
    Some(session.join("updates.jsonl"))
}

/// Where Grok Build keeps its files: `$GROK_HOME`, or `~/.grok`.
fn grok_home() -> Option<PathBuf> {
    let own = std::env::var_os("GROK_HOME").filter(|h| !h.is_empty());
    own.map(PathBuf::from)
        .or_else(|| Some(home()?.join(".grok")))
}

/// Where what Grok Build is to hear of its turns waits for its next call, by its session.
fn grok_news_file(e: &Value) -> Option<PathBuf> {
    let id = e["session_id"].as_str().filter(|id| plain_id(id))?;
    Some(paths::state_dir().join("grok").join(format!("{id}.news")))
}

/// An id that is a file's name as it is: letters, digits and `-`.
fn plain_id(id: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    !id.is_empty() && id.len() <= 64 && id.chars().all(plain)
}

/// News kept until it can be told, after what is already waiting.
fn keep(file: &Path, news: &str) {
    let before = std::fs::read_to_string(file).unwrap_or_default();
    let all = match before.trim().is_empty() {
        true => news.to_string(),
        false => format!("{}\n{news}", before.trim_end()),
    };
    let _ = paths::write_private(file, all.as_bytes());
}

/// What waits in a file, taken from it: by one hook only, of those that run at once.
fn taken(file: &Path) -> Option<String> {
    let mine = file.with_extension(format!("taken-{}", std::process::id()));
    std::fs::rename(file, &mine).ok()?;
    let news = std::fs::read_to_string(&mine).ok();
    let _ = std::fs::remove_file(&mine);
    news.filter(|n| !n.trim().is_empty())
}

/// One of Antigravity CLI's events, and what to tell it back, if anything. Its hooks have no
/// event for a prompt: its model's first call for one (`PreInvocation`, number 0) is where a
/// turn starts, and where Odnu's commands are answered in its model's place, as a step its
/// window shows as a line. What its model is to hear of its turns goes in with that call.
async fn antigravity(e: &Value, session: &str) -> Option<Value> {
    // A subagent's events are part of the turn that started it.
    let root = e["rootConversationId"].as_str();
    if root.is_some_and(|root| e["conversationId"].as_str() != Some(root)) {
        return None;
    }
    let event = e["hookEventName"].as_str()?;
    let first = event == "PreInvocation" && e["invocationNum"] == 0;
    if event == "PreInvocation" && !first {
        return None;
    }
    let place = Place {
        agent: &ANTIGRAVITY,
        pid: agent_above()?,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &ANTIGRAVITY,
        shown: Shown::Plain,
    };
    let log = e["transcriptPath"].as_str().map(PathBuf::from);
    if first && let Some(asked) = antigravity_asks(e["lastUserInput"].as_str().unwrap_or("")) {
        // Antigravity tells no hook of a turn stopped with Esc. One still open when a
        // message can be sent was stopped, and is the one meant.
        if let Some(client) = place.server(false).await {
            let stopped = json!({
                "app": ANTIGRAVITY.app, "name": ANTIGRAVITY.name, "pid": place.pid,
                "terminal": place.terminal, "event": "idle", "cwd": e["cwd"], "log": log,
            });
            let _ = client.call("agent.event", stopped).await;
        }
        // The log says which turns are this session's, when it goes on in another process.
        let mut e = e.clone();
        e["transcript_path"] = json!(log);
        if let Some(answer) = command(&place, &asked, &e, how).await {
            return Some(json!({
                "injectSteps": [{"userMessage": format!("Odnu: {answer}")}],
                "terminationBehavior": "terminate",
            }));
        }
    }
    let said = antigravity_says(e, log.as_deref())?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    // A prompt's steps so far name it, in its conversation.
    let conversation = e["conversationId"].as_str().unwrap_or("");
    let turn = first.then(|| format!("{conversation}:{}", e["initialNumSteps"]));
    let asked = json!({
        "app": ANTIGRAVITY.app, "name": ANTIGRAVITY.name, "pid": place.pid,
        "terminal": place.terminal, "event": said.event, "text": said.text, "kind": said.kind,
        "own": said.own, "turn": turn, "cwd": e["cwd"], "log": log,
    });
    let answer = client.call("agent.event", asked).await.ok()?;
    let news = news(&answer).filter(|_| said.event == "prompt")?;
    Some(json!({"injectSteps": [{"systemMessage": {"systemMessage": news}}]}))
}

/// One of Droid's events, and what to tell it back, if anything. Odnu's plugin for Droid
/// (`droid-plugin/`) runs `odnu hook droid` alone; the plugin made for Claude Code, which Droid
/// takes too, runs `odnu hook claude-code` through `sh`.
async fn droid(e: &Value, session: &str) -> Option<Value> {
    // A subagent works in a session of its own, for the turn that started it.
    if e["calling_session_id"].is_string() {
        return None;
    }
    let place = Place {
        agent: &DROID,
        pid: agent_above()?,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &DROID,
        shown: Shown::Plain,
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let log = e["transcript_path"].as_str().map(Path::new);
    if e["hook_event_name"] == "UserPromptSubmit"
        && let Some(asked) = droid_command(e["prompt"].as_str().unwrap_or(""))
    {
        // No hook of Droid's hears of a turn stopped with Esc. One still open when a message
        // can be sent was stopped, and is the one meant.
        if let Some(client) = place.server(false).await {
            let stopped = json!({
                "app": DROID.app, "name": DROID.name, "pid": place.pid,
                "terminal": place.terminal, "event": "idle", "cwd": e["cwd"], "log": log,
            });
            let _ = client.call("agent.event", stopped).await;
        }
        if let Some(answer) = command(&place, &asked, e, how).await {
            // Droid shows the reason, and gives the message back unsent.
            return Some(json!({"decision": "block", "reason": answer}));
        }
    }
    let said = droid_says(e, log)?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    // A prompt is its message; the other events name messages of their own.
    let turn = (said.event == "prompt").then(|| e["message_id"].clone());
    let asked = json!({
        "app": DROID.app, "name": DROID.name, "pid": place.pid, "terminal": place.terminal,
        "event": said.event, "text": said.text, "kind": said.kind, "own": said.own,
        "turn": turn, "cwd": e["cwd"], "log": e["transcript_path"],
    });
    match client.call("agent.event", asked).await {
        Ok(answer) if said.event == "start" => {
            answer["terminal"].as_str().and_then(|_| hello(cwd, &DROID))
        }
        Ok(answer) if said.event == "prompt" => {
            let news = news(&answer)?;
            Some(json!({"hookSpecificOutput": {
                "hookEventName": "UserPromptSubmit", "additionalContext": news,
            }}))
        }
        Ok(_) => None,
        Err(err) => {
            let old = err
                .downcast_ref::<RpcError>()
                .is_some_and(|x| x.code == code::NO_METHOD);
            (old && said.event == "start").then(old_server)
        }
    }
}

/// What Droid's prompt asks of Odnu: one of the plugin's skills (`/odnu-undo 2`), or the
/// command as the other agents have it (`/odnu:undo 2`).
fn droid_command(prompt: &str) -> Option<String> {
    let prompt = prompt.trim();
    let asked = ["/odnu-", "/odnu:"]
        .iter()
        .find_map(|p| prompt.strip_prefix(p))?;
    Some(asked.trim().to_string())
}

/// Droid's events, as `agent.event` takes them. A turn ends with `Stop`, and one stopped with
/// Esc with no event: the next message says it was. A permission Droid asks for, or a question,
/// comes as a notification, and the call that was allowed says it goes on.
fn droid_says(e: &Value, log: Option<&Path>) -> Option<Said> {
    let said = |event, text| Said {
        event,
        text,
        ..Said::default()
    };
    let text = |k: &str| {
        e[k].as_str()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
    };
    Some(match e["hook_event_name"].as_str()? {
        "SessionStart" => said("start", None),
        "UserPromptSubmit" => said("prompt", Some(text("prompt").unwrap_or_default())),
        "Notification" => {
            let (kind, asks) = match e["notification_type"].as_str()? {
                "permission_prompt" => (
                    "permission",
                    log.and_then(agentlog::droid_asks)
                        .or_else(|| text("message")),
                ),
                "elicitation_dialog" => ("question", text("message")),
                _ => return None,
            };
            Said {
                event: "blocked",
                text: asks,
                kind: Some(kind),
                own: false,
            }
        }
        "PostToolUse" => said("working", None),
        "Stop" => {
            let last = log.and_then(agentlog::droid_said);
            said("done", last.map(|last| agentlog::without_paths(&last)))
        }
        // `/clear` goes on in the same window with another session.
        "SessionEnd" if e["reason"] == "clear" => return None,
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// One of the events that Odnu's plugin for OpenCode tells (`opencode-plugin/`), and what to
/// tell it back, if anything. The plugin runs in OpenCode's own process, which it names, and
/// keeps what each turn ran in a file that it names too. Its commands come from OpenCode's
/// menu, not as prompts, and the turns for its list of them come with their answer.
async fn opencode(e: &Value, session: &str) -> Option<Value> {
    let named = e["pid"].as_u64().and_then(|p| u32::try_from(p).ok());
    let pid = named
        .filter(|p| agentlog::born(*p).is_some())
        .or_else(agent_above)?;
    let place = Place {
        agent: &OPENCODE,
        pid,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let how = How {
        agent: &OPENCODE,
        shown: Shown::Plain,
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let log = e["transcriptPath"].as_str().map(PathBuf::from);
    // The event in the words that the others' have, where those are read.
    let mut asked_here = e.clone();
    asked_here["transcript_path"] = json!(log);
    let event = e["hookEventName"].as_str()?;
    if event == "Hello" {
        let said = hello(cwd, &OPENCODE)?;
        return Some(json!({"hello": said["systemMessage"]}));
    }
    if event == "Command" {
        let asked = e["asked"].as_str().unwrap_or("").trim();
        asked_here["prompt"] = json!(format!("{}{asked}", OPENCODE.command));
        let text = command(&place, asked, &asked_here, how).await?;
        if asked != "turns" {
            return Some(json!({ "text": text }));
        }
        let client = place.server(false).await;
        let turns = match &client {
            Some(client) => place.turns(client, &asked_here).await,
            None => None,
        };
        let picks = turns.map(|(_, t)| picks(&t, how)).unwrap_or_default();
        let text = match (picks.is_empty(), text.starts_with("The turns here")) {
            (true, true) => "No turn here has changed files, so there is nothing to undo.".into(),
            _ => text,
        };
        return Some(json!({ "text": text, "turns": picks }));
    }
    // One of Odnu's commands, typed with its number: OpenCode sends it on to its model as a
    // message, so Odnu answers it first, and tells the model so.
    let prompt = e["prompt"].as_str().unwrap_or("").trim();
    if event == "UserPromptSubmit"
        && let Some(asked) = prompt.strip_prefix(OPENCODE.command)
    {
        asked_here["prompt"] = json!(prompt);
        if let Some(answer) = command(&place, asked, &asked_here, how).await {
            let news = format!(
                "The user typed `{prompt}`, one of Odnu's commands, which OpenCode sends on as a message. Odnu has answered it already: {answer} Don't act on it. Reply with Odnu's answer in one line, and nothing else."
            );
            return Some(json!({ "answered": answer, "news": news }));
        }
    }
    let said = opencode_says(e)?;
    let starts = matches!(said.event, "start" | "prompt");
    let client = place.server(starts).await?;
    let asked = json!({
        "app": OPENCODE.app, "name": OPENCODE.name, "pid": place.pid,
        "terminal": place.terminal, "event": said.event, "text": said.text, "kind": said.kind,
        "own": said.own, "turn": e["messageID"], "cwd": e["cwd"], "log": log,
    });
    let answer = client.call("agent.event", asked).await.ok()?;
    let news = news(&answer).filter(|_| said.event == "prompt")?;
    Some(json!({ "news": news }))
}

/// The turns OpenCode's list of them offers, the latest first: those that changed files,
/// each with what it was asked, what it changed, and whether it is undone.
fn picks(turns: &[TurnInfo], how: How) -> Vec<Value> {
    let shown = how.shown;
    turns
        .iter()
        .rev()
        .filter(|t| t.state == "finished" && !t.files.is_empty())
        .take(TURNS_MAX)
        .map(|t| {
            let undone = t.review == "undone";
            let changed = match t.files.as_slice() {
                [one] => format!("{}, +{} -{}", shown.file(&one.path), t.added, t.removed),
                all => format!("{} files, +{} -{}", all.len(), t.added, t.removed),
            };
            let input = shown.words(&first_line(&t.input, BRIEF_MAX));
            json!({
                "turn": t.turn, "input": format!("\"{input}\""), "undone": undone,
                "changed": if undone { format!("{changed}, undone") } else { changed },
            })
        })
        .collect()
}

/// OpenCode's events, as the plugin tells them and `agent.event` takes them. A prompt that
/// OpenCode sends on by itself, as after it compacts a session, isn't one typed. A turn ends
/// when its session is idle again, was stopped, or failed.
fn opencode_says(e: &Value) -> Option<Said> {
    let said = |event, text: Option<&str>| Said {
        event,
        text: text
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from),
        ..Said::default()
    };
    Some(match e["hookEventName"].as_str()? {
        "SessionStart" => said("start", None),
        "UserPromptSubmit" if e["own"] == true => {
            let about = first_line(e["prompt"].as_str().unwrap_or(""), BRIEF_MAX);
            Said {
                own: true,
                ..said("prompt", Some(&about))
            }
        }
        "UserPromptSubmit" => said("prompt", e["prompt"].as_str()),
        "PermissionRequest" => {
            let asked = e["permission"].as_str().unwrap_or("");
            let what = match e["metadata"]["command"].as_str() {
                Some(command) => command.to_string(),
                None => {
                    let patterns = e["patterns"].as_array().into_iter().flatten();
                    let patterns: Vec<&str> = patterns.filter_map(Value::as_str).collect();
                    patterns.join(", ")
                }
            };
            let text = match what.is_empty() {
                true => asked.to_string(),
                false => format!("{asked}: {what}"),
            };
            Said {
                kind: Some("permission"),
                ..said("blocked", Some(&text))
            }
        }
        "QuestionAsked" => {
            let first = &e["questions"][0];
            let text = first["question"].as_str().or(first["header"].as_str());
            Said {
                kind: Some("question"),
                ..said("blocked", text)
            }
        }
        "Answered" => said("working", None),
        "Stop" => {
            let last = e["text"].as_str().map(agentlog::without_paths);
            said("done", last.as_deref())
        }
        "Interrupted" => said("idle", None),
        "Error" => said("error", e["text"].as_str()),
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// What Antigravity CLI's prompt asks of Odnu: `/odnu:undo 2`. A plain `/undo` is its own.
fn antigravity_asks(prompt: &str) -> Option<String> {
    let asked = prompt.trim().strip_prefix(ANTIGRAVITY.command)?;
    Some(asked.trim().to_string())
}

/// Antigravity CLI's events, as `agent.event` takes them. It goes on after a turn by itself
/// too (a subagent it left working has finished, say): that prompt isn't one typed. A turn
/// ends with `Stop`, which says why; one with work of its own still going isn't over yet,
/// and one that a hook of Odnu's ended was a command, never a turn. One stopped with Esc
/// ends with no event: the next message says it was.
fn antigravity_says(e: &Value, log: Option<&Path>) -> Option<Said> {
    let said = |event, text| Said {
        event,
        text,
        ..Said::default()
    };
    Some(match e["hookEventName"].as_str()? {
        "SessionStart" => said("start", None),
        "PreInvocation" => {
            let steps = e["initialNumSteps"].as_u64().unwrap_or(0);
            match log.and_then(|log| agentlog::antigravity_own(log, steps)) {
                Some(about) => Said {
                    event: "prompt",
                    text: Some(about),
                    own: true,
                    ..Said::default()
                },
                None => {
                    let typed = e["lastUserInput"].as_str().unwrap_or("").trim();
                    said("prompt", Some(typed.to_string()))
                }
            }
        }
        "Stop" if e["fullyIdle"] == false => return None,
        "Stop" => match e["terminationReason"].as_str() {
            Some("TERMINAL_CUSTOM_HOOK") => return None,
            Some("USER_CANCELED") => said("idle", None),
            Some("ERROR") => {
                let why = e["error"].as_str().map(str::trim).filter(|w| !w.is_empty());
                said("error", why.map(String::from))
            }
            _ => {
                let last = log.and_then(agentlog::antigravity_said);
                said("done", last.map(|last| agentlog::without_paths(&last)))
            }
        },
        _ => return None,
    })
}

/// What Codex's prompt asks of Odnu: `odnu undo`, `odnu undo 2`, or the same as one of the
/// plugin's skills (`$odnu:undo`). A prompt that only begins like that is Codex's.
fn codex_asks(prompt: &str) -> Option<String> {
    let prompt = prompt.trim().to_lowercase();
    let asked = ["odnu ", "$odnu:", "/odnu:"]
        .iter()
        .find_map(|p| prompt.strip_prefix(p))?;
    let mut words = asked.split_whitespace();
    let known = matches!(words.next(), Some("undo" | "redo" | "turns"));
    let fits = |w: &str| matches!(w, "force" | "--force") || w.parse::<u32>().is_ok();
    (known && words.all(fits)).then(|| asked.to_string())
}

/// What a turn changed and how to take it back, for the line it ends with; `None` where
/// there is nothing to take back.
fn changed(t: &TurnInfo, how: How) -> Option<String> {
    let files = match t.files.as_slice() {
        [] => return None,
        [one] => how.shown.file(&one.path),
        more => format!("{} files", more.len()),
    };
    let lines = [('+', t.added), ('-', t.removed)].map(|(sign, lines)| match lines {
        0 => String::new(),
        lines => format!(" {sign}{lines}"),
    });
    let undo = how.command("undo");
    Some(format!(
        "{files}{} · {undo} {} takes this back",
        lines.concat(),
        t.turn
    ))
}

/// How an answer is shown: as it is, or drawn as Markdown, where a line ends only after two
/// spaces, `src/__init__.py` reads "src/init.py" unless it is marked, and a prompt's `<nav>`
/// is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Plain,
    Markdown,
}

impl Shown {
    /// The plugin's module says how it is shown. Without it, that goes by what started
    /// Claude Code: a terminal, where it goes by `cli` and `claude -p` by `sdk-cli`, or an
    /// app, such as T3 Code (`t3-code`), which draws it as Markdown.
    fn of(e: &Value, started_by: Option<&str>) -> Shown {
        match (e["answer_as"].as_str(), started_by) {
            (Some("markdown"), _) => Shown::Markdown,
            (_, None | Some("cli" | "sdk-cli")) => Shown::Plain,
            _ => Shown::Markdown,
        }
    }

    /// Words that aren't Odnu's own.
    fn words(self, text: &str) -> String {
        let marks = |c: &char| self == Shown::Markdown && "\\`*_~<>[]&$|".contains(*c);
        text.chars()
            .flat_map(|c| [marks(&c).then_some('\\'), Some(c)])
            .flatten()
            .collect()
    }

    /// A file, by its path. An agent named it, so nothing in it acts on what shows it.
    fn file(self, path: &str) -> String {
        let path = shown(path.as_bytes(), PATH_MAX);
        match self {
            Shown::Markdown if !path.contains('`') => format!("`{path}`"),
            _ => self.words(&path),
        }
    }

    fn lines(self, lines: &[String]) -> String {
        lines.join(match self {
            Shown::Plain => "\n",
            Shown::Markdown => "  \n",
        })
    }
}

/// Whom an answer is for, and how it is shown there.
#[derive(Clone, Copy)]
struct How {
    agent: &'static Agent,
    shown: Shown,
}

impl How {
    /// One of Odnu's commands, as it is typed there.
    fn command(self, name: &str) -> String {
        format!("{}{name}", self.agent.command)
    }

    /// Where the turns and their numbers are.
    fn lists(self) -> String {
        format!("{} lists the turns.", self.command("turns"))
    }
}

/// What a first session says, once on each computer: nothing else shows that turns are
/// recorded, or how to take one back. The first where none can be says that instead.
fn hello(cwd: &Path, agent: &'static Agent) -> Option<Value> {
    let (once, says) = match no_repository(cwd, home().as_deref(), agent) {
        Some(why) => ("no-repository", why),
        None => ("greeted", greeting(agent)),
    };
    let said = paths::state_dir().join(format!("{}-{once}", agent.app));
    if said.exists() {
        return None;
    }
    paths::write_private(&said, b"").ok()?;
    Some(json!({ "systemMessage": says }))
}

fn greeting(agent: &Agent) -> String {
    let recorded = "Odnu records your turns here from now on, each as a diff.";
    let c = agent.command;
    match c.starts_with('/') {
        true => format!(
            "{recorded} {c}undo takes back the latest and keeps the rest; {c}turns lists them."
        ),
        // Not a command as others are: a prompt that Odnu answers.
        false => format!(
            "{recorded} Send `{c}undo` to take back the latest and keep the rest, or `{c}turns` to list them."
        ),
    }
}

fn home() -> Option<PathBuf> {
    paths::home_in(|k| std::env::var(k).ok())
}

/// That no turn can be recorded in this folder, and what to do about it, if so. Not
/// `git init` for the home folder: a turn there would start with a snapshot of all of it.
fn no_repository(cwd: &Path, home: Option<&Path>, agent: &Agent) -> Option<String> {
    if ledger::find_repo(cwd).is_some() {
        return None;
    }
    let real = |p: &Path| crate::sys::real(p).unwrap_or_else(|_| p.to_path_buf());
    let instead = match home.is_some_and(|h| real(h).starts_with(real(cwd))) {
        true => format!(
            "Start {} in a project's folder to have its turns recorded.",
            agent.program
        ),
        false => "`git init` makes it one, and turns are recorded from the next prompt on.".into(),
    };
    Some(format!(
        "Odnu records turns in git repositories, and this folder isn't in one. {instead}"
    ))
}

/// That a turn can't be undone, as it wasn't recorded.
fn not_recorded(t: &TurnInfo, why: &str, cwd: &Path, how: How) -> String {
    let turn = format!("Turn {} wasn't recorded, so it can't be undone", t.turn);
    if !why.contains("git repository") {
        return format!("{turn}: {}.", how.shown.words(why));
    }
    match no_repository(cwd, home().as_deref(), how.agent) {
        Some(none) => format!("{turn}. {none}"),
        None => format!(
            "{turn}: it didn't start in a git repository. This folder is in one now, so later turns are recorded."
        ),
    }
}

/// Claude Code's events, as `agent.event` takes them; `None` for one that says nothing of
/// a turn.
fn claude_code_says(e: &Value) -> Option<Said> {
    let text = |k: &str| {
        e[k].as_str()
            .map(str::to_string)
            .filter(|t| !t.trim().is_empty())
    };
    let said = |event, text| Said {
        event,
        text,
        ..Said::default()
    };
    Some(match e["hook_event_name"].as_str()? {
        "SessionStart" => said("start", None),
        "UserPromptSubmit" => {
            let prompt = text("prompt").unwrap_or_default();
            match its_own(&prompt) {
                Some(about) => Said {
                    event: "prompt",
                    text: Some(about),
                    own: true,
                    ..Said::default()
                },
                None => said("prompt", Some(without_sender(&prompt).to_string())),
            }
        }
        "PermissionRequest" => {
            let tool = e["tool_name"].as_str().unwrap_or("");
            let input = &e["tool_input"];
            let (kind, asks) = match tool {
                "AskUserQuestion" => (
                    "question",
                    input["questions"][0]["question"]
                        .as_str()
                        .unwrap_or("it has a question")
                        .to_string(),
                ),
                "ExitPlanMode" => ("question", "its plan is ready for you to approve".into()),
                _ => {
                    let what = agentlog::what_of(tool, input);
                    // A file in the folder it works in goes by its path there, on Windows too.
                    let cwd = e["cwd"].as_str().unwrap_or("");
                    let inside = |sep| what.strip_prefix(&format!("{cwd}{sep}"));
                    let what = inside('/').or_else(|| inside('\\')).unwrap_or(&what);
                    let asks = match what.is_empty() {
                        true => tool.to_string(),
                        false => format!("{tool}: {what}"),
                    };
                    ("permission", asks)
                }
            };
            Said {
                event: "blocked",
                text: Some(asks),
                kind: Some(kind),
                own: false,
            }
        }
        "Stop" => {
            let last = text("last_assistant_message");
            said("done", last.map(|last| agentlog::without_paths(&last)))
        }
        "StopFailure" => said("error", text("last_assistant_message").or(text("error"))),
        "Interrupt" => said("idle", None),
        // `/clear` and `/resume` go on in the same window with another conversation.
        "SessionEnd" if matches!(e["reason"].as_str(), Some("clear" | "resume")) => return None,
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// Codex's events, as `agent.event` takes them.
fn codex_says(e: &Value) -> Option<Said> {
    let text = |k: &str| {
        let text = e[k].as_str().filter(|t| !t.trim().is_empty());
        text.map(str::to_string)
    };
    let said = |event, text| Said {
        event,
        text,
        ..Said::default()
    };
    Some(match e["hook_event_name"].as_str()? {
        "UserPromptSubmit" => {
            let prompt = text("prompt").unwrap_or_default();
            said("prompt", Some(without_sender(&prompt).to_string()))
        }
        "PermissionRequest" => {
            let tool = e["tool_name"].as_str().unwrap_or("");
            Said {
                kind: Some("permission"),
                ..said("blocked", Some(agentlog::asked_of(tool, &e["tool_input"])))
            }
        }
        "Stop" => {
            let last = text("last_assistant_message");
            said("done", last.map(|last| agentlog::without_paths(&last)))
        }
        "Interrupt" => said("idle", None),
        "SessionEnd" => said("exit", None),
        _ => return None,
    })
}

/// What a prompt Claude Code gives itself is about: something it started in the
/// background has ended.
fn its_own(prompt: &str) -> Option<String> {
    let rest = prompt.trim_start().strip_prefix("<task-notification>")?;
    let summary = rest
        .split_once("<summary>")
        .and_then(|(_, s)| s.split_once("</summary>"))
        .map(|(s, _)| s.trim())
        .filter(|s| !s.is_empty());
    Some(summary.unwrap_or("something it started ended").to_string())
}

/// A prompt without the line T3 Code puts before one that nobody typed there, which says who
/// sent it: another agent, a schedule or a script. All such turns would go by that line.
fn without_sender(prompt: &str) -> &str {
    let rest = prompt.strip_prefix("[T3 Code: ").and_then(|p| {
        let (sender, rest) = p.split_once("]\n\n")?;
        (!sender.contains('\n') && !rest.trim().is_empty()).then_some(rest)
    });
    rest.unwrap_or(prompt)
}

/// What the agent has to know before it goes on: which of its turns were undone, or
/// brought back, since it was last told. Nobody else tells it.
fn news(answer: &Value) -> Option<String> {
    let one = |t: &Value| -> String {
        let files: Vec<&str> = t["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let mut named = files
            .iter()
            .take(FILES_MAX)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if files.len() > FILES_MAX {
            named.push_str(&format!(" and {} more", files.len() - FILES_MAX));
        }
        let input = t["input"].as_str().unwrap_or("");
        format!(
            "your turn {} (\"{input}\", which changed {named})",
            t["turn"]
        )
    };
    let all = |k: &str| -> Vec<String> {
        answer[k]
            .as_array()
            .into_iter()
            .flatten()
            .map(one)
            .collect()
    };
    let (undone, redone) = (all("undone"), all("redone"));
    let mut out = Vec::new();
    if !undone.is_empty() {
        out.push(format!(
            "The user undid {} with Odnu. The files are as they were before it, so don't count on what it changed, and don't do it again unless you are asked to.",
            undone.join(" and ")
        ));
    }
    if !redone.is_empty() {
        out.push(format!(
            "The user brought back {} with Odnu: what it changed is in the files again.",
            redone.join(" and ")
        ));
    }
    (!out.is_empty()).then(|| out.join("\n"))
}

/// Where the agent runs, and which server records it.
struct Place {
    agent: &'static Agent,
    /// Its process, which runs its hooks.
    pid: u32,
    /// The terminal its environment names: where it runs, unless it runs in a window that
    /// was opened from there.
    terminal: Option<String>,
    session: String,
}

impl Place {
    /// The server, started if it isn't there and something is to be recorded. It gets
    /// the environment the agent was started with, not the hook's own, which has what
    /// belongs to that one run of the agent in it.
    async fn server(&self, start: bool) -> Option<Client> {
        let socket = paths::socket_path(&self.session);
        match Client::connect(&socket).await {
            Ok(c) => return Some(c),
            Err(e) if e.is::<crate::ipc::OtherUser>() || !start => return None,
            Err(_) => {}
        }
        let own = std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)));
        let env = started_with(agentlog::proc_environ(self.pid), own.collect());
        client::start_server_in(&self.session, Some(env)).ok()?;
        // As long as it takes: `run` has the limit.
        loop {
            tokio::time::sleep(Duration::from_millis(25)).await;
            if let Ok(c) = Client::connect(&socket).await {
                return Some(c);
            }
        }
    }

    /// Its terminal and the turns in it, the latest last. The server is told that a hook
    /// answers this prompt, and says which terminal is meant.
    async fn turns(&self, client: &Client, e: &Value) -> Option<(String, Vec<TurnInfo>)> {
        let answered = json!({
            "app": self.agent.app, "event": "answered", "pid": self.pid,
            "terminal": self.terminal, "conversation": self.conversation(e),
            "text": e["prompt"], "log": e["transcript_path"],
        });
        let told = client.call("agent.event", answered).await.ok();
        let told = told.and_then(|a| Some(a["terminal"].as_str()?.to_string()));
        let own = match told {
            Some(id) => id,
            // Only what it runs in says where Claude Code is, when another agent started it.
            None if self.conversation(e).is_none() => {
                let listed = client.call("terminal.list", json!({})).await.ok()?;
                let all: Vec<TerminalInfo> = serde_json::from_value(listed).ok()?;
                let by_process = all.iter().find(|t| t.pid == Some(self.pid));
                let own = by_process
                    .or_else(|| all.iter().find(|t| Some(&t.id) == self.terminal.as_ref()))?;
                own.id.clone()
            }
            None => return None,
        };
        let turns = client.call("turns.list", json!({"id": own})).await.ok()?;
        Some((own, serde_json::from_value(turns).ok()?))
    }

    /// The conversation an event is from, for an agent whose windows share one process.
    fn conversation<'a>(&self, e: &'a Value) -> Option<&'a str> {
        e["session_id"]
            .as_str()
            .filter(|_| self.agent.app == CODEX.app)
    }
}

/// The environment an agent was started with: its process's, or where the system hides
/// that, as a Mac does for a program it protects, what is the agent's in the hook's own.
fn started_with(
    process: Option<HashMap<String, String>>,
    hook: HashMap<String, String>,
) -> HashMap<String, String> {
    match process.filter(|env| env.contains_key("HOME")) {
        Some(env) => env,
        None => hook
            .into_iter()
            .filter(|(k, _)| !HOOKS_OWN.iter().any(|own| k.starts_with(own)))
            .collect(),
    }
}

/// `/odnu:undo`, `/odnu:redo` and `/odnu:turns`, answered here: the agent doesn't see
/// them, so they take no turn and no tokens. `None` for anything else, which goes on to
/// the agent.
async fn command(place: &Place, asked: &str, e: &Value, how: How) -> Option<String> {
    let mut words = asked.split_whitespace();
    let which = words
        .next()
        .filter(|w| ["undo", "redo", "turns"].contains(w))?;
    let (mut turn, mut force) = (None, false);
    for w in words {
        match w {
            "--force" | "force" => force = true,
            w => match w.parse::<u32>() {
                Ok(n) => turn = Some(n),
                Err(_) => {
                    let w = how.shown.words(&format!("{w:?}"));
                    return Some(format!("{w} is no turn's number. {}", how.lists()));
                }
            },
        }
    }
    let none = "Odnu has no turns from here yet.";
    // Stopped for an upgrade, say, it knows the turns again once it runs.
    let Some(client) = place.server(true).await else {
        return Some("Odnu's server doesn't start, so nothing changed.".into());
    };
    let Some((terminal, turns)) = place.turns(&client, e).await else {
        return Some(none.into());
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    if which == "turns" {
        return Some(match turns.is_empty() {
            true => none.into(),
            false => {
                let why_none = no_repository(cwd, home().as_deref(), how.agent);
                listed(&turns, why_none, how)
            }
        });
    }
    let undoes = which == "undo";
    // The latest that wasn't recorded may be the one meant, so an earlier one isn't
    // undone in its place.
    let fits = |t: &&TurnInfo| {
        let changed = !t.files.is_empty() && (t.review == "undone") != undoes;
        t.state == "finished" && (changed || undoes && t.unrecorded().is_some())
    };
    let picked = match turn {
        Some(n) => turns.iter().find(|t| t.turn == n),
        None => turns.iter().rev().find(fits),
    };
    if let Some(t) = picked
        && let Some(why) = t.unrecorded()
    {
        return Some(not_recorded(t, why, cwd, how));
    }
    let Some(picked) = picked else {
        return Some(match (turn, undoes) {
            (Some(n), _) => format!("There is no turn {n}. {}", how.lists()),
            (None, true) => "No turn here has changed files, so there is nothing to undo.".into(),
            (None, false) => "No turn here is undone, so there is nothing to bring back.".into(),
        });
    };
    if picked.state == "finished" && picked.files.is_empty() {
        let does = if undoes { "undo" } else { "bring back" };
        return Some(format!(
            "Turn {} changed no files, so there is nothing to {does}.",
            picked.turn
        ));
    }
    let review = json!({
        "id": terminal, "turn": picked.turn, "action": which, "force": force,
    });
    Some(match client.call("turns.review", review).await {
        Ok(r) => reviewed(picked, which, &r, how, &terminal),
        Err(e) => format!("Nothing changed: {}", how.shown.words(&e.to_string())),
    })
}

/// The turns, the latest first, a line each; and why there will be no more, if so.
fn listed(turns: &[TurnInfo], none: Option<String>, how: How) -> String {
    let shown = how.shown;
    let mut out: Vec<String> = turns
        .iter()
        .rev()
        .take(TURNS_MAX)
        .map(|t| {
            let changed = match (t.state.as_str(), t.files.len()) {
                ("open", _) => "under way".to_string(),
                (_, 0) => match t.unrecorded() {
                    Some(why) => format!("not recorded: {}", shown.words(why)),
                    None => "changed nothing".to_string(),
                },
                (_, 1) => {
                    let file = shown.file(&t.files[0].path);
                    format!("{file}, +{} -{}", t.added, t.removed)
                }
                (_, n) => format!("{n} files, +{} -{}", t.added, t.removed),
            };
            let undone = if t.review == "undone" { ", undone" } else { "" };
            let input = shown.words(&first_line(&t.input, BRIEF_MAX));
            format!("  {}  \"{input}\": {changed}{undone}", t.turn)
        })
        .collect();
    out.insert(0, "The turns here, the latest first:".into());
    if turns.len() > TURNS_MAX {
        out.push(format!("  and {} earlier", turns.len() - TURNS_MAX));
    }
    out.push(none.unwrap_or_else(|| {
        let (undo, redo) = (how.command("undo"), how.command("redo"));
        if !how.agent.numbered {
            return format!(
                "Pick one in {} to undo it, or to bring it back.",
                how.command("turns")
            );
        }
        match how.agent.command.starts_with('/') {
            true => format!("Undo one with {undo} and its number, and bring it back with {redo}."),
            false => {
                format!("Undo one with `{undo}` and its number, and bring it back with `{redo}`.")
            }
        }
    }));
    shown.lines(&out)
}

/// What an undo or a redo did, or why it did nothing.
fn reviewed(t: &TurnInfo, action: &str, r: &Value, how: How, terminal: &str) -> String {
    let shown = how.shown;
    let list = |k: &str| -> String {
        let one = |x: &Value| match k {
            "busy" => x.as_str().map(|agent| shown.words(agent)),
            _ => x.as_str().map(|path| shown.file(path)),
        };
        let all = r[k].as_array().into_iter().flatten();
        all.filter_map(one).collect::<Vec<_>>().join(", ")
    };
    let input = shown.words(&first_line(&t.input, BRIEF_MAX));
    let which = format!("turn {}, \"{input}\"", t.turn);
    let again = |action: &str| match how.agent.numbered {
        true => format!("{} {}", how.command(action), t.turn),
        false => how.command(action),
    };
    // Where the commands take no number, nor `--force`, the command line does.
    let anyway = match how.agent.numbered {
        true => format!("{} --force does it anyway", again(action)),
        false => format!(
            "`odnu {action} {terminal} {} --force` in a shell does it anyway",
            t.turn
        ),
    };
    if r["applied"].as_bool() != Some(true) {
        let why = if !list("busy").is_empty() {
            format!(
                "an agent works in this folder now ({}). Wait until its turn ends",
                list("busy")
            )
        } else if !list("shared").is_empty() {
            format!("another agent wrote {} too", list("shared"))
        } else {
            format!("{} changed after that turn", list("conflicts"))
        };
        return format!(
            "Nothing changed: {why}. {anyway}, and keeps a backup of the files as they are."
        );
    }
    let (back, gone) = (list("restored"), list("deleted"));
    let mut out = vec![match action {
        "undo" => format!("Undone: {which}."),
        _ => format!("Brought back: {which}."),
    }];
    if !back.is_empty() {
        out.push(format!("  restored: {back}"));
    }
    if !gone.is_empty() {
        out.push(format!("  deleted: {gone}"));
    }
    if !list("left").is_empty() {
        out.push(format!(
            "  left as they are, written by another agent: {}",
            list("left")
        ));
    }
    let hears = format!("{} hears of it {}.", how.agent.called, how.agent.hears);
    out.push(match action {
        "undo" => format!("{} brings it back. {hears}", again("redo")),
        _ => hears,
    });
    shown.lines(&out)
}

/// The agent a hook runs for, where it doesn't say: the first program above this one
/// that isn't a shell. On Windows, Claude Code runs hooks in Git Bash or PowerShell, and
/// Codex in `cmd`.
fn agent_above() -> Option<u32> {
    const SHELLS: [&str; 10] = [
        "sh",
        "bash",
        "dash",
        "zsh",
        "ash",
        "ksh",
        "fish",
        "cmd",
        "powershell",
        "pwsh",
    ];
    let mut pid = crate::sys::parent_id();
    for _ in 0..16 {
        if pid <= 1 {
            return None;
        }
        let argv = agentlog::proc_argv(pid)?;
        let name = argv
            .first()?
            .rsplit(['/', '\\'])
            .next()?
            .trim_start_matches('-');
        #[cfg(windows)]
        let name = &name.to_ascii_lowercase();
        #[cfg(windows)]
        let name = name.strip_suffix(".exe").unwrap_or(name);
        if !SHELLS.contains(&name) {
            return Some(pid);
        }
        pid = agentlog::parent(pid)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn says(e: Value) -> Option<Said> {
        claude_code_says(&e)
    }

    fn claude(shown: Shown) -> How {
        How {
            agent: &CLAUDE,
            shown,
        }
    }

    #[test]
    fn claude_codes_events_say_where_its_turn_is() {
        let said = says(json!({"hook_event_name": "UserPromptSubmit", "prompt": "Fix it"}));
        let said = said.unwrap();
        assert_eq!((said.event, said.own), ("prompt", false));
        assert_eq!(said.text.as_deref(), Some("Fix it"));
        let stop = json!({"hook_event_name": "Stop", "last_assistant_message": "Fixed."});
        let said = says(stop).unwrap();
        assert_eq!((said.event, said.text.as_deref()), ("done", Some("Fixed.")));
        let failed = json!({"hook_event_name": "StopFailure", "error": "rate_limit"});
        let said = says(failed).unwrap();
        assert_eq!(
            (said.event, said.text.as_deref()),
            ("error", Some("rate_limit"))
        );
        for (event, want) in [
            ("SessionStart", Some("start")),
            ("Interrupt", Some("idle")),
            ("SessionEnd", Some("exit")),
            ("PostToolUse", None),
        ] {
            let got = says(json!({"hook_event_name": event})).map(|s| s.event);
            assert_eq!(got, want, "{event}");
        }
        for reason in ["clear", "resume"] {
            let e = json!({"hook_event_name": "SessionEnd", "reason": reason});
            assert_eq!(says(e), None, "{reason}");
        }
    }

    #[test]
    fn copilots_events_say_where_its_turn_is_and_when_it_asks() {
        let says = |e: Value| copilot_says(&e).map(|s| (s.event, s.text, s.kind));
        let asked = json!({"hook_event_name": "UserPromptSubmit", "prompt": " Fix it\n"});
        assert_eq!(says(asked), Some(("prompt", Some("Fix it".into()), None)));
        // As Copilot CLI 1.0.129 sends it when it asks you, after a permissionRequest that it
        // sends all the same where all is allowed.
        let asks = json!({
            "sessionId": "e479eb3f", "cwd": "/tmp/app", "hook_event_name": "Notification",
            "title": "Permission needed", "notification_type": "permission_prompt",
            "message": "Run command: echo hi > header.html",
        });
        let wanted = Some("Run command: echo hi > header.html".to_string());
        assert_eq!(says(asks), Some(("blocked", wanted, Some("permission"))));
        let idle = json!({"hook_event_name": "Notification", "notification_type": "idle"});
        assert_eq!(says(idle), None);
        for (event, want) in [
            ("SessionStart", Some("start")),
            ("Stop", Some("done")),
            ("SessionEnd", Some("exit")),
            // Copilot tries again after each, and says nothing when it gives up.
            ("ErrorOccurred", None),
            ("PreToolUse", None),
        ] {
            let got = says(json!({"hook_event_name": event})).map(|s| s.0);
            assert_eq!(got, want, "{event}");
        }
        let early = json!({"hookName": "permissionRequest", "toolName": "bash"});
        assert_eq!(says(early), None);
    }

    #[test]
    fn a_command_is_found_as_typed_and_as_copilot_hands_its_skill_on() {
        assert_eq!(copilot_asks(" /odnu:undo 2\n").as_deref(), Some("undo 2"));
        // As Copilot CLI 1.0.129 hands on `/odnu:turns`, typed in its own window.
        let skill = "The user explicitly invoked the \"/odnu:turns\" skill. Follow its instructions now.\n\n<skill-context name=\"turns\">\nBase directory for this skill: /home/me/.copilot/installed-plugins/odnu/odnu/skills/turns\n\n`/odnu:turns `\n\nOdnu's hook answers this itself, before you see it.\n</skill-context>";
        assert_eq!(copilot_asks(skill).as_deref(), Some("turns"));
        let given = skill
            .replace("turns `", "undo 3`")
            .replace("\"/odnu:turns\"", "\"/odnu:undo\"");
        assert_eq!(copilot_asks(&given).as_deref(), Some("undo 3"));
        assert_eq!(copilot_asks("Explain `/odnu:undo 2` to me"), None);
        assert_eq!(copilot_asks("Fix the build"), None);
    }

    #[test]
    fn what_copilot_is_told_is_ascii_and_means_the_same() {
        let said = json!({"reason": "Undone: turn 1, \"Tee \u{2615} · caf\u{e9}\"."});
        let written = ascii(&said);
        assert!(written.is_ascii(), "{written}");
        assert_eq!(serde_json::from_str::<Value>(&written).unwrap(), said);
    }

    #[test]
    fn copilots_log_is_found_by_its_session_where_its_turn_end_doesnt_name_it() {
        let config = std::env::temp_dir().join(format!("odnu-copilot-{}", std::process::id()));
        let id = "0dbb310f-13a5-4f77-b243-0a3a16d7c237";
        let log = config.join("session-state").join(id).join("events.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        let found = |e: Value| copilot_log(&e, Some(&config));
        assert_eq!(found(json!({"session_id": id})), Some(log.clone()));
        let named = json!({"session_id": id, "transcript_path": "/elsewhere/events.jsonl"});
        assert_eq!(found(named), Some(PathBuf::from("/elsewhere/events.jsonl")));
        assert_eq!(found(json!({"session_id": "0dbb310f-0000"})), None);
        assert_eq!(found(json!({"session_id": "../session-state"})), None);
        assert_eq!(copilot_log(&json!({"session_id": id}), None), None);
        std::fs::remove_dir_all(&config).unwrap();
    }

    /// An event as Grok Build 1.0.122 sends its hooks one: its own names beside Claude Code's.
    fn grok_event(own: &str, claudes: &str, more: Value) -> Value {
        let mut e = json!({
            "hookEventName": own, "sessionId": "01a2ce8f-423a", "cwd": "/tmp/app",
            "workspaceRoot": "/tmp/app", "timestamp": "2027-01-01T00:03:44.85+00:00",
            "permissionMode": "default", "hook_event_name": claudes,
            "session_id": "01a2ce8f-423a", "permission_mode": "default",
        });
        for (k, v) in more.as_object().unwrap() {
            e[k] = v.clone();
        }
        e
    }

    #[test]
    fn groks_events_say_where_its_turn_is_and_when_it_asks() {
        let says = |e: Value| grok_says(&e, None).map(|s| (s.event, s.text, s.kind, s.own));
        let prompt = grok_event(
            "user_prompt_submit",
            "UserPromptSubmit",
            json!({"prompt": " Fix it\n", "promptId": "00afd5f3"}),
        );
        assert_eq!(
            says(prompt),
            Some(("prompt", Some("Fix it".into()), None, false))
        );
        // A subagent finished while it waited, and it takes that up by itself.
        let woke = "<system-reminder>\nWhile you were idle, 1 background subagent completed:\n- [general-purpose] \"Look around\"\n</system-reminder>";
        let woke = grok_event(
            "user_prompt_submit",
            "UserPromptSubmit",
            json!({"prompt": woke}),
        );
        let about = "While you were idle, 1 background subagent completed";
        assert_eq!(says(woke), Some(("prompt", Some(about.into()), None, true)));
        let asks = grok_event(
            "notification",
            "Notification",
            json!({
                "notificationType": "permission_prompt", "message": "Tool permission requested",
                "level": "info", "notification_type": "permission_prompt",
            }),
        );
        let wanted = Some("Tool permission requested".to_string());
        assert_eq!(
            says(asks),
            Some(("blocked", wanted, Some("permission"), false))
        );
        let done = grok_event(
            "stop",
            "Stop",
            json!({"reason": "end_turn", "last_assistant_message": "Done."}),
        );
        assert_eq!(
            says(done),
            Some(("done", Some("Done.".into()), None, false))
        );
        // The one that comes again as the session ends, beside `SessionEnd`.
        for reason in ["shutdown", "channel_closed"] {
            let again = grok_event("stop", "Stop", json!({"reason": reason}));
            assert_eq!(says(again), None, "{reason}");
        }
        let failed = grok_event(
            "stop_failure",
            "StopFailure",
            json!({"error": "rate_limit", "errorDetails": "429: slow down"}),
        );
        assert_eq!(says(failed).unwrap().1.as_deref(), Some("429: slow down"));
        for (own, event, want) in [
            ("session_start", "SessionStart", Some("start")),
            ("stop_cancelled", "StopCancelled", Some("idle")),
            ("session_end", "SessionEnd", Some("exit")),
            ("pre_tool_use", "PreToolUse", None),
            ("subagent_stop", "SubagentStop", None),
        ] {
            let got = says(grok_event(own, event, json!({}))).map(|s| s.0);
            assert_eq!(got, want, "{event}");
        }
        let idle = grok_event(
            "notification",
            "Notification",
            json!({"notification_type": "idle_prompt"}),
        );
        assert_eq!(says(idle), None);
    }

    #[test]
    fn what_grok_asks_to_run_is_read_from_its_log() {
        let dir = std::env::temp_dir().join(format!("odnu-grok-asks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("updates.jsonl");
        let update = |u: Value| json!({"method": "session/update", "params": {"update": u}});
        let call = |id: &str, command: &str| {
            update(json!({
                "sessionUpdate": "tool_call", "toolCallId": id, "title": "run_terminal_command",
                "rawInput": {"command": command, "description": "Run it"},
                "_meta": {"x.ai/tool": {"name": "run_terminal_command", "kind": "execute"}},
            }))
        };
        let lines = [
            call("c1", "echo one > a.txt"),
            update(
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "c1",
                "status": "completed", "rawOutput": {"type": "Bash", "exit_code": 0}}),
            ),
            call("c2", "npm publish"),
            // What the call is about to do, written before it is allowed.
            update(
                json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2",
                "kind": "execute", "title": "Execute `npm publish`"}),
            ),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&log, text).unwrap();
        let asks = grok_event(
            "notification",
            "Notification",
            json!({"notification_type": "permission_prompt", "message": "Tool permission requested"}),
        );
        let said = grok_says(&asks, Some(&log)).unwrap();
        let wanted = "run_terminal_command: npm publish";
        assert_eq!(said.text.as_deref(), Some(wanted));
        // Once it went, nothing waits: the notification's own words stand.
        let went = update(
            json!({"sessionUpdate": "tool_call_update", "toolCallId": "c2",
            "status": "completed", "rawOutput": {"type": "Bash", "exit_code": 0}}),
        );
        let all = std::fs::read_to_string(&log).unwrap();
        std::fs::write(&log, format!("{all}{went}\n")).unwrap();
        let said = grok_says(&asks, Some(&log)).unwrap();
        assert_eq!(said.text.as_deref(), Some("Tool permission requested"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn antigravity_event(event: &str, more: Value) -> Value {
        let mut e = json!({
            "hookEventName": event, "conversationId": "518a0102-3c73",
            "rootConversationId": "518a0102-3c73", "cwd": "/tmp/app",
            "workspacePaths": ["/tmp/app"], "lastUserInput": "Fix it",
            "modelName": "gemini-4-neon-high",
        });
        for (k, v) in more.as_object().unwrap() {
            e[k] = v.clone();
        }
        e
    }

    fn opencode_event(name: &str, more: Value) -> Value {
        let mut e = json!({"hookEventName": name, "pid": 1, "cwd": "/w", "sessionID": "ses_1"});
        for (k, v) in more.as_object().unwrap() {
            e[k] = v.clone();
        }
        e
    }

    #[test]
    fn opencodes_events_say_where_its_turn_is() {
        let says = |name: &str, more: Value| {
            opencode_says(&opencode_event(name, more)).map(|s| (s.event, s.text, s.kind, s.own))
        };
        assert_eq!(
            says("SessionStart", json!({})),
            Some(("start", None, None, false))
        );
        assert_eq!(
            says(
                "UserPromptSubmit",
                json!({"prompt": " Fix it ", "own": false})
            ),
            Some(("prompt", Some("Fix it".into()), None, false))
        );
        // What OpenCode sends on by itself, after it compacts a session, say.
        let own = json!({"prompt": "Continue if you have next steps\nor stop", "own": true});
        assert_eq!(
            says("UserPromptSubmit", own),
            Some((
                "prompt",
                Some("Continue if you have next steps".into()),
                None,
                true
            ))
        );
        let command = json!({"permission": "bash", "patterns": ["echo hi"], "metadata": {"command": "echo hi > a.txt"}});
        assert_eq!(
            says("PermissionRequest", command),
            Some((
                "blocked",
                Some("bash: echo hi > a.txt".into()),
                Some("permission"),
                false
            ))
        );
        let edit =
            json!({"permission": "edit", "patterns": ["src/a.rs", "src/b.rs"], "metadata": {}});
        assert_eq!(
            says("PermissionRequest", edit),
            Some((
                "blocked",
                Some("edit: src/a.rs, src/b.rs".into()),
                Some("permission"),
                false
            ))
        );
        let asked = json!({"questions": [{"question": "Which one?", "header": "Pick"}]});
        assert_eq!(
            says("QuestionAsked", asked),
            Some((
                "blocked",
                Some("Which one?".into()),
                Some("question"),
                false
            ))
        );
        assert_eq!(
            says("Answered", json!({"reply": "once"})),
            Some(("working", None, None, false))
        );
        assert_eq!(
            says("Stop", json!({"text": "Done in [a.rs](/w/a.rs)."})),
            Some(("done", Some("Done in a.rs.".into()), None, false))
        );
        assert_eq!(
            says("Interrupted", json!({})),
            Some(("idle", None, None, false))
        );
        assert_eq!(
            says("Error", json!({"text": "Rate limited"})),
            Some(("error", Some("Rate limited".into()), None, false))
        );
        assert_eq!(
            says("SessionEnd", json!({})),
            Some(("exit", None, None, false))
        );
        assert_eq!(says("Command", json!({"asked": "undo"})), None);
    }

    /// Droid's events, as Droid 1.44.1 gives them to a hook.
    #[test]
    fn droids_events_say_where_its_turn_is() {
        let d = std::env::temp_dir().join(format!("odnu-droid-says-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let log = d.join("s1.jsonl");
        let message = |role: &str, content: Value| {
            json!({"type": "message", "message": {"role": role, "content": content}}).to_string()
        };
        let lines = [
            message(
                "assistant",
                json!([{"type": "text", "text": "Done in [a.rs](/w/a.rs)."}]),
            ),
            message(
                "assistant",
                json!([{"type": "tool_use", "id": "c1", "name": "Execute", "input": {"command": "rm -rf build"}}]),
            ),
        ];
        std::fs::write(&log, lines.join("\n") + "\n").unwrap();
        let event = |name: &str, more: Value| {
            let mut e = json!({
                "session_id": "s1", "transcript_path": log, "cwd": "/w",
                "permission_mode": "auto-low", "hook_event_name": name,
            });
            for (k, v) in more.as_object().unwrap() {
                e[k] = v.clone();
            }
            e
        };
        let says = |name: &str, more: Value| {
            let e = event(name, more);
            droid_says(&e, Some(&log)).map(|s| (s.event, s.text, s.kind, s.own))
        };
        assert!(droids(&event("Stop", json!({}))));
        assert!(!droids(&json!({"permission_mode": "default"})));
        assert_eq!(
            says("SessionStart", json!({"source": "startup"})),
            Some(("start", None, None, false))
        );
        assert_eq!(
            says(
                "UserPromptSubmit",
                json!({"prompt": " Fix it ", "message_id": "m1"})
            ),
            Some(("prompt", Some("Fix it".into()), None, false))
        );
        // What it asks is its latest call with no result, by its log.
        let asks = json!({"notification_type": "permission_prompt", "message": "Droid needs your permission"});
        assert_eq!(
            says("Notification", asks),
            Some((
                "blocked",
                Some("Execute: rm -rf build".into()),
                Some("permission"),
                false
            ))
        );
        let question = json!({"notification_type": "elicitation_dialog", "message": "Which one?"});
        assert_eq!(
            says("Notification", question),
            Some((
                "blocked",
                Some("Which one?".into()),
                Some("question"),
                false
            ))
        );
        let idle = json!({"notification_type": "idle_prompt", "message": "Waiting"});
        assert_eq!(says("Notification", idle), None);
        assert_eq!(
            says("PostToolUse", json!({"tool_name": "Execute"})),
            Some(("working", None, None, false))
        );
        assert_eq!(says("PreToolUse", json!({"tool_name": "Execute"})), None);
        // Its last words are read from its log, the latest of its model's.
        std::fs::write(&log, lines[0].clone() + "\n").unwrap();
        assert_eq!(
            says("Stop", json!({"tool_execution_count": 1})),
            Some(("done", Some("Done in a.rs.".into()), None, false))
        );
        assert_eq!(says("SessionEnd", json!({"reason": "clear"})), None);
        assert_eq!(
            says("SessionEnd", json!({"reason": "other"})),
            Some(("exit", None, None, false))
        );
        assert_eq!(droid_command("/odnu-undo 2").as_deref(), Some("undo 2"));
        assert_eq!(droid_command(" /odnu:turns ").as_deref(), Some("turns"));
        assert_eq!(droid_command("/rewind"), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// OpenCode's commands are picked in its menu, with no number: its list of the turns
    /// offers the ones to pick, and the answers say what to pick.
    #[test]
    fn opencodes_list_offers_the_turns_that_changed_files() {
        let how = How {
            agent: &OPENCODE,
            shown: Shown::Plain,
        };
        let turn = |n: u32, review: &str, files: Value| -> TurnInfo {
            serde_json::from_value(json!({
                "terminal": "t1", "name": "opencode", "turn": n, "state": "finished",
                "started_ms": n, "input": format!("Step {n}\nand more"), "review": review,
                "files": files, "added": 2, "removed": 1,
            }))
            .unwrap()
        };
        let a = json!({"path": "a.rs", "status": "M"});
        let b = json!({"path": "b.rs", "status": "A"});
        let turns = [
            turn(1, "kept", json!([a])),
            turn(2, "empty", json!([])),
            turn(3, "undone", json!([a, b])),
        ];
        assert_eq!(
            picks(&turns, how),
            [
                json!({"turn": 3, "input": "\"Step 3\"", "undone": true, "changed": "2 files, +2 -1, undone"}),
                json!({"turn": 1, "input": "\"Step 1\"", "undone": false, "changed": "a.rs, +2 -1"}),
            ]
        );
        let undone = json!({"applied": true, "deleted": ["b.rs"]});
        assert_eq!(
            reviewed(&turns[0], "undo", &undone, how, "t4"),
            "Undone: turn 1, \"Step 1\".\n  deleted: b.rs\n/odnu:redo brings it back. OpenCode hears of it with your next message."
        );
        let refused = json!({"applied": false, "conflicts": ["a.rs"]});
        assert_eq!(
            reviewed(&turns[0], "undo", &refused, how, "t4"),
            "Nothing changed: a.rs changed after that turn. `odnu undo t4 1 --force` in a shell does it anyway, and keeps a backup of the files as they are."
        );
        let said = listed(&turns, None, how);
        assert!(
            said.ends_with("Pick one in /odnu:turns to undo it, or to bring it back."),
            "{said}"
        );
    }

    #[test]
    fn antigravitys_events_say_where_its_turn_is() {
        let says = |e: Value| antigravity_says(&e, None).map(|s| (s.event, s.text, s.own));
        assert_eq!(
            says(antigravity_event("SessionStart", json!({}))),
            Some(("start", None, false))
        );
        let first = json!({"invocationNum": 0, "initialNumSteps": 1});
        assert_eq!(
            says(antigravity_event("PreInvocation", first)),
            Some(("prompt", Some("Fix it".into()), false))
        );
        let stop = |more: Value| {
            let mut e = antigravity_event("Stop", json!({"fullyIdle": true, "error": ""}));
            for (k, v) in more.as_object().unwrap() {
                e[k] = v.clone();
            }
            says(e)
        };
        assert_eq!(
            stop(json!({"terminationReason": "NO_TOOL_CALL"})),
            Some(("done", None, false))
        );
        assert_eq!(
            stop(json!({"terminationReason": "USER_CANCELED"})),
            Some(("idle", None, false))
        );
        assert_eq!(
            stop(json!({"terminationReason": "ERROR", "error": " quota exhausted "})),
            Some(("error", Some("quota exhausted".into()), false))
        );
        // Odnu's own answer to a command ended it: that was no turn.
        assert_eq!(
            stop(json!({"terminationReason": "TERMINAL_CUSTOM_HOOK"})),
            None
        );
        // Something it started still works: the turn goes on.
        let working = json!({"terminationReason": "NO_TOOL_CALL", "fullyIdle": false});
        assert_eq!(stop(working), None);
        assert_eq!(says(antigravity_event("PreToolUse", json!({}))), None);
    }

    #[test]
    fn what_antigravity_went_on_from_by_itself_is_no_prompt_typed() {
        let dir = std::env::temp_dir().join(format!("odnu-hook-agy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("transcript_full.jsonl");
        let lines = [
            json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT",
                   "created_at": "2027-01-01T21:41:59Z",
                   "content": "<USER_REQUEST>\nFix it\n</USER_REQUEST>"}),
            json!({"step_index": 1, "source": "SYSTEM_SDK", "type": "SYSTEM_MESSAGE",
                   "created_at": "2027-01-01T21:42:30Z",
                   "content": "The subagent you started has finished."}),
        ];
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(&log, text).unwrap();
        let says = |steps: u64| {
            let e = antigravity_event(
                "PreInvocation",
                json!({"invocationNum": 0, "initialNumSteps": steps}),
            );
            antigravity_says(&e, Some(&log)).map(|s| (s.event, s.text, s.own))
        };
        assert_eq!(says(1), Some(("prompt", Some("Fix it".into()), false)));
        let own = "The subagent you started has finished.";
        assert_eq!(says(2), Some(("prompt", Some(own.into()), true)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_antigravity_command_is_odnus_only_by_its_name() {
        assert_eq!(
            antigravity_asks(" /odnu:undo 2\n").as_deref(),
            Some("undo 2")
        );
        assert_eq!(antigravity_asks("/odnu:turns").as_deref(), Some("turns"));
        // Antigravity's own, which rewinds its conversation.
        assert_eq!(antigravity_asks("/undo"), None);
        assert_eq!(antigravity_asks("/turns"), None);
        assert_eq!(antigravity_asks("Explain /odnu:undo to me"), None);
    }

    #[test]
    fn a_grok_command_is_found_by_the_names_grok_lists_it_by() {
        assert_eq!(grok_asks(" /odnu:undo 2\n").as_deref(), Some("undo 2"));
        assert_eq!(grok_asks("/odnu:turns").as_deref(), Some("turns"));
        assert_eq!(grok_asks("/turns").as_deref(), Some("turns"));
        assert_eq!(
            grok_asks("/redo 3 --force").as_deref(),
            Some("redo 3 --force")
        );
        // Grok's own, which rewinds its conversation.
        assert_eq!(grok_asks("/undo"), None);
        assert_eq!(grok_asks("/turnstile"), None);
        assert_eq!(grok_asks("Explain /odnu:undo to me"), None);
        assert_eq!(grok_asks("Fix the build"), None);
    }

    #[test]
    fn groks_events_are_known_by_its_names_or_its_variables() {
        let own = grok_event("stop", "Stop", json!({}));
        assert!(groks(&own));
        let claudes = json!({"hook_event_name": "Stop", "session_id": "s1"});
        assert!(!groks(&claudes));
    }

    #[test]
    fn groks_log_is_found_by_its_session_where_its_prompt_doesnt_name_it() {
        let home = std::env::temp_dir().join(format!("odnu-grok-{}", std::process::id()));
        let id = "01a2ce8f-423a-7f30-ad8f-841d0384659a";
        let log = home
            .join("sessions")
            .join("%2Ftmp%2Fapp")
            .join(id)
            .join("updates.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::create_dir_all(home.join("sessions/%2Ftmp%2Fother")).unwrap();
        let found = |e: Value| grok_log(&e, Some(&home));
        assert_eq!(found(json!({"session_id": id})), Some(log.clone()));
        let named = json!({"session_id": id, "transcript_path": "/elsewhere/updates.jsonl"});
        assert_eq!(
            found(named),
            Some(PathBuf::from("/elsewhere/updates.jsonl"))
        );
        assert_eq!(found(json!({"session_id": "01a2ce8f-0000"})), None);
        assert_eq!(found(json!({"session_id": "../sessions"})), None);
        assert_eq!(grok_log(&json!({"session_id": id}), None), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn news_for_grok_waits_in_a_file_and_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("odnu-grok-news-{}", std::process::id()));
        let file = dir.join("grok").join("s1.news");
        assert_eq!(taken(&file), None);
        keep(&file, "The user undid your turn 1.");
        keep(&file, "The user brought back your turn 1.");
        let both = "The user undid your turn 1.\nThe user brought back your turn 1.";
        assert_eq!(taken(&file).as_deref(), Some(both));
        assert_eq!(taken(&file), None);
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_server_gets_the_agents_environment_and_nothing_that_is_only_the_hooks() {
        let env = |vars: &[(&str, &str)]| -> HashMap<String, String> {
            let vars = vars.iter().map(|(k, v)| (k.to_string(), v.to_string()));
            vars.collect()
        };
        let agent = env(&[("HOME", "/home/me"), ("LANG", "C")]);
        let hook = env(&[
            ("HOME", "/home/me"),
            ("PATH", "/bin"),
            ("CLAUDE_CONFIG_DIR", "/home/me/.cc"),
            ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_MESSAGING_TOKEN", "x"),
            ("CLAUDE_PLUGIN_ROOT", "/p"),
        ]);
        assert_eq!(started_with(Some(agent.clone()), hook.clone()), agent);
        // A Mac that hides a program's environment gives an empty one.
        for hidden in [None, Some(HashMap::new())] {
            let mut got: Vec<_> = started_with(hidden, hook.clone()).into_keys().collect();
            got.sort_unstable();
            let kept = [
                "CLAUDE_CODE_USE_BEDROCK",
                "CLAUDE_CONFIG_DIR",
                "HOME",
                "PATH",
            ];
            assert_eq!(got, kept);
        }
    }

    #[test]
    fn a_folder_without_git_is_told_what_makes_one_but_not_the_home_folder() {
        let home = std::env::temp_dir().join(format!("odnu-no-git-{}", std::process::id()));
        let project = home.join("project");
        std::fs::create_dir_all(&project).unwrap();
        let says = |cwd: &Path| no_repository(cwd, Some(&home), &CLAUDE).unwrap();
        assert!(says(&project).contains("`git init` makes it one"));
        // Nor a folder that holds it.
        for cwd in [
            &home,
            home.parent().unwrap(),
            home.ancestors().last().unwrap(),
        ] {
            let said = says(cwd);
            assert!(said.contains("in a project's folder"), "{cwd:?}: {said}");
            assert!(!said.contains("git init"), "{cwd:?}: {said}");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn what_it_asks_for_is_named() {
        let asks = |tool: &str, input: Value| {
            let e = json!({
                "hook_event_name": "PermissionRequest", "tool_name": tool, "tool_input": input,
            });
            let said = says(e).unwrap();
            assert_eq!(said.event, "blocked");
            (said.kind.unwrap(), said.text.unwrap())
        };
        assert_eq!(
            asks("Bash", json!({"command": "rm -rf build"})),
            ("permission", "Bash: rm -rf build".into())
        );
        let e = json!({
            "hook_event_name": "PermissionRequest", "cwd": "/home/ann/app",
            "tool_name": "Write", "tool_input": {"file_path": "/home/ann/app/README.md"},
        });
        assert_eq!(says(e).unwrap().text.as_deref(), Some("Write: README.md"));
        let e = json!({
            "hook_event_name": "PermissionRequest", "cwd": r"C:\Users\ann\app",
            "tool_name": "Write", "tool_input": {"file_path": r"C:\Users\ann\app\src\main.rs"},
        });
        assert_eq!(
            says(e).unwrap().text.as_deref(),
            Some(r"Write: src\main.rs")
        );
        let questions = json!({"questions": [{"question": "Which colour?"}]});
        assert_eq!(
            asks("AskUserQuestion", questions),
            ("question", "Which colour?".into())
        );
        assert_eq!(asks("EnterPlanMode", json!({})).1, "EnterPlanMode");
    }

    #[test]
    fn a_prompt_it_gives_itself_shows_what_it_is_about() {
        let ended = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n\
                     <summary>Background command \"Run the tests\" completed (exit code 0)</summary>\n\
                     </task-notification>";
        let said = says(json!({"hook_event_name": "UserPromptSubmit", "prompt": ended})).unwrap();
        assert!(said.own);
        assert_eq!(
            said.text.as_deref(),
            Some("Background command \"Run the tests\" completed (exit code 0)")
        );
        let bare = says(json!({
            "hook_event_name": "UserPromptSubmit", "prompt": "<task-notification></task-notification>",
        }));
        assert_eq!(
            bare.unwrap().text.as_deref(),
            Some("something it started ended")
        );
    }

    #[test]
    fn it_is_told_which_of_its_turns_were_undone_and_brought_back() {
        assert_eq!(news(&json!({"undone": [], "redone": []})), None);
        assert_eq!(news(&json!({"terminal": null})), None);
        let files: Vec<String> = (0..12).map(|i| format!("f{i}.rs")).collect();
        let said = news(&json!({
            "undone": [{"turn": 2, "input": "Remove what nothing uses", "files": ["a.py"]}],
            "redone": [{"turn": 1, "input": "Add", "files": files}],
        }))
        .unwrap();
        assert!(
            said.contains("undid your turn 2 (\"Remove what nothing uses\", which changed a.py)"),
            "{said}"
        );
        assert!(said.contains("brought back your turn 1"), "{said}");
        assert!(said.contains("f9.rs and 2 more"), "{said}");
    }

    #[test]
    fn an_undo_that_did_nothing_says_why_and_how_to_do_it_anyway() {
        let turn: TurnInfo = serde_json::from_value(json!({
            "terminal": "t1", "name": "claude", "turn": 3, "state": "finished",
            "started_ms": 1, "input": "Tidy up", "review": "unreviewed",
        }))
        .unwrap();
        let said = reviewed(
            &turn,
            "undo",
            &json!({"applied": false, "conflicts": ["a.rs"]}),
            claude(Shown::Plain),
            "t1",
        );
        assert_eq!(
            said,
            "Nothing changed: a.rs changed after that turn. /odnu:undo 3 --force does it anyway, and keeps a backup of the files as they are."
        );
        let said = reviewed(
            &turn,
            "undo",
            &json!({"applied": true, "restored": ["a.rs"]}),
            claude(Shown::Plain),
            "t1",
        );
        assert!(
            said.starts_with("Undone: turn 3, \"Tidy up\".\n  restored: a.rs\n/odnu:redo 3"),
            "{said}"
        );
    }

    #[test]
    fn an_answer_keeps_its_lines_and_every_name_where_it_is_drawn_as_markdown() {
        let (hook, module) = (json!({}), json!({"answer_as": "markdown"}));
        for (e, started_by, how) in [
            (&hook, None, Shown::Plain),
            (&hook, Some("cli"), Shown::Plain),
            (&hook, Some("sdk-cli"), Shown::Plain),
            (&hook, Some("t3-code"), Shown::Markdown),
            (&module, Some("cli"), Shown::Markdown),
        ] {
            assert_eq!(Shown::of(e, started_by), how, "{e} {started_by:?}");
        }
        let turn: TurnInfo = serde_json::from_value(json!({
            "terminal": "t1", "name": "claude", "turn": 3, "state": "finished",
            "started_ms": 1, "input": "Put the <nav> in __init__", "review": "kept",
            "files": [{"path": "src/__init__.py", "status": "M"}], "added": 2, "removed": 1,
        }))
        .unwrap();
        let undone = json!({
            "applied": true, "restored": ["src/__init__.py", "a`b"], "deleted": ["new.py"],
        });
        assert_eq!(
            reviewed(&turn, "undo", &undone, claude(Shown::Markdown), "t1"),
            "Undone: turn 3, \"Put the \\<nav\\> in \\_\\_init\\_\\_\".  \n  \
             restored: `src/__init__.py`, a\\`b  \n  \
             deleted: `new.py`  \n\
             /odnu:redo 3 brings it back. Claude hears of it with your next message."
        );
        let busy = json!({"applied": false, "busy": ["my_agent"]});
        let said = reviewed(&turn, "undo", &busy, claude(Shown::Markdown), "t1");
        assert!(said.contains("now (my\\_agent)."), "{said}");
        let said = listed(std::slice::from_ref(&turn), None, claude(Shown::Markdown));
        let lines: Vec<&str> = said.split("  \n").collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert_eq!(
            lines[1],
            "  3  \"Put the \\<nav\\> in \\_\\_init\\_\\_\": `src/__init__.py`, +2 -1"
        );
        let said = listed(&[turn], None, claude(Shown::Plain));
        let line = "\n  3  \"Put the <nav> in __init__\": src/__init__.py, +2 -1\n";
        assert!(said.contains(line), "{said}");
    }

    #[test]
    fn codexs_events_say_where_its_turn_is() {
        let says = |e: Value| codex_says(&e);
        let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "Fix it"});
        let said = says(prompt).unwrap();
        assert_eq!(
            (said.event, said.text.as_deref()),
            ("prompt", Some("Fix it"))
        );
        let asks = json!({
            "hook_event_name": "PermissionRequest", "tool_name": "Bash",
            "tool_input": {"command": "npm publish", "description": "Ship it"},
        });
        let said = says(asks).unwrap();
        assert_eq!((said.event, said.kind), ("blocked", Some("permission")));
        assert_eq!(said.text.as_deref(), Some("Bash: npm publish"));
        // It writes the names of files as links to where they are.
        let last = "Fixed [a.rs](/x/a.rs).";
        let stop = json!({"hook_event_name": "Stop", "last_assistant_message": last});
        let said = says(stop).unwrap();
        assert_eq!(
            (said.event, said.text.as_deref()),
            ("done", Some("Fixed a.rs."))
        );
        for (event, want) in [
            ("Interrupt", Some("idle")),
            ("SessionEnd", Some("exit")),
            ("SessionStart", None),
            ("SubagentStop", None),
        ] {
            let got = says(json!({"hook_event_name": event})).map(|s| s.event);
            assert_eq!(got, want, "{event}");
        }
    }

    #[test]
    fn codexs_events_are_told_from_claude_codes_and_wait_no_longer_than_it_does() {
        let rollout = "/h/.codex/sessions/2026/12/27/rollout-2026-12-27T07-17-14-1.jsonl";
        let codex = json!({"hook_event_name": "SessionStart", "transcript_path": rollout});
        assert!(codexs(&codex));
        // One nothing is kept of.
        let aside = json!({"turn_id": "t", "transcript_path": null});
        assert!(codexs(&aside));
        let claude = json!({"prompt_id": "p", "transcript_path": "/h/.claude/projects/a/1.jsonl"});
        assert!(!codexs(&claude) && !codexs(&json!({})));
        let event = |name: &str| json!({"hook_event_name": name, "transcript_path": rollout});
        // Codex gives these three seconds, the shell that runs the hook included.
        assert!(within(&event("Interrupt")) < Duration::from_secs(3));
        assert!(within(&event("SessionEnd")) < Duration::from_secs(3));
        assert_eq!(within(&event("Stop")), WITHIN);
        assert_eq!(within(&json!({"hook_event_name": "Interrupt"})), WITHIN);
    }

    #[test]
    fn a_prompt_to_codex_is_a_command_only_when_all_of_it_is() {
        for (prompt, asked) in [
            ("odnu undo", Some("undo")),
            (" Odnu Undo 2\n", Some("undo 2")),
            ("odnu undo 2 --force", Some("undo 2 --force")),
            ("odnu redo", Some("redo")),
            ("odnu turns", Some("turns")),
            // As it is picked from Codex's menu.
            ("$odnu:undo", Some("undo")),
            ("$odnu:undo 3", Some("undo 3")),
            ("odnu", None),
            ("odnu ls", None),
            ("odnu undo doesn't work here, why?", None),
            ("odnu undo two", None),
            ("Undo", None),
            ("Explain odnu undo", None),
        ] {
            assert_eq!(codex_asks(prompt).as_deref(), asked, "{prompt:?}");
        }
    }

    #[test]
    fn codex_is_answered_in_its_own_commands() {
        let how = How {
            agent: &CODEX,
            shown: Shown::Plain,
        };
        let turn = |files: Value| -> TurnInfo {
            serde_json::from_value(json!({
                "terminal": "t1", "name": "codex", "turn": 3, "state": "finished",
                "started_ms": 1, "input": "Tidy up", "review": "kept",
                "files": files, "added": 2, "removed": 1,
            }))
            .unwrap()
        };
        let (one, two) = (
            json!({"path": "a.rs", "status": "M"}),
            json!({"path": "b.rs", "status": "A"}),
        );
        assert_eq!(changed(&turn(json!([])), how), None);
        assert_eq!(
            changed(&turn(json!([one])), how).unwrap(),
            "a.rs +2 -1 · odnu undo 3 takes this back"
        );
        // A name is an agent's, and may have anything in it.
        let odd = json!({"path": "a\u{1b}]0;x\u{7}\u{1b}[31m.rs", "status": "A"});
        let line = changed(&turn(json!([odd])), how).unwrap();
        assert_eq!(line, "a]0;x[31m.rs +2 -1 · odnu undo 3 takes this back");
        let both = turn(json!([one, two]));
        assert_eq!(
            changed(&both, how).unwrap(),
            "2 files +2 -1 · odnu undo 3 takes this back"
        );
        // An empty file has no lines.
        let mut empty = both.clone();
        (empty.added, empty.removed) = (0, 0);
        assert_eq!(
            changed(&empty, how).unwrap(),
            "2 files · odnu undo 3 takes this back"
        );
        let undone = json!({"applied": true, "restored": ["a.rs"], "deleted": ["b.rs"]});
        assert_eq!(
            reviewed(&both, "undo", &undone, how, "t1"),
            "Undone: turn 3, \"Tidy up\".\n  restored: a.rs\n  deleted: b.rs\n\
             odnu redo 3 brings it back. Codex hears of it with your next message."
        );
        let conflict = json!({"applied": false, "conflicts": ["a.rs"]});
        let said = reviewed(&both, "undo", &conflict, how, "t1");
        assert!(
            said.contains("odnu undo 3 --force does it anyway"),
            "{said}"
        );
        let said = listed(&[both], None, how);
        let last = "Undo one with `odnu undo` and its number, and bring it back with `odnu redo`.";
        assert!(said.ends_with(last), "{said}");
        assert_eq!(how.lists(), "odnu turns lists the turns.");
        // Claude Code has them as commands, and Codex as prompts.
        assert!(greeting(&CLAUDE).ends_with(
            "/odnu:undo takes back the latest and keeps the rest; /odnu:turns lists them."
        ));
        assert!(greeting(&CODEX).contains("Send `odnu undo` to take back the latest"));
    }

    #[test]
    fn a_prompt_t3_code_passes_on_goes_by_what_it_asks() {
        let asked = |prompt: &str| {
            let said = says(json!({"hook_event_name": "UserPromptSubmit", "prompt": prompt}));
            let said = said.unwrap();
            assert!(!said.own);
            said.text.unwrap()
        };
        for sender in [
            "the agent in T3 thread \"mcp:1\" sent this message, not the user.",
            "scheduled task \"2\" sent this prompt, not the user typing in this chat.",
            "this message came through T3 Code's tools, not from the user typing in this chat.",
        ] {
            let passed_on = format!("[T3 Code: {sender}]\n\nFix it\n\n[1]\n\nand test it");
            assert_eq!(asked(&passed_on), "Fix it\n\n[1]\n\nand test it");
        }
        for as_it_is in [
            "[T3 Code: alone.]",
            "[T3 Code: a\nb]\n\nc",
            "Fix [T3 Code: it]\n\nnow",
        ] {
            assert_eq!(asked(as_it_is), as_it_is);
        }
    }
}
