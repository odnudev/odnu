//! Holders keep each terminal's program alive while servers come and go.
//!
//! The server starts one holder per program (`odnu __hold`, with the program's spec
//! on stdin). The holder opens the terminal (a PTY), runs the program in it, and
//! listens on a socket of its own. Whichever server connects gets the terminal itself:
//! the PTY's master end, passed over the socket, which the server then reads, writes
//! and resizes directly. The holder only keeps it open, so the program keeps its
//! terminal when a server stops or crashes. While no server is connected, the holder
//! reads the program's output, so the program never blocks on a full terminal, and
//! keeps the last `HOLD_MAX` bytes for the next server. It is the program's parent, so
//! it reports how the program ended, to the server connected then or to the next one,
//! and exits once a server has that.
//!
//! The wire, on the holder's socket (the server connects):
//! - the holder sends one JSON line, `Hello`, with the PTY attached (SCM_RIGHTS), then
//!   `buffered` bytes of output that came while no server was connected;
//! - while connected, it sends `{"exited": {...}}` when the program ends;
//! - the server answers `{"done": true}` once it has that, and the holder exits.
//!
//! A server that goes away (or closes the socket) leaves the holder reading again.
//! A second server that connects while one is connected gets `busy`.
//!
//! Holders are Unix only for now: on Windows, Odnu records agents that run in windows of
//! their own, and starts no programs of its own.

// What only the holder process uses goes unused on Windows.
#![cfg_attr(windows, allow(unused_imports, dead_code))]

use crate::sys::{LinkStream, OwnedFd, RawFd};
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(unix)]
use {
    portable_pty::{CommandBuilder, PtySize, native_pty_system},
    std::os::fd::{AsRawFd, FromRawFd},
    std::os::unix::net::{UnixListener, UnixStream},
};

/// The holder protocol's version, sent first.
pub const VERSION: u32 = 1;
/// Output kept for the next server while none is connected.
pub const HOLD_MAX: usize = 2 * 1024 * 1024;

/// What a holder runs, and how the server describes the terminal.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Spec {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// The program's whole environment.
    pub env: Vec<(String, String)>,
    pub rows: u16,
    pub cols: u16,
    /// Where the holder listens.
    pub socket: PathBuf,
    /// The server's description of the terminal, handed to every server that connects:
    /// enough to take it over if nothing else remembers it.
    #[serde(default)]
    pub meta: Value,
}

/// How the program ended.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Exit {
    pub code: Option<i32>,
    pub signal: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
struct Hello {
    v: u32,
    #[serde(default)]
    busy: bool,
    #[serde(default)]
    pid: u32,
    /// When the program started (ms since the epoch).
    #[serde(default)]
    started_ms: u64,
    #[serde(default)]
    buffered: usize,
    /// Output dropped from the front, because more than `HOLD_MAX` came while no
    /// server was connected.
    #[serde(default)]
    dropped: u64,
    #[serde(default)]
    exited: Option<Exit>,
    #[serde(default)]
    spec: Spec,
}

/// Nothing answers on a holder's socket: the holder is gone, and its socket file is
/// only left over. Any other failure to attach (`busy`, another version) means a
/// holder is still there, so its socket must stay for a server that can attach.
#[derive(Debug)]
pub struct Gone;

impl std::fmt::Display for Gone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the holder is gone")
    }
}

impl std::error::Error for Gone {}

/// A terminal taken over from its holder.
pub struct Held {
    /// The program.
    pub pid: u32,
    /// When it started (ms since the epoch; 0 from a holder that didn't say).
    pub started_ms: u64,
    /// The PTY's master end.
    pub pty: OwnedFd,
    /// Output that came while no server was connected, oldest first.
    pub output: Vec<u8>,
    /// Bytes of it lost from the front.
    pub dropped: u64,
    /// The program ended while no server was connected.
    pub exited: Option<Exit>,
    /// What the holder was started with.
    pub spec: Spec,
    pub link: Link,
}

