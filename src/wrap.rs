//! `corral wrap -- PROGRAM`: run a program in this terminal (a tmux or herdr pane,
//! any window) while corral records it like one of its own terminals: status,
//! attention, and its turns in the ledger.
//!
//! The program gets a PTY of its own. Every byte it writes reaches this terminal
//! unchanged, and a copy goes to the server; what you type reaches the program and
//! the server. Input sent through corral (`corral send`, the TUI) comes back from
//! the server. corral never stands in the program's way: if no server can be
//! reached, or this already is one of its terminals, the program just runs, and if
//! the server goes away mid-run, recording stops and the program carries on.
use crate::client::Client;
use crate::paths;
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use ratatui::crossterm;
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::sync::Arc;
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

pub struct Options {
    pub session: String,
    pub name: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub ledger: bool,
    pub argv: Vec<String>,
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

pub async fn run(opts: Options) -> Result<i32> {
    let socket = paths::socket_path(&opts.session);
    // Already in one of this server's terminals: it records the program anyway.
    let inside = std::env::var_os("CORRAL_TERMINAL_ID").is_some()
        && std::env::var_os("CORRAL_SOCKET").is_some_and(|s| std::path::Path::new(&s) == socket);
    if inside {
        return exec(&opts.argv, None);
    }
    let client = match Client::connect_or_start(&opts.session).await {
        Ok(c) => Arc::new(c),
        Err(e) => {
            return exec(
                &opts.argv,
                Some(format!("can't reach the corral server ({e:#})")),
            );
        }
    };
    let cwd = std::env::current_dir()?;
    let (rows, cols) = outer_size();
    let opened = client
        .call(
            "wrap.open",
            json!({"argv": opts.argv, "cwd": cwd, "name": opts.name, "labels": opts.labels,
                   "rows": rows, "cols": cols, "ledger": opts.ledger}),
        )
        .await;
    let id = match opened {
        Ok(info) => info["id"].as_str().unwrap_or_default().to_string(),
        Err(e) => {
            return exec(
                &opts.argv,
                Some(format!("the corral server refused ({e:#})")),
            );
        }
    };

    let pty = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| anyhow!("openpty: {e}"))?;
    let mut cmd = CommandBuilder::new(&opts.argv[0]);
    cmd.args(&opts.argv[1..]);
    cmd.cwd(&cwd);
    cmd.env("CORRAL", "1");
    cmd.env("CORRAL_SOCKET", &socket);
    cmd.env("CORRAL_TERMINAL_ID", &id);
    let mut child = match pty.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            let _ = client
                .call("wrap.exit", json!({"id": id, "code": 127}))
                .await;
            bail!("{}: {e}", opts.argv[0]);
        }
    };
    drop(pty.slave);
    let pid = child.process_id().unwrap_or(0);
    let _ = client.notify("wrap.started", json!({"id": id, "pid": pid}));
    let raw = RawMode::enable();

    // Everything bound for the program goes through one writer.
    let mut writer = pty
        .master
        .take_writer()
        .map_err(|e| anyhow!("pty writer: {e}"))?;
    let (to_program, from_all) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        while let Ok(buf) = from_all.recv() {
            if writer.write_all(&buf).and_then(|_| writer.flush()).is_err() {
                break;
            }
        }
    });

    // What you type: to the program, and to the server for the next turn's prompt.
    {
        let (tx, client, id) = (to_program.clone(), client.clone(), id.clone());
        std::thread::spawn(move || {
            let mut stdin = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
            let mut buf = [0u8; 8192];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let _ = tx.send(buf[..n].to_vec());
                        let _ =
                            client.notify("wrap.typed", json!({"id": id, "data": b64(&buf[..n])}));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
    }

    // What the program writes: to this terminal first, then a copy to the server.
    let mut reader = pty
        .master
        .try_clone_reader()
        .map_err(|e| anyhow!("pty reader: {e}"))?;
    let drained = {
        let (client, id) = (client.clone(), id.clone());
        std::thread::spawn(move || {
            let mut stdout = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
            let mut buf = vec![0u8; 64 * 1024];
            let mut recording = true;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let _ = stdout.write_all(&buf[..n]);
                        let _ = stdout.flush();
                        if recording {
                            recording = client
                                .notify("wrap.output", json!({"id": id, "data": b64(&buf[..n])}))
                                .is_ok();
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    // EIO once the program and everything it started has closed the PTY.
                    Err(_) => break,
                }
            }
        })
    };

    // Input sent through corral (corral send, keys, the TUI).
    {
        let mut notes = client.take_notes();
        let tx = to_program.clone();
        tokio::spawn(async move {
            while let Some(note) = notes.recv().await {
                if note.method != "wrap.input" {
                    continue;
                }
                let data = note.params["data"].as_str().unwrap_or_default();
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                    let _ = tx.send(bytes);
                }
            }
        });
    }

    // This terminal resized: so is the program's, and corral's copy of its screen.
    {
        let (client, id, master) = (client.clone(), id.clone(), pty.master);
        tokio::spawn(async move {
            let Ok(mut winch) = signal(SignalKind::window_change()) else {
                return;
            };
            while winch.recv().await.is_some() {
                let (rows, cols) = outer_size();
                let _ = master.resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
                let _ = client.notify("wrap.resize", json!({"id": id, "rows": rows, "cols": cols}));
            }
        });
    }

    // A hangup or termination aimed at the wrapper is meant for the program.
    for kind in [
        SignalKind::hangup(),
        SignalKind::terminate(),
        SignalKind::interrupt(),
    ] {
        let Ok(mut sig) = signal(kind) else { continue };
        let num = kind.as_raw_value();
        tokio::spawn(async move {
            while sig.recv().await.is_some() {
                if pid > 0 {
                    unsafe { libc::kill(-(pid as i32), num) };
                }
            }
        });
    }

    let status = tokio::task::spawn_blocking(move || child.wait()).await??;
    let (code, signame) = match status.signal() {
        Some(s) => (None, Some(s.to_string())),
        None => (Some(status.exit_code() as i32), None),
    };
    // Let the last output through, unless something the program left behind keeps
    // the PTY open.
    let _ = tokio::time::timeout(
        Duration::from_millis(500),
        tokio::task::spawn_blocking(move || drained.join()),
    )
    .await;
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        client.call(
            "wrap.exit",
            json!({"id": id, "code": code, "signal": signame}),
        ),
    )
    .await;
    drop(raw);
    Ok(code.unwrap_or_else(|| 128 + signal_number(signame.as_deref())))
}

