//! A client for the one protocol, shared by the CLI and the TUI. It connects to
//! the session's socket, starting a detached server if none answers, or speaks
//! over any command's stdio (`--via "ssh box corral connect"`).

use crate::paths;
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone)]
pub struct Note {
    pub method: String,
    pub params: Value,
}

#[derive(Debug)]
pub struct RpcError {
    #[allow(dead_code)]
    pub code: i64,
    pub message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RpcError {}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<std::result::Result<Value, RpcError>>>>>;

pub struct Client {
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    next: AtomicU64,
    notes: Mutex<Option<mpsc::UnboundedReceiver<Note>>>,
    _child: Option<tokio::process::Child>,
}

impl Client {
    fn from_io<R, W>(r: R, w: W, child: Option<tokio::process::Child>) -> Client
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        let (note_tx, note_rx) = mpsc::unbounded_channel::<Note>();
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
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
                    if let Some(waiter) = pend.lock().unwrap().remove(&id) {
                        let _ = waiter.send(result);
                    }
                }
            }
            // Connection gone: fail everything still waiting.
            for (_, waiter) in pend.lock().unwrap().drain() {
                let _ = waiter.send(Err(RpcError {
                    code: -1,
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
        }
    }

    pub async fn connect(socket: &std::path::Path) -> Result<Client> {
        let stream = UnixStream::connect(socket).await?;
        let (r, w) = stream.into_split();
        Ok(Client::from_io(r, w, None))
    }

    /// Connect to the session's server, starting one if nothing answers.
    pub async fn connect_or_start(session: &str) -> Result<Client> {
        let socket = paths::socket_path(session);
        if let Ok(c) = Client::connect(&socket).await {
            return Ok(c);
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

    pub async fn open(session: &str, via: Option<&str>) -> Result<Client> {
        match via {
            Some(cmd) => Client::via(cmd).await,
            None => Client::connect_or_start(session).await,
        }
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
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

/// Start `corral server run` detached from this terminal, logging to the session log.
pub fn start_server(session: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let dir = paths::runtime_dir();
    paths::ensure_private_dir(&dir)?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(paths::log_path(session))?;
    // After `cargo install`, the new corral: a TUI or wrapper from before an upgrade
    // starts the upgraded server.
    let exe = crate::hold::exe();
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["server", "run", "--session", session])
        .env("CORRAL_SERVER_SOCKET", paths::socket_path(session))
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