/// The connection to a holder, kept while the server has its terminal.
pub struct Link {
    stream: LinkStream,
    pending: Vec<u8>,
}

#[cfg(windows)]
impl Link {
    pub fn next(&mut self) -> Option<Value> {
        match self.stream {}
    }

    pub fn done(&self) {
        match self.stream {}
    }

    pub fn handle(&self) -> Option<LinkStream> {
        match self.stream {}
    }
}

#[cfg(unix)]
impl Link {
    /// The holder's next message; None once the connection is gone.
    pub fn next(&mut self) -> Option<Value> {
        loop {
            if let Some(nl) = self.pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.pending.drain(..=nl).collect();
                match serde_json::from_slice(&line[..nl]) {
                    Ok(v) => return Some(v),
                    Err(_) => continue,
                }
            }
            let mut buf = [0u8; 4096];
            match (&self.stream).read(&mut buf) {
                Ok(0) => return None,
                Ok(n) => self.pending.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }

    /// Tell the holder its program's end is recorded: it exits.
    pub fn done(&self) {
        let _ = (&self.stream).write_all(b"{\"done\":true}\n");
    }

    /// Another handle on the same connection, to close it from elsewhere.
    pub fn handle(&self) -> Option<LinkStream> {
        self.stream.try_clone().ok()
    }
}

/// The program Odnu runs as, even after `cargo install` replaced its file: Linux
/// shows a replaced binary as "<path> (deleted)", and the path now holds the new one.
pub fn exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("odnu"));
    let s = exe.to_string_lossy();
    match s.strip_suffix(" (deleted)") {
        Some(path) => PathBuf::from(path),
        None => exe,
    }
}

/// Start a holder for `spec` and wait until it listens on `spec.socket`.
#[cfg(unix)]
pub fn start(spec: &Spec) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(exe());
    cmd.arg("__hold")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().context("starting the holder")?;
    let line = serde_json::to_string(spec)? + "\n";
    child
        .stdin
        .take()
        .context("holder stdin")?
        .write_all(line.as_bytes())?;
    let mut said = String::new();
    child
        .stdout
        .take()
        .context("holder stdout")?
        .read_to_string(&mut said)?;
    // The holder forks and its first half exits once the second listens.
    let _ = child.wait();
    let said = said.trim();
    if said.starts_with("ready") {
        Ok(())
    } else if said.is_empty() {
        bail!("the holder exited without starting {}", spec.argv[0])
    } else {
        bail!("{said}")
    }
}

/// Take a terminal over from the holder listening on `socket`.
#[cfg(unix)]
pub fn attach(socket: &Path) -> Result<Held> {
    let stream = UnixStream::connect(socket)
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::NotFound => {
                anyhow::Error::new(Gone)
            }
            _ => anyhow::Error::new(e),
        })
        .with_context(|| format!("connecting to {}", socket.display()))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut buf = vec![0u8; 64 * 1024];
    let (n, fd) = recv_with_fd(stream.as_raw_fd(), &mut buf)?;
    if n == 0 {
        bail!("the holder closed the connection");
    }
    let mut data = buf[..n].to_vec();
    while !data.contains(&b'\n') {
        let n = (&stream).read(&mut buf)?;
        if n == 0 {
            bail!("the holder closed the connection");
        }
        data.extend_from_slice(&buf[..n]);
    }
    let nl = data.iter().position(|b| *b == b'\n').unwrap();
    let hello: Hello = serde_json::from_slice(&data[..nl]).context("the holder's hello")?;
    if hello.v != VERSION {
        bail!("the holder speaks version {}, not {VERSION}", hello.v);
    }
    if hello.busy {
        bail!("another server has this terminal");
    }
    let pty = fd.ok_or_else(|| anyhow!("the holder sent no terminal"))?;
    let mut rest = data.split_off(nl + 1);
    while rest.len() < hello.buffered {
        let n = (&stream).read(&mut buf)?;
        if n == 0 {
            bail!("the holder closed the connection");
        }
        rest.extend_from_slice(&buf[..n]);
    }
    // Anything after the buffered output is the start of the holder's next message.
    let pending = rest.split_off(hello.buffered);
    stream.set_read_timeout(None)?;
    Ok(Held {
        pid: hello.pid,
        started_ms: hello.started_ms,
        pty,
        output: rest,
        dropped: hello.dropped,
        exited: hello.exited,
        spec: hello.spec,
        link: Link { stream, pending },
    })
}

