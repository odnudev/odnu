//! Holders on Windows. Each program runs in a pseudo console of its holder's
//! (`conpty.rs`), and the holder listens on a named pipe only this user may open, named
//! after `Spec::socket`, where an empty file stands for it so that a server finds it by
//! its folder. Windows can't hand a console from one process to another, as Unix hands a
//! PTY, so the holder carries the terminal to the server connected: what the program
//! shows goes to it, and what is typed and the terminal's size come back. While no server
//! is connected, it keeps the newest `HOLD_MAX` bytes, as on Unix.
//!
//! The wire, on the holder's pipe (the server connects): the holder sends one JSON line,
//! `Hello`, then `buffered` bytes of output that came while no server was connected, then
//! frames: a kind (one byte), a length (four, little-endian) and that many bytes.
//! - from the holder: `o` output, `x` how the program ended (JSON), and `h` once the
//!   terminal is back with it, after all the output it sent before;
//! - from the server: `i` input, `r` a size (rows, then columns, two bytes each), `d`
//!   once the program's end is recorded (the holder exits), and `l` to give the terminal
//!   back (the holder answers `h` and leaves the connection, holding the program on).

use super::{Exit, Gone, HOLD_MAX, Held, Hello, Ring, Spec, VERSION, exe};
use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use windows_sys::Win32::Foundation::{
    ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_PIPE_BUSY,
    ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, ReadFile, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{GetNamedPipeServerProcessId, WaitNamedPipeW};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

const OUTPUT: u8 = b'o';
const EXITED: u8 = b'x';
const HANDED_BACK: u8 = b'h';
const INPUT: u8 = b'i';
const RESIZE: u8 = b'r';
const DONE: u8 = b'd';
const LET_GO: u8 = b'l';

/// A frame longer than this is no frame of ours: the connection is dropped.
const FRAME_MAX: usize = 16 << 20;

fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut f = Vec::with_capacity(5 + body.len());
    f.push(kind);
    f.extend((body.len() as u32).to_le_bytes());
    f.extend(body);
    f
}

/// The first whole frame at the start of `pending`, taken off it; `Err` for one that
/// can't be.
fn take_frame(pending: &mut Vec<u8>) -> std::result::Result<Option<(u8, Vec<u8>)>, ()> {
    if pending.len() < 5 {
        return Ok(None);
    }
    let len = u32::from_le_bytes([pending[1], pending[2], pending[3], pending[4]]) as usize;
    if len > FRAME_MAX {
        return Err(());
    }
    if pending.len() < 5 + len {
        return Ok(None);
    }
    let kind = pending[0];
    let body = pending[5..5 + len].to_vec();
    pending.drain(..5 + len);
    Ok(Some((kind, body)))
}

// ---- the server's end --------------------------------------------------------------

/// The server's connection to a holder: one handle that a reader and writers use at
/// once, each waiting on its own transfer, as Windows allows only for a pipe opened this
/// way (overlapped).
struct Conn {
    pipe: HANDLE,
    writing: Mutex<()>,
}

// The handle is used only through the calls below, which Windows makes safe from any
// thread, and writes go one at a time.
unsafe impl Send for Conn {}
unsafe impl Sync for Conn {}

impl Drop for Conn {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.pipe) };
    }
}

impl Conn {
    /// The holder listening for `socket`, once it is known to run as this user.
    fn open(socket: &Path) -> Result<Conn> {
        let name: Vec<u16> = crate::ipc::pipe_name(socket)
            .encode_utf16()
            .chain([0])
            .collect();
        let mut tries = 0;
        let pipe = loop {
            let h = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE {
                break h;
            }
            let e = std::io::Error::last_os_error();
            match e.raw_os_error().map(|c| c as u32) {
                Some(ERROR_FILE_NOT_FOUND) => return Err(Gone.into()),
                // Between one connection and the next instance: it comes at once.
                Some(ERROR_PIPE_BUSY) if tries < 3 => {
                    tries += 1;
                    unsafe { WaitNamedPipeW(name.as_ptr(), 2000) };
                }
                _ => return Err(e.into()),
            }
        };
        let conn = Conn {
            pipe,
            writing: Mutex::new(()),
        };
        let mut pid = 0u32;
        if unsafe { GetNamedPipeServerProcessId(conn.pipe, &mut pid) } == 0 {
            return Err(std::io::Error::last_os_error()).context("who holds the terminal");
        }
        if crate::sys::same_user(pid) != Some(true) {
            bail!("the holder for {} isn't this user's", socket.display());
        }
        Ok(conn)
    }

