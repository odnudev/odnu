//! The other machines in the config, followed: one connection to each machine's
//! server, for as long as the TUI, `odnu events --all` or the server's notifications
//! want it. Their terminals join this machine's, named `NAME:ID` (`box:t3`) wherever
//! an id appears in what their servers send, and a call about one goes to its machine
//! with the id it has there.

use crate::client::{Client, Note};
use crate::machines::Machine;
use crate::proto::TerminalInfo;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;

/// What happens with the other machines, as whoever follows them hears of it.
pub enum FarEvent {
    /// A machine's server answered: the connection to it, and its terminals as of
    /// event `seq` there.
    Up {
        machine: String,
        client: Arc<Client>,
        terms: Vec<TerminalInfo>,
        seq: u64,
    },
    /// What a machine's server sent, its ids named `NAME:ID`.
    Note(Note),
    /// A machine couldn't be reached, or its connection ended: why, in a line.
    Down { machine: String, why: String },
    /// The machine's server is this machine's own, listed as another (a config shared
    /// between machines): not followed, since its terminals are here already.
    Itself { machine: String },
}

/// What a connection to a machine is for.
#[derive(Clone)]
pub struct Follow {
    /// The name it greets the machine's server with, as `hello`'s `client`.
    pub client: &'static str,
    /// `events.subscribe`'s params there: which terminals.
    pub subscribe: Value,
    /// This machine's own server's `instance`, to know it again under another name.
    pub own: Option<String>,
}

/// How long a machine has to answer, each time it is reached.
const WAIT: Duration = Duration::from_secs(10);

/// Whether `s` is a terminal id as a server gives it: `t` and a number.
fn is_id(s: &str) -> bool {
    s.strip_prefix('t')
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The machine a terminal is on, and its id there: None for this machine's.
pub fn split(id: &str) -> Option<(&str, &str)> {
    id.split_once(':').filter(|(_, rest)| is_id(rest))
}

/// The machine a terminal is on, if not this one.
pub fn machine_of(id: &str) -> Option<&str> {
    split(id).map(|(m, _)| m)
}

/// What machine `m`'s server sent, with each terminal id in it named `m:ID`: the
/// `id`, `parent` and `terminal` fields that hold one, at any depth.
pub fn rename(m: &str, v: &mut Value) {
    match v {
        Value::Object(map) => {
            for (k, x) in map.iter_mut() {
                match x {
                    Value::String(s)
                        if matches!(k.as_str(), "id" | "parent" | "terminal") && is_id(s) =>
                    {
                        *s = format!("{m}:{s}");
                    }
                    _ => rename(m, x),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|x| rename(m, x)),
        _ => {}
    }
}

/// Reach machine `m` after `after`, and keep the connection while it lasts: `Up` with
/// its terminals, then each thing its server sends, then `Down` once it ends. `Down`
/// alone when it can't be reached, and `Itself` alone when it is this machine.
pub fn reach(m: Machine, after: Duration, follow: Follow, tx: UnboundedSender<FarEvent>) {
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let machine = m.name.clone();
        let client = match Client::via_quiet(&m.via).await {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(FarEvent::Down {
                    machine,
                    why: format!("{e:#}"),
                });
                return;
            }
        };
        let mut notes = client.take_notes();
        let (terms, seq) = match tokio::time::timeout(WAIT, greet(&client, &machine, &follow)).await
        {
            Ok(Ok(Greeted::Terms { terms, seq })) => (terms, seq),
            Ok(Ok(Greeted::Itself)) => {
                let _ = tx.send(FarEvent::Itself { machine });
                return;
            }
            Ok(Err(e)) => {
                let why = client
                    .said_at_end(Duration::from_secs(1))
                    .await
                    .unwrap_or(e);
                let _ = tx.send(FarEvent::Down { machine, why });
                return;
            }
            Err(_) => {
                let why = match client.said() {
                    Some(said) => format!("no answer in {} s: {said}", WAIT.as_secs()),
                    None => format!("no answer in {} s", WAIT.as_secs()),
                };
                let _ = tx.send(FarEvent::Down { machine, why });
                return;
            }
        };
        let client = Arc::new(client);
        let up = FarEvent::Up {
            machine: machine.clone(),
            client: client.clone(),
            terms,
            seq,
        };
        if tx.send(up).is_err() {
            return;
        }
        while let Some(mut note) = notes.recv().await {
            rename(&machine, &mut note.params);
            // A resync replaces this machine's terminals, not every one.
            if note.method == "events.resync" {
                note.params["machine"] = json!(machine);
            }
            if tx.send(FarEvent::Note(note)).is_err() {
                return;
            }
        }
        let why = client
            .said_at_end(Duration::from_secs(1))
            .await
            .unwrap_or_else(|| "its connection closed".into());
        let _ = tx.send(FarEvent::Down { machine, why });
    });
}

