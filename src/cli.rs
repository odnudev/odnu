//! CLI commands: each is a thin wrapper over one API call.

use crate::client::Client;
use crate::far::{self, FarEvent};
use crate::machines;
use crate::proto::{self, TerminalInfo};
use crate::{Cli, Cmd, PhoneCmd, ServerCmd, paths, server, tui};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io::IsTerminal;
use std::time::Duration;

pub async fn dispatch(cli: Cli) -> i32 {
    match run(cli).await {
        Ok(code) => code,
        Err(e) => {
            eprintln!("odnu: {e:#}");
            1
        }
    }
}

/// Write what a command prints (`out!`, `outln!`). A reader that stopped reading
/// (`odnu ls | head`) ends the command at once with status 0, as SIGPIPE ends other
/// programs quietly: Rust ignores that signal, so `println!` would panic instead, and
/// restoring it would also kill a client whose server hangs up while it writes.
pub fn out(args: std::fmt::Arguments) {
    use std::io::Write;
    let mut stdout = std::io::stdout().lock();
    if let Err(e) = stdout.write_fmt(args).and_then(|_| stdout.flush()) {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(0);
        }
        eprintln!("odnu: can't write the output: {e}");
        std::process::exit(1);
    }
}

fn pairs(list: &[String]) -> Result<BTreeMap<String, String>> {
    list.iter()
        .map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .ok_or_else(|| anyhow!("expected key=value, got {kv:?}"))
        })
        .collect()
}

fn info(v: Value) -> Result<TerminalInfo> {
    Ok(serde_json::from_value(v)?)
}

/// The caller's terminal, when the caller runs inside one (for parent links).
fn parent() -> Option<String> {
    std::env::var("ODNU_TERMINAL_ID")
        .ok()
        .filter(|s| !s.is_empty())
}

/// `s` on one line, whitespace collapsed, at most `max` characters, a cut marked with `…`.
fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// How long ago, in words: "just now", "5m ago", "3h ago", "2d ago".
pub(crate) fn ago(at_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(at_ms) / 1000;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86400),
    }
}

/// A failed call and what came back: `✗ $ ls /nope → Exit code 2 · ls: …`.
fn with_error(r: &proto::RanInfo) -> String {
    match &r.error {
        Some(e) => format!("{} → {e}", r.line()),
        None => r.line(),
    }
}

/// When a call came, counted from the turn's start: `+1:05`, or `-0:12` before it.
fn since(at_ms: u64, start_ms: u64) -> String {
    let (sign, d) = if at_ms >= start_ms {
        ('+', at_ms - start_ms)
    } else {
        ('-', start_ms - at_ms)
    };
    let s = d / 1000;
    format!("{sign}{}:{:02}", s / 60, s % 60)
}

fn describe(t: &TerminalInfo) -> String {
    let what = t
        .attention
        .as_ref()
        .and_then(|a| a.msg.clone())
        .or_else(|| t.top_record().and_then(|r| r.msg.clone()))
        .unwrap_or_else(|| t.command());
    one_line(&what, 60)
}

/// The server a command speaks to: `--via`'s command, the machine named by `--machine`
/// or by the command's terminal as `NAME:ID` (its id there then), or None for this
/// machine's. With the machine's name, when one is named.
fn route(
    via: Option<String>,
    machine: Option<String>,
    cmd: &mut Cmd,
) -> Result<(Option<String>, Option<String>)> {
    let mut to = (via, None);
    if let Some(name) = machine {
        let list = machines::load()?;
        let m = machines::named(&list, &name).ok_or_else(|| {
            anyhow!(
                "no machine named {name} in {}: add one, as [[machine]] with name = \"{name}\" and its via",
                paths::config_path().display()
            )
        })?;
        to = (Some(m.via), Some(m.name));
    }
    if let Some(id) = cmd.target()
        && id.contains(':')
        && let Some((m, rest)) = machines::split(&machines::load()?, id)
    {
        if to.0.is_some() && to.1.as_deref() != Some(m.name.as_str()) {
            bail!(
                "{id} is a terminal on the machine {}, and --via or --machine names another server: give one",
                m.name
            );
        }
        *id = rest.to_string();
        to = (Some(m.via), Some(m.name));
    }
    Ok(to)
}