    /// One transfer, waited for: within `within`, or for as long as it takes.
    fn transfer(
        &self,
        within: Option<Duration>,
        start: impl FnOnce(*mut OVERLAPPED) -> windows_sys::core::BOOL,
    ) -> std::io::Result<usize> {
        let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let event = unsafe { OwnedHandle::from_raw_handle(event) };
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        ov.hEvent = event.as_raw_handle();
        if start(&mut ov) == 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
                return Err(e);
            }
        }
        let mut late = false;
        if let Some(within) = within {
            let ms = within.as_millis().min(u32::MAX as u128 - 1) as u32;
            if unsafe { WaitForSingleObject(event.as_raw_handle(), ms) } != WAIT_OBJECT_0 {
                unsafe { CancelIoEx(self.pipe, &ov) };
                late = true;
            }
        }
        let mut n = 0u32;
        if unsafe { GetOverlappedResult(self.pipe, &ov, &mut n, 1) } == 0 {
            if late {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the holder didn't answer in time",
                ));
            }
            return Err(std::io::Error::last_os_error());
        }
        Ok(n as usize)
    }

    /// What came, 0 once the holder has closed its end.
    fn read(&self, buf: &mut [u8], within: Option<Duration>) -> std::io::Result<usize> {
        let len = buf.len().min(u32::MAX as usize) as u32;
        let got = self.transfer(within, |ov| unsafe {
            ReadFile(self.pipe, buf.as_mut_ptr(), len, std::ptr::null_mut(), ov)
        });
        match got {
            Err(e)
                if matches!(
                    e.raw_os_error().map(|c| c as u32),
                    Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED)
                ) =>
            {
                Ok(0)
            }
            other => other,
        }
    }

    fn write_all(&self, mut data: &[u8]) -> std::io::Result<()> {
        let _one = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        while !data.is_empty() {
            let len = data.len().min(1 << 20) as u32;
            let n = self.transfer(None, |ov| unsafe {
                WriteFile(self.pipe, data.as_ptr(), len, std::ptr::null_mut(), ov)
            })?;
            if n == 0 {
                return Err(std::io::ErrorKind::WriteZero.into());
            }
            data = &data[n..];
        }
        Ok(())
    }

    /// Stop what waits on this connection now: a read returns.
    fn cancel(&self) {
        unsafe { CancelIoEx(self.pipe, std::ptr::null()) };
    }
}

/// The terminal, as the server has it: what goes to the holder's program.
#[derive(Clone)]
pub struct Pty(Arc<Conn>);

impl Pty {
    pub fn input(&self, bytes: &[u8]) -> std::io::Result<()> {
        self.0.write_all(&frame(INPUT, bytes))
    }

    pub fn resize(&self, rows: u16, cols: u16) {
        let mut size = rows.to_le_bytes().to_vec();
        size.extend(cols.to_le_bytes());
        let _ = self.0.write_all(&frame(RESIZE, &size));
    }

    /// Give the terminal back to its holder: the reader hears `HandedBack` after the
    /// last of what came before.
    pub fn let_go(&self) {
        let _ = self.0.write_all(&frame(LET_GO, &[]));
    }

    /// No more waiting on the holder: its reader returns.
    pub fn shutdown(&self, _: std::net::Shutdown) -> std::io::Result<()> {
        self.0.cancel();
        Ok(())
    }
}

