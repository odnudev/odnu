//! `odnu wrap -- PROGRAM`: run a program in this terminal (a tmux or herdr pane,
//! any window) while Odnu records it like one of its own terminals: status,
//! attention, and its turns in the ledger.
//!
//! The program gets a PTY of its own. Every byte it writes reaches this terminal
//! unchanged, and a copy goes to the server; what you type reaches the program and
//! the server. Input sent through Odnu (`odnu send`, the TUI) comes back from
//! the server. Odnu never stands in the program's way: if no server can be
//! reached, or this already is one of its terminals, the program just runs. If the
//! server goes away mid-run (a restart, an upgrade, a crash), the program carries on,
//! and the wrapper comes back to the next server, starting it if need be: the same
//! terminal, its turns, and what the program printed in between. Only a server
//! stopped with `--kill` lets it go for good.
//!
//! This terminal answers the program's queries, as it would without Odnu. The one
//! it may not know, the OSC 7501 status probe, Odnu answers in its place (see
//! [`Relay`]).
use crate::client::Client;
use crate::{paths, status};
use anyhow::{Result, anyhow, bail};
use base64::Engine;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use ratatui::crossterm;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::signal::unix::{SignalKind, signal};

/// The wrapper's way to the server. It comes back after the server restarts: the next
/// server gets the same terminal (`resume`), and what the program printed meanwhile.
#[derive(Default)]
struct Line {
    client: Mutex<Option<Arc<Client>>>,
    id: Mutex<String>,
    /// The run the terminal is (its turns are saved under it), to come back as.
    session: Mutex<Option<String>>,
    /// What the program printed while no server was there: the newest `GAP_MAX` bytes.
    gap: Mutex<VecDeque<u8>>,
}

/// Output kept while no server is there, as a holder keeps it.
const GAP_MAX: usize = crate::hold::HOLD_MAX;

impl Line {
    fn client(&self) -> Option<Arc<Client>> {
        self.client.lock().unwrap().clone()
    }

    fn id(&self) -> String {
        self.id.lock().unwrap().clone()
    }

    fn notify(&self, method: &str, params: serde_json::Value) {
        if let Some(c) = self.client() {
            let _ = c.notify(method, params);
        }
    }

    /// The program's output: to the server, or kept for the next one. Deciding under
    /// the gap's lock keeps the order when a server comes back.
    fn output(&self, data: &[u8]) {
        let mut gap = self.gap.lock().unwrap();
        let sent = self.client().is_some_and(|c| {
            c.notify("wrap.output", json!({"id": self.id(), "data": b64(data)}))
                .is_ok()
        });
        if !sent {
            gap.extend(data);
            let over = gap.len().saturating_sub(GAP_MAX);
            gap.drain(..over);
        }
    }

    fn gone(&self) {
        let _gap = self.gap.lock().unwrap();
        *self.client.lock().unwrap() = None;
    }

    /// The server is stopping and leaves its terminals to the next: from here on the
    /// output waits for that one. The server hears so after everything sent before.
    fn pause(&self) {
        let _gap = self.gap.lock().unwrap();
        if let Some(c) = self.client.lock().unwrap().take() {
            let _ = c.notify("wrap.pause", json!({"id": self.id()}));
        }
    }

    /// Open (or reopen) the terminal on `client`: a new one the first time, the same
    /// one after. Then what was kept goes first, and the connection is the line's.
    /// The server's answer: the terminal, and where its program is to start.
    async fn open(
        &self,
        client: Client,
        opts: &Options,
        cwd: &std::path::Path,
        pid: u32,
    ) -> Result<(
        tokio::sync::mpsc::UnboundedReceiver<crate::client::Note>,
        Value,
    )> {
        let (rows, cols) = outer_size();
        let back = self.client().is_none() && !self.id().is_empty();
        // Its worktree is made the first time only: back, it has it, and `cwd` is in it.
        let first = self.id().is_empty();
        let info = client
            .call(
                "wrap.open",
                json!({"argv": opts.argv, "cwd": cwd, "name": opts.name, "labels": opts.labels,
                       "rows": rows, "cols": cols, "ledger": opts.ledger,
                       "infer_turns": opts.infer_turns,
                       "worktree": first.then(|| opts.worktree.clone()).flatten(),
                       "resume": back.then(|| self.id()),
                       "session": back.then(|| self.session.lock().unwrap().clone()).flatten()}),
            )
            .await?;
        *self.id.lock().unwrap() = info["id"].as_str().unwrap_or_default().to_string();
        *self.session.lock().unwrap() = info["session"].as_str().map(String::from);
        let client = Arc::new(client);
        if pid > 0 {
            let _ = client.notify("wrap.started", json!({"id": self.id(), "pid": pid}));
        }
        let notes = client.take_notes();
        let mut gap = self.gap.lock().unwrap();
        if !gap.is_empty() {
            let kept: Vec<u8> = gap.drain(..).collect();
            let _ = client.notify("wrap.output", json!({"id": self.id(), "data": b64(&kept)}));
        }
        *self.client.lock().unwrap() = Some(client);
        Ok((notes, info))
    }
}