/// What a machine's server said to a greeting.
enum Greeted {
    /// Its terminals, named, as of event `seq` there.
    Terms { terms: Vec<TerminalInfo>, seq: u64 },
    /// It is this machine's own server.
    Itself,
}

/// Greet machine `machine`'s server and take its terminals, named.
async fn greet(client: &Client, machine: &str, follow: &Follow) -> Result<Greeted, String> {
    let hello = client
        .call("hello", json!({"client": follow.client}))
        .await
        .map_err(|e| format!("{e:#}"))?;
    if hello["protocol"].as_u64() != Some(crate::proto::PROTOCOL as u64) {
        return Err(format!(
            "odnu {} there speaks protocol {}, and this one {}: upgrade the older",
            hello["version"].as_str().unwrap_or("?"),
            hello["protocol"],
            crate::proto::PROTOCOL
        ));
    }
    if is_own(&hello, follow.own.as_deref()) {
        return Ok(Greeted::Itself);
    }
    let mut snap = client
        .call("events.subscribe", follow.subscribe.clone())
        .await
        .map_err(|e| format!("{e:#}"))?;
    rename(machine, &mut snap["terminals"]);
    let seq = snap["seq"].as_u64().unwrap_or(0);
    let terms = serde_json::from_value(snap["terminals"].take()).map_err(|e| e.to_string())?;
    Ok(Greeted::Terms { terms, seq })
}

/// Whether a server's `hello` is this machine's own server's, whose `instance` is
/// `own`. A server from before Odnu 0.21 says none, and is taken as another.
pub fn is_own(hello: &Value, own: Option<&str>) -> bool {
    own.is_some_and(|own| hello["instance"].as_str() == Some(own))
}

/// How long to wait before reaching a machine again, after `tries` that failed:
/// 15 s, doubling, at most 5 minutes.
pub fn again_after(tries: u32) -> Duration {
    Duration::from_secs(15u64.saturating_mul(1 << tries.min(5)).min(300))
}

#[cfg(test)]
mod tests {
    use super::{again_after, machine_of, rename, split};
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn a_terminal_on_another_machine_is_named_name_colon_id() {
        assert_eq!(split("box:t3"), Some(("box", "t3")));
        assert_eq!(split("t3"), None);
        assert_eq!(split("box:claude"), None, "names aren't ids");
        assert_eq!(machine_of("lab-2:t10"), Some("lab-2"));
        assert_eq!(machine_of("t10"), None);
    }

    #[test]
    fn every_terminal_id_a_machine_sends_is_named_and_nothing_else() {
        let mut v = json!({
            "id": "t3",
            "parent": "t1",
            "name": "t9",
            "records": [{"id": "root", "msg": "t4"}],
            "terminal": {"id": "t5", "worktree": {"path": "/x", "branch": "odnu/t5"}},
            "turns": [{"terminal": "t6", "turn": 2, "ran": [{"id": "call_1"}]}],
            "data": "dDM=",
        });
        rename("box", &mut v);
        assert_eq!(
            v,
            json!({
                "id": "box:t3",
                "parent": "box:t1",
                "name": "t9",
                "records": [{"id": "root", "msg": "t4"}],
                "terminal": {"id": "box:t5", "worktree": {"path": "/x", "branch": "odnu/t5"}},
                "turns": [{"terminal": "box:t6", "turn": 2, "ran": [{"id": "call_1"}]}],
                "data": "dDM=",
            })
        );
    }

    #[test]
    fn a_machine_that_cant_be_reached_is_tried_again_less_and_less_often() {
        assert_eq!(again_after(0), Duration::from_secs(15));
        assert_eq!(again_after(1), Duration::from_secs(30));
        assert_eq!(again_after(4), Duration::from_secs(240));
        assert_eq!(again_after(9), Duration::from_secs(300));
    }
}