/// Set a terminal's size, through its holder.
pub fn set_size(pty: &Pty, rows: u16, cols: u16) {
    pty.resize(rows, cols);
}

/// What the holder sends while the server has its terminal.
pub enum Frame {
    Output(Vec<u8>),
    Exited(Exit),
    /// The holder has the terminal back, and nothing it sent before is still on the way.
    HandedBack,
}

/// The connection to a holder, read while the server has its terminal.
pub struct Link {
    conn: Arc<Conn>,
    pending: Vec<u8>,
    buf: Vec<u8>,
}

impl Link {
    /// The holder's next frame; None once the connection is gone.
    pub fn next(&mut self) -> Option<Frame> {
        loop {
            match take_frame(&mut self.pending) {
                Err(()) => return None,
                Ok(Some((OUTPUT, body))) => return Some(Frame::Output(body)),
                Ok(Some((EXITED, body))) => {
                    return Some(Frame::Exited(
                        serde_json::from_slice(&body).unwrap_or_default(),
                    ));
                }
                Ok(Some((HANDED_BACK, _))) => return Some(Frame::HandedBack),
                // Something a later holder says: not for this server.
                Ok(Some(_)) => continue,
                Ok(None) => {}
            }
            match self.conn.read(&mut self.buf, None) {
                Ok(0) | Err(_) => return None,
                Ok(n) => self.pending.extend_from_slice(&self.buf[..n]),
            }
        }
    }

    /// Tell the holder its program's end is recorded: it exits.
    pub fn done(&self) {
        let _ = self.conn.write_all(&frame(DONE, &[]));
    }
}

/// Start a holder for `spec` and wait until it listens.
pub fn start(spec: &Spec) -> Result<()> {
    let (spec_in, mut spec_out) = std::io::pipe()?;
    let (mut said_in, said_out) = std::io::pipe()?;
    // What the holder writes of its own goes where this server's own goes, its log.
    let null = std::fs::OpenOptions::new().write(true).open("NUL")?;
    let own = std::io::stderr().as_raw_handle();
    let errors = match own.is_null() || own == INVALID_HANDLE_VALUE {
        true => null.as_raw_handle(),
        false => own,
    };
    let folder = spec.socket.parent().unwrap_or(Path::new("."));
    let env: Vec<_> = std::env::vars_os().collect();
    crate::sys::start_with(
        &exe(),
        &["__hold"],
        &env,
        folder,
        [spec_in.as_raw_handle(), said_out.as_raw_handle(), errors],
    )
    .context("starting the holder")?;
    // Only the holder's copies stay: its ends close with it.
    drop((spec_in, said_out, null));
    let line = serde_json::to_string(spec)? + "\n";
    spec_out.write_all(line.as_bytes())?;
    drop(spec_out);
    // One line: another program this server starts meanwhile may take a copy of the end
    // the holder writes to along, and the end of what it wrote would wait for that one.
    let mut said = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(&mut said_in), &mut said)?;
    let said = said.trim();
    if said.starts_with("ready") {
        Ok(())
    } else if said.is_empty() {
        bail!("the holder exited without starting {}", spec.argv[0])
    } else {
        bail!("{said}")
    }
}

