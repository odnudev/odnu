//! `odnu wrap -- PROGRAM` on Windows. Odnu doesn't give a program a terminal of its own
//! there yet, so the wrapper does what it does on Unix when no server can be reached: it
//! runs the program as it would run without Odnu, and says that nothing is recorded.

use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;

/// As on Unix. Only `argv` is used here.
#[allow(dead_code)]
pub struct Options {
    pub session: String,
    pub name: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub ledger: bool,
    pub infer_turns: Option<bool>,
    pub worktree: Option<String>,
    pub argv: Vec<String>,
}

pub async fn run(opts: Options) -> Result<i32> {
    let Some((program, args)) = opts.argv.split_first() else {
        bail!("nothing to run");
    };
    eprintln!(
        "odnu: on Windows, odnu wrap doesn't record {program} yet. It runs as it would without Odnu."
    );
    // Ctrl-C reaches the program, which shares this console; this waits for it to end.
    let _ctrl_c = tokio::signal::windows::ctrl_c()?;
    let status = tokio::process::Command::new(program)
        .args(args)
        .status()
        .await
        .with_context(|| format!("starting {program}"))?;
    Ok(status.code().unwrap_or(1))
}
