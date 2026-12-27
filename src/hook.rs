//! `odnu hook AGENT`: what an agent's own hooks run, so that an agent in a window of its
//! own (a terminal, an editor, an app) has its turns recorded as one in Odnu's terminals
//! has (`agent.event`). The Claude Code plugin in `plugin/` runs it.
//!
//! It never gets in the agent's way. Whatever goes wrong, it exits with 0 and says
//! nothing, and a prompt waits for it a few seconds at most.

use crate::agentlog;
use crate::client::{self, Client, RpcError};
use crate::ledger;
use crate::paths;
use crate::proto::{BRIEF_MAX, TerminalInfo, TurnInfo, code, first_line};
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
/// The turns `/odnu:turns` lists.
const TURNS_MAX: usize = 12;
/// How the variables begin that Claude Code sets for one run of a hook.
const HOOKS_OWN: [&str; 13] = [
    "AI_AGENT",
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
    "LINES",
];

/// The hook's command: the event on standard input, the answer on standard output.
pub async fn run(agent: &str, session: &str) {
    if agent != "claude-code" {
        return;
    }
    let mut text = String::new();
    let read = std::io::stdin().take(READ_MAX).read_to_string(&mut text);
    let Some(event) = read.ok().and_then(|_| serde_json::from_str(&text).ok()) else {
        return;
    };
    if let Ok(Some(answer)) = tokio::time::timeout(WITHIN, claude_code(&event, session)).await {
        outln!("{answer}");
    }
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
        pid,
        terminal: std::env::var("ODNU_TERMINAL_ID").ok(),
        session: session.to_string(),
    };
    let cwd = Path::new(e["cwd"].as_str().unwrap_or("."));
    let prompt = e["prompt"].as_str().unwrap_or("").trim();
    let started_by = std::env::var("CLAUDE_CODE_ENTRYPOINT").ok();
    if e["hook_event_name"] == "UserPromptSubmit"
        && let Some(asked) = prompt.strip_prefix("/odnu:")
        && let Some(reason) = command(&place, asked, cwd, Shown::of(e, started_by.as_deref())).await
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
        Ok(answer) if said.event == "start" => answer["terminal"].as_str().and_then(|_| hello(cwd)),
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
            (old && said.event == "start").then(|| {
                json!({"systemMessage": "Odnu was updated, and its server is still the one from before. Run `odnu server stop` once: what runs in Odnu keeps running, and your turns here are recorded again."})
            })
        }
    }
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

    /// A file, by its path.
    fn file(self, path: &str) -> String {
        match self {
            Shown::Markdown if !path.contains('`') => format!("`{path}`"),
            _ => self.words(path),
        }
    }

    fn lines(self, lines: &[String]) -> String {
        lines.join(match self {
            Shown::Plain => "\n",
            Shown::Markdown => "  \n",
        })
    }
}