/// Take a terminal over from the holder listening for `socket`.
pub fn attach(socket: &Path) -> Result<Held> {
    let conn = Arc::new(
        Conn::open(socket).with_context(|| format!("connecting to {}", socket.display()))?,
    );
    let within = Some(Duration::from_secs(5));
    let mut buf = vec![0u8; 64 * 1024];
    let mut data = Vec::new();
    while !data.contains(&b'\n') {
        let n = conn.read(&mut buf, within)?;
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
    let mut rest = data.split_off(nl + 1);
    while rest.len() < hello.buffered {
        let n = conn.read(&mut buf, within)?;
        if n == 0 {
            bail!("the holder closed the connection");
        }
        rest.extend_from_slice(&buf[..n]);
    }
    // Anything after the buffered output is the start of the holder's frames.
    let pending = rest.split_off(hello.buffered);
    Ok(Held {
        pid: hello.pid,
        started_ms: hello.started_ms,
        pty: Pty(conn.clone()),
        output: rest,
        dropped: hello.dropped,
        exited: hello.exited,
        spec: hello.spec,
        link: Link {
            conn,
            pending,
            buf: vec![0u8; 64 * 1024],
        },
    })
}

// ---- the holder process ------------------------------------------------------------

/// `odnu __hold`: read the spec, start the program in a pseudo console, and hold it
/// until the program has ended and a server knows it. Prints `ready <pid>` once it
/// listens, then closes its standard output, which the server reads to the end.
pub fn main() -> i32 {
    keep_stdio();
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
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            println!("holder: {e}");
            return 1;
        }
    };
    rt.block_on(hold(spec))
}

/// This process's standard handles stay its own: nothing it starts takes them along, its
/// pseudo console included, which would keep the server waiting for its output to end.
fn keep_stdio() {
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        let h = unsafe { GetStdHandle(which) };
        if !h.is_null() && h != INVALID_HANDLE_VALUE {
            unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
        }
    }
}

/// Close this process's standard output, as the server reads it to its end.
fn close_stdout() {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_OUTPUT_HANDLE, SetStdHandle};
    let _ = std::io::stdout().flush();
    let Ok(null) = std::fs::OpenOptions::new().write(true).open("NUL") else {
        return;
    };
    let old = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
    // The null device is this process's standard output from now on.
    let null = null.into_raw_handle();
    if unsafe { SetStdHandle(STD_OUTPUT_HANDLE, null) } != 0
        && !old.is_null()
        && old != INVALID_HANDLE_VALUE
    {
        unsafe { CloseHandle(old) };
    }
}

/// What reaches the holder from where it waits.
enum Event {
    /// What the program showed; None once its console has closed.
    Shown(Option<Vec<u8>>),
    /// The program ended, with this code.
    Ended(Option<u32>),
    /// From the server on connection `n`.
    Said(u64, Said),
}

enum Said {
    Input(Vec<u8>),
    Resize(u16, u16),
    Done,
    LetGo,
    /// The connection is gone.
    Gone,
}

async fn hold(spec: Spec) -> i32 {
    let (console, typed, shown) = match crate::conpty::Console::open(spec.rows, spec.cols) {
        Ok(c) => c,
        Err(e) => {
            println!("{e}");
            return 1;
        }
    };
    let program = match console.start(&spec.argv, &spec.cwd, &spec.env) {
        Ok(p) => p,
        Err(e) => {
            println!("{e}");
            return 1;
        }
    };
    let (pid, started_ms) = (program.pid, crate::proto::now_ms());
    // A file where the socket would be: the server finds holders by their folder.
    if let Err(e) = crate::paths::write_private(&spec.socket, b"") {
        println!("{}: {e}", spec.socket.display());
        return 1;
    }
    let listener = match crate::ipc::Listener::bind(&spec.socket) {
        Ok(l) => l,
        Err(e) => {
            let _ = std::fs::remove_file(&spec.socket);
            println!("{e:#}");
            return 1;
        }
    };
    println!("ready {pid}");
    close_stdout();
    let (events, mut heard) = tokio::sync::mpsc::unbounded_channel::<Event>();
    // What the program shows, read as it comes, even while no server has it.
    let tx = events.clone();
    std::thread::spawn(move || {
        let mut shown = shown;
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match shown.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(Event::Shown(Some(buf[..n].to_vec()))).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Event::Shown(None));
    });
    // What is typed, written in order.
    let (to_type, typing) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut typed = typed;
        while let Ok(bytes) = typing.recv() {
            if typed.write_all(&bytes).and_then(|_| typed.flush()).is_err() {
                break;
            }
        }
    });
    let tx = events.clone();
    std::thread::spawn(move || {
        let _ = tx.send(Event::Ended(program.wait()));
    });
    let code = serve(
        &spec,
        (pid, started_ms),
        listener,
        console,
        to_type,
        events,
        &mut heard,
    )
    .await;
    let _ = std::fs::remove_file(&spec.socket);
    code
}

