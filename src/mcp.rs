//! `odnu mcp`: Odnu's turns as tools, for an agent that speaks the Model Context
//! Protocol. It is one more client of the one API: a line of JSON-RPC in, a line out,
//! on standard input and output.
//!
//! Both ways of opening are answered: the handshake (`initialize`) of the versions up to
//! 2025-11-25, and since 2026-07-28 none, where each request says which version it
//! speaks.

use crate::client::{self, Client};
use crate::proto::{self, TerminalInfo, TurnInfo, first_line};
use crate::review;
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// The versions with a handshake, the latest last.
const HANDSHAKE: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
/// The one without.
const MODERN: &str = "2026-07-28";
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const UNSUPPORTED_VERSION: i64 = -32022;
/// How long a client may keep the list of tools: it only changes with Odnu's version.
const TTL_MS: u64 = 3_600_000;
/// The most of an answer's text, in bytes: agents take no more, or keep it all in mind.
const TEXT_MAX: usize = 80 * 1024;
/// The turns `turns` lists unless told how many.
const TURNS: usize = 10;

const INSTRUCTIONS: &str = "Odnu records every turn of the coding agents on this computer, yours too, as a diff of the files it changed, edits made through shell commands included, and can undo one turn and keep the rest. Use these tools when the user asks what a turn changed or ran, wants one undone or brought back, or asks about the other agents. Undo only when asked. After an undo, read the files again before you go on.";

/// The same, for a reviewer.
const REVIEW: &str = "Odnu records every turn of the coding agents on this computer as a diff of the files it changed, edits made through shell commands included. A task from Odnu names the turns to review: read each with show_turn, and answer with note_turn.";