async fn run(mut cli: Cli) -> Result<i32> {
    // A link to a terminal names its session too.
    if let Some(Cmd::Ui {
        terminal: Some(link),
        ..
    }) = &mut cli.cmd
        && let Some((session, id)) = crate::notify::parse_link(link)
    {
        cli.session = session;
        *link = id;
    }
    let session = cli.session.clone();
    let mut cmd = cli.cmd.unwrap_or(Cmd::Ui {
        terminal: None,
        clicks: false,
    });
    let (via, machine) = route(cli.via, cli.machine, &mut cmd)?;
    // Over --via the server is on another machine: don't send our environment or cwd.
    let local = via.is_none();
    if local
        && let Some(id) = cmd.target()
        && id == "me"
    {
        let client = Client::open(&session, None).await?;
        *id = match crate::client::own_terminal(&client).await {
            Some(own) => own.id,
            None => bail!(
                "me is the terminal this runs in, or the agent that runs it, and Odnu has neither"
            ),
        };
    }
    // Ids are shown as NAME:ID when a machine is named.
    let at = machine
        .as_deref()
        .map(|m| format!("{m}:"))
        .unwrap_or_default();
    let open = || Client::open(&session, via.as_deref());
    // The terminal this is asked from: an agent's own turn doesn't hold up what it asks
    // for in the middle of it.
    let asker = async |client: &Client| match local {
        true => crate::client::own_terminal(client).await.map(|t| t.id),
        false => None,
    };
    match cmd {
        Cmd::Wrap {
            name,
            labels,
            no_ledger,
            infer_turns,
            worktree,
            argv,
        } => {
            if via.is_some() {
                bail!(
                    "odnu wrap records turns in this machine's repositories, so it needs this machine's server, not --via or --machine"
                );
            }
            crate::wrap::run(crate::wrap::Options {
                session,
                name,
                labels: pairs(&labels)?,
                ledger: !no_ledger,
                infer_turns: infer_turns.then_some(true),
                worktree,
                argv,
            })
            .await
        }
        Cmd::Click { link } => {
            let Some((session, id)) = crate::notify::parse_link(&link) else {
                bail!("{link:?} isn't a link to a terminal");
            };
            crate::click::run(&session, &id).await?;
            Ok(0)
        }
        Cmd::Ui { terminal, clicks } => {
            let client = open().await?;
            // The terminal to open on, if it's still there: a notification's may be gone.
            let focus = match terminal {
                Some(id) => match client.call("terminal.get", json!({"id": id})).await {
                    Ok(v) => Some(info(v)?.id),
                    Err(_) => None,
                },
                None => None,
            };
            tui::run(
                client,
                tui::Options {
                    review: false,
                    board: false,
                    focus,
                    clicks,
                    sidebar: true,
                    exit_with_program: false,
                    local,
                    session: session.clone(),
                    via: via.clone(),
                    machines: local,
                },
            )
            .await
        }
        Cmd::Run {
            name,
            cwd,
            labels,
            restart,
            bg,
            size,
            no_ledger,
            infer_turns,
            worktree,
            sandbox,
            argv,
        } => {
            // Until it is, nothing would show the program here, which still ran.
            #[cfg(windows)]
            if !bg && std::io::stdout().is_terminal() && std::io::stdin().is_terminal() {
                bail!(
                    "odnu ui isn't on Windows yet, and odnu run shows the program in it: odnu run --bg starts it, odnu read shows its screen, and odnu send types into it"
                );
            }
            let client = open().await?;
            // An older server would leave the sandbox out and run the agent here.
            if sandbox.is_some() {
                let hello = client.call("hello", json!({"client": "odnu-cli"})).await?;
                let knows = hello["features"]
                    .as_array()
                    .is_some_and(|f| f.iter().any(|x| x == "sandbox"));
                if !knows {
                    bail!(
                        "the server is odnu {}, which can't run an agent in a sandbox: `odnu server stop` stops it, keeping every terminal, and the next odnu command starts this one's",
                        hello["version"].as_str().unwrap_or("?")
                    );
                }
            }
            let cwd = cwd.or_else(|| {
                local
                    .then(|| {
                        std::env::current_dir()
                            .ok()
                            .map(|d| d.display().to_string())
                    })
                    .flatten()
            });
            let (cols, rows) = match size {
                Some(s) => {
                    let (r, c) = s
                        .split_once('x')
                        .ok_or_else(|| anyhow!("--size is ROWSxCOLS, e.g. 30x100"))?;
                    (c.parse::<u16>()?, r.parse::<u16>()?)
                }
                None => ratatui::crossterm::terminal::size().unwrap_or((80, 24)),
            };
            // Not for a program started in the background: that is how scripts and
            // agents start them, and no one there is to answer.
            let just_on = local && !bg && offer_termaxa(&client, &argv, cwd.as_deref()).await;
            let params = json!({
                "argv": argv, "cwd": cwd, "env": local.then(|| std::env::vars().collect::<BTreeMap<_, _>>()),
                "name": name, "labels": pairs(&labels)?, "restart": restart,
                "parent": local.then(parent).flatten(),
                "rows": rows, "cols": cols, "ledger": !no_ledger,
                "infer_turns": infer_turns.then_some(true), "worktree": worktree,
                "sandbox": sandbox,
            });
            let reply = client.call("terminal.run", params).await?;
            let t = info(reply.clone())?;
            for line in started_where(&t, &reply) {
                eprintln!("{line}");
            }
            if let Some(line) = termaxa_said(&reply["termaxa"], just_on) {
                eprintln!("{line}");
            }
            if bg {
                outln!("{at}{}\t{}", t.id, t.name);
                return Ok(0);
            }
            if std::io::stdout().is_terminal() && std::io::stdin().is_terminal() {
                return tui::run(
                    client,
                    tui::Options {
                        review: false,
                        board: false,
                        focus: Some(t.id),
                        clicks: false,
                        sidebar: false,
                        exit_with_program: true,
                        local,
                        session: session.clone(),
                        via: via.clone(),
                        machines: false,
                    },
                )
                .await;
            }
            let done = client
                .call("terminal.wait", json!({"id": t.id, "until": "exit"}))
                .await?;
            let read = client
                .call("terminal.read", json!({"id": t.id, "lines": 100000}))
                .await?;
            outln!("{}", read["text"].as_str().unwrap_or(""));
            Ok(done["terminal"]["exit_code"].as_i64().unwrap_or(1) as i32)
        }
        Cmd::Ls { json, labels, all } => {
            let client = open().await?;
            let params = json!({"labels": pairs(&labels)?, "all": all});
            // With --all here, every machine in the config too, asked at once.
            let others = match all && local {
                true => machines::load().unwrap_or_else(|e| {
                    eprintln!("odnu: {e:#}");
                    Vec::new()
                }),
                false => Vec::new(),
            };
            let asks = [
                ("hello", json!({"client": "odnu-cli"})),
                ("terminal.list", params.clone()),
            ];
            let (hello, list, far) = tokio::join!(
                client.call("hello", json!({"client": "odnu-cli"})),
                client.call("terminal.list", params),
                machines::ask_all(&others, &asks, machines::WAIT)
            );
            let own = hello?["instance"].as_str().map(String::from);
            // Each machine's terminals, as (its name, or None here, and them, their ids
            // NAME:ID), None for a machine that is this one, or why it didn't answer.
            let mut here = list?;
            if let Some(m) = &machine {
                far::rename(m, &mut here);
            }
            let mut lists = vec![(machine.clone(), Ok(Some(here)))];
            for (m, answer) in others.iter().zip(far) {
                let answer = answer.map(|mut v| {
                    if far::is_own(&v[0], own.as_deref()) {
                        return None;
                    }
                    let mut list = v.remove(1);
                    far::rename(&m.name, &mut list);
                    Some(list)
                });
                lists.push((Some(m.name.clone()), answer));
            }
            if json {
                let mut all = Vec::new();
                for (name, list) in lists {
                    match list {
                        Ok(Some(Value::Array(terms))) => {
                            all.extend(terms.into_iter().map(|mut t| {
                                if let Some(name) = &name {
                                    t["machine"] = json!(name);
                                }
                                t
                            }))
                        }
                        Ok(_) => {}
                        Err(why) => {
                            eprintln!("odnu: {}: can't reach it: {why}", name.unwrap_or_default())
                        }
                    }
                }
                outln!("{}", serde_json::to_string_pretty(&all)?);
                return Ok(0);
            }
            // A machine with nothing to list, or no answer, gets a line of its own.
            let mut rows: Vec<(String, Option<TerminalInfo>, String)> = Vec::new();
            for (name, list) in lists {
                match list.and_then(|v| match v {
                    None => Ok(None),
                    Some(v) => serde_json::from_value::<Vec<TerminalInfo>>(v)
                        .map(Some)
                        .map_err(|e| e.to_string()),
                }) {
                    Ok(None) => rows.push((name.unwrap_or_default(), None, "this machine".into())),
                    Ok(Some(terms)) if terms.is_empty() && name.is_some() && all => {
                        rows.push((name.unwrap_or_default(), None, "no terminals".into()))
                    }
                    Ok(Some(terms)) => rows.extend(
                        terms
                            .into_iter()
                            .map(|t| (t.id.clone(), Some(t), String::new())),
                    ),
                    Err(why) => rows.push((
                        name.unwrap_or_default(),
                        None,
                        format!("can't reach it: {why}"),
                    )),
                }
            }
            let w = rows
                .iter()
                .map(|r| r.0.chars().count())
                .max()
                .unwrap_or(0)
                .max(5);
            outln!("{:<w$} {:<16} {:<12} WHAT", "ID", "NAME", "STATUS");
            for (id, t, said) in rows {
                let Some(t) = t else {
                    outln!("{id:<w$} {said}");
                    continue;
                };
                let mut status = if t.restored {
                    "restored".to_string()
                } else {
                    t.summary.clone()
                };
                if t.attention.is_some() {
                    status.push('!');
                }
                if !t.reported && t.life == "running" {
                    status.push('~'); // inferred
                }
                let what = match t.reviewer {
                    true => format!("reviewer · {}", describe(&t)),
                    false => describe(&t),
                };
                outln!(
                    "{id:<w$} {:<16} {:<12} {}",
                    t.name.chars().take(16).collect::<String>(),
                    status,
                    what
                );
            }
            Ok(0)
        }
        Cmd::Machines => {
            let list = machines::load()?;
            if list.is_empty() {
                outln!(
                    "No machines in {}. Add one like this:\n\n[[machine]]\nname = \"box\"\nvia = \"ssh -o BatchMode=yes box odnu connect\"",
                    paths::config_path().display()
                );
                return Ok(0);
            }
            let asks = [
                ("hello", json!({"client": "odnu-cli"})),
                ("terminal.list", json!({})),
            ];
            // This machine's server, if it runs, to know it again among them.
            let own = match Client::connect(&paths::socket_path(&session)).await {
                Ok(c) => c
                    .call("hello", json!({"client": "odnu-cli"}))
                    .await
                    .ok()
                    .and_then(|h| h["instance"].as_str().map(String::from)),
                Err(_) => None,
            };
            let answers = machines::ask_all(&list, &asks, machines::WAIT).await;
            let w = list.iter().map(|m| m.name.len()).max().unwrap_or(0).max(7);
            outln!("{:<w$} ANSWERS", "MACHINE");
            let mut code = 0;
            for (m, answer) in list.iter().zip(answers) {
                let said = match answer {
                    Ok(v) if v[0]["protocol"].as_u64() != Some(proto::PROTOCOL as u64) => {
                        code = 1;
                        format!(
                            "odnu {} there speaks protocol {}, and this one {}: upgrade the older",
                            v[0]["version"].as_str().unwrap_or("?"),
                            v[0]["protocol"],
                            proto::PROTOCOL
                        )
                    }
                    Ok(v) if far::is_own(&v[0], own.as_deref()) => format!(
                        "odnu {}, this machine",
                        v[0]["version"].as_str().unwrap_or("?")
                    ),
                    Ok(v) => {
                        let n = v[1].as_array().map_or(0, Vec::len);
                        format!(
                            "odnu {}, {n} terminal{}",
                            v[0]["version"].as_str().unwrap_or("?"),
                            if n == 1 { "" } else { "s" }
                        )
                    }
                    Err(why) => {
                        code = 1;
                        format!("can't reach it: {why}")
                    }
                };
                outln!("{:<w$} {said}", m.name);
            }
            Ok(code)
        }
        Cmd::Get { id } => {
            let client = open().await?;
            outln!(
                "{}",
                serde_json::to_string_pretty(
                    &client.call("terminal.get", json!({"id": id})).await?
                )?
            );
            Ok(0)
        }
        Cmd::Read { id, lines } => {
            let client = open().await?;
            let r = client
                .call("terminal.read", json!({"id": id, "lines": lines}))
                .await?;
            outln!("{}", r["text"].as_str().unwrap_or(""));
            Ok(0)
        }
        Cmd::Send {
            id,
            text,
            no_enter,
            wait,
            timeout,
        } => {
            let client = open().await?;
            let text = text.join(" ");
            let sent = client
                .call("terminal.send", json!({"id": id, "text": if text.is_empty() { None } else { Some(text) }, "enter": !no_enter}))
                .await?;
            if !wait {
                return Ok(0);
            }
            let params = json!({
                "id": id, "after_turn": sent["turn"], "since_ms": sent["at_ms"],
                "timeout_ms": timeout.map(|s| (s * 1000.0) as u64),
            });
            report_wait(client.call("terminal.wait", params).await?, false)
        }
        Cmd::Keys { id, keys } => {
            let client = open().await?;
            client
                .call("terminal.keys", json!({"id": id, "keys": keys}))
                .await?;
            Ok(0)
        }
        Cmd::Wait {
            id,
            until,
            timeout,
            after_turn,
            json,
        } => {
            let client = open().await?;
            let params = json!({"id": id, "until": until, "after_turn": after_turn, "timeout_ms": timeout.map(|s| (s * 1000.0) as u64)});
            report_wait(client.call("terminal.wait", params).await?, json)
        }
        Cmd::Attach { id } => {
            let client = open().await?;
            let t = info(client.call("terminal.get", json!({"id": id})).await?)?;
            tui::run(
                client,
                tui::Options {
                    review: false,
                    board: false,
                    focus: Some(t.id),
                    clicks: false,
                    sidebar: false,
                    exit_with_program: false,
                    local,
                    session: session.clone(),
                    via: via.clone(),
                    machines: false,
                },
            )
            .await
        }
        Cmd::Kill { id } => simple(open().await?, "terminal.kill", json!({"id": id})).await,
        Cmd::Restart { id } => simple(open().await?, "terminal.restart", json!({"id": id})).await,
        Cmd::Rm { id, force } => {
            let client = open().await?;
            let v = client
                .call("terminal.rm", json!({"id": id, "force": force}))
                .await?;
            let removed = v["worktree"]["removed"] == true;
            let kept = v["worktree"]["kept"].as_str().unwrap_or("").to_string();
            let t = info(v)?;
            outln!("{} {} {}", t.id, t.name, t.summary);
            if let Some(w) = &t.worktree {
                if removed {
                    outln!(
                        "Its worktree and the branch {} are removed, all of it merged: {}",
                        w.branch,
                        w.path
                    );
                } else {
                    let why = match kept.is_empty() {
                        true => String::new(),
                        false => format!(" ({kept})"),
                    };
                    outln!(
                        "Its worktree stays, with all it changed, on the branch {}{why}: {}",
                        w.branch,
                        w.path
                    );
                    outln!(
                        "Once you have what you want from it: git -C {} worktree remove .",
                        sh_word(&w.path)
                    );
                }
            }
            Ok(0)
        }
        Cmd::Merge { id, message } => {
            let client = open().await?;
            let v = client
                .call("terminal.merge", json!({"id": id, "message": message}))
                .await?;
            let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
            if v["committed"] == true {
                outln!(
                    "What {} left uncommitted is committed on {} first.",
                    s("id"),
                    s("branch")
                );
            }
            let files = v["files"].as_u64().unwrap_or(0);
            outln!(
                "{} merged into {} as {}: {} file{}.",
                s("branch"),
                s("into"),
                s("commit"),
                files,
                if files == 1 { "" } else { "s" }
            );
            outln!(
                "Its worktree and branch stay while it works on; odnu rm {} removes them, once merged.",
                s("id")
            );
            Ok(0)
        }
        Cmd::Ack { id } => simple(open().await?, "terminal.ack", json!({"id": id})).await,
        Cmd::Rename { id, name } => {
            simple(
                open().await?,
                "terminal.rename",
                json!({"id": id, "name": name}),
            )
            .await
        }
        Cmd::Label { id, pairs: list } => {
            let mut set = BTreeMap::new();
            let mut unset = Vec::new();
            for (k, v) in pairs(&list)? {
                if v.is_empty() {
                    unset.push(k);
                } else {
                    set.insert(k, v);
                }
            }
            simple(
                open().await?,
                "terminal.label",
                json!({"id": id, "set": set, "unset": unset}),
            )
            .await
        }
        Cmd::Status {
            id,
            source,
            state,
            kind,
            msg,
            title,
            progress,
            record,
            clear,
        } => {
            let client = open().await?;
            if clear {
                let r = client
                    .call(
                        "status.clear",
                        json!({"id": id, "source": source, "record": record}),
                    )
                    .await?;
                outln!("removed {}", r["removed"]);
                return Ok(0);
            }
            let state = state.ok_or_else(|| {
                anyhow!("give a state (idle, working, done, blocked, error) or --clear")
            })?;
            let params = json!({"id": id, "source": source, "state": state, "kind": kind, "msg": msg,
                                "title": title, "progress": progress, "record": record});
            let t = info(client.call("status.report", params).await?)?;
            outln!("{} {}", t.id, t.summary);
            Ok(0)
        }
        Cmd::Turns { id, all, json } => {
            let client = open().await?;
            let params = match &id {
                Some(id) => json!({"id": id}),
                // The turns waiting, and the latest kept and undone: undo and redo stay a
                // command away.
                None => json!({"unreviewed": !all, "kept": proto::RECENT_KEPT,
                               "undone": proto::RECENT_KEPT}),
            };
            // With --all here, every machine's turns in the config too, asked at once.
            let others = match all && id.is_none() && local {
                true => machines::load().unwrap_or_else(|e| {
                    eprintln!("odnu: {e:#}");
                    Vec::new()
                }),
                false => Vec::new(),
            };
            let asks = [
                ("hello", json!({"client": "odnu-cli"})),
                ("turns.list", params.clone()),
            ];
            let (hello, list, far) = tokio::join!(
                client.call("hello", json!({"client": "odnu-cli"})),
                client.call("turns.list", params),
                machines::ask_all(&others, &asks, machines::WAIT)
            );
            let own = hello?["instance"].as_str().map(String::from);
            // Each machine's turns, as (its name, or None here, and them, their
            // terminals NAME:ID), or why it didn't answer. A machine that is this one's
            // are listed already.
            let mut here = list?;
            if let Some(m) = &machine {
                far::rename(m, &mut here);
            }
            let mut lists = vec![(machine.clone(), Ok(here))];
            for (m, answer) in others.iter().zip(far) {
                match answer {
                    Ok(v) if far::is_own(&v[0], own.as_deref()) => {}
                    Ok(mut v) => {
                        let mut list = v.remove(1);
                        far::rename(&m.name, &mut list);
                        lists.push((Some(m.name.clone()), Ok(list)));
                    }
                    Err(why) => lists.push((Some(m.name.clone()), Err(why))),
                }
            }
            if json {
                let mut all = Vec::new();
                for (name, list) in lists {
                    match list {
                        Ok(Value::Array(turns)) => all.extend(turns.into_iter().map(|mut t| {
                            if let Some(name) = &name {
                                t["machine"] = json!(name);
                            }
                            t
                        })),
                        Ok(_) => {}
                        Err(why) => {
                            eprintln!("odnu: {}: can't reach it: {why}", name.unwrap_or_default())
                        }
                    }
                }
                outln!("{}", serde_json::to_string_pretty(&all)?);
                return Ok(0);
            }
            let mut turns: Vec<proto::TurnInfo> = Vec::new();
            let mut unreached: Vec<(String, String)> = Vec::new();
            for (name, list) in lists {
                match list.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string())) {
                    Ok(more) => turns.extend::<Vec<proto::TurnInfo>>(more),
                    Err(why) => unreached.push((name.unwrap_or_default(), why)),
                }
            }
            let w = turns
                .iter()
                .map(|t| t.terminal.chars().count())
                .chain(unreached.iter().map(|(n, _)| n.chars().count()))
                .max()
                .unwrap_or(0)
                .max(4);
            if turns.is_empty() {
                outln!(
                    "{}",
                    if id.is_none() && !all {
                        "nothing waiting for review, and nothing kept or undone yet"
                    } else {
                        "no turns yet"
                    }
                );
            }
            for t in turns {
                let mut what = one_line(&t.summary(), 50);
                if !t.notices.is_empty() {
                    what = format!("⚠{} {what}", t.notices.len());
                }
                outln!(
                    "{:<w$} {:<14} turn {:<3} {:<10} {:>2} files  +{:<4} -{:<4} {}",
                    t.terminal,
                    t.name.chars().take(14).collect::<String>(),
                    // `~`: inferred from typing and quiet, as in `odnu ls`.
                    format!("{}{}", t.turn, if t.inferred { "~" } else { "" }),
                    if t.auto_kept { "auto-kept" } else { &t.review },
                    t.files.len(),
                    t.added,
                    t.removed,
                    what
                );
                // What a review found: the latest note's first line.
                if let Some(n) = t.notes.last() {
                    let more = match t.notes.len() {
                        1 => String::new(),
                        k => format!(" ({k} notes: odnu notes {} {})", t.terminal, t.turn),
                    };
                    let first = n.text.lines().next().unwrap_or("");
                    outln!(
                        "     {} {} · {}: {}{more}",
                        n.mark(),
                        n.word(),
                        n.by,
                        one_line(first, 120)
                    );
                }
                if t.reviewing {
                    outln!("     ⧗ being reviewed");
                }
                // A turn waiting behind one with ⚑ or ✗ in its checkout may be built on it.
                if let Some(a) = &t.after {
                    outln!(
                        "     after {} turn {}, {} {}: this turn may be built on it",
                        a.name,
                        a.turn,
                        proto::verdict_mark(a.verdict.as_deref()),
                        verdict_word(a.verdict.as_deref())
                    );
                }
                // Desktop notifications sent during the turn, e.g. Termaxa refusing a command.
                for n in t.notices.iter().take(3) {
                    outln!("     ⚠ {}", one_line(&n.text(), 200));
                }
                if t.notices.len() > 3 {
                    outln!(
                        "     ⚠ and {} more (odnu turns {} --json)",
                        t.notices.len() - 3,
                        t.terminal
                    );
                }
                // What the agent ran, from its session log: counts, then what failed.
                if !t.ran.is_empty() {
                    let more = match t.ran_more {
                        0 => String::new(),
                        n => format!(" · {n} more"),
                    };
                    outln!("     ran {}{more}", proto::ran_summary(&t.ran));
                    let failed: Vec<_> = t.ran.iter().filter(|r| r.ok == Some(false)).collect();
                    for r in failed.iter().take(3) {
                        outln!("     {}", one_line(&with_error(r), 200));
                    }
                    if failed.len() > 3 {
                        outln!(
                            "     and {} more failed (odnu ran {} {})",
                            failed.len() - 3,
                            t.terminal,
                            t.turn
                        );
                    }
                }
                // What Termaxa did with those calls: the line, then up to three verdicts.
                if let Some(g) = &t.termaxa {
                    outln!("     {}", one_line(&g.summary(), 200));
                    for c in g.calls.iter().take(3) {
                        outln!("       {}", one_line(&c.line(), 200));
                    }
                    if g.calls.len() > 3 {
                        outln!(
                            "       and {} more (odnu ran {} {})",
                            g.calls.len() - 3 + g.more as usize,
                            t.terminal,
                            t.turn
                        );
                    }
                }
                if let Some(e) = &t.error {
                    outln!("     note: {e}");
                }
                for line in t.shared_lines() {
                    outln!("     {}", one_line(&line, 200));
                }
            }
            for (name, why) in unreached {
                outln!("{name:<w$} can't reach it: {why}");
            }
            Ok(0)
        }
        Cmd::Diff { id, turn, path } => {
            let client = open().await?;
            let r = client
                .call("turns.diff", json!({"id": id, "turn": turn, "path": path}))
                .await?;
            out!("{}", r["diff"].as_str().unwrap_or(""));
            if r["truncated"].as_bool() == Some(true) {
                eprintln!("(diff truncated)");
            }
            Ok(0)
        }
        Cmd::Replay { id, out } => {
            let client = open().await?;
            let term = info(client.call("terminal.get", json!({"id": id})).await?)?;
            let list = client.call("turns.list", json!({"id": id})).await?;
            let turns: Vec<proto::TurnInfo> = serde_json::from_value(list)?;
            let mut with = Vec::new();
            for t in turns {
                let changed = t.ended_ms.is_some() && t.head.is_some() && !t.files.is_empty();
                let diff = match changed {
                    true => client
                        .call("turns.diff", json!({"id": id, "turn": t.turn}))
                        .await
                        .ok()
                        .map(|r| {
                            (
                                r["diff"].as_str().unwrap_or("").to_string(),
                                r["truncated"].as_bool() == Some(true),
                            )
                        }),
                    false => None,
                };
                with.push((t, diff));
            }
            let html = crate::replay::page(&term, &with, proto::now_ms());
            match out.as_deref() {
                Some("-") => out!("{html}"),
                _ => {
                    let path = out.unwrap_or_else(|| crate::replay::file_name(&term));
                    std::fs::write(&path, html).map_err(|e| anyhow!("writing {path}: {e}"))?;
                    outln!("{path}");
                }
            }
            Ok(0)
        }
        Cmd::Ran { id, turn, json } => {
            let client = open().await?;
            let list = client
                .call("turns.list", json!({"id": id, "turn": turn}))
                .await?;
            let turns: Vec<proto::TurnInfo> = serde_json::from_value(list)?;
            // Default: the latest finished turn.
            let found = match turn {
                Some(n) => turns.into_iter().find(|t| t.turn == n),
                None => turns.into_iter().rev().find(|t| t.ended_ms.is_some()),
            };
            let Some(t) = found else {
                return Err(anyhow!(match turn {
                    Some(n) => format!("{id} has no turn {n}"),
                    None => format!("{id} has no finished turns"),
                }));
            };
            if json {
                outln!("{}", serde_json::to_string_pretty(&t.ran)?);
                return Ok(0);
            }
            if t.ran.is_empty() {
                let why = match (&t.log, t.ended_ms) {
                    (_, None) => "still open; its calls are read when it ends",
                    (Some(_), _) => "no tool calls",
                    (None, _) => "no session log found (Odnu reads Claude Code's)",
                };
                outln!("{} turn {}: {why}", t.terminal, t.turn);
                return Ok(0);
            }
            outln!(
                "{} turn {}: ran {}",
                t.terminal,
                t.turn,
                proto::ran_summary(&t.ran)
            );
            for r in &t.ran {
                outln!("  {:>6}  {}", since(r.at_ms, t.started_ms), r.line());
                if let Some(e) = &r.error {
                    outln!("          → {e}");
                }
            }
            if t.ran_more > 0 {
                outln!("  and {} more", t.ran_more);
            }
            if let Some(log) = &t.log {
                outln!("  from {log}");
            }
            if let Some(g) = &t.termaxa {
                for line in g.lines() {
                    outln!("{line}");
                }
            }
            Ok(0)
        }
        Cmd::Note {
            id,
            turn,
            verdict,
            by,
            text,
        } => {
            let text = if text == ["-"] {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                s
            } else {
                text.join(" ")
            };
            let client = open().await?;
            let t = client
                .call(
                    "turns.note",
                    json!({"id": id, "turn": turn, "verdict": verdict, "text": text,
                           "by": by, "from": parent()}),
                )
                .await?;
            let t: proto::TurnInfo = serde_json::from_value(t)?;
            if let Some(n) = t.notes.last() {
                outln!(
                    "{} turn {}: {} {} · {}",
                    t.terminal,
                    t.turn,
                    n.mark(),
                    n.word(),
                    n.by
                );
            }
            Ok(0)
        }
        Cmd::Ask { id, turn, wait } => {
            let client = open().await?;
            let r = client
                .call("turns.ask", json!({"id": id, "turn": turn}))
                .await?;
            let label = r["terminal"].as_str().unwrap_or(&id).to_string();
            let n = r["turn"].as_u64().unwrap_or(0);
            outln!(
                "{label} turn {n}: asked {}",
                r["by"].as_str().unwrap_or("the review command")
            );
            if !wait {
                return Ok(0);
            }
            // The review always ends in a note, an answer or why there was none.
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let list = client
                    .call("turns.list", json!({"id": label, "turn": n}))
                    .await?;
                let turns: Vec<proto::TurnInfo> = serde_json::from_value(list)?;
                let Some(t) = turns.into_iter().next() else {
                    return Err(anyhow!("{label} turn {n} is gone"));
                };
                if t.reviewing {
                    continue;
                }
                if let Some(note) = t.notes.last() {
                    outln!("{} {} · {}", note.mark(), note.word(), note.by);
                    for line in note.text.lines() {
                        outln!("  {line}");
                    }
                }
                return Ok(0);
            }
        }
        Cmd::Show { id, turn } => {
            let client = open().await?;
            let list = client
                .call("turns.list", json!({"id": id, "turn": turn}))
                .await?;
            let turns: Vec<proto::TurnInfo> = serde_json::from_value(list)?;
            let found = match turn {
                Some(n) => turns.into_iter().find(|t| t.turn == n),
                None => turns.into_iter().rev().find(|t| t.ended_ms.is_some()),
            };
            let Some(t) = found else {
                return Err(anyhow!(match turn {
                    Some(n) => format!("{id} has no turn {n}"),
                    None => format!("{id} has no finished turns"),
                }));
            };
            let diff = match client
                .call("turns.diff", json!({"id": t.terminal, "turn": t.turn}))
                .await
            {
                Ok(v) => v["diff"].as_str().unwrap_or("").to_string(),
                Err(e) => format!("(no diff: {e:#})\n"),
            };
            out!("{}", crate::review::turn_text(&t, &diff));
            Ok(0)
        }
        Cmd::Termaxa { action } => {
            let client = open().await?;
            let cwd = local
                .then(|| {
                    std::env::current_dir()
                        .ok()
                        .map(|d| d.display().to_string())
                })
                .flatten();
            let env: Vec<(String, String)> = std::env::vars().collect();
            let params = |more: Value| {
                let mut p = json!({"cwd": cwd, "env": local.then(|| env_map(&env))});
                if let (Some(p), Some(more)) = (p.as_object_mut(), more.as_object()) {
                    p.extend(more.clone());
                }
                p
            };
            let status = client.call("termaxa.status", params(json!({}))).await?;
            let status = match action.as_deref() {
                Some("on") => {
                    if local && !turn_on_termaxa(&status, &env) {
                        return Ok(1);
                    }
                    client
                        .call("termaxa.answer", params(json!({"watch": true})))
                        .await?
                }
                Some("off") => {
                    client
                        .call("termaxa.answer", params(json!({"watch": false})))
                        .await?
                }
                _ => status,
            };
            for line in termaxa_status_lines(&status) {
                outln!("{line}");
            }
            Ok(0)
        }
        Cmd::Reviewer {
            id,
            off,
            start,
            argv,
        } => {
            let client = open().await?;
            if start {
                return start_reviewer(&client, local, argv).await;
            }
            let r = client
                .call("turns.reviewer", json!({"id": id, "off": off}))
                .await?;
            // A server from before reviewers were per project says it of its one.
            let list = match r["reviewers"].as_array() {
                Some(list) => list.clone(),
                None => r["reviewer"]
                    .as_object()
                    .map(|one| {
                        let mut one = Value::Object(one.clone());
                        one["task"] = r["task"].clone();
                        one["waiting"] = r["waiting"].clone();
                        vec![one]
                    })
                    .unwrap_or_default(),
            };
            if list.is_empty() {
                outln!("no reviewer");
                return Ok(0);
            }
            for rv in &list {
                let rid = rv["id"].as_str().unwrap_or("");
                // With more than one, each says its project.
                let project = match rv["project"]["name"].as_str() {
                    Some(p) if list.len() > 1 => format!(" ({p})"),
                    _ => String::new(),
                };
                outln!(
                    "reviewer: {} {rid}{project}",
                    rv["name"].as_str().unwrap_or("")
                );
                if rv["running"] == false {
                    outln!(
                        "not running: turns go on without review; Ctrl-b r or `odnu restart {rid}` starts it again"
                    );
                }
                if let Some(task) = rv["task"].as_object() {
                    let turns: Vec<String> = task["turns"]
                        .as_array()
                        .map(|a| a.iter().map(|n| n.to_string()).collect())
                        .unwrap_or_default();
                    outln!(
                        "reviewing: {} turn{} {}",
                        task["terminal"].as_str().unwrap_or(""),
                        if turns.len() == 1 { "" } else { "s" },
                        turns.join(", ")
                    );
                }
                let waiting: Vec<String> = rv["waiting"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|w| {
                                format!(
                                    "{} turn {}",
                                    w["terminal"].as_str().unwrap_or(""),
                                    w["turn"]
                                )
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if waiting.is_empty() {
                    outln!("waiting: nothing");
                } else {
                    outln!("waiting: {}", waiting.join(", "));
                }
            }
            Ok(0)
        }
        Cmd::Notes { id, turn, json } => {
            let client = open().await?;
            let list = client
                .call("turns.list", json!({"id": id, "turn": turn}))
                .await?;
            let turns: Vec<proto::TurnInfo> = serde_json::from_value(list)?;
            let found = match turn {
                Some(n) => turns.into_iter().find(|t| t.turn == n),
                None => turns.into_iter().rev().find(|t| t.ended_ms.is_some()),
            };
            let Some(t) = found else {
                return Err(anyhow!(match turn {
                    Some(n) => format!("{id} has no turn {n}"),
                    None => format!("{id} has no finished turns"),
                }));
            };
            if json {
                outln!("{}", serde_json::to_string_pretty(&t.notes)?);
                return Ok(0);
            }
            if t.notes.is_empty() {
                outln!("{} turn {}: no notes", t.terminal, t.turn);
                return Ok(0);
            }
            let now = proto::now_ms();
            for n in &t.notes {
                outln!(
                    "{} {} · {} · {}",
                    n.mark(),
                    n.word(),
                    n.by,
                    ago(n.at_ms, now)
                );
                for line in n.text.lines() {
                    outln!("  {line}");
                }
            }
            Ok(0)
        }
        Cmd::Keep { fine: true, .. } => keep_fine(open().await?).await,
        Cmd::Keep { id, turn, .. } => {
            review(
                open().await?,
                &id.unwrap_or_default(),
                turn,
                "keep",
                false,
                None,
            )
            .await
        }
        Cmd::Rewind {
            id,
            turn,
            force,
            dry_run,
        } => {
            let client = open().await?;
            let from = asker(&client).await;
            rewind(client, &id, turn, force, dry_run, from).await
        }
        Cmd::Undo { id, turn, force } => {
            let client = open().await?;
            let from = asker(&client).await;
            review(client, &id, turn, "undo", force, from).await
        }
        Cmd::Redo { id, turn, force } => {
            let client = open().await?;
            let from = asker(&client).await;
            review(client, &id, turn, "redo", force, from).await
        }
        cmd @ (Cmd::Review | Cmd::Board) => {
            let client = open().await?;
            tui::run(
                client,
                tui::Options {
                    review: matches!(cmd, Cmd::Review),
                    board: matches!(cmd, Cmd::Board),
                    focus: None,
                    clicks: false,
                    sidebar: true,
                    exit_with_program: false,
                    local,
                    session: session.clone(),
                    via: via.clone(),
                    machines: local,
                },
            )
            .await
        }
        Cmd::Events { labels, all } => {
            let client = open().await?;
            use std::io::Write;
            let mut notes = client.take_notes();
            let subscribe = json!({"labels": pairs(&labels)?});
            // With --all here, every machine in the config too.
            let others = match all && local {
                true => machines::load().unwrap_or_else(|e| {
                    eprintln!("odnu: {e:#}");
                    Vec::new()
                }),
                false => Vec::new(),
            };
            // This machine's server, to know it again among them.
            let own = match others.is_empty() {
                true => None,
                false => client.call("hello", json!({"client": "odnu-cli"})).await?["instance"]
                    .as_str()
                    .map(String::from),
            };
            let snap = client.call("events.subscribe", subscribe.clone()).await?;
            let mut out = std::io::stdout().lock();
            let first =
                json!({"type": "snapshot", "seq": snap["seq"], "terminals": snap["terminals"]});
            if writeln!(out, "{first}").and_then(|_| out.flush()).is_err() {
                return Ok(0); // reader went away
            }
            let follow = far::Follow {
                client: "odnu-cli",
                subscribe,
                own,
            };
            let (far_tx, mut far_rx) = tokio::sync::mpsc::unbounded_channel();
            for m in &others {
                far::reach(m.clone(), Duration::ZERO, follow.clone(), far_tx.clone());
            }
            // For each machine that went away or couldn't be reached: the tries since.
            let mut tries: HashMap<String, u32> = HashMap::new();
            loop {
                let line = tokio::select! {
                    n = notes.recv() => match n {
                        // This machine's server went away.
                        None => return Ok(0),
                        Some(n) => match n.method.as_str() {
                            "event" => n.params.to_string(),
                            "events.resync" => json!({"type": "snapshot", "seq": n.params["seq"], "terminals": n.params["terminals"]}).to_string(),
                            _ => continue,
                        },
                    },
                    Some(ev) = far_rx.recv() => match ev {
                        // Another machine's, its ids NAME:ID, each line saying which.
                        FarEvent::Up { machine, terms, seq, .. } => {
                            tries.remove(&machine);
                            json!({"type": "snapshot", "machine": machine, "seq": seq, "terminals": terms}).to_string()
                        }
                        FarEvent::Note(mut n) => match n.method.as_str() {
                            "event" => {
                                let id = n.params["terminal"]["id"].as_str().unwrap_or("");
                                n.params["machine"] = json!(far::machine_of(id));
                                n.params.to_string()
                            }
                            "events.resync" => json!({"type": "snapshot", "machine": n.params["machine"], "seq": n.params["seq"], "terminals": n.params["terminals"]}).to_string(),
                            _ => continue,
                        },
                        // Said when it goes, and the first time it can't be reached; tried
                        // again as the TUI does.
                        FarEvent::Down { machine, why } => {
                            let first = !tries.contains_key(&machine);
                            let t = tries.entry(machine.clone()).or_insert(0);
                            if let Some(m) = others.iter().find(|m| m.name == machine) {
                                far::reach(m.clone(), far::again_after(*t), follow.clone(), far_tx.clone());
                            }
                            *t += 1;
                            if !first {
                                continue;
                            }
                            json!({"type": "down", "machine": machine, "why": why}).to_string()
                        }
                        // Its terminals are this machine's, here already.
                        FarEvent::Itself { .. } => continue,
                    },
                };
                if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
                    return Ok(0); // reader went away: a pipe consumer exited
                }
            }
        }
        Cmd::Methods => {
            for (m, s) in proto::METHODS {
                outln!("{m:<20} {s}");
            }
            Ok(0)
        }
        Cmd::Phone {
            action,
            url,
            port,
            yes,
        } => {
            if !local && action.is_none() {
                bail!(
                    "`odnu phone` sets up the machine it runs on: run it there, not with --via or --machine"
                );
            }
            if cfg!(windows) && action.is_none() {
                bail!("the phone's page isn't on Windows yet: run Odnu in WSL for it");
            }
            let client = open().await?;
            use crate::phone::setup;
            match action {
                None => {
                    let options = setup::Options {
                        port,
                        url,
                        yes,
                        parent: parent(),
                    };
                    setup::pair(&client, options).await
                }
                Some(PhoneCmd::Ls { json }) => setup::ls(&client, json).await,
                Some(PhoneCmd::Unpair { phone, all }) => setup::unpair(&client, phone, all).await,
                Some(PhoneCmd::Log { limit, json }) => setup::log(&client, limit, json).await,
                Some(PhoneCmd::Off) => setup::off(&client).await,
            }
        }
        Cmd::Server { action } => match action {
            ServerCmd::Run => {
                let socket = std::env::var_os("ODNU_SERVER_SOCKET")
                    .map(Into::into)
                    .unwrap_or_else(|| paths::socket_path(&session));
                server::run_server(socket).await?;
                Ok(0)
            }
            ServerCmd::Start => {
                let client = Client::connect_or_start(&session).await?;
                let s = client.call("server.status", json!({})).await?;
                outln!(
                    "running: pid {} on {}",
                    s["pid"],
                    s["socket"].as_str().unwrap_or("")
                );
                Ok(0)
            }
            ServerCmd::Autostart { off } => {
                if cfg!(windows) {
                    bail!("odnu server autostart isn't on Windows yet");
                }
                let said = match off {
                    true => crate::autostart::off(&session)?,
                    false => crate::autostart::on(&session)?,
                };
                for line in said {
                    outln!("{line}");
                }
                Ok(0)
            }
            ServerCmd::Stop { kill } => {
                match Client::connect(&paths::socket_path(&session)).await {
                    Ok(client) => {
                        let reply = match client.call("server.stop", json!({"kill": kill})).await {
                            Ok(v) => Some(v),
                            // The server can be gone before its reply arrives: it's stopping either way.
                            Err(e) if e.to_string() == "connection to the server closed" => None,
                            Err(e) => return Err(e),
                        };
                        // Wait for the server to be gone, so "stopped" means stopped.
                        for _ in 0..100 {
                            if crate::ipc::gone(&paths::socket_path(&session)) {
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        }
                        let n = reply
                            .as_ref()
                            .and_then(|v| v["running"].as_u64())
                            .unwrap_or(0);
                        match reply.as_ref().map(|v| v["terminals"].as_str()) {
                            // From before 0.9: it ends its terminals, and doesn't say.
                            Some(None) => outln!(
                                "stopped; its terminals ended too (a server from before 0.9 can't keep them)"
                            ),
                            _ if n == 0 => outln!("stopped"),
                            Some(Some("kept")) => outln!(
                                "stopped; {n} terminal(s) keep running, and the next server takes them over"
                            ),
                            _ => outln!("stopped, and ended {n} terminal(s)"),
                        }
                        Ok(0)
                    }
                    Err(_) => {
                        outln!("not running");
                        Ok(0)
                    }
                }
            }
            ServerCmd::Status => match Client::connect(&paths::socket_path(&session)).await {
                Ok(client) => {
                    outln!(
                        "{}",
                        serde_json::to_string_pretty(
                            &client.call("server.status", json!({})).await?
                        )?
                    );
                    Ok(0)
                }
                Err(_) => {
                    outln!("not running");
                    Ok(3)
                }
            },
        },
        Cmd::Hook { agent } => {
            crate::hook::run(&agent, &session).await;
            Ok(0)
        }
        Cmd::Mcp { review } => {
            crate::mcp::serve(&session, review).await?;
            Ok(0)
        }
        Cmd::Connect => {
            let socket = paths::socket_path(&session);
            let stream = match crate::ipc::connect(&socket).await {
                Ok(s) => s,
                Err(e) if e.is::<crate::ipc::OtherUser>() => return Err(e),
                Err(_) => {
                    crate::client::start_server(&session)?;
                    let mut found = None;
                    for _ in 0..200 {
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                        match crate::ipc::connect(&socket).await {
                            Ok(s) => {
                                found = Some(s);
                                break;
                            }
                            Err(e) if e.is::<crate::ipc::OtherUser>() => return Err(e),
                            Err(_) => {}
                        }
                    }
                    found.ok_or_else(|| anyhow!("the server did not start"))?
                }
            };
            let (mut r, mut w) = crate::ipc::split(stream);
            let up =
                tokio::spawn(async move { tokio::io::copy(&mut tokio::io::stdin(), &mut w).await });
            let mut stdout = tokio::io::stdout();
            let _ = tokio::io::copy(&mut r, &mut stdout).await;
            up.abort();
            Ok(0)
        }
        Cmd::PrintEnv | Cmd::Hold | Cmd::Emit { .. } => unreachable!(),
    }
}