/// Run the program in place of this process, as if corral weren't there.
fn exec(argv: &[String], why: Option<String>) -> Result<i32> {
    use std::os::unix::process::CommandExt;
    if let Some(why) = why {
        eprintln!("corral: {why}; running {} without recording it", argv[0]);
    }
    let err = std::process::Command::new(&argv[0]).args(&argv[1..]).exec();
    bail!("{}: {err}", argv[0])
}

/// This terminal's size, or 24x80 when there's no terminal.
fn outer_size() -> (u16, u16) {
    match crossterm::terminal::size() {
        Ok((cols, rows)) if rows > 0 && cols > 0 => (rows, cols),
        _ => (24, 80),
    }
}

/// The number behind a signal's name as `strsignal` gives it, for the exit code.
fn signal_number(name: Option<&str>) -> i32 {
    match name.unwrap_or("") {
        "Hangup" => 1,
        "Interrupt" => 2,
        "Quit" => 3,
        "Aborted" => 6,
        "Killed" => 9,
        "Segmentation fault" => 11,
        "Broken pipe" => 13,
        "Terminated" => 15,
        _ => 1,
    }
}

/// Raw mode for this terminal while the program runs, so every key reaches it.
struct RawMode(bool);

impl RawMode {
    fn enable() -> RawMode {
        let tty = unsafe { libc::isatty(0) == 1 };
        RawMode(tty && crossterm::terminal::enable_raw_mode().is_ok())
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        if self.0 {
            let _ = crossterm::terminal::disable_raw_mode();
        }
    }
}