/// Answer the requests on standard input until it closes. With `review`, only the tools a
/// reviewer needs: reading a turn, and noting what it found.
pub async fn serve(session: &str, review: bool) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        if let Some(answer) = answer(&line, session, review).await {
            out.write_all(format!("{answer}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

/// The answer to one line; `None` to a notification, which gets none.
async fn answer(line: &str, session: &str, review: bool) -> Option<Value> {
    if line.trim().is_empty() {
        return None;
    }
    let refuse = |id: &Value, code: i64, message: &str| {
        Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}))
    };
    let Ok(request) = serde_json::from_str::<Value>(line) else {
        return refuse(&Value::Null, proto::code::PARSE, "not JSON");
    };
    let id = request.get("id").filter(|id| !id.is_null())?.clone();
    let params = &request["params"];
    let asked = params["_meta"][VERSION_KEY].as_str();
    if let Some(version) = asked.filter(|v| *v != MODERN) {
        return Some(json!({"jsonrpc": "2.0", "id": id, "error": {
            "code": UNSUPPORTED_VERSION, "message": "Unsupported protocol version",
            "data": {"supported": [MODERN], "requested": version},
        }}));
    }
    let info = json!({"name": "odnu", "title": "Odnu", "version": env!("CARGO_PKG_VERSION")});
    let instructions = if review { REVIEW } else { INSTRUCTIONS };
    let mut result = match request["method"].as_str().unwrap_or("") {
        "initialize" => {
            let wanted = params["protocolVersion"].as_str().unwrap_or("");
            let version = HANDSHAKE.iter().find(|v| **v == wanted);
            json!({
                "protocolVersion": version.unwrap_or(&HANDSHAKE[HANDSHAKE.len() - 1]),
                "capabilities": {"tools": {}}, "serverInfo": info, "instructions": instructions,
            })
        }
        "server/discover" => json!({
            "supportedVersions": [MODERN], "capabilities": {"tools": {}},
            "_meta": {"io.modelcontextprotocol/serverInfo": info},
            "instructions": instructions, "ttlMs": TTL_MS, "cacheScope": "public",
        }),
        "ping" => json!({}),
        "tools/list" => {
            let mut list = json!({"tools": tools(review)});
            if asked.is_some() {
                list["ttlMs"] = json!(TTL_MS);
                list["cacheScope"] = json!("public");
            }
            list
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or("");
            if !tools(review).iter().any(|t| t["name"] == name) {
                let message = format!("there is no tool {name:?}");
                return refuse(&id, proto::code::PARAMS, &message);
            }
            let said = call(name, &params["arguments"], session).await;
            let failed = said.is_err();
            let text = said.unwrap_or_else(|e| format!("{e:#}"));
            json!({"content": [{"type": "text", "text": cut(text)}], "isError": failed})
        }
        other => {
            let message = format!("unknown method {other:?}");
            return refuse(&id, proto::code::NO_METHOD, &message);
        }
    };
    if asked.is_some() || request["method"] == "server/discover" {
        result["resultType"] = json!("complete");
    }
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// The tools, as a client is told of them.
fn tools(review: bool) -> Vec<Value> {
    // A reviewer reads other agents' turns, and its task names each.
    let whose = match review {
        true => "The agent's terminal, as the task names it (t3).",
        false => "The agent's terminal, by its id or name (t3, claude-2), as `agents` lists them.",
    };
    let own = match review {
        true => whose.to_string(),
        false => format!("{whose} Yours when left out."),
    };
    let named: &[&str] = if review { &["terminal", "turn"] } else { &[] };
    let number = json!({"type": "integer", "minimum": 1, "description": "The turn's number."});
    let last = match review {
        true => number.clone(),
        false => {
            json!({"type": "integer", "minimum": 1, "description": "The turn's number. The latest finished one when left out."})
        }
    };
    let force = json!({"type": "boolean", "description": "Do it even where files changed since; they are kept in a backup. Only when the user says so."});
    let terminal = json!({"type": "string", "description": own});
    let tool =
        |name: &str, title: &str, about: &str, takes: Value, needs: &[&str], writes: bool| {
            json!({
                "name": name, "title": title, "description": about,
                "inputSchema": {
                    "type": "object", "properties": takes, "required": needs,
                    "additionalProperties": false,
                },
                "annotations": {
                    "title": title, "readOnlyHint": !writes, "destructiveHint": false,
                    "idempotentHint": true, "openWorldHint": false,
                },
            })
        };
    let all = vec![
        tool(
            "agents",
            "List agents",
            "The coding agents Odnu knows on this computer, you among them: where each works, what it does now, and whether it waits for the user.",
            json!({}),
            &[],
            false,
        ),
        tool(
            "turns",
            "List turns",
            "An agent's latest turns: what each was asked, which files it changed, how it ended, and whether it was kept or undone.",
            json!({
                "terminal": terminal,
                "limit": {"type": "integer", "minimum": 1, "maximum": 100, "description": "How many, the latest first (10 when left out)."},
            }),
            &[],
            false,
        ),
        tool(
            "show_turn",
            "Show a turn",
            "All of one turn: what the agent was asked, the commands and edits it made, what reviews said, and the diff of what it changed. With `path`, the diff of that file alone.",
            json!({
                "terminal": terminal, "turn": last,
                "path": {"type": "string", "description": "Only this file's diff, by its path in the repository."},
            }),
            named,
            false,
        ),
        tool(
            "undo_turn",
            "Undo a turn",
            "Put the files one turn changed back as they were before it, and keep every other turn. It refuses when a file changed since, and says which. redo_turn brings the turn back.",
            json!({"terminal": terminal, "turn": number, "force": force}),
            &["turn"],
            true,
        ),
        tool(
            "redo_turn",
            "Bring a turn back",
            "Apply again what an undone turn changed.",
            json!({"terminal": terminal, "turn": number, "force": force}),
            &["turn"],
            true,
        ),
        tool(
            "note_turn",
            "Note a turn",
            "Attach what a review of a turn found to it, for the user to read: ok lets the turn keep itself, look and problem leave it waiting for the user.",
            json!({
                "terminal": {"type": "string", "description": whose}, "turn": number,
                "verdict": {"type": "string", "enum": ["ok", "look", "problem"], "description": "ok: it does what was asked, and nothing is wrong. look: something deserves a second look before it is kept. problem: it is wrong, breaks something, or does what it was not asked to."},
                "text": {"type": "string", "description": "What you found, in at most ten short lines, with file and line."},
            }),
            &["terminal", "turn", "text"],
            true,
        ),
    ];
    all.into_iter()
        .filter(|t| !review || ["show_turn", "note_turn"].iter().any(|n| t["name"] == *n))
        .collect()
}

/// What a tool says. An error is told to the agent as text too.
async fn call(name: &str, asked: &Value, session: &str) -> Result<String> {
    let client = Client::connect_or_start(session).await?;
    if name == "agents" {
        return agents(&client).await;
    }
    let terminal = match asked["terminal"].as_str().filter(|t| *t != "me") {
        Some(t) => t.to_string(),
        None => match client::own_terminal(&client).await {
            Some(own) => own.id,
            None => {
                bail!("Odnu doesn't record this agent, so name a terminal: `agents` lists them")
            }
        },
    };
    let turn = asked["turn"].as_u64();
    let turns = async |turn: Option<u64>| -> Result<Vec<TurnInfo>> {
        let list = client.call("turns.list", json!({"id": terminal, "turn": turn}));
        Ok(serde_json::from_value(list.await?)?)
    };
    match name {
        "turns" => {
            let limit = asked["limit"].as_u64().map_or(TURNS, |n| n as usize);
            let all = turns(None).await?;
            if all.is_empty() {
                return Ok(format!("{terminal} has no turns yet"));
            }
            let mut out: Vec<String> = all.iter().rev().take(limit).map(summary).collect();
            if all.len() > limit {
                out.push(format!("and {} earlier", all.len() - limit));
            }
            Ok(out.join("\n"))
        }
        "show_turn" => {
            let found = match turn {
                Some(_) => turns(turn).await?.pop(),
                None => turns(None)
                    .await?
                    .into_iter()
                    .rev()
                    .find(|t| t.ended_ms.is_some()),
            };
            let t = found.ok_or_else(|| match turn {
                Some(n) => anyhow!("{terminal} has no turn {n}"),
                None => anyhow!("{terminal} has no finished turn"),
            })?;
            let path = asked["path"].as_str();
            let diff = client
                .call(
                    "turns.diff",
                    json!({"id": t.terminal, "turn": t.turn, "path": path}),
                )
                .await
                .map(|v| v["diff"].as_str().unwrap_or("").to_string());
            Ok(match (path, diff) {
                (Some(p), Ok(d)) if d.is_empty() => format!("that turn didn't change {p}"),
                (Some(_), Ok(d)) => d,
                (Some(_), Err(e)) => return Err(e),
                (None, d) => {
                    review::turn_text(&t, &d.unwrap_or_else(|e| format!("(no diff: {e:#})\n")))
                }
            })
        }
        "note_turn" => {
            let own = client::own_terminal(&client).await;
            let note = json!({
                "id": terminal, "turn": turn, "verdict": asked["verdict"], "text": asked["text"],
                "by": own.is_none().then_some("agent"), "from": own.as_ref().map(|o| &o.id),
            });
            let t: TurnInfo = serde_json::from_value(client.call("turns.note", note).await?)?;
            Ok(format!("noted on {} turn {}", t.terminal, t.turn))
        }
        _ => {
            let action = name.trim_end_matches("_turn");
            let own = client::own_terminal(&client).await.map(|t| t.id);
            let review = json!({
                "id": terminal, "turn": turn, "action": action, "from": own,
                "force": asked["force"].as_bool().unwrap_or(false),
            });
            let r = client.call("turns.review", review).await?;
            let done = did(&terminal, turn.unwrap_or(0), action, &r);
            if r["applied"].as_bool() == Some(true) {
                Ok(done)
            } else {
                Err(anyhow!(done))
            }
        }
    }
}

/// Every agent and program Odnu knows, a line each.
async fn agents(client: &Client) -> Result<String> {
    let own = client::own_terminal(client).await.map(|t| t.id);
    let listed = client.call("terminal.list", json!({})).await?;
    let all: Vec<TerminalInfo> = serde_json::from_value(listed)?;
    if all.is_empty() {
        return Ok("Odnu knows no agents now".into());
    }
    let line = |t: &TerminalInfo| {
        let you = if own.as_ref() == Some(&t.id) {
            ", you"
        } else {
            ""
        };
        let waits = match &t.attention {
            Some(a) => match &a.msg {
                Some(m) => format!("; waits for the user ({}: {m})", a.reason),
                None => format!("; waits for the user ({})", a.reason),
            },
            None => String::new(),
        };
        let turn = t.brief.as_ref().map_or(String::new(), |b| {
            format!("; turn {} ({}): {}", b.turn, b.state, b.input)
        });
        format!(
            "{} {}{you}: {} in {}{turn}{waits}",
            t.id,
            t.name,
            t.summary,
            if t.dir.is_empty() { &t.cwd } else { &t.dir }
        )
    };
    Ok(all.iter().map(line).collect::<Vec<_>>().join("\n"))
}

/// A turn in two lines or three.
fn summary(t: &TurnInfo) -> String {
    let mut names: Vec<&str> = t.files.iter().take(8).map(|f| f.path.as_str()).collect();
    if t.files.len() > 8 {
        names.push("…");
    }
    let changed = match t.files.len() {
        _ if t.state == "open" => "under way".to_string(),
        0 => match t.unrecorded() {
            Some(why) => format!("not recorded: {why}"),
            None => "changed no files".to_string(),
        },
        n => format!(
            "{n} {} (+{} -{}): {}",
            if n == 1 { "file" } else { "files" },
            t.added,
            t.removed,
            names.join(", ")
        ),
    };
    let ended = t.end_state.as_deref().unwrap_or("open");
    let mut out = format!(
        "{} turn {}, {ended}, {}: {changed}\n  asked: {}",
        t.terminal,
        t.turn,
        t.review,
        first_line(&t.input, 200)
    );
    if let Some(said) = t.end_msg.as_deref().filter(|m| !m.is_empty()) {
        out.push_str(&format!("\n  said: {}", first_line(said, 200)));
    }
    out
}

/// What an undo or a redo did, or why it did nothing.
fn did(terminal: &str, turn: u64, action: &str, r: &Value) -> String {
    let list = |k: &str| -> String {
        let names: Vec<&str> = r[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().or(x["path"].as_str()).or(x["name"].as_str()))
            .collect();
        names.join(", ")
    };
    let of = format!("{terminal} turn {turn}");
    if r["applied"].as_bool() != Some(true) {
        let why = if !list("busy").is_empty() {
            format!("{} is in a turn in the same folder now", list("busy"))
        } else if !list("shared").is_empty() {
            format!("another agent wrote these files too: {}", list("shared"))
        } else {
            format!("these files changed after it: {}", list("conflicts"))
        };
        return format!(
            "nothing changed, {of} is as it was: {why}. Ask the user before you use force."
        );
    }
    let mut out = format!(
        "{of} is {}",
        if action == "undo" { "undone" } else { "back" }
    );
    for (k, word) in [
        ("restored", "restored"),
        ("deleted", "deleted"),
        ("left", "left, another agent wrote it"),
    ] {
        if !list(k).is_empty() {
            out.push_str(&format!("; {word}: {}", list(k)));
        }
    }
    out.push_str(". Read these files again before you go on.");
    out
}

/// Text no longer than [`TEXT_MAX`], cut at a line's end.
fn cut(mut text: String) -> String {
    if text.len() <= TEXT_MAX {
        return text;
    }
    let mut at = TEXT_MAX;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let at = text[..at].rfind('\n').unwrap_or(at);
    text.truncate(at);
    text.push_str("\n(cut here: show_turn with `path` gives one file's diff)");
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn ask(request: Value, review: bool) -> Value {
        // No session of this name runs: what is answered here needs no server.
        answer(&request.to_string(), "none-such", review)
            .await
            .unwrap()
    }

    fn names(list: &Value) -> Vec<String> {
        let tools = list["result"]["tools"].as_array().unwrap();
        tools
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn a_client_with_a_handshake_gets_the_version_it_asks_for_or_the_latest() {
        for (asked, got) in [("2025-06-18", "2025-06-18"), ("1999-01-01", "2025-11-25")] {
            let hello = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {"protocolVersion": asked, "capabilities": {}}});
            let r = ask(hello, false).await;
            assert_eq!(r["result"]["protocolVersion"], got, "{r}");
            assert_eq!(r["result"]["serverInfo"]["name"], "odnu", "{r}");
            assert_eq!(r["result"]["resultType"], Value::Null, "{r}");
        }
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert_eq!(answer(&note.to_string(), "none-such", false).await, None);
    }

    #[tokio::test]
    async fn a_client_without_one_says_its_version_with_each_request() {
        let with = |version: &str, method: &str| {
            json!({"jsonrpc": "2.0", "id": "a", "method": method,
                "params": {"_meta": {VERSION_KEY: version}}})
        };
        let r = ask(with(MODERN, "server/discover"), false).await;
        assert_eq!(r["result"]["supportedVersions"], json!([MODERN]), "{r}");
        assert_eq!(r["result"]["resultType"], "complete", "{r}");
        let r = ask(with(MODERN, "tools/list"), false).await;
        assert_eq!(r["result"]["resultType"], "complete", "{r}");
        let r = ask(with("2031-01-01", "tools/list"), false).await;
        assert_eq!(r["error"]["code"], UNSUPPORTED_VERSION, "{r}");
        assert_eq!(r["error"]["data"]["supported"], json!([MODERN]), "{r}");
    }

    #[tokio::test]
    async fn a_reviewer_gets_only_what_reads_and_notes_a_turn() {
        let list = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"});
        let all = ask(list.clone(), false).await;
        assert_eq!(
            names(&all),
            [
                "agents",
                "turns",
                "show_turn",
                "undo_turn",
                "redo_turn",
                "note_turn"
            ]
        );
        for t in all["result"]["tools"].as_array().unwrap() {
            assert!(t["annotations"]["readOnlyHint"].is_boolean(), "{t}");
            assert_eq!(t["inputSchema"]["additionalProperties"], false, "{t}");
        }
        assert_eq!(names(&ask(list, true).await), ["show_turn", "note_turn"]);
        let undo = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "undo_turn", "arguments": {"turn": 1}}});
        let r = ask(undo, true).await;
        assert_eq!(r["error"]["code"], proto::code::PARAMS, "{r}");
    }

    #[tokio::test]
    async fn what_it_cannot_read_or_does_not_know_is_an_error() {
        let r = answer("{not json", "none-such", false).await.unwrap();
        assert_eq!(r["error"]["code"], proto::code::PARSE, "{r}");
        let r = ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "resources/list"}),
            false,
        )
        .await;
        assert_eq!(r["error"]["code"], proto::code::NO_METHOD, "{r}");
    }

    #[test]
    fn a_long_answer_is_cut_at_a_line_and_says_so() {
        let text = "one line\n".repeat(TEXT_MAX / 8);
        let short = cut(text);
        assert!(short.len() < TEXT_MAX + 100);
        assert!(
            short.ends_with("one line\n(cut here: show_turn with `path` gives one file's diff)")
        );
    }
}