// ---- the holder process ----------------------------------------------------------

/// `odnu __hold`: read the spec, start the program, and hold its terminal until the
/// program has ended and a server knows it. Prints `ready <pid>` once it listens.
#[cfg(unix)]
pub fn main() -> i32 {
    close_inherited_fds();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return 2;
    }
    let spec: Spec = match serde_json::from_str(&line) {
        Ok(s) => s,
        Err(e) => {
            println!("bad holder spec: {e}");
            return 2;
        }
    };
    if spec.argv.is_empty() {
        println!("nothing to run");
        return 2;
    }
    // Fork, so the server doesn't have to reap the holder: this half reports whether
    // the other started, then exits; the other is nobody's child but init's.
    let (rd, wr) = match pipe() {
        Ok(p) => p,
        Err(e) => {
            println!("pipe: {e}");
            return 1;
        }
    };
    match unsafe { libc::fork() } {
        -1 => {
            println!("fork: {}", std::io::Error::last_os_error());
            1
        }
        0 => {
            drop(rd);
            unsafe { libc::setsid() };
            let mut ready = std::fs::File::from(wr);
            let code = match hold(&spec, &mut ready) {
                Ok(()) => 0,
                Err(e) => {
                    let _ = writeln!(ready, "{e:#}");
                    eprintln!("hold t: {e:#}");
                    1
                }
            };
            unsafe { libc::_exit(code) }
        }
        _ => {
            drop(wr);
            let mut said = String::new();
            let _ = std::fs::File::from(rd).read_to_string(&mut said);
            print!("{said}");
            let _ = std::io::stdout().flush();
            if said.starts_with("ready") { 0 } else { 1 }
        }
    }
}

#[cfg(unix)]
fn hold(spec: &Spec, ready: &mut std::fs::File) -> Result<()> {
    set_name("odnu-hold");
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: spec.rows.max(2),
            cols: spec.cols.max(2),
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| anyhow!("openpty: {e}"))?;
    let mut cmd = CommandBuilder::new(&spec.argv[0]);
    cmd.args(&spec.argv[1..]);
    cmd.cwd(&spec.cwd);
    cmd.env_clear();
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| anyhow!("{}: {e}", spec.argv[0]))?;
    drop(pair.slave);
    let pid = child.process_id().unwrap_or(0);
    let started_ms = crate::proto::now_ms();
    let master = pair
        .master
        .as_raw_fd()
        .ok_or_else(|| anyhow!("the terminal has no file descriptor"))?;
    let _ = std::fs::remove_file(&spec.socket);
    let listener = UnixListener::bind(&spec.socket)
        .with_context(|| format!("listening on {}", spec.socket.display()))?;
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&spec.socket, std::fs::Permissions::from_mode(0o600))?;
    }
    let (exit_rd, exit_wr) = pipe()?;
    std::thread::spawn(move || {
        let exit = match child.wait() {
            Ok(s) => match s.signal() {
                Some(sig) => Exit {
                    code: None,
                    signal: Some(sig.to_string()),
                },
                None => Exit {
                    code: Some(s.exit_code() as i32),
                    signal: None,
                },
            },
            Err(_) => Exit::default(),
        };
        let line = serde_json::to_string(&exit).unwrap_or_default() + "\n";
        let _ = std::fs::File::from(exit_wr).write_all(line.as_bytes());
    });
    writeln!(ready, "ready {pid}")?;
    drop(std::mem::replace(ready, std::fs::File::open("/dev/null")?));
    null_stdio();
    let result = serve(spec, (pid, started_ms), &listener, master, exit_rd);
    let _ = std::fs::remove_file(&spec.socket);
    drop(pair.master);
    result
}

