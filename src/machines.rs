//! Other machines: `[[machine]]` entries in the config, each a name and the command
//! that reaches that machine's server (`ssh box odnu connect`). The CLI names one with
//! `--machine NAME`, or a terminal on one as `NAME:ID`, and `odnu ls --all` lists every
//! machine's terminals.

use crate::client::{CLOSED, Client, RpcError};
use crate::{paths, supervise};
use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

/// A machine: its name, and a command whose stdin and stdout speak the protocol to
/// its server. Both default to empty, so a mistake in one is the CLI's to report and
/// never stops a server reading the config.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Machine {
    pub name: String,
    pub via: String,
}

/// How long each machine has to answer when they are asked at once.
pub const WAIT: Duration = Duration::from_secs(10);

/// The machines in the config, checked.
pub fn load() -> Result<Vec<Machine>> {
    let path = paths::config_path();
    let config =
        supervise::load_config(&path).with_context(|| format!("reading {}", path.display()))?;
    check(&config.machines).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    Ok(config.machines)
}

pub fn check(list: &[Machine]) -> Result<(), String> {
    for (i, m) in list.iter().enumerate() {
        let fits = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
        if m.name.is_empty() || !m.name.chars().all(fits) {
            return Err(format!(
                "a machine's name is letters, digits, '.', '_' and '-', and {:?} isn't",
                m.name
            ));
        }
        if m.via.trim().is_empty() {
            return Err(format!(
                "the machine {0} has no via, the command that reaches its server: via = \"ssh {0} odnu connect\", say",
                m.name
            ));
        }
        if list[..i].iter().any(|o| o.name == m.name) {
            return Err(format!("two machines are named {}", m.name));
        }
    }
    Ok(())
}

/// The machine named `name`.
pub fn named(list: &[Machine], name: &str) -> Option<Machine> {
    list.iter().find(|m| m.name == name).cloned()
}

/// `NAME:ID` as the machine and the id there, when NAME is one of `list`'s.
pub fn split<'a>(list: &[Machine], id: &'a str) -> Option<(Machine, &'a str)> {
    let (name, rest) = id.split_once(':')?;
    Some((named(list, name)?, rest))
}

/// What a machine answers to each of `calls`, in order, over one connection; or why
/// it doesn't, in a line.
pub async fn ask(
    m: &Machine,
    calls: &[(&str, Value)],
    wait: Duration,
) -> Result<Vec<Value>, String> {
    let client = Client::via_quiet(&m.via)
        .await
        .map_err(|e| format!("{e:#}"))?;
    let answers = tokio::time::timeout(wait, async {
        let mut answers = Vec::new();
        for (method, params) in calls {
            answers.push(client.call(method, params.clone()).await?);
        }
        anyhow::Ok(answers)
    })
    .await;
    match answers {
        Ok(Ok(answers)) => Ok(answers),
        // Its server answered, with an error.
        Ok(Err(e))
            if e.downcast_ref::<RpcError>()
                .is_some_and(|r| r.code != CLOSED) =>
        {
            Err(e.to_string())
        }
        // The command ended first: what it said is why.
        Ok(Err(e)) => Err(client
            .said_at_end(Duration::from_secs(1))
            .await
            .unwrap_or_else(|| format!("{e:#}"))),
        Err(_) => Err(match client.said() {
            Some(said) => format!("no answer in {} s: {said}", wait.as_secs()),
            None => format!("no answer in {} s", wait.as_secs()),
        }),
    }
}

/// Every machine in `list` asked at once, the answers in the same order.
pub async fn ask_all(
    list: &[Machine],
    calls: &[(&'static str, Value)],
    wait: Duration,
) -> Vec<Result<Vec<Value>, String>> {
    let asked: Vec<_> = list
        .iter()
        .cloned()
        .map(|m| {
            let calls = calls.to_vec();
            tokio::spawn(async move { ask(&m, &calls, wait).await })
        })
        .collect();
    let mut answers = Vec::new();
    for a in asked {
        answers.push(a.await.unwrap_or_else(|e| Err(e.to_string())));
    }
    answers
}

#[cfg(test)]
mod tests {
    use super::{Machine, check, split};
    #[cfg(unix)]
    use {
        super::{WAIT, ask_all},
        serde_json::json,
    };

    fn m(name: &str, via: &str) -> Machine {
        Machine {
            name: name.into(),
            via: via.into(),
        }
    }

    #[test]
    fn a_machine_needs_a_plain_name_of_its_own_and_a_via() {
        assert_eq!(
            check(&[m("box", "ssh box odnu connect"), m("lab-2.local", "x")]),
            Ok(())
        );
        assert!(
            check(&[m("my box", "x")])
                .unwrap_err()
                .contains("\"my box\" isn't")
        );
        assert!(
            check(&[m("a:b", "x")])
                .unwrap_err()
                .contains("\"a:b\" isn't")
        );
        assert!(check(&[m("", "x")]).is_err());
        assert_eq!(
            check(&[m("box", " ")]),
            Err("the machine box has no via, the command that reaches its server: via = \"ssh box odnu connect\", say".into())
        );
        assert_eq!(
            check(&[m("box", "a"), m("box", "b")]),
            Err("two machines are named box".into())
        );
        // Read from the config: a mistake there doesn't stop the server reading it.
        let config: crate::supervise::Config = toml::from_str(
            "[[machine]]\nname = \"box\"\n\n[[machine]]\nvia = \"ssh lab odnu connect\"\n",
        )
        .unwrap();
        assert_eq!(
            config.machines,
            [m("box", ""), m("", "ssh lab odnu connect")]
        );
    }

    #[test]
    fn name_colon_id_names_a_terminal_on_a_machine() {
        let list = [m("box", "ssh box odnu connect")];
        assert_eq!(split(&list, "box:t3"), Some((list[0].clone(), "t3")));
        assert_eq!(
            split(&list, "box:claude"),
            Some((list[0].clone(), "claude"))
        );
        assert_eq!(split(&list, "lab:t3"), None, "not a machine");
        assert_eq!(split(&list, "t3"), None);
    }

    #[tokio::test]
    #[cfg(unix)]
    async fn machines_are_asked_at_once_and_one_that_cant_answer_says_why() {
        let list = [
            // A server stand-in that answers hello.
            m(
                "up",
                r#"read line; echo '{"jsonrpc":"2.0","id":1,"result":{"server":"odnu"}}'; exec sleep 5"#,
            ),
            m(
                "down",
                "echo 'ssh: Could not resolve hostname down' >&2; exit 255",
            ),
            m(
                "refuses",
                r#"read line; echo '{"jsonrpc":"2.0","id":1,"error":{"code":-32601,"message":"unknown method"}}'; exec sleep 5"#,
            ),
            m("slow", "echo 'Warning: slow link' >&2; exec sleep 30"),
        ];
        let started = std::time::Instant::now();
        let answers = ask_all(
            &list,
            &[("hello", json!({}))],
            std::time::Duration::from_secs(2),
        )
        .await;
        assert!(started.elapsed() < WAIT, "at once, each with its own wait");
        assert_eq!(answers[0], Ok(vec![json!({"server": "odnu"})]));
        assert_eq!(
            answers[1],
            Err("ssh: Could not resolve hostname down".into())
        );
        assert_eq!(answers[2], Err("unknown method".into()));
        assert_eq!(
            answers[3],
            Err("no answer in 2 s: Warning: slow link".into())
        );
    }
}