/// What a first session says, once on each computer: nothing else shows that turns are
/// recorded, or how to take one back. The first where none can be says that instead.
fn hello(cwd: &Path) -> Option<Value> {
    let (once, says) = match no_repository(cwd, home().as_deref()) {
        Some(why) => ("claude-code-no-repository", why),
        None => (
            "claude-code-greeted",
            "Odnu records your turns here from now on, each as a diff. /odnu:undo takes back the latest and keeps the rest; /odnu:turns lists them.".to_string(),
        ),
    };
    let said = paths::state_dir().join(once);
    if said.exists() {
        return None;
    }
    paths::write_private(&said, b"").ok()?;
    Some(json!({ "systemMessage": says }))
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// That no turn can be recorded in this folder, and what to do about it, if so. Not
/// `git init` for the home folder: a turn there would start with a snapshot of all of it.
fn no_repository(cwd: &Path, home: Option<&Path>) -> Option<String> {
    if ledger::find_repo(cwd).is_some() {
        return None;
    }
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let instead = match home.is_some_and(|h| real(h).starts_with(real(cwd))) {
        true => "Start Claude Code in a project's folder to have its turns recorded.",
        false => "`git init` makes it one, and turns are recorded from the next prompt on.",
    };
    Some(format!(
        "Odnu records turns in git repositories, and this folder isn't in one. {instead}"
    ))
}

/// That a turn can't be undone, as it wasn't recorded.
fn not_recorded(t: &TurnInfo, why: &str, cwd: &Path, how: Shown) -> String {
    let turn = format!("Turn {} wasn't recorded, so it can't be undone", t.turn);
    if !why.contains("git repository") {
        return format!("{turn}: {}.", how.words(why));
    }
    match no_repository(cwd, home().as_deref()) {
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
                    // A file in the folder it works in goes by its path there.
                    let folder = format!("{}/", e["cwd"].as_str().unwrap_or(""));
                    let what = what.strip_prefix(&folder).unwrap_or(&what);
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
        "Stop" => said("done", text("last_assistant_message")),
        "StopFailure" => said("error", text("last_assistant_message").or(text("error"))),
        "Interrupt" => said("idle", None),
        // `/clear` and `/resume` go on in the same window with another conversation.
        "SessionEnd" if matches!(e["reason"].as_str(), Some("clear" | "resume")) => return None,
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
            Err(e) if e.is::<client::OtherUser>() || !start => return None,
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

    /// Its terminal and the turns in it, the latest last.
    async fn turns(&self, client: &Client) -> Option<(TerminalInfo, Vec<TurnInfo>)> {
        let listed = client.call("terminal.list", json!({})).await.ok()?;
        let all: Vec<TerminalInfo> = serde_json::from_value(listed).ok()?;
        let by_process = all.iter().find(|t| t.pid == Some(self.pid));
        let own = by_process
            .or_else(|| all.iter().find(|t| Some(&t.id) == self.terminal.as_ref()))?
            .clone();
        let turns = client
            .call("turns.list", json!({"id": own.id}))
            .await
            .ok()?;
        Some((own, serde_json::from_value(turns).ok()?))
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
async fn command(place: &Place, asked: &str, cwd: &Path, how: Shown) -> Option<String> {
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
                    return Some(format!(
                        "{} is no turn's number. /odnu:turns lists the turns.",
                        how.words(&format!("{w:?}"))
                    ));
                }
            },
        }
    }
    let none = "Odnu has no turns from here yet.";
    let Some(client) = place.server(false).await else {
        return Some("Odnu's server doesn't run, so it has no turns from here.".into());
    };
    let answered = json!({
        "app": "claude-code", "event": "answered", "pid": place.pid, "terminal": place.terminal,
    });
    let _ = client.call("agent.event", answered).await;
    let Some((terminal, turns)) = place.turns(&client).await else {
        return Some(none.into());
    };
    if which == "turns" {
        return Some(match turns.is_empty() {
            true => none.into(),
            false => listed(&turns, no_repository(cwd, home().as_deref()), how),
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
            (Some(n), _) => format!("There is no turn {n}. /odnu:turns lists the turns."),
            (None, true) => "No turn here has changed files, so there is nothing to undo.".into(),
            (None, false) => "No turn here is undone, so there is nothing to bring back.".into(),
        });
    };
    let review = json!({
        "id": terminal.id, "turn": picked.turn, "action": which, "force": force,
    });
    Some(match client.call("turns.review", review).await {
        Ok(r) => reviewed(picked, which, &r, how),
        Err(e) => format!("Nothing changed: {}", how.words(&e.to_string())),
    })
}

