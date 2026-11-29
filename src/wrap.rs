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
//!
//! This terminal answers the program's queries, as it would without corral. The one
//! it may not know, the OSC 7501 status probe, corral answers in its place (see
//! [`Relay`]).
use crate::client::Client;
use crate::{paths, status};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use ratatui::crossterm;
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

pub struct Options {
    pub session: String,
    pub name: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub ledger: bool,
    /// Infer turns from typing and quiet; unset leaves it to the server.
    pub infer_turns: Option<bool>,
    pub argv: Vec<String>,
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// The status probe's answer, in the right place.
///
/// Programs ask whether a terminal takes OSC 7501 the usual way: the probe, then
/// `CSI c`, which every terminal answers. If the probe's answer arrives first, status
/// is supported. The terminal around `corral wrap` answers `CSI c` and every other
/// query, but it may not know OSC 7501, and an answer from corral would arrive after
/// its own. So the probe goes on to it as a `CSI c` of our own, and its answer to that
/// one reaches the program as the probe's answer: in order, and exactly once.
#[derive(Default)]
struct Relay {
    /// One entry per `CSI c` sent on to the outer terminal, oldest first: whether it
    /// stands in for a probe.
    asked: Mutex<VecDeque<bool>>,
}

const PROBES: [&[u8]; 2] = [b"\x1b]7501;?\x07", b"\x1b]7501;?\x1b\\"];
const DA1: [&[u8]; 2] = [b"\x1b[c", b"\x1b[0c"];
/// More `CSI c` than this left unanswered, and the outer terminal isn't answering.
const MAX_ASKED: usize = 64;

impl Relay {
    /// The program's output, as it goes on to the outer terminal. A sequence cut off
    /// at the end of `chunk` waits in `held` for the rest.
    fn outgoing(&self, held: &mut Vec<u8>, chunk: &[u8]) -> Vec<u8> {
        let mut data = std::mem::take(held);
        data.extend_from_slice(chunk);
        let mut out = Vec::with_capacity(data.len());
        let mut asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        let mut i = 0;
        while i < data.len() {
            let rest = &data[i..];
            if rest[0] != 0x1b {
                let n = rest.iter().position(|&b| b == 0x1b).unwrap_or(rest.len());
                out.extend_from_slice(&rest[..n]);
                i += n;
            } else if let Some(p) = PROBES.iter().find(|p| rest.starts_with(p)) {
                out.extend_from_slice(DA1[0]);
                ask(&mut asked, true);
                i += p.len();
            } else if let Some(q) = DA1.iter().find(|q| rest.starts_with(q)) {
                out.extend_from_slice(q);
                ask(&mut asked, false);
                i += q.len();
            } else if PROBES.iter().chain(&DA1).any(|p| p.starts_with(rest)) {
                held.extend_from_slice(rest);
                break;
            } else {
                out.push(0x1b);
                i += 1;
            }
        }
        out
    }

