//! A client for the one protocol, shared by the CLI and the TUI. It connects to
//! the session's socket, starting a detached server if none answers, or speaks
//! over any command's stdio (`--via "ssh box odnu connect"`).

use crate::agentlog;
use crate::paths;
use crate::proto::TerminalInfo;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct Note {
    pub method: String,
    pub params: Value,
}

#[derive(Debug)]
pub struct RpcError {
    /// The server's code, or `CLOSED`.
    pub code: i64,
    pub message: String,
}

/// The code of the error a call gets when the connection closed before the answer.
pub const CLOSED: i64 = -1;

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RpcError {}

/// Calls waiting for their answers; `None` once the connection is gone, so a call
/// made after that fails at once instead of waiting for an answer that never comes.
type Pending =
    Arc<Mutex<Option<HashMap<u64, oneshot::Sender<std::result::Result<Value, RpcError>>>>>>;

/// The end of what a command wrote to stderr, and whether its stderr has closed.
type Said = Arc<Mutex<(Vec<u8>, bool)>>;

pub struct Client {
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    notes: Mutex<Option<mpsc::UnboundedReceiver<Note>>>,
    _child: Option<tokio::process::Child>,
    /// What a `via` command writes to stderr, when it is kept (`via_quiet`).
    said: Option<Said>,
}

impl Client {
    fn from_io<R, W>(r: R, w: W, child: Option<tokio::process::Child>) -> Client
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (note_tx, note_rx) = mpsc::unbounded_channel::<Note>();
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(async move {
            let mut w = w;
            while let Some(line) = rx.recv().await {
                if w.write_all(line.as_bytes()).await.is_err()
                    || w.write_all(b"\n").await.is_err()
                    || w.flush().await.is_err()
                {
                    break;
                }
            }
        });
        let pend = pending.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(method) = msg.get("method").and_then(|m| m.as_str()) {
                    let _ = note_tx.send(Note {
                        method: method.to_string(),
                        params: msg.get("params").cloned().unwrap_or(Value::Null),
                    });
                } else if let Some(id) = msg.get("id").and_then(|i| i.as_u64()) {
                    let result = match msg.get("error") {
                        Some(e) => Err(RpcError {
                            code: e.get("code").and_then(|c| c.as_i64()).unwrap_or(0),
                            message: e
                                .get("message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("error")
                                .to_string(),
                        }),
                        None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    let waiter = pend.lock().unwrap().as_mut().and_then(|p| p.remove(&id));
                    if let Some(waiter) = waiter {
                        let _ = waiter.send(result);
                    }
                }
            }
            // Connection gone: fail everything still waiting, and every later call.
            let gone = pend.lock().unwrap().take().unwrap_or_default();
            for (_, waiter) in gone {
                let _ = waiter.send(Err(RpcError {
                    code: CLOSED,
                    message: "connection to the server closed".into(),
                }));
            }
        });
        Client {
            tx,
            pending,
            next: AtomicU64::new(1),
            notes: Mutex::new(Some(note_rx)),
            _child: child,
            said: None,
        }
    }

    pub async fn connect(socket: &std::path::Path) -> Result<Client> {
        let stream = UnixStream::connect(socket).await?;
        refuse_other_user(&stream, socket)?;
        let (r, w) = stream.into_split();
        Ok(Client::from_io(r, w, None))
    }

    /// Connect to the session's server, starting one if nothing answers.
    pub async fn connect_or_start(session: &str) -> Result<Client> {
        let socket = paths::socket_path(session);
        match Client::connect(&socket).await {
            Ok(c) => return Ok(c),
            Err(e) if e.is::<OtherUser>() => return Err(e),
            Err(_) => {}
        }
        start_server(session)?;
        for _ in 0..200 {
            tokio::time::sleep(Duration::from_millis(25)).await;
            if let Ok(c) = Client::connect(&socket).await {
                return Ok(c);
            }
        }
        bail!(
            "the server did not start; see {}",
            paths::log_path(session).display()
        )
    }

    /// Speak the protocol over a command's stdin/stdout.
    pub async fn via(command: &str) -> Result<Client> {
        let mut child = tokio::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {command:?}"))?;
        let r = child.stdout.take().unwrap();
        let w = child.stdin.take().unwrap();
        Ok(Client::from_io(r, w, Some(child)))
    }

    /// `via`, with what the command writes to stderr kept rather than shown: for asking
    /// several machines at once, where an ssh error is worth a line, not a screen.
    pub async fn via_quiet(command: &str) -> Result<Client> {
        let mut child = tokio::process::Command::new("sh")
            .arg("-c")
            .arg(command)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("starting {command:?}"))?;
        let r = child.stdout.take().unwrap();
        let w = child.stdin.take().unwrap();
        let mut e = child.stderr.take().unwrap();
        let said: Said = Arc::new(Mutex::new((Vec::new(), false)));
        let keep = said.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok(n) = e.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let (s, _) = &mut *keep.lock().unwrap();
                s.extend_from_slice(&buf[..n]);
                let over = s.len().saturating_sub(4096);
                s.drain(..over);
            }
            keep.lock().unwrap().1 = true;
        });
        let mut client = Client::from_io(r, w, Some(child));
        client.said = Some(said);
        Ok(client)
    }

    /// The last line a `via_quiet` command wrote to stderr, if any.
    pub fn said(&self) -> Option<String> {
        let said = self.said.as_ref()?.lock().unwrap();
        String::from_utf8_lossy(&said.0)
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .map(str::to_string)
    }

    /// `said`, once the command's stderr has closed, or after `wait`: a command that
    /// ended writes its last words a moment after its stdout closes.
    pub async fn said_at_end(&self, wait: Duration) -> Option<String> {
        let until = std::time::Instant::now() + wait;
        while std::time::Instant::now() < until
            && self.said.as_ref().is_some_and(|s| !s.lock().unwrap().1)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        self.said()
    }

    pub async fn open(session: &str, via: Option<&str>) -> Result<Client> {
        match via {
            Some(cmd) => Client::via(cmd).await,
            None => Client::connect_or_start(session).await,
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match self.pending.lock().unwrap().as_mut() {
            Some(pending) => pending.insert(id, tx),
            None => bail!("connection to the server closed"),
        };
        let line =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        self.tx
            .send(line)
            .map_err(|_| anyhow!("connection to the server closed"))?;
        match rx.await {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(e.into()),
            Err(_) => Err(anyhow!("connection to the server closed")),
        }
    }

    /// Send a notification: no id, so no reply. Callable from any thread; it fails
    /// only once the connection is gone.
    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        self.tx
            .send(line)
            .map_err(|_| anyhow!("connection to the server closed"))
    }

    /// Notifications (output, snapshots, events). Can be taken once.
    pub fn take_notes(&self) -> mpsc::UnboundedReceiver<Note> {
        self.notes
            .lock()
            .unwrap()
            .take()
            .expect("notifications already taken")
    }
}