/// The turns, the latest first, a line each; and why there will be no more, if so.
fn listed(turns: &[TurnInfo], none: Option<String>, how: Shown) -> String {
    let mut out: Vec<String> = turns
        .iter()
        .rev()
        .take(TURNS_MAX)
        .map(|t| {
            let changed = match (t.state.as_str(), t.files.len()) {
                ("open", _) => "under way".to_string(),
                (_, 0) => match t.unrecorded() {
                    Some(why) => format!("not recorded: {}", how.words(why)),
                    None => "changed nothing".to_string(),
                },
                (_, 1) => {
                    let file = how.file(&t.files[0].path);
                    format!("{file}, +{} -{}", t.added, t.removed)
                }
                (_, n) => format!("{n} files, +{} -{}", t.added, t.removed),
            };
            let undone = if t.review == "undone" { ", undone" } else { "" };
            let input = how.words(&first_line(&t.input, BRIEF_MAX));
            format!("  {}  \"{input}\": {changed}{undone}", t.turn)
        })
        .collect();
    out.insert(0, "The turns here, the latest first:".into());
    if turns.len() > TURNS_MAX {
        out.push(format!("  and {} earlier", turns.len() - TURNS_MAX));
    }
    out.push(none.unwrap_or_else(|| {
        "Undo one with /odnu:undo and its number, and bring it back with /odnu:redo.".into()
    }));
    how.lines(&out)
}

/// What an undo or a redo did, or why it did nothing.
fn reviewed(t: &TurnInfo, action: &str, r: &Value, how: Shown) -> String {
    let list = |k: &str| -> String {
        let shown = |x: &Value| match k {
            "busy" => x.as_str().map(|agent| how.words(agent)),
            _ => x.as_str().map(|path| how.file(path)),
        };
        let all = r[k].as_array().into_iter().flatten();
        all.filter_map(shown).collect::<Vec<_>>().join(", ")
    };
    let input = how.words(&first_line(&t.input, BRIEF_MAX));
    let which = format!("turn {}, \"{input}\"", t.turn);
    let anyway = format!("/odnu:{action} {} --force does it anyway", t.turn);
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
    out.push(match action {
        "undo" => format!(
            "/odnu:redo {} brings it back. Claude hears of it with your next message.",
            t.turn
        ),
        _ => "Claude hears of it with your next message.".into(),
    });
    how.lines(&out)
}

/// The agent a hook runs for, where it doesn't say: the first program above this one
/// that isn't a shell.
fn agent_above() -> Option<u32> {
    let mut pid = std::os::unix::process::parent_id();
    for _ in 0..16 {
        if pid <= 1 {
            return None;
        }
        let argv = agentlog::proc_argv(pid)?;
        let name = argv.first()?.rsplit('/').next()?.trim_start_matches('-');
        if !["sh", "bash", "dash", "zsh", "ash", "ksh", "fish"].contains(&name) {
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
        let says = |cwd: &Path| no_repository(cwd, Some(&home)).unwrap();
        assert!(says(&project).contains("`git init` makes it one"));
        // Nor a folder that holds it.
        for cwd in [&home, home.parent().unwrap(), Path::new("/")] {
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
            Shown::Plain,
        );
        assert_eq!(
            said,
            "Nothing changed: a.rs changed after that turn. /odnu:undo 3 --force does it anyway, and keeps a backup of the files as they are."
        );
        let said = reviewed(
            &turn,
            "undo",
            &json!({"applied": true, "restored": ["a.rs"]}),
            Shown::Plain,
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
            reviewed(&turn, "undo", &undone, Shown::Markdown),
            "Undone: turn 3, \"Put the \\<nav\\> in \\_\\_init\\_\\_\".  \n  \
             restored: `src/__init__.py`, a\\`b  \n  \
             deleted: `new.py`  \n\
             /odnu:redo 3 brings it back. Claude hears of it with your next message."
        );
        let busy = json!({"applied": false, "busy": ["my_agent"]});
        let said = reviewed(&turn, "undo", &busy, Shown::Markdown);
        assert!(said.contains("now (my\\_agent)."), "{said}");
        let said = listed(std::slice::from_ref(&turn), None, Shown::Markdown);
        let lines: Vec<&str> = said.split("  \n").collect();
        assert_eq!(lines.len(), 3, "{said}");
        assert_eq!(
            lines[1],
            "  3  \"Put the \\<nav\\> in \\_\\_init\\_\\_\": `src/__init__.py`, +2 -1"
        );
        let said = listed(&[turn], None, Shown::Plain);
        let line = "\n  3  \"Put the <nav> in __init__\": src/__init__.py, +2 -1\n";
        assert!(said.contains(line), "{said}");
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