pub struct Options {
    pub session: String,
    pub name: Option<String>,
    pub labels: BTreeMap<String, String>,
    pub ledger: bool,
    /// Infer turns from typing and quiet; unset leaves it to the server.
    pub infer_turns: Option<bool>,
    /// A git worktree of its own: its name, or empty for the terminal's.
    pub worktree: Option<String>,
    pub argv: Vec<String>,
}

fn b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(data)
}

/// The status probe's answer, in the right place.
///
/// Programs ask whether a terminal takes OSC 7501 the usual way: the probe, then
/// `CSI c`, which every terminal answers. If the probe's answer arrives first, status
/// is supported. The terminal around `odnu wrap` answers `CSI c` and every other
/// query, but it may not know OSC 7501, and an answer from Odnu would arrive after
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
    let inside = std::env::var_os("ODNU_TERMINAL_ID").is_some()
        && std::env::var_os("ODNU_SOCKET").is_some_and(|s| std::path::Path::new(&s) == socket);
    // A worktree takes the server, which makes it and records the program in it:
    // without one, nothing runs, rather than run in the checkout others share.
    if inside && opts.worktree.is_some() {
        bail!(
            "this is one of Odnu's terminals already: odnu run --worktree starts {} in a worktree of its own",
            opts.argv[0]
        );
    }
    if inside {
        return exec(&opts.argv, None);
    }
    let client = match Client::connect_or_start(&opts.session).await {
        Ok(c) => c,
        Err(e) if opts.worktree.is_some() => {
            bail!("can't reach the odnu server, which makes the worktree ({e:#}): nothing started")
        }
        Err(e) => {
            return exec(
                &opts.argv,
                Some(format!("can't reach the odnu server ({e:#})")),
            );
        }
    };
    let cwd = std::env::current_dir()?;
    let here = cwd.display().to_string();
    let just_on = crate::cli::offer_termaxa(&client, &opts.argv, Some(&here)).await;
    let (rows, cols) = outer_size();
    let line = Arc::new(Line::default());
    let (notes, info) = match line.open(client, &opts, &cwd, 0).await {
        Ok(opened) => opened,
        // Asked for a worktree it couldn't make: nothing runs in the wrong checkout.
        Err(e) if opts.worktree.is_some() => bail!("{e:#}"),
        Err(e) => {
            return exec(&opts.argv, Some(format!("the odnu server refused ({e:#})")));
        }
    };
    let id = line.id();
    // In a worktree of its own, the program starts there, and the wrapper says where.
    let cwd = match (&opts.worktree, info["cwd"].as_str()) {
        (Some(_), Some(at)) => std::path::PathBuf::from(at),
        _ => cwd,
    };
    if opts.worktree.is_some()
        && let Ok(t) = serde_json::from_value::<crate::proto::TerminalInfo>(info.clone())
    {
        for line in crate::cli::started_where(&t, &info) {
            eprintln!("odnu: {line}");
        }
    }
    let argv = match line.client() {
        Some(c) => termaxa_argv(&c, &opts.argv, &cwd, just_on).await,
        None => opts.argv.clone(),
    };

    let pty = native_pty_system()
        .openpty(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| anyhow!("openpty: {e}"))?;
    let mut cmd = CommandBuilder::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.cwd(&cwd);
    cmd.env("ODNU", "1");
    cmd.env("ODNU_SOCKET", &socket);
    cmd.env("ODNU_TERMINAL_ID", &id);
    let mut child = match pty.slave.spawn_command(cmd) {
        Ok(c) => c,
        Err(e) => {
            if let Some(client) = line.client() {
                let _ = client
                    .call("wrap.exit", json!({"id": id, "code": 127}))
                    .await;
            }
            bail!("{}: {e}", opts.argv[0]);
        }
    };
    drop(pty.slave);
    let pid = child.process_id().unwrap_or(0);
    line.notify("wrap.started", json!({"id": id, "pid": pid}));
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
        let (tx, line) = (to_program.clone(), line.clone());
        let relay = relay.clone();
        std::thread::spawn(move || {
            let mut stdin = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
            let mut buf = [0u8; 8192];
            let mut held = Vec::new();
            let deliver = |data: Vec<u8>| {
                if !data.is_empty() {
                    line.notify("wrap.typed", json!({"id": line.id(), "data": b64(&data)}));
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
        let line = line.clone();
        std::thread::spawn(move || {
            let mut stdout = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
            let mut buf = vec![0u8; 64 * 1024];
            let mut held = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let _ = stdout.write_all(&relay.outgoing(&mut held, &buf[..n]));
                        let _ = stdout.flush();
                        // The server gets the bytes as the program wrote them.
                        line.output(&buf[..n]);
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

    let master = Arc::new(Mutex::new(pty.master));
    let ended = Arc::new(AtomicBool::new(false));

    // Input sent through Odnu (odnu send, keys, the TUI). When the server goes, the
    // wrapper comes back to the next one, unless it was stopped with --kill. After a
    // crash, the next server has nothing of this screen: the program draws it again.
    {
        let (tx, line, master) = (to_program.clone(), line.clone(), master.clone());
        let opts = Options {
            session: opts.session.clone(),
            name: opts.name.clone(),
            labels: opts.labels.clone(),
            ledger: opts.ledger,
            infer_turns: opts.infer_turns,
            worktree: opts.worktree.clone(),
            argv: opts.argv.clone(),
        };
        let cwd = cwd.clone();
        tokio::spawn(async move {
            let mut notes = notes;
            let mut kept: Option<bool> = None;
            loop {
                match notes.recv().await {
                    Some(note) if note.method == "wrap.input" => {
                        let data = note.params["data"].as_str().unwrap_or_default();
                        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                            let _ = tx.send(bytes);
                        }
                    }
                    Some(note) if note.method == "server.stopping" => {
                        kept = Some(note.params["terminals"] != "ended");
                        if kept == Some(true) {
                            line.pause();
                        }
                    }
                    Some(_) => {}
                    None => {
                        line.gone();
                        if kept == Some(false) {
                            return;
                        }
                        // Even once the program has ended: the next server should hear
                        // that (the wrapper waits a moment for it, then exits anyway).
                        let mut wait = Duration::from_millis(200);
                        loop {
                            tokio::time::sleep(wait).await;
                            wait = (wait * 2).min(Duration::from_secs(2));
                            let Ok(client) = Client::connect_or_start(&opts.session).await else {
                                continue;
                            };
                            if let Ok((n, _)) = line.open(client, &opts, &cwd, pid).await {
                                notes = n;
                                break;
                            }
                        }
                        if kept.is_none() {
                            let (rows, cols) = outer_size();
                            let m = master.lock().unwrap();
                            let _ = m.resize(PtySize {
                                rows,
                                cols: cols.saturating_sub(1).max(2),
                                pixel_width: 0,
                                pixel_height: 0,
                            });
                            let _ = m.resize(PtySize {
                                rows,
                                cols,
                                pixel_width: 0,
                                pixel_height: 0,
                            });
                        }
                        kept = None;
                    }
                }
            }
        });
    }

    // This terminal resized: so is the program's, and Odnu's copy of its screen.
    {
        let (line, master) = (line.clone(), master.clone());
        tokio::spawn(async move {
            let Ok(mut winch) = signal(SignalKind::window_change()) else {
                return;
            };
            while winch.recv().await.is_some() {
                let (rows, cols) = outer_size();
                let _ = master.lock().unwrap().resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                });
                line.notify(
                    "wrap.resize",
                    json!({"id": line.id(), "rows": rows, "cols": cols}),
                );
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
    ended.store(true, Ordering::SeqCst);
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
    // The server hears how it ended; one that is away right then hears it from the
    // next, if that comes soon.
    let report = async {
        for _ in 0..20 {
            if let Some(client) = line.client() {
                return client
                    .call(
                        "wrap.exit",
                        json!({"id": line.id(), "code": code, "signal": signame}),
                    )
                    .await
                    .is_ok();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    };
    let _ = tokio::time::timeout(Duration::from_secs(3), report).await;
    drop(raw);
    Ok(code.unwrap_or_else(|| 128 + signal_number(signame.as_deref())))
}

/// The command to run: Claude Code with Termaxa's hooks while Odnu has Termaxa watch
/// the sessions it starts, else `argv` as it is.
async fn termaxa_argv(
    client: &Client,
    argv: &[String],
    cwd: &std::path::Path,
    just_on: bool,
) -> Vec<String> {
    if !crate::termaxa::is_claude(argv) {
        return argv.to_vec();
    }
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let Ok(reply) = client
        .call(
            "termaxa.argv",
            json!({"argv": argv, "cwd": cwd, "env": env}),
        )
        .await
    else {
        return argv.to_vec();
    };
    if let Some(line) = crate::cli::termaxa_said(&reply["termaxa"], just_on) {
        eprintln!("odnu: {line}");
    }
    let got: Vec<String> = reply["argv"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|w| w.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    match got.is_empty() {
        true => argv.to_vec(),
        false => got,
    }
}

/// Run the program in place of this process, as if Odnu weren't there.
fn exec(argv: &[String], why: Option<String>) -> Result<i32> {
    use std::os::unix::process::CommandExt;
    if let Some(why) = why {
        eprintln!("odnu: {why}; running {} without recording it", argv[0]);
    }
    let err = std::process::Command::new(&argv[0]).args(&argv[1..]).exec();
    bail!("{}: {err}", argv[0])
}

/// Go by the program's name, as far as tools that look at this terminal's
/// foreground process can tell. herdr, for one, picks the agent in a pane by that
/// process's name, and would otherwise see `odnu`. On Linux this sets the process
/// name (`comm`, at most 15 bytes); the full command line still says `odnu wrap`.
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