/// Build and print one OSC 7501 report. Validates locally so a typo fails loudly
/// here instead of being silently discarded by the terminal.
pub fn emit(
    state: &str,
    msg: &Option<String>,
    title: &Option<String>,
    app: &Option<String>,
    kind: &Option<String>,
    progress: Option<u8>,
    id: &Option<String>,
) -> i32 {
    use crate::status::{self, Kind, Record, State};
    use std::io::Write;
    let id = id.clone().unwrap_or_default();
    if !id.is_empty() && !status::valid_id(&id) {
        eprintln!("odnu: invalid id {id:?}");
        return 2;
    }
    let bytes = if state == "clear" {
        let mut s = String::from("\x1b]7501;state=clear");
        if !id.is_empty() {
            s.push_str(&format!(":id={id}"));
        }
        s.push_str("\x1b\\");
        s.into_bytes()
    } else {
        let Some(st) = State::parse(state) else {
            eprintln!("odnu: unknown state {state:?} (idle, working, done, blocked, error, clear)");
            return 2;
        };
        for (what, text, max) in [
            ("msg", msg, status::MAX_MSG_DECODED),
            ("title", title, status::MAX_TITLE_DECODED),
        ] {
            if let Some(t) = text
                && (t.len() > max || status::has_control(t))
            {
                eprintln!("odnu: {what} must be one line of at most {max} bytes");
                return 2;
            }
        }
        if let Some(a) = app
            && !status::valid_app(a)
        {
            eprintln!("odnu: app must match [A-Za-z0-9_.+-]{{1,32}}");
            return 2;
        }
        let mut r = Record::new(st);
        r.kind = if st == State::Blocked {
            kind.as_deref().and_then(Kind::parse)
        } else {
            None
        };
        r.progress = if matches!(st, State::Working | State::Blocked) {
            progress.filter(|p| *p <= 100)
        } else {
            None
        };
        r.app = app.clone();
        r.title = title.clone();
        r.msg = msg.clone();
        status::encode(&id, &r)
    };
    // A console on Windows shows an escape sequence as text unless asked to read it.
    #[cfg(windows)]
    crate::sys::read_sequences_out();
    let mut out = std::io::stdout();
    let _ = out.write_all(&bytes).and_then(|_| out.flush());
    0
}