/// A socket that another user's process listens on.
#[derive(Debug)]
pub struct OtherUser(String);

impl std::fmt::Display for OtherUser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for OtherUser {}

/// Never talk to another user's server: what is typed and shown would go to them.
pub fn refuse_other_user(stream: &UnixStream, socket: &std::path::Path) -> Result<()> {
    use std::os::fd::AsRawFd;
    if let Some(uid) = paths::other_user(stream.as_raw_fd())? {
        return Err(OtherUser(format!(
            "{} belongs to uid {uid}, another user; not using it",
            socket.display()
        ))
        .into());
    }
    Ok(())
}

/// The terminal this process works for: the one it runs in, or that of the agent, in a
/// window of its own, that started it. What started it says so better than its
/// environment, which an editor or a tmux opened from a terminal hands on. Where one
/// process has many windows, neither says which.
pub async fn own_terminal(client: &Client) -> Option<TerminalInfo> {
    let listed = client.call("terminal.list", json!({})).await.ok()?;
    let all: Vec<TerminalInfo> = serde_json::from_value(listed).ok()?;
    let mut above = Some(std::os::unix::process::parent_id());
    for _ in 0..64 {
        let Some(pid) = above.filter(|p| *p > 1) else {
            break;
        };
        if agentlog::serves_many(pid) {
            let conversation = std::env::var("CODEX_SESSION_ID").ok();
            let folder = std::env::current_dir().ok()?;
            return agentlog::one_of_many(&all, conversation.as_deref(), &folder).cloned();
        }
        if let Some(own) = all.iter().find(|t| t.pid == Some(pid)) {
            return Some(own.clone());
        }
        above = agentlog::parent(pid);
    }
    let named = std::env::var("ODNU_TERMINAL_ID").ok()?;
    all.into_iter().find(|t| t.id == named)
}

/// Start `odnu server run` detached from this terminal, logging to the session log.
pub fn start_server(session: &str) -> Result<()> {
    start_server_in(session, None)
}

/// The same, in the environment given instead of this process's own, but for where
/// Odnu keeps its files.
pub fn start_server_in(session: &str, env: Option<HashMap<String, String>>) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let dir = paths::runtime_dir();
    paths::ensure_private_dir(&dir)?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_path(session))?;
    // After `cargo install`, the new Odnu: a TUI or wrapper from before an upgrade
    // starts the upgraded server.
    let exe = crate::hold::exe();
    let mut cmd = std::process::Command::new(exe);
    if let Some(env) = env {
        let ours = ["ODNU_RUNTIME_DIR", "ODNU_STATE_DIR", "ODNU_CONFIG"];
        let ours = ours.iter().filter_map(|k| Some((k, std::env::var_os(k)?)));
        cmd.env_clear().envs(env).envs(ours);
    }
    cmd.args(["server", "run", "--session", session])
        .env("ODNU_SERVER_SOCKET", paths::socket_path(session))
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn().context("starting the server")?;
    // Reap it if it ever exits while we are still around.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_call_after_the_server_hung_up_fails_instead_of_waiting() {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (r, w) = ours.into_split();
        let client = Client::from_io(r, w, None);
        drop(theirs);
        // The client hears the hang-up before it makes its call, as when a server
        // refuses a connection at once.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let call = client.call("server.status", json!({}));
        let answer = tokio::time::timeout(Duration::from_secs(2), call).await;
        let err = answer.expect("an answer, not a wait").unwrap_err();
        assert!(err.to_string().contains("closed"), "{err}");
    }
}