/// The server connected now, and the number of its connection. When it goes, so does
/// what reads from it, and the connection closes.
struct Server {
    n: u64,
    to: tokio::io::WriteHalf<crate::ipc::Stream>,
    reading: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.reading.abort();
    }
}

#[allow(clippy::too_many_arguments)]
async fn serve(
    spec: &Spec,
    (pid, started_ms): (u32, u64),
    listener: crate::ipc::Listener,
    console: crate::conpty::Console,
    to_type: std::sync::mpsc::Sender<Vec<u8>>,
    events: tokio::sync::mpsc::UnboundedSender<Event>,
    heard: &mut tokio::sync::mpsc::UnboundedReceiver<Event>,
) -> i32 {
    let mut ring = Ring::new(HOLD_MAX);
    let mut server: Option<Server> = None;
    let mut connections = 0u64;
    let mut console = Some(console);
    // The program has ended; its end is told once the last of what it showed is out.
    let mut ending: Option<(Exit, tokio::time::Instant)> = None;
    let mut shown_open = true;
    let mut exited: Option<Exit> = None;
    let mut look = tokio::time::interval(Duration::from_secs(5));
    loop {
        let give_up = ending.as_ref().map(|(_, at)| *at);
        tokio::select! {
            conn = listener.accept() => {
                let Ok(conn) = conn else { continue };
                let (mut from, mut to) = tokio::io::split(conn);
                if server.is_some() {
                    let busy = Hello { v: VERSION, busy: true, ..Default::default() };
                    let line = serde_json::to_vec(&busy).unwrap_or_default();
                    let _ = tokio::time::timeout(Duration::from_secs(2), async {
                        to.write_all(&line).await?;
                        to.write_all(b"\n").await
                    })
                    .await;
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
                let mut line = serde_json::to_vec(&hello).unwrap_or_default();
                line.push(b'\n');
                let sent = tokio::time::timeout(Duration::from_secs(5), async {
                    to.write_all(&line).await?;
                    to.write_all(&output).await?;
                    to.flush().await
                })
                .await;
                if !matches!(sent, Ok(Ok(()))) {
                    // It went away before it had it all: keep what it didn't get.
                    ring.push(&output);
                    continue;
                }
                connections += 1;
                let n = connections;
                let tx = events.clone();
                let reading = tokio::spawn(async move {
                    let mut pending = Vec::new();
                    let mut buf = vec![0u8; 64 * 1024];
                    loop {
                        loop {
                            let said = match take_frame(&mut pending) {
                                Err(()) => Said::Gone,
                                Ok(None) => break,
                                Ok(Some((INPUT, body))) => Said::Input(body),
                                Ok(Some((RESIZE, b))) if b.len() == 4 => Said::Resize(
                                    u16::from_le_bytes([b[0], b[1]]),
                                    u16::from_le_bytes([b[2], b[3]]),
                                ),
                                Ok(Some((DONE, _))) => Said::Done,
                                Ok(Some((LET_GO, _))) => Said::LetGo,
                                Ok(Some(_)) => continue,
                            };
                            let gone = matches!(said, Said::Gone);
                            if tx.send(Event::Said(n, said)).is_err() || gone {
                                return;
                            }
                        }
                        match from.read(&mut buf).await {
                            Ok(0) | Err(_) => {
                                let _ = tx.send(Event::Said(n, Said::Gone));
                                return;
                            }
                            Ok(got) => pending.extend_from_slice(&buf[..got]),
                        }
                    }
                });
                server = Some(Server { n, to, reading });
            }
            event = heard.recv() => {
                let Some(event) = event else { return 1 };
                match event {
                    Event::Shown(Some(bytes)) => {
                        let sent = match server.as_mut() {
                            Some(s) => s.to.write_all(&frame(OUTPUT, &bytes)).await.is_ok(),
                            None => false,
                        };
                        // No server, or one that went: kept for the next.
                        if !sent {
                            server = None;
                            ring.push(&bytes);
                        }
                    }
                    Event::Shown(None) => {
                        shown_open = false;
                        if let Some((exit, _)) = ending.take() {
                            exited = Some(exit.clone());
                            tell_end(&mut server, &exit).await;
                        }
                    }
                    Event::Ended(code) => {
                        let exit = Exit { code: code.map(|c| c as i32), signal: None };
                        // Closing the console sends what it still shows, and then its end;
                        // it may wait for that to be read, which goes on meanwhile.
                        if let Some(c) = console.take() {
                            std::thread::spawn(move || drop(c));
                        }
                        if shown_open {
                            ending = Some((exit, tokio::time::Instant::now() + Duration::from_secs(3)));
                        } else {
                            exited = Some(exit.clone());
                            tell_end(&mut server, &exit).await;
                        }
                    }
                    Event::Said(n, said) => {
                        if server.as_ref().map(|s| s.n) != Some(n) {
                            continue;
                        }
                        match said {
                            Said::Input(bytes) => {
                                let _ = to_type.send(bytes);
                            }
                            Said::Resize(rows, cols) => {
                                if let Some(c) = &console {
                                    let _ = c.resize(rows, cols);
                                }
                            }
                            Said::Done if exited.is_some() => return 0,
                            Said::Done => {}
                            Said::LetGo => {
                                if let Some(mut s) = server.take() {
                                    let _ = s.to.write_all(&frame(HANDED_BACK, &[])).await;
                                    let _ = s.to.flush().await;
                                    let _ = s.to.shutdown().await;
                                }
                            }
                            Said::Gone => server = None,
                        }
                    }
                }
            }
            _ = tokio::time::sleep_until(give_up.unwrap_or_else(tokio::time::Instant::now)), if give_up.is_some() => {
                // The console didn't close in time: its end is told without the rest.
                if let Some((exit, _)) = ending.take() {
                    exited = Some(exit.clone());
                    tell_end(&mut server, &exit).await;
                }
            }
            _ = look.tick() => {
                // Once the program has ended, a holder nobody can reach any more (its
                // file was removed) has nothing left to do; until then it waits.
                if exited.is_some() && server.is_none() && !spec.socket.exists() {
                    return 0;
                }
            }
        }
    }
}

async fn tell_end(server: &mut Option<Server>, exit: &Exit) {
    if let Some(s) = server.as_mut() {
        let body = serde_json::to_vec(exit).unwrap_or_default();
        if s.to.write_all(&frame(EXITED, &body)).await.is_err() {
            *server = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_come_apart_as_they_were_put_together() {
        let mut pending = frame(OUTPUT, b"hello");
        pending.extend(frame(DONE, &[]));
        pending.extend(&frame(INPUT, b"abc")[..4]);
        assert_eq!(
            take_frame(&mut pending),
            Ok(Some((OUTPUT, b"hello".to_vec())))
        );
        assert_eq!(take_frame(&mut pending), Ok(Some((DONE, Vec::new()))));
        // Not all of it yet.
        assert_eq!(take_frame(&mut pending), Ok(None));
        pending.extend(&frame(INPUT, b"abc")[4..]);
        assert_eq!(take_frame(&mut pending), Ok(Some((INPUT, b"abc".to_vec()))));
        assert!(pending.is_empty());
        let mut huge = vec![OUTPUT];
        huge.extend(((FRAME_MAX + 1) as u32).to_le_bytes());
        assert_eq!(take_frame(&mut huge), Err(()));
    }
}