/// What the holder keeps while no server is connected: the newest output, at most
/// `cap` bytes, and how much fell off the front.
#[cfg(unix)]
struct Ring {
    data: VecDeque<u8>,
    cap: usize,
    dropped: u64,
}

#[cfg(unix)]
impl Ring {
    fn new(cap: usize) -> Ring {
        Ring {
            data: VecDeque::new(),
            cap,
            dropped: 0,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.data.extend(bytes);
        let over = self.data.len().saturating_sub(self.cap);
        if over > 0 {
            self.data.drain(..over);
            self.dropped += over as u64;
        }
    }

    fn take(&mut self) -> (Vec<u8>, u64) {
        let out = self.data.drain(..).collect();
        (out, std::mem::take(&mut self.dropped))
    }
}

#[cfg(unix)]
fn serve(
    spec: &Spec,
    (pid, started_ms): (u32, u64),
    listener: &UnixListener,
    master: RawFd,
    exit_rd: OwnedFd,
) -> Result<()> {
    let mut ring = Ring::new(HOLD_MAX);
    let mut server: Option<UnixStream> = None;
    let mut from_server = Vec::new();
    let mut master_open = true;
    let mut exited: Option<Exit> = None;
    let mut exit_text = Vec::new();
    let mut exit_open = true;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let mut fds = vec![poll_in(listener.as_raw_fd())];
        let exit_at = exit_open.then(|| {
            fds.push(poll_in(exit_rd.as_raw_fd()));
            fds.len() - 1
        });
        let master_at = (server.is_none() && master_open).then(|| {
            fds.push(poll_in(master));
            fds.len() - 1
        });
        let server_at = server.as_ref().map(|s| {
            fds.push(poll_in(s.as_raw_fd()));
            fds.len() - 1
        });
        // Once the program has ended, a holder nobody can reach any more (its socket was
        // removed) has nothing left to do; until then it waits for a server.
        let waiting = exited.is_some() && server.is_none();
        let timeout = if waiting { 5000 } else { -1 };
        let n = wait_readable(&mut fds, timeout);
        if n < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(e.into());
        }
        if waiting && !spec.socket.exists() {
            return Ok(());
        }
        let ready = |i: Option<usize>| i.is_some_and(|i| fds[i].revents != 0);
        if ready(exit_at) {
            match read_fd(exit_rd.as_raw_fd(), &mut buf) {
                Ok(0) | Err(_) => exit_open = false,
                Ok(n) => exit_text.extend_from_slice(&buf[..n]),
            }
            if let Some(nl) = exit_text.iter().position(|b| *b == b'\n') {
                exit_open = false;
                let exit: Exit = serde_json::from_slice(&exit_text[..nl]).unwrap_or_default();
                if let Some(s) = &server
                    && send_line(s, &json!({ "exited": exit })).is_err()
                {
                    server = None;
                }
                exited = Some(exit);
            } else if !exit_open {
                exited = Some(Exit::default());
            }
        }
        if ready(master_at) {
            match read_fd(master, &mut buf) {
                Ok(0) | Err(_) => master_open = false,
                Ok(n) => ring.push(&buf[..n]),
            }
        }
        if ready(server_at) {
            let s = server.as_ref().unwrap();
            match read_fd(s.as_raw_fd(), &mut buf) {
                Ok(0) | Err(_) => {
                    // The server went away: hold the program's output for the next one.
                    server = None;
                    from_server.clear();
                }
                Ok(n) => {
                    from_server.extend_from_slice(&buf[..n]);
                    while let Some(nl) = from_server.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = from_server.drain(..=nl).collect();
                        let msg: Value = serde_json::from_slice(&line[..nl]).unwrap_or_default();
                        if msg["done"] == true && exited.is_some() {
                            return Ok(());
                        }
                    }
                }
            }
        }
        if fds[0].revents != 0 {
            let Ok((conn, _)) = listener.accept() else {
                continue;
            };
            // Whoever connects gets the terminal: never another user, even if the
            // folder's permissions are loosened.
            if !matches!(crate::paths::other_user(conn.as_raw_fd()), Ok(None)) {
                continue;
            }
            if server.is_some() {
                let busy = Hello {
                    v: VERSION,
                    busy: true,
                    ..Default::default()
                };
                let _ = send_line(&conn, &serde_json::to_value(busy).unwrap_or_default());
                continue;
            }
            let (output, dropped) = ring.take();
            let hello = Hello {
                v: VERSION,
                busy: false,
                pid,
                started_ms,
                buffered: output.len(),
                dropped,
                exited: exited.clone(),
                spec: spec.clone(),
            };
            let mut line = serde_json::to_vec(&hello)?;
            line.push(b'\n');
            let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));
            if send_with_fd(conn.as_raw_fd(), &line, master).is_ok()
                && (&conn).write_all(&output).is_ok()
            {
                server = Some(conn);
                from_server.clear();
            } else {
                // It went away before it had it all: keep what it didn't get.
                ring.push(&output);
            }
        }
    }
}

