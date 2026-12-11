//! Supervision: restart policies with backoff, services from config, and the
//! login-shell environment services start with. A service is just a terminal
//! with a restart policy, so it is visible, attachable, and can report status.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    #[default]
    Never,
    OnFailure,
    Always,
}

impl Restart {
    pub fn parse(s: &str) -> Option<Restart> {
        Some(match s {
            "never" | "no" => Restart::Never,
            "on-failure" => Restart::OnFailure,
            "always" => Restart::Always,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Restart::Never => "never",
            Restart::OnFailure => "on-failure",
            Restart::Always => "always",
        }
    }
}

/// Exponential backoff: 1s, 2s, 4s … capped at 60s; a run of 30s or more resets it.
#[derive(Clone, Debug, Default)]
pub struct Backoff {
    failures: u32,
}

pub const BACKOFF_BASE: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(60);
pub const HEALTHY_RUN: Duration = Duration::from_secs(30);

impl Backoff {
    /// Decide whether to restart after an exit, and after how long.
    pub fn next(&mut self, policy: Restart, success: bool, ran_for: Duration) -> Option<Duration> {
        let restart = match policy {
            Restart::Never => false,
            Restart::OnFailure => !success,
            Restart::Always => true,
        };
        if !restart {
            return None;
        }
        if ran_for >= HEALTHY_RUN {
            self.failures = 0;
        }
        let delay = BACKOFF_BASE
            .saturating_mul(1u32 << self.failures.min(6))
            .min(BACKOFF_MAX);
        self.failures = self.failures.saturating_add(1);
        Some(delay)
    }
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct Config {
    /// Default program for new terminals with no argv (else $SHELL, else /bin/sh).
    #[serde(default)]
    pub shell: Vec<String>,
    #[serde(default, rename = "service")]
    pub services: Vec<Service>,
    /// The environment of a terminal started again after the machine restarted:
    /// "login" (the default: the login environment, and nothing written to disk) or
    /// "saved" (its own, kept in a private file, API keys and tokens included).
    #[serde(default)]
    pub restore_env: Option<String>,
    /// `[review]`: the command that gives a second opinion on a turn.
    #[serde(default)]
    pub review: crate::review::ReviewConfig,
    /// `[termaxa]`: whether Termaxa watches the Claude Code sessions Odnu starts.
    #[serde(default)]
    pub termaxa: crate::termaxa::Config,
    /// `[[machine]]`: other machines' servers, for the CLI and the TUI. The server
    /// itself doesn't use them, and a mistake in one never stops it.
    #[serde(default, rename = "machine")]
    pub machines: Vec<crate::machines::Machine>,
    /// `[notify]`: how Odnu tells you a terminal needs you.
    #[serde(default)]
    pub notify: crate::notify::Config,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Service {
    pub name: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default = "always")]
    pub restart: Restart,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

fn always() -> Restart {
    Restart::Always
}

pub fn load_config(path: &std::path::Path) -> anyhow::Result<Config> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(toml::from_str(&text)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

/// The environment a login shell would give, so services find what your
/// terminal finds even when the server was started by launchd or systemd.
/// Falls back to this process's environment.
pub fn login_env() -> Vec<(String, String)> {
    fn capture() -> Option<Vec<(String, String)>> {
        let shell = std::env::var("SHELL").ok().filter(|s| !s.is_empty())?;
        let exe = std::env::current_exe().ok()?;
        let mut child = std::process::Command::new(&shell)
            .arg("-l")
            .arg("-c")
            .arg("exec \"$0\" __print-env")
            .arg(&exe)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait().ok()? {
                Some(_) => break,
                None if std::time::Instant::now() > deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        let mut out = String::new();
        use std::io::Read;
        child.stdout.take()?.read_to_string(&mut out).ok()?;
        let map: BTreeMap<String, String> = serde_json::from_str(out.trim()).ok()?;
        Some(map.into_iter().collect())
    }
    capture().unwrap_or_else(|| std::env::vars().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_caps_and_resets_after_a_healthy_run() {
        let mut b = Backoff::default();
        let quick = Duration::from_millis(10);
        let delays: Vec<_> = (0..8)
            .map(|_| b.next(Restart::Always, false, quick).unwrap().as_secs())
            .collect();
        assert_eq!(delays, vec![1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(
            b.next(Restart::Always, false, HEALTHY_RUN).unwrap(),
            BACKOFF_BASE
        );
    }

    #[test]
    fn policies_decide_whether_to_restart() {
        let mut b = Backoff::default();
        let t = Duration::ZERO;
        assert_eq!(b.next(Restart::Never, false, t), None);
        assert_eq!(b.next(Restart::OnFailure, true, t), None);
        assert!(b.next(Restart::OnFailure, false, t).is_some());
        assert!(b.next(Restart::Always, true, t).is_some());
    }

    #[test]
    fn config_parses_services() {
        let cfg: Config = toml::from_str(
            r#"
            shell = ["zsh"]
            [[service]]
            name = "watch"
            argv = ["termaxa", "log", "--follow"]
            cwd = "~/code/app"
            [[service]]
            name = "once"
            argv = ["true"]
            restart = "on-failure"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.shell, vec!["zsh"]);
        assert_eq!(
            cfg.services[0].restart,
            Restart::Always,
            "services restart by default"
        );
        assert_eq!(cfg.services[1].restart, Restart::OnFailure);
    }
}