/// A verdict in words: fine, worth a look, a problem.
fn verdict_word(verdict: Option<&str>) -> &'static str {
    proto::NoteInfo {
        verdict: verdict.map(String::from),
        ..Default::default()
    }
    .word()
}

/// Why a turn waits: its verdict, a review on its way, or none yet.
fn why_waiting(t: &proto::TurnInfo) -> String {
    match proto::leading_note(&t.notes).and_then(|n| n.verdict.as_deref()) {
        _ if t.reviewing => "⧗ being reviewed".into(),
        Some(v @ ("look" | "problem")) => {
            format!("{} {}", proto::verdict_mark(Some(v)), verdict_word(Some(v)))
        }
        _ => "no ✓ yet".into(),
    }
}

/// `odnu keep --fine`: what the bulk keep kept, and where each checkout waits.
async fn keep_fine(client: Client) -> Result<i32> {
    let r = client.call("turns.keep_fine", json!({})).await?;
    let kept: Vec<proto::TurnInfo> = serde_json::from_value(r["kept"].clone())?;
    let named = |t: &proto::TurnInfo| format!("{} turn {}", t.name, t.turn);
    match kept.len() {
        0 => outln!(
            "nothing to keep: no turn waiting for review has a ✓ with nothing before it still waiting"
        ),
        n => outln!(
            "kept {n} turn{} the review found fine: {}",
            if n == 1 { "" } else { "s" },
            kept.iter().map(named).collect::<Vec<_>>().join(", ")
        ),
    }
    for w in r["waiting"].as_array().into_iter().flatten() {
        let Ok(t) = serde_json::from_value::<proto::TurnInfo>(w["turn"].clone()) else {
            continue;
        };
        let behind = w["behind"].as_u64().unwrap_or(0);
        outln!(
            "waiting: {} ({}){}",
            named(&t),
            why_waiting(&t),
            match behind {
                0 => String::new(),
                1 => ", and the turn after it".into(),
                n => format!(", and the {n} turns after it"),
            }
        );
    }
    Ok(0)
}