// ---- small pieces ------------------------------------------------------------------

#[cfg(unix)]
fn poll_in(fd: RawFd) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// `poll(2)` for reading, as the holder and the server's readers wait on a terminal.
/// macOS's `poll` says it doesn't take devices, and a terminal is one, so there it is
/// `select(2)`, as tmux does there, while every descriptor fits in an `fd_set`.
#[cfg(unix)]
pub fn wait_readable(fds: &mut [libc::pollfd], timeout_ms: libc::c_int) -> libc::c_int {
    #[cfg(target_os = "macos")]
    if fds
        .iter()
        .all(|p| p.fd >= 0 && (p.fd as usize) < libc::FD_SETSIZE)
    {
        let mut set: libc::fd_set = unsafe { std::mem::zeroed() };
        unsafe { libc::FD_ZERO(&mut set) };
        let mut top = 0;
        for p in fds.iter() {
            unsafe { libc::FD_SET(p.fd, &mut set) };
            top = top.max(p.fd);
        }
        let mut tv = libc::timeval {
            tv_sec: (timeout_ms / 1000) as libc::time_t,
            tv_usec: ((timeout_ms % 1000) * 1000) as libc::suseconds_t,
        };
        let wait = if timeout_ms < 0 {
            std::ptr::null_mut()
        } else {
            &mut tv as *mut libc::timeval
        };
        let n = unsafe {
            libc::select(
                top + 1,
                &mut set,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                wait,
            )
        };
        if n >= 0 {
            for p in fds.iter_mut() {
                p.revents = if unsafe { libc::FD_ISSET(p.fd, &set) } {
                    libc::POLLIN
                } else {
                    0
                };
            }
        }
        return n;
    }
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) }
}