    /// What the outer terminal sends the program: the answer to a `CSI c` that stood
    /// in for a probe becomes the probe's answer. While an answer is expected, one cut
    /// off at the end of `chunk` waits in `held` for the rest. Keys never wait.
    fn incoming(&self, held: &mut Vec<u8>, chunk: &[u8]) -> Vec<u8> {
        let mut data = std::mem::take(held);
        data.extend_from_slice(chunk);
        let mut out = Vec::with_capacity(data.len());
        let mut asked = self.asked.lock().unwrap_or_else(|e| e.into_inner());
        let mut i = 0;
        while i < data.len() {
            let rest = &data[i..];
            match da1_answer(rest) {
                Some(Some(n)) => {
                    if asked.pop_front() == Some(true) {
                        out.extend_from_slice(status::QUERY_REPLY);
                    } else {
                        out.extend_from_slice(&rest[..n]);
                    }
                    i += n;
                }
                Some(None) if !asked.is_empty() => {
                    held.extend_from_slice(rest);
                    break;
                }
                _ => {
                    let n = 1 + rest[1..]
                        .iter()
                        .position(|&b| b == 0x1b)
                        .unwrap_or(rest.len() - 1);
                    out.extend_from_slice(&rest[..n]);
                    i += n;
                }
            }
        }
        out
    }
}

fn ask(asked: &mut VecDeque<bool>, probe: bool) {
    if asked.len() == MAX_ASKED {
        asked.pop_front();
    }
    asked.push_back(probe);
}

/// The answer to `CSI c` that `data` starts with, such as `CSI ? 62 ; 22 c`: its
/// length, `Some(None)` if `data` ends partway through one, or `None`. Keys can't
/// start with `ESC [ ?`, so an Esc pressed on its own is never taken for a start.
fn da1_answer(data: &[u8]) -> Option<Option<usize>> {
    if !data.starts_with(b"\x1b[?") {
        return None;
    }
    match data[3..]
        .iter()
        .take(32)
        .position(|b| !matches!(b, b'0'..=b'9' | b';'))
    {
        Some(n) if data[3 + n] == b'c' => Some(Some(3 + n + 1)),
        Some(_) => None,
        None if data.len() < 3 + 32 => Some(None),
        None => None,
    }
}

/// Whether `fd` has something to read within `ms` milliseconds.
fn readable(fd: i32, ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut p, 1, ms) != 0 }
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
                   "rows": rows, "cols": cols, "ledger": opts.ledger,
                   "infer_turns": opts.infer_turns}),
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
    show_as(&opts.argv[0]);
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

    let relay = Arc::new(Relay::default());

    // What you type, and this terminal's answers: to the program, and to the server
    // for the next turn's prompt.
    {
        let (tx, client, id) = (to_program.clone(), client.clone(), id.clone());
        let relay = relay.clone();
        std::thread::spawn(move || {
            let mut stdin = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
            let mut buf = [0u8; 8192];
            let mut held = Vec::new();
            let deliver = |data: Vec<u8>| {
                if !data.is_empty() {
                    let _ = client.notify("wrap.typed", json!({"id": id, "data": b64(&data)}));
                    let _ = tx.send(data);
                }
            };
            loop {
                // Part of an answer is waiting for the rest. If it doesn't come, pass
                // it on as it is.
                if !held.is_empty() && !readable(0, 100) {
                    deliver(std::mem::take(&mut held));
                    continue;
                }
                match stdin.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => deliver(relay.incoming(&mut held, &buf[..n])),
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
            let mut held = Vec::new();
            let mut recording = true;
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let _ = stdout.write_all(&relay.outgoing(&mut held, &buf[..n]));
                        let _ = stdout.flush();
                        // The server gets the bytes as the program wrote them.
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
            let _ = stdout.write_all(&held);
            let _ = stdout.flush();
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

/// Go by the program's name, as far as tools that look at this terminal's
/// foreground process can tell. herdr, for one, picks the agent in a pane by that
/// process's name, and would otherwise see `corral`. On Linux this sets the process
/// name (`comm`, at most 15 bytes); the full command line still says `corral wrap`.
fn show_as(program: &str) {
    let name = std::path::Path::new(program)
        .file_name()
        .map(|n| n.as_encoded_bytes().to_vec())
        .unwrap_or_default();
    if !name.is_empty() {
        let _ = std::fs::write("/proc/self/comm", &name[..name.len().min(15)]);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &[u8] = b"\x1b[?62;22c";

    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    #[test]
    fn the_probe_goes_on_as_csi_c_and_that_answer_comes_back_as_the_probes() {
        let r = Relay::default();
        let mut held = Vec::new();
        // Claude Code's first queries: background colour, kitty keyboard, the probe,
        // each followed by CSI c.
        let out = r.outgoing(
            &mut held,
            b"\x1b]11;?\x07\x1b[c\x1b[?u\x1b[c\x1b]7501;?\x07\x1b[c",
        );
        assert_eq!(out, b"\x1b]11;?\x07\x1b[c\x1b[?u\x1b[c\x1b[c\x1b[c");
        // The outer terminal answers the colour and each CSI c, in order.
        let colour: &[u8] = b"\x1b]11;rgb:0000/0000/0000\x1b\\";
        let back = r.incoming(&mut held, &cat(&[colour, ANSWER, ANSWER, ANSWER, ANSWER]));
        assert_eq!(
            back,
            cat(&[colour, ANSWER, ANSWER, status::QUERY_REPLY, ANSWER])
        );
        assert!(held.is_empty());
    }

    #[test]
    fn sequences_cut_off_between_reads_are_put_back_together() {
        let r = Relay::default();
        let mut held = Vec::new();
        assert_eq!(r.outgoing(&mut held, b"hello \x1b]75"), b"hello ");
        assert_eq!(r.outgoing(&mut held, b"01;?\x1b"), b"");
        assert_eq!(r.outgoing(&mut held, b"\\ok"), b"\x1b[cok");
        // Status reports and everything else pass unchanged.
        let other: &[u8] = b"\x1b]7501;state=working\x07\x1b[31mred\x1b[0m\x1b[0c";
        assert_eq!(r.outgoing(&mut held, other), other);
        // Answers cut off too: the probe's, then the program's own CSI c.
        assert_eq!(r.incoming(&mut held, b"x\x1b[?62"), b"x");
        assert_eq!(r.incoming(&mut held, b";22c\x1b[?6"), status::QUERY_REPLY);
        assert_eq!(r.incoming(&mut held, b"2;22cy"), cat(&[ANSWER, b"y"]));
    }

    #[test]
    fn keys_are_never_held_back() {
        let r = Relay::default();
        let mut held = Vec::new();
        r.outgoing(&mut held, b"\x1b]7501;?\x07");
        // An answer is expected, but Esc, a lone ESC [ and an arrow go straight on.
        assert_eq!(r.incoming(&mut held, b"\x1b"), b"\x1b");
        assert_eq!(r.incoming(&mut held, b"\x1b["), b"\x1b[");
        assert_eq!(r.incoming(&mut held, b"\x1b[A"), b"\x1b[A");
        // The kitty keyboard answer starts the same way but isn't an answer to CSI c.
        assert_eq!(r.incoming(&mut held, b"\x1b[?1u"), b"\x1b[?1u");
        assert!(held.is_empty());
        assert_eq!(r.incoming(&mut held, ANSWER), status::QUERY_REPLY);
        // Nothing expected: even a cut-off answer passes as it is.
        assert_eq!(r.incoming(&mut held, b"\x1b[?62"), b"\x1b[?62");
        assert!(held.is_empty());
    }
}