/// `odnu rewind`: a turn and every later one in its checkout, undone newest first.
async fn rewind(
    client: Client,
    id: &str,
    turn: u32,
    force: bool,
    dry: bool,
    from: Option<String>,
) -> Result<i32> {
    let r = client
        .call(
            "turns.rewind",
            json!({"id": id, "turn": turn, "force": force, "dry": dry, "from": from}),
        )
        .await?;
    let names = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| serde_json::from_value::<proto::TurnInfo>(t.clone()).ok())
            .map(|t| format!("{} turn {}", t.name, t.turn))
            .collect()
    };
    if dry {
        match names(&r["turns"]) {
            list if list.is_empty() => outln!("nothing to undo"),
            list => outln!("would undo, newest first: {}", list.join(", ")),
        }
        return Ok(0);
    }
    let undone = names(&r["undone"]);
    if !undone.is_empty() {
        outln!("undid, newest first: {}", undone.join(", "));
        if let Some(b) = r["backup"].as_str() {
            outln!("backup of the files as they were: git restore --source={b} -- <path>");
        }
    }
    let stopped = &r["stopped"];
    if stopped.is_null() {
        if undone.is_empty() {
            outln!("nothing to undo");
        }
        return Ok(0);
    }
    let which = serde_json::from_value::<proto::TurnInfo>(stopped["turn"].clone())
        .map(|t| format!("{} turn {}", t.name, t.turn))
        .unwrap_or_else(|_| "a turn".into());
    let list = |k: &str| {
        stopped[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(e) = stopped["error"].as_str() {
        outln!("stopped at {which}: {e}");
    } else if !list("busy").is_empty() {
        outln!(
            "stopped at {which}: {} working in this checkout. Wait until its turn ends, or use --force.",
            list("busy")
        );
    } else if !list("shared").is_empty() {
        outln!(
            "stopped at {which}: another agent wrote these files too: {}. Use --force to undo anyway (what it wrote is kept in a backup snapshot).",
            list("shared")
        );
    } else {
        outln!(
            "stopped at {which}: these files were edited after it: {}. Use --force to undo anyway (your edits are kept in a backup snapshot).",
            list("conflicts")
        );
    }
    Ok(3)
}

async fn review(
    client: Client,
    id: &str,
    turn: Option<u32>,
    action: &str,
    force: bool,
    from: Option<String>,
) -> Result<i32> {
    let r = client
        .call(
            "turns.review",
            json!({"id": id, "turn": turn, "action": action, "force": force, "from": from}),
        )
        .await?;
    let t: proto::TurnInfo = serde_json::from_value(r["turn"].clone())?;
    let list = |key: &str| {
        r[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    // Each file with the other agents that wrote it: `b.txt (beta)`.
    let whose = |key: &str| {
        r[key]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str())
                    .map(|p| {
                        let others: Vec<&str> = t
                            .files
                            .iter()
                            .find(|f| f.path == p)
                            .map(|f| {
                                f.by.iter()
                                    .filter(|b| **b != t.name)
                                    .map(String::as_str)
                                    .collect()
                            })
                            .unwrap_or_default();
                        match others.is_empty() {
                            true => p.to_string(),
                            false => format!("{p} ({})", others.join(", ")),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
    };
    if r["applied"].as_bool() != Some(true) && !list("busy").is_empty() {
        outln!(
            "{} turn {}: nothing changed. {} working in this checkout: what it writes \
             now could be undone too, and its turn would show the {action} as its own change.",
            t.terminal,
            t.turn,
            match list("busy").contains(", ") {
                true => format!("{} are", list("busy")),
                false => format!("{} is", list("busy")),
            }
        );
        outln!("Wait until its turn ends, or use --force to {action} anyway.");
        return Ok(3);
    }
    if r["applied"].as_bool() != Some(true) && !list("shared").is_empty() {
        outln!(
            "{} turn {}: nothing changed. Another agent wrote these files too: {}",
            t.terminal,
            t.turn,
            whose("shared")
        );
        outln!("Use --force to {action} anyway (what it wrote is kept in a backup snapshot).");
        return Ok(3);
    }
    if r["applied"].as_bool() != Some(true) {
        outln!(
            "{} turn {}: nothing changed. These files were edited after the turn: {}",
            t.terminal,
            t.turn,
            list("conflicts")
        );
        outln!("Use --force to {action} anyway (your edits are kept in a backup snapshot).");
        return Ok(3);
    }
    match action {
        "keep" => outln!("{} turn {} kept", t.terminal, t.turn),
        _ => {
            outln!(
                "{} turn {} {}: restored [{}] deleted [{}]",
                t.terminal,
                t.turn,
                t.review,
                list("restored"),
                list("deleted")
            );
            if !list("skipped").is_empty() {
                outln!("skipped: {}", list("skipped"));
            }
            if !list("left").is_empty() {
                outln!(
                    "left as they are, written by another agent: {}",
                    whose("left")
                );
            }
            if let Some(b) = r["backup"].as_str() {
                outln!("backup of the files as they were: git restore --source={b} -- <path>");
            }
        }
    }
    Ok(0)
}

/// What a reviewer started by `odnu reviewer --start` may run in its copy of the
/// project at `root`, besides reading: the project's own checks, found from the files
/// that say how it is built, and what installs what they need in a fresh worktree.
/// Each is a Claude Code permission pattern for the shell.
fn reviewer_checks(root: &std::path::Path) -> Vec<String> {
    let has = |f: &str| root.join(f).is_file();
    let mut checks: Vec<String> = Vec::new();
    if has("package.json") {
        let scripts: Vec<String> = std::fs::read_to_string(root.join("package.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| {
                v["scripts"]
                    .as_object()
                    .map(|m| m.keys().cloned().collect())
            })
            .unwrap_or_default();
        let (tool, install) = if has("pnpm-lock.yaml") {
            ("pnpm", "pnpm install --frozen-lockfile")
        } else if has("yarn.lock") {
            ("yarn", "yarn install --frozen-lockfile")
        } else if has("bun.lock") || has("bun.lockb") {
            ("bun", "bun install --frozen-lockfile")
        } else if has("package-lock.json") {
            ("npm", "npm ci")
        } else {
            ("npm", "npm install")
        };
        checks.push(install.into());
        // With any arguments (` *` takes none too): one test file, say.
        for script in ["test", "lint", "typecheck", "check", "build"] {
            if scripts.iter().any(|k| k == script) {
                checks.push(match (tool, script) {
                    ("npm", "test") => "npm test *".into(),
                    ("npm" | "bun", _) => format!("{tool} run {script} *"),
                    _ => format!("{tool} {script} *"),
                });
            }
        }
    }
    if has("Cargo.toml") {
        checks.extend(["cargo test *", "cargo clippy *"].map(String::from));
    }
    if has("go.mod") {
        checks.extend(["go test *", "go vet *"].map(String::from));
    }
    if has("pyproject.toml") || has("pytest.ini") || has("setup.py") {
        checks.push("pytest *".into());
    }
    let make_test = std::fs::read_to_string(root.join("Makefile"))
        .is_ok_and(|t| t.lines().any(|l| l.starts_with("test:")));
    if make_test {
        checks.push("make test".into());
    }
    checks
}

/// Claude Code as a reviewer: no project settings or MCP servers of the folder it
/// reads, nothing written, asking nothing, and only the project's `checks` run. It reads
/// a turn and answers with the two tools of `odnu mcp --review`: the shell's rules refuse
/// a command with a backtick or a `$` in double quotes, and a finding has both. `odnu` is
/// how that server is started.
fn reviewer_argv(odnu: &str, checks: &[String]) -> Vec<String> {
    // Always loaded: it has no other tools to search for.
    let server = json!({"command": odnu, "args": ["mcp", "--review"], "alwaysLoad": true});
    let servers = json!({"mcpServers": {"odnu": server}}).to_string();
    let mut argv: Vec<String> = [
        "claude",
        "--setting-sources",
        "user",
        "--strict-mcp-config",
        "--mcp-config",
        &servers,
        "--permission-mode",
        "dontAsk",
        "--disallowedTools",
        "Edit",
        "Write",
        "NotebookEdit",
        "--allowedTools",
        "mcp__odnu__show_turn",
        "mcp__odnu__note_turn",
    ]
    .map(String::from)
    .into();
    argv.extend(checks.iter().map(|c| format!("Bash({c})")));
    argv
}

/// How a program started later finds this very one: by its name when that is what the
/// PATH has, as an upgrade may move it (Homebrew's does), else by its path.
fn own_command() -> String {
    let real = |p: &std::path::Path| crate::sys::real(p).ok();
    let exe = crate::hold::exe();
    let env: Vec<(String, String)> = std::env::vars().collect();
    match crate::termaxa::which("odnu", &env) {
        Some(found) if real(&found).is_some() && real(&found) == real(&exe) => "odnu".into(),
        _ => exe.display().to_string(),
    }
}

/// `odnu reviewer --start`: a reviewer for the project this folder is in, in a
/// worktree of its own, marked as that project's. Claude Code by default (see
/// [`reviewer_argv`]), else the program given.
async fn start_reviewer(client: &Client, local: bool, argv: Vec<String>) -> Result<i32> {
    if !local {
        bail!("--start starts a reviewer for a folder on this machine: run it there");
    }
    let here = std::env::current_dir()?;
    let root = crate::worktree::project_root(&here).ok_or_else(|| {
        anyhow!(
            "{} is in no git repository: a reviewer works in a worktree of the project's",
            here.display()
        )
    })?;
    let root = crate::sys::real(&root).unwrap_or(root);
    let r = client.call("turns.reviewer", json!({})).await?;
    let mine = r["reviewers"].as_array().and_then(|list| {
        list.iter()
            .find(|rv| rv["project"]["root"].as_str() == Some(&root.display().to_string()))
    });
    if let Some(rv) = mine {
        let said = |v: &Value| v.as_str().unwrap_or("").to_string();
        let (id, name) = (said(&rv["id"]), said(&rv["name"]));
        let project = said(&rv["project"]["name"]);
        let stopped = rv["running"] == false;
        if stopped {
            client.call("terminal.restart", json!({"id": id})).await?;
        }
        outln!("{id}\t{name}");
        if stopped {
            eprintln!("{name} {id} had stopped. It is started again, and reviews {project}.");
        } else {
            eprintln!("{name} {id} reviews {project} already");
        }
        return Ok(0);
    }
    let claude = argv.is_empty();
    let checks = reviewer_checks(&root);
    let argv = match claude {
        true => reviewer_argv(&own_command(), &checks),
        false => argv,
    };
    let (cols, rows) = ratatui::crossterm::terminal::size().unwrap_or((120, 40));
    let params = json!({
        "argv": argv, "cwd": root.display().to_string(),
        "env": std::env::vars().collect::<BTreeMap<_, _>>(),
        "name": "reviewer", "parent": parent(), "rows": rows, "cols": cols,
        "worktree": "",
    });
    let reply = client.call("terminal.run", params).await?;
    let t = info(reply.clone())?;
    for line in started_where(&t, &reply) {
        eprintln!("{line}");
    }
    client.call("turns.reviewer", json!({"id": t.id})).await?;
    outln!("{}\t{}", t.id, t.name);
    let project = t
        .project
        .as_ref()
        .map_or("this project", |p| p.name.as_str());
    eprintln!("{} {} reviews {project} now.", t.name, t.id);
    if claude {
        if !checks.is_empty() {
            eprintln!("Besides reading, it may run: {}.", checks.join(", "));
        }
        eprintln!(
            "Claude Code asks a question or two the first time: answer them in its terminal ({}), then it takes turns.",
            t.id
        );
    }
    Ok(0)
}

/// What `odnu run` says about where it started the program: in a worktree of its own,
/// or in a checkout where other agents work too.
pub(crate) fn started_where(t: &TerminalInfo, reply: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(w) = &t.worktree {
        let more = &reply["worktree"];
        if more["created"].as_bool() == Some(true) {
            let from = more["from"].as_str().filter(|f| !f.is_empty());
            let mut line = format!(
                "{} {} works in a worktree of its own: {}, on the new branch {}{}.",
                t.name,
                t.id,
                w.path,
                w.branch,
                from.map(|f| format!(" from {f}")).unwrap_or_default()
            );
            if more["dirty"].as_bool() == Some(true) {
                let repo = more["repo"].as_str().unwrap_or("the checkout");
                line.push_str(&format!(" What isn't committed in {repo} isn't in it."));
            }
            lines.push(line);
        } else {
            lines.push(format!(
                "{} {} works in a worktree made before: {}, on the branch {}.",
                t.name, t.id, w.path, w.branch
            ));
        }
    }
    if let Some(name) = reply["sandbox"].as_str() {
        lines.push(format!(
            "{} {} runs in the Docker Sandbox {name}, which `sbx rm {name}` removes once you're done with it.",
            t.name, t.id
        ));
    }
    let others: Vec<&str> = reply["shares_checkout_with"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !others.is_empty() {
        let place = match t.worktree {
            Some(_) => "this worktree",
            None => "this checkout",
        };
        let (who, verb) = match others.as_slice() {
            [one] => (one.to_string(), "works"),
            [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "work"),
            [] => unreachable!(),
        };
        let fix = match t.worktree {
            Some(_) => "--worktree=NAME with a name of its own gives it a checkout of its own",
            None => "odnu run --worktree gives each agent a checkout of its own",
        };
        lines.push(format!(
            "{who} {verb} in {place} too: what one changes shows in the other's turns, and an undo can take back the other's work. {fix}."
        ));
    }
    lines
}

/// An environment as `terminal.run` and `termaxa.*` take it.
fn env_map(env: &[(String, String)]) -> BTreeMap<String, String> {
    env.iter().cloned().collect()
}

/// The Termaxa offer, made before Odnu starts Claude Code where someone can answer (at
/// a terminal, and not inside an agent's): asked once, the answer kept by the server.
/// Whether Termaxa was turned on just now.
pub(crate) async fn offer_termaxa(client: &Client, argv: &[String], cwd: Option<&str>) -> bool {
    use crate::termaxa;
    if !termaxa::is_claude(argv)
        || !std::io::stdin().is_terminal()
        || !std::io::stderr().is_terminal()
    {
        return false;
    }
    let env: Vec<(String, String)> = std::env::vars().collect();
    let place = json!({"cwd": cwd, "env": env_map(&env), "parent": parent()});
    // A server from before the offer knows nothing of it.
    let Ok(status) = client.call("termaxa.status", place.clone()).await else {
        return false;
    };
    if status["offer"].as_bool() != Some(true) {
        return false;
    }
    let (version, new_enough, install) = termaxa_here(&status, &env);
    eprint!(
        "{}",
        termaxa::offer_text(version.as_deref(), new_enough, install.as_deref())
    );
    loop {
        eprint!("Watch with Termaxa? [y/n] ");
        let mut answer = String::new();
        // No answer (end of input): nothing is kept, and the question comes again.
        if matches!(std::io::stdin().read_line(&mut answer), Ok(0) | Err(_)) {
            eprintln!();
            return false;
        }
        let watch = match answer.trim().to_ascii_lowercase().as_str() {
            "y" | "yes" => true,
            "n" | "no" | "not now" => false,
            _ => {
                eprintln!("Type y or n.");
                continue;
            }
        };
        if watch && !turn_on_termaxa(&status, &env) {
            return false;
        }
        let mut answer = place.clone();
        answer["watch"] = json!(watch);
        if client.call("termaxa.answer", answer).await.is_err() {
            return false;
        }
        if !watch {
            eprintln!("Not now: Odnu won't ask again. `odnu termaxa on` watches later.");
        }
        return watch;
    }
}

/// Termaxa as `termaxa.status` found it: its version, whether it is new enough to
/// watch, and the command that installs it (or brings it up to date) when it isn't.
fn termaxa_here(
    status: &Value,
    env: &[(String, String)],
) -> (Option<String>, bool, Option<Vec<String>>) {
    use crate::termaxa;
    let version = status["installed"]["version"].as_str().map(String::from);
    let new_enough = version
        .as_deref()
        .and_then(termaxa::parse_version)
        .is_some_and(|v| v >= termaxa::MIN);
    let have = status["installed"]["path"]
        .as_str()
        .map(std::path::PathBuf::from);
    let install = (!new_enough)
        .then(|| termaxa::installer(env, have.as_deref()))
        .flatten();
    (version, new_enough, install)
}

/// What Yes (or `odnu termaxa on`) does before the answer is kept: install Termaxa, or
/// bring it up to date, when it isn't new enough to watch. False when that failed.
fn turn_on_termaxa(status: &Value, env: &[(String, String)]) -> bool {
    use crate::termaxa;
    let (_, new_enough, install) = termaxa_here(status, env);
    if new_enough {
        return true;
    }
    let Some(cmd) = install else {
        let which = match status["installed"]["version"].as_str() {
            Some(v) => format!(
                "Termaxa {} or later (the one here is {v})",
                termaxa::show(termaxa::MIN)
            ),
            None => "Termaxa".to_string(),
        };
        eprintln!(
            "Install {which} with Homebrew (brew install termaxa/tap/termaxa) or cargo \
             (cargo install termaxa), or from github.com/termaxa/termaxa/releases: the \
             Claude Code sessions Odnu starts are watched from then on."
        );
        return true;
    };
    eprintln!("Running: {}", cmd.join(" "));
    let ran = std::process::Command::new(&cmd[0]).args(&cmd[1..]).status();
    if ran.is_ok_and(|s| s.success()) {
        return true;
    }
    eprintln!("That didn't install Termaxa, so nothing changed. `odnu termaxa on` tries again.");
    false
}

/// What `odnu run` and `odnu wrap` say about Termaxa: why it isn't watching a session
/// it is meant to watch, or, right after the person said yes, that it is.
pub(crate) fn termaxa_said(t: &Value, just_on: bool) -> Option<String> {
    if let Some(why) = t["why"].as_str() {
        return Some(format!(
            "Termaxa isn't watching this session: {why}. `odnu termaxa` says more."
        ));
    }
    if !just_on || t["watching"].as_bool() != Some(true) {
        return None;
    }
    Some(match (t["plugin"].as_bool(), t["hook"].as_str()) {
        (Some(true), _) => "Termaxa's Claude Code plugin watches this session.".to_string(),
        (_, Some(file)) => format!("Termaxa's hook in {file} watches this session."),
        _ => format!(
            "Termaxa {} watches this session, and each Claude Code session Odnu starts from now on.",
            t["version"].as_str().unwrap_or_default()
        ),
    })
}

/// `odnu termaxa`, in words.
fn termaxa_status_lines(status: &Value) -> Vec<String> {
    let installed = &status["installed"];
    let min = status["min"].as_str().unwrap_or("0.23.0");
    let mut lines = vec![match (installed["path"].as_str(), installed["version"].as_str()) {
        (None, _) => "Termaxa isn't installed here (brew install termaxa/tap/termaxa, or cargo install termaxa).".to_string(),
        (Some(path), Some(v)) => {
            let old = crate::termaxa::parse_version(v)
                .zip(crate::termaxa::parse_version(min))
                .is_some_and(|(v, min)| v < min);
            match old {
                true => format!("Termaxa {v} is installed ({path}), and watching needs {min} or later."),
                false => format!("Termaxa {v} is installed: {path}"),
            }
        }
        (Some(path), None) => format!(
            "Termaxa is at {path}, but {}.",
            installed["error"].as_str().unwrap_or("its version can't be read")
        ),
    }];
    lines.push(match status["plugin"].as_bool() {
        Some(true) => {
            "Its Claude Code plugin is on here: it watches every Claude Code session itself.".into()
        }
        _ => "Its Claude Code plugin isn't on here.".into(),
    });
    if let Some(file) = status["hook"].as_str() {
        lines.push(format!(
            "Its hook is in {file}: it watches every Claude Code session here itself."
        ));
    }
    let config = status["set_by"].as_str() == Some("config");
    lines.push(match (status["watch"].as_bool(), config) {
        (Some(true), true) => "Odnu watches the Claude Code sessions it starts: `watch = true` under [termaxa] in the config says so.".into(),
        (Some(false), true) => "Odnu doesn't watch the Claude Code sessions it starts: `watch = false` under [termaxa] in the config says so.".into(),
        (Some(true), false) => "Odnu watches the Claude Code sessions it starts. `odnu termaxa off` stops that.".into(),
        (Some(false), false) => "Odnu doesn't watch the Claude Code sessions it starts. `odnu termaxa on` does.".into(),
        (None, _) => "Odnu hasn't asked yet: it asks the first time it starts Claude Code where you can answer. `odnu termaxa on` watches now.".into(),
    });
    lines
}

/// A path as one word for a shell: quoted when it needs to be.
pub(crate) fn sh_word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:,@%=~".contains(c));
    match plain {
        true => s.to_string(),
        false => format!("'{}'", s.replace('\'', "'\\''")),
    }
}

async fn simple(client: Client, method: &str, params: Value) -> Result<i32> {
    let t = info(client.call(method, params).await?)?;
    outln!("{} {} {}", t.id, t.name, t.summary);
    Ok(0)
}

fn report_wait(v: Value, as_json: bool) -> Result<i32> {
    let reason = v["reason"].as_str().unwrap_or("").to_string();
    if as_json {
        outln!("{}", serde_json::to_string_pretty(&v)?);
    } else if let Ok(t) = serde_json::from_value::<TerminalInfo>(v["terminal"].clone()) {
        outln!("{} {}: {} {}", t.id, reason, t.summary, describe(&t));
    } else {
        outln!("{reason}");
    }
    Ok(if reason == "timeout" { 124 } else { 0 })
}

#[cfg(test)]
mod tests {
    use super::{reviewer_argv, reviewer_checks};
    use std::fs;

    #[test]
    fn a_reviewer_may_run_the_checks_its_project_has() {
        let dir = std::env::temp_dir().join(format!("odnu-checks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        assert!(reviewer_checks(&dir).is_empty());
        // The scripts it has, after what installs what they need.
        fs::write(
            dir.join("package.json"),
            r#"{"scripts": {"test": "vitest run", "lint": "eslint .", "dev": "next dev",
                "build": "next build"}}"#,
        )
        .unwrap();
        assert_eq!(
            reviewer_checks(&dir),
            [
                "npm install",
                "npm test *",
                "npm run lint *",
                "npm run build *"
            ]
        );
        fs::write(dir.join("package-lock.json"), "{}").unwrap();
        assert_eq!(
            reviewer_checks(&dir),
            ["npm ci", "npm test *", "npm run lint *", "npm run build *"]
        );
        fs::write(dir.join("pnpm-lock.yaml"), "").unwrap();
        assert_eq!(
            reviewer_checks(&dir),
            [
                "pnpm install --frozen-lockfile",
                "pnpm test *",
                "pnpm lint *",
                "pnpm build *"
            ]
        );
        for f in ["pnpm-lock.yaml", "package-lock.json", "package.json"] {
            fs::remove_file(dir.join(f)).unwrap();
        }
        fs::write(dir.join("Cargo.toml"), "[package]\n").unwrap();
        fs::write(dir.join("Makefile"), "build:\n\ttrue\ntest:\n\ttrue\n").unwrap();
        assert_eq!(
            reviewer_checks(&dir),
            ["cargo test *", "cargo clippy *", "make test"]
        );
        // Claude Code, reading, writing nothing, asking nothing, and running those.
        let argv = reviewer_argv("odnu", &["npm test *".into()]);
        assert_eq!(argv[0], "claude");
        assert!(
            argv.windows(2)
                .any(|w| w == ["--permission-mode", "dontAsk"])
        );
        assert!(
            argv.windows(4)
                .any(|w| w == ["--disallowedTools", "Edit", "Write", "NotebookEdit"])
        );
        // Odnu's own server and no other, and of it the two tools a reviewer needs.
        let at = argv.iter().position(|a| a == "--mcp-config").unwrap();
        assert_eq!(argv[at - 1], "--strict-mcp-config");
        let servers: serde_json::Value = serde_json::from_str(&argv[at + 1]).unwrap();
        let server = &servers["mcpServers"]["odnu"];
        assert_eq!(server["command"], "odnu");
        assert_eq!(server["args"], serde_json::json!(["mcp", "--review"]));
        assert_eq!(servers["mcpServers"].as_object().unwrap().len(), 1);
        assert_eq!(
            argv[argv.len() - 4..],
            [
                "--allowedTools",
                "mcp__odnu__show_turn",
                "mcp__odnu__note_turn",
                "Bash(npm test *)"
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