#[cfg(unix)]
fn read_fd(fd: RawFd, buf: &mut [u8]) -> std::io::Result<usize> {
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
        if n >= 0 {
            return Ok(n as usize);
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

#[cfg(unix)]
fn send_line(s: &UnixStream, v: &Value) -> std::io::Result<()> {
    let line = v.to_string() + "\n";
    let mut s = s;
    s.write_all(line.as_bytes())
}

/// A pipe whose ends close on exec.
#[cfg(unix)]
pub fn pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let (rd, wr) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    cloexec(fds[0]);
    cloexec(fds[1]);
    Ok((rd, wr))
}

#[cfg(unix)]
fn cloexec(fd: RawFd) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

/// Send `data` with `fd` attached to its first byte.
#[cfg(unix)]
pub fn send_with_fd(sock: RawFd, data: &[u8], fd: RawFd) -> std::io::Result<()> {
    let size = std::mem::size_of::<RawFd>();
    let space = unsafe { libc::CMSG_SPACE(size as u32) } as usize;
    let mut control = vec![0u8; space];
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut libc::c_void,
        iov_len: data.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = space as _;
    let sent = unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&msg);
        (*cmsg).cmsg_level = libc::SOL_SOCKET;
        (*cmsg).cmsg_type = libc::SCM_RIGHTS;
        (*cmsg).cmsg_len = libc::CMSG_LEN(size as u32) as _;
        std::ptr::copy_nonoverlapping(
            &fd as *const RawFd as *const u8,
            libc::CMSG_DATA(cmsg),
            size,
        );
        loop {
            let n = libc::sendmsg(sock, &msg, 0);
            if n >= 0 {
                break n as usize;
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    };
    // The descriptor went with the first byte; anything left goes as plain bytes.
    if sent < data.len() {
        let s = unsafe { std::mem::ManuallyDrop::new(UnixStream::from_raw_fd(sock)) };
        (&*s).write_all(&data[sent..])?;
    }
    Ok(())
}

/// Receive into `buf`, and the descriptor that came with it if one did. It closes on
/// exec, so programs started later don't keep it.
#[cfg(unix)]
pub fn recv_with_fd(sock: RawFd, buf: &mut [u8]) -> std::io::Result<(usize, Option<OwnedFd>)> {
    let size = std::mem::size_of::<RawFd>();
    let space = unsafe { libc::CMSG_SPACE((size * 4) as u32) } as usize;
    let mut control = vec![0u8; space];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr() as *mut libc::c_void,
        iov_len: buf.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = space as _;
    #[cfg(target_os = "linux")]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(target_os = "linux"))]
    let flags = 0;
    let n = loop {
        let n = unsafe { libc::recvmsg(sock, &mut msg, flags) };
        if n >= 0 {
            break n as usize;
        }
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e);
        }
    };
    let mut got = None;
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize) / size;
                let data = libc::CMSG_DATA(cmsg);
                for i in 0..count {
                    let raw = std::ptr::read_unaligned(data.add(i * size) as *const RawFd);
                    cloexec(raw);
                    let fd = OwnedFd::from_raw_fd(raw);
                    // One is expected; any others are closed.
                    if got.is_none() {
                        got = Some(fd);
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    Ok((n, got))
}

/// Descriptors the server had open and didn't mark close-on-exec stay out of the
/// holder, so nothing of the server's (another terminal, a client) lives on in it.
#[cfg(unix)]
fn close_inherited_fds() {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        #[cfg(target_os = "linux")]
        const OPEN: &str = "/proc/self/fd";
        #[cfg(target_os = "macos")]
        const OPEN: &str = "/dev/fd";
        let fds: Vec<RawFd> = std::fs::read_dir(OPEN)
            .map(|d| {
                d.flatten()
                    .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        for fd in fds.into_iter().filter(|fd| *fd > 2) {
            unsafe { libc::close(fd) };
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    for fd in 3..1024 {
        unsafe { libc::close(fd) };
    }
}

#[cfg(unix)]
fn null_stdio() {
    if let Ok(null) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/null")
    {
        unsafe {
            libc::dup2(null.as_raw_fd(), 0);
            libc::dup2(null.as_raw_fd(), 1);
        }
    }
}

#[cfg(unix)]
fn set_name(name: &str) {
    #[cfg(target_os = "linux")]
    if let Ok(c) = std::ffi::CString::new(name) {
        unsafe { libc::prctl(libc::PR_SET_NAME, c.as_ptr() as libc::c_ulong, 0, 0, 0) };
    }
    #[cfg(not(target_os = "linux"))]
    let _ = name;
}

/// Set a terminal's size, through its master end.
#[cfg(unix)]
pub fn set_size(pty: RawFd, rows: u16, cols: u16) {
    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    unsafe { libc::ioctl(pty, libc::TIOCSWINSZ, &ws) };
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn waiting_hears_which_descriptor_has_something_to_read() {
        let (a_rd, a_wr) = pipe().unwrap();
        let (b_rd, _b_wr) = pipe().unwrap();
        let mut fds = [poll_in(a_rd.as_raw_fd()), poll_in(b_rd.as_raw_fd())];
        assert_eq!(
            wait_readable(&mut fds, 50),
            0,
            "nothing yet, after the timeout"
        );
        assert_eq!(
            unsafe { libc::write(a_wr.as_raw_fd(), b"x".as_ptr() as *const libc::c_void, 1) },
            1
        );
        assert_eq!(wait_readable(&mut fds, -1), 1);
        assert_ne!(fds[0].revents, 0);
        assert_eq!(fds[1].revents, 0);
        // A closed far end counts as something to read: the end.
        let mut buf = [0u8; 8];
        read_fd(a_rd.as_raw_fd(), &mut buf).unwrap();
        drop(a_wr);
        assert_eq!(wait_readable(&mut fds, 1000), 1);
        assert_eq!(read_fd(a_rd.as_raw_fd(), &mut buf).unwrap(), 0);
    }

    #[test]
    fn a_descriptor_travels_with_the_first_byte() {
        let (a, b) = UnixStream::pair().unwrap();
        let (rd, wr) = pipe().unwrap();
        send_with_fd(a.as_raw_fd(), b"hello\n", wr.as_raw_fd()).unwrap();
        drop(wr);
        let mut buf = [0u8; 64];
        let (n, fd) = recv_with_fd(b.as_raw_fd(), &mut buf).unwrap();
        assert_eq!(&buf[..n], b"hello\n");
        // What's written to the descriptor that came arrives at the pipe we kept.
        let mut sent = std::fs::File::from(fd.expect("a descriptor"));
        sent.write_all(b"through").unwrap();
        drop(sent);
        let mut got = String::new();
        std::fs::File::from(rd).read_to_string(&mut got).unwrap();
        assert_eq!(got, "through");
    }

    #[test]
    fn the_ring_keeps_the_newest_bytes_and_counts_the_rest() {
        let mut r = Ring::new(8);
        r.push(b"hello ");
        r.push(b"world");
        let (out, dropped) = r.take();
        assert_eq!(out, b"lo world");
        assert_eq!(dropped, 3);
        assert_eq!(r.take(), (Vec::new(), 0));
    }

    #[test]
    fn a_replaced_binary_is_found_at_its_path() {
        // current_exe() of a test binary has no suffix; the rule is what matters.
        let s = "/home/u/.cargo/bin/odnu (deleted)";
        assert_eq!(
            s.strip_suffix(" (deleted)"),
            Some("/home/u/.cargo/bin/odnu")
        );
        assert!(exe().is_absolute());
    }
}

/// What Windows has of holders: none yet.
#[cfg(windows)]
pub fn start(spec: &Spec) -> Result<()> {
    bail!(
        "{} isn't started: on Windows, Odnu records agents that run in windows of their own, and doesn't run programs in terminals of its own yet",
        spec.argv
            .first()
            .map(String::as_str)
            .unwrap_or("the program")
    )
}

/// No holder is ever there to take a terminal from.
#[cfg(windows)]
pub fn attach(_: &Path) -> Result<Held> {
    Err(Gone.into())
}

#[cfg(windows)]
pub fn main() -> i32 {
    eprintln!("odnu: holders aren't on Windows yet");
    2
}

#[cfg(windows)]
pub fn set_size(_: RawFd, _: u16, _: u16) {}
