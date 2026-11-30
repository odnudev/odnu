//! End-to-end tests against a real server process, through the public CLI and
//! the raw protocol. Each test gets its own runtime directory and server.
//! Needs `sh`, `base64` and `python3` on PATH.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_corral");
const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-agent.sh");
const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-claude.py");
const FAKE_QUIET: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-quiet-agent.py");

struct Server {
    dir: PathBuf,
}

impl Server {
    fn start(config: &str) -> Server {
        let dir = std::env::temp_dir().join(format!(
            "corral-e2e-{}-{}",
            std::process::id(),
            rand_suffix()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), config).unwrap();
        let s = Server { dir };
        let out = s.cli(&["server", "start"]);
        assert!(
            out.status.success(),
            "server start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        s
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(BIN);
        c.env("CORRAL_RUNTIME_DIR", &self.dir)
            .env("CORRAL_STATE_DIR", self.dir.join("state"))
            .env("CORRAL_CONFIG", self.dir.join("config.toml"))
            .env_remove("CORRAL_SOCKET")
            .env_remove("CORRAL_TERMINAL_ID")
            .env("FAKE_AGENT_STEP", "0.2")
            .current_dir(&self.dir);
        c
    }

    /// Stop the server and start it again, keeping this test's directories.
    fn restart(&self) {
        self.ok(&["server", "stop"]);
        let out = self.cli(&["server", "start"]);
        assert!(
            out.status.success(),
            "server start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.cli(args);
        assert!(
            out.status.success(),
            "corral {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn get(&self, id: &str) -> Value {
        serde_json::from_str(&self.ok(&["get", id])).unwrap()
    }

    /// A git repository with one commit, inside this test's directory.
    fn repo(&self, name: &str) -> PathBuf {
        let dir = self.dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        std::fs::write(dir.join("README.md"), "hello\n").unwrap();
        git(&["add", "-A"]);
        git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "init",
        ]);
        dir
    }

    fn turns(&self, args: &[&str]) -> Vec<Value> {
        let mut all = vec!["turns", "--json"];
        all.extend_from_slice(args);
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    /// Wait until a terminal's latest turn is closed and its snapshots recorded.
    fn settled_turn(&self, id: &str, n: usize) -> Value {
        let mut last = Value::Null;
        self.eventually("turn recorded", Duration::from_secs(10), || {
            let turns = self.turns(&[id]);
            match turns.get(n - 1) {
                Some(t) if t["state"] == "finished" && t["review"] != "open" => {
                    last = t.clone();
                    None
                }
                other => Some(format!("{other:?}")),
            }
        });
        last
    }

    fn socket(&self) -> PathBuf {
        self.dir.join("default.sock")
    }

    /// Poll until `f` holds or fail with what was last seen.
    fn eventually(&self, what: &str, timeout: Duration, mut f: impl FnMut() -> Option<String>) {
        let deadline = Instant::now() + timeout;
        let mut last = String::new();
        while Instant::now() < deadline {
            match f() {
                None => return,
                Some(seen) => last = seen,
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("timed out waiting for {what}; last saw: {last}");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.cli(&["server", "stop"]);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn rand_suffix() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u64(Instant::now().elapsed().as_nanos() as u64);
    h.finish() % 1_000_000_000
}

/// A raw JSON-RPC connection, for checks the CLI doesn't expose.
struct Rpc {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
    next: u64,
    notes: Vec<Value>,
}

impl Rpc {
    fn connect(s: &Server) -> Rpc {
        Rpc::connect_to(&s.socket())
    }

    fn connect_to(socket: &std::path::Path) -> Rpc {
        let stream = UnixStream::connect(socket).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        Rpc {
            reader: BufReader::new(stream.try_clone().unwrap()),
            writer: stream,
            next: 1,
            notes: Vec::new(),
        }
    }

    fn send_line(&mut self, line: &str) {
        self.writer.write_all(line.as_bytes()).unwrap();
        self.writer.write_all(b"\n").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad line {line:?}: {e}"))
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send_line(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        loop {
            let msg = self.read();
            if msg.get("id").and_then(|v| v.as_u64()) == Some(id) {
                return msg;
            }
            self.notes.push(msg);
        }
    }

    /// Next notification of this method, from the backlog or the wire.
    fn note(&mut self, method: &str) -> Value {
        if let Some(i) = self.notes.iter().position(|n| n["method"] == method) {
            return self.notes.remove(i);
        }
        loop {
            let msg = self.read();
            if msg["method"] == method {
                return msg;
            }
            self.notes.push(msg);
        }
    }
}

fn first_field(s: &str) -> String {
    s.split_whitespace().next().unwrap_or("").to_string()
}

#[test]
fn osc_7501_reports_drive_status_turns_and_waits() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--name", "agent", "--", "sh", FAKE]));
    s.eventually("idle report", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    let out = s.ok(&["send", &id, "write docs", "--wait", "--timeout", "10"]);
    assert!(out.contains("turn: done"), "{out}");
    let t = s.get(&id);
    assert_eq!(t["reported"], true);
    assert_eq!(t["turn"], 1);
    assert_eq!(t["attention"]["reason"], "done");
    assert_eq!(t["records"][0]["app"], "fake-agent");
    assert_eq!(t["records"][0]["msg"], "Finished: write docs");
    // Looking at it clears the done attention.
    s.ok(&["ack", &id]);
    assert!(s.get(&id)["attention"].is_null());
}

#[test]
fn a_permission_prompt_is_attention_and_answering_it_finishes_the_turn() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--", "sh", FAKE]));
    std::thread::sleep(Duration::from_millis(400));
    let out = s.ok(&[
        "send",
        &id,
        "delete the build dir",
        "--wait",
        "--timeout",
        "10",
    ]);
    assert!(out.contains("turn: blocked"), "{out}");
    let t = s.get(&id);
    assert_eq!(t["attention"]["reason"], "blocked");
    assert_eq!(t["attention"]["kind"], "permission");
    let out = s.ok(&["send", &id, "y", "--wait", "--timeout", "10"]);
    assert!(out.contains("turn: done"), "{out}");
}

#[test]
fn programs_that_report_nothing_get_labelled_inferred_activity_only() {
    let s = Server::start("");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        "python3",
        "-c",
        "print('hi', flush=True); import time; time.sleep(60)",
    ]));
    let out = s.ok(&["wait", &id, "--timeout", "8"]);
    assert!(out.contains("quiet"), "{out}");
    let t = s.get(&id);
    assert_eq!(t["reported"], false);
    assert_eq!(t["summary"], "quiet");
    assert!(
        t["records"].as_array().unwrap().is_empty(),
        "inference never creates records"
    );
}

#[test]
fn the_probe_is_answered_before_the_device_attributes_sentinel() {
    let s = Server::start("");
    let probe = r#"
import os, sys, termios, tty, select, time
fd = sys.stdin.fileno(); old = termios.tcgetattr(fd); tty.setraw(fd)
os.write(1, b"\x1b]7501;?\x1b\\\x1b[c\x1b[3;7H\x1b[6n")
got = b""
while select.select([fd], [], [], 1.0)[0]:
    got += os.read(fd, 1024)
termios.tcsetattr(fd, termios.TCSADRAIN, old)
print("\r\nREPLIES", got.hex())
time.sleep(30)
"#;
    let id = first_field(&s.ok(&[
        "run", "--bg", "--size", "10x200", "--", "python3", "-c", probe,
    ]));
    let mut hex = String::new();
    s.eventually("probe replies", Duration::from_secs(6), || {
        let text = s.ok(&["read", &id]);
        match text.lines().find_map(|l| l.strip_prefix("REPLIES ")) {
            Some(h) => {
                hex = h.trim().to_string();
                None
            }
            None => Some(text),
        }
    });
    let got = String::from_utf8_lossy(
        &(0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>(),
    )
    .into_owned();
    let p = got.find("\x1b]7501;?").expect("7501 reply");
    let d = got.find("\x1b[?62;22c").expect("DA1 reply");
    assert!(p < d, "7501 reply must come first: {got:?}");
    assert!(got.contains("\x1b[3;7R"), "cursor position report: {got:?}");
}

#[test]
fn external_reports_raise_attention_and_drop_on_exit() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--", "sleep", "60"]));
    s.ok(&[
        "status",
        &id,
        "--source",
        "termaxa",
        "blocked",
        "--kind",
        "permission",
        "--msg",
        "Refused: git push --force",
    ]);
    let t = s.get(&id);
    assert_eq!(t["attention"]["from"], "termaxa");
    assert_eq!(t["attention"]["msg"], "Refused: git push --force");
    assert_eq!(t["summary"], "blocked");
    // Control characters are refused, as for OSC 7501.
    let out = s.cli(&[
        "status",
        &id,
        "--source",
        "termaxa",
        "error",
        "--msg",
        "two\nlines",
    ]);
    assert!(!out.status.success());
    // When the program exits, blocked records go (spec lifetime rules).
    s.ok(&["kill", &id]);
    s.eventually("exit", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert!(s.get(&id)["records"].as_array().unwrap().is_empty());
}

#[test]
fn restart_policies_back_off_and_kill_stops_them() {
    let s = Server::start("");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--restart",
        "on-failure",
        "--",
        "python3",
        "-c",
        "print('try'); raise SystemExit(3)",
    ]));
    s.eventually("two restarts", Duration::from_secs(8), || {
        let t = s.get(&id);
        (t["restarts"].as_u64().unwrap_or(0) < 2).then(|| t.to_string())
    });
    assert!(
        s.ok(&["read", &id, "--lines", "50"])
            .contains("restarted (2)")
    );
    s.ok(&["kill", &id]);
    std::thread::sleep(Duration::from_millis(300));
    let t = s.get(&id);
    assert_eq!(t["life"], "exited");
    let restarts = t["restarts"].clone();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(s.get(&id)["restarts"], restarts, "no restarts after kill");
}

#[cfg(target_os = "linux")]
#[test]
fn stopping_the_server_ends_whole_sessions_including_nohup_jobs() {
    let marker = format!("{}", 40000 + std::process::id() % 20000);
    let alive = |m: &str| {
        std::fs::read_dir("/proc").unwrap().flatten().any(|e| {
            std::fs::read(e.path().join("cmdline"))
                .map(|c| c.split(|b| *b == 0).any(|a| a == m.as_bytes()))
                .unwrap_or(false)
        })
    };
    {
        let s = Server::start("");
        let script =
            format!("sleep {marker} & nohup sleep {marker} >/dev/null 2>&1 & sleep {marker}");
        s.ok(&["run", "--bg", "--", "sh", "-c", &script]);
        s.eventually("jobs running", Duration::from_secs(3), || {
            (!alive(&marker)).then(|| "none yet".into())
        });
        s.ok(&["server", "stop"]);
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !alive(&marker),
        "a process from the stopped server survived"
    );
}

#[test]
fn services_from_config_start_supervised_and_labelled() {
    let s = Server::start(
        r#"
        [[service]]
        name = "ticker"
        argv = ["python3", "-c", "import time\nwhile True: print('tick', flush=True); time.sleep(0.2)"]
        "#,
    );
    let list: Value =
        serde_json::from_str(&s.ok(&["ls", "--json", "--label", "role=service"])).unwrap();
    let svc = &list.as_array().unwrap()[0];
    assert_eq!(svc["name"], "ticker");
    assert_eq!(svc["restart"], "always");
    s.eventually("ticks", Duration::from_secs(5), || {
        let text = s.ok(&["read", "ticker"]);
        (!text.contains("tick")).then_some(text)
    });
}

#[test]
fn attach_streams_a_snapshot_then_output_and_events_are_ordered() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--", "cat"]));
    let mut rpc = Rpc::connect(&s);
    let sub = rpc.call("events.subscribe", json!({"terminals": [id]}));
    let seq0 = sub["result"]["seq"].as_u64().unwrap();
    let att = rpc.call("terminal.attach", json!({"id": id, "rows": 10, "cols": 40}));
    assert_eq!(att["result"]["rows"], 10);
    rpc.call(
        "terminal.send",
        json!({"id": id, "text": "hello corral", "enter": true}),
    );
    let mut seen = String::new();
    while !seen.contains("hello corral") {
        let n = rpc.note("terminal.output");
        let data = n["params"]["data"].as_str().unwrap();
        seen.push_str(&String::from_utf8_lossy(&base64_decode(data)));
    }
    let ev = rpc.note("event");
    assert!(ev["params"]["seq"].as_u64().unwrap() > seq0);
    assert_eq!(ev["params"]["terminal"]["id"], id.as_str());
}

#[test]
fn the_protocol_tolerates_unknown_fields_and_reports_unknown_methods() {
    let s = Server::start("");
    let mut rpc = Rpc::connect(&s);
    let hello = rpc.call(
        "hello",
        json!({"client": "test", "from_the_future": [1, 2, 3]}),
    );
    assert_eq!(hello["result"]["protocol"], 1);
    assert!(
        hello["result"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "osc7501")
    );
    let bad = rpc.call("terminal.teleport", json!({}));
    assert_eq!(bad["error"]["code"], -32601);
    let missing = rpc.call("terminal.get", json!({"id": "t999"}));
    assert_eq!(missing["error"]["code"], 1);
    rpc.send_line("{not json");
    assert_eq!(rpc.read()["error"]["code"], -32700);
}

#[test]
fn the_tui_is_just_another_client() {
    // Run the TUI inside a terminal of a second session and read what it drew.
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    inner(&["run", "--bg", "--name", "agent", "--", "sh", FAKE]);
    inner(&["run", "--bg", "--name", "build", "--", "sleep", "60"]);
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x100",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!(text.contains("agent") && text.contains("build") && text.contains("fake-agent ready")))
            .then_some(text)
    });
    // Ctrl-b c starts a shell, Ctrl-b d detaches and the TUI exits cleanly.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "c"]);
    s.eventually("third terminal", Duration::from_secs(5), || {
        let list = inner(&["ls"]);
        (list.lines().count() < 4).then_some(list)
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

/// The TUI (with its sidebar) in a 24x100 terminal of the outer session, showing the
/// inner session. The pane starts at column 32, row 2; the sidebar takes columns 1-30.
fn tui_on_inner(s: &Server) -> String {
    first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x100",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]))
}

/// What the TUI shows right of the sidebar's border: the header, then the pane.
fn right_of_sidebar(screen: &str) -> Vec<String> {
    screen
        .lines()
        .filter_map(|l| l.split_once('│').map(|(_, r)| r.to_string()))
        .collect()
}

#[test]
fn the_tui_reads_back_what_scrolled_off_the_screen() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    inner(&[
        "run",
        "--bg",
        "--name",
        "lines",
        "--",
        "sh",
        "-c",
        "i=1; while [ $i -le 300 ]; do echo \"line $i\"; i=$((i+1)); done; exec sleep 600",
    ]);
    s.eventually("all printed", Duration::from_secs(5), || {
        let text = inner(&["read", "lines"]);
        (!text.contains("line 300")).then_some(text)
    });
    // Attaching makes it 22 rows (the pane), which pushes two more into the scrollback:
    // 279 lines there, and 22 on the screen, the last of them empty.
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    let footer = |text: &str| text.lines().last().unwrap_or("").trim().to_string();
    s.eventually("the lines", Duration::from_secs(6), || {
        let text = screen();
        (!text.contains("line 29")).then_some(text)
    });
    // Ctrl-b [ reads the scrollback; g goes to the top, where line 1 is.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "["]);
    s.eventually("scrollback", Duration::from_secs(5), || {
        let text = screen();
        (!footer(&text).starts_with("scrollback · q back")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "g"]);
    s.eventually("the top", Duration::from_secs(5), || {
        let text = screen();
        let pane = right_of_sidebar(&text);
        let top = pane.get(1).cloned().unwrap_or_default();
        (!(top.starts_with("line 1 ") && top.trim_end().ends_with("lines 1–22 of 301")))
            .then_some(text)
    });
    // q goes back to the live screen.
    s.ok(&["send", &tui, "--no-enter", "q"]);
    s.eventually("live again", Duration::from_secs(5), || {
        let text = screen();
        (!footer(&text).starts_with("^b c new") || text.contains("lines 1–")).then_some(text)
    });
    // The wheel up starts reading; down to the bottom goes back.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<64;50;12M"]);
    s.eventually("wheel up", Duration::from_secs(5), || {
        let text = screen();
        (!(footer(&text).starts_with("scrollback") && text.contains("lines 277–298 of 301")))
            .then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "\x1b[<65;50;12M"]);
    s.eventually("wheel down", Duration::from_secs(5), || {
        let text = screen();
        (!footer(&text).starts_with("^b c new")).then_some(text)
    });
    // Ctrl-b PgUp reads a page up, and Ctrl-b still works from there: d detaches.
    s.ok(&["keys", &tui, "ctrl-b", "pageup"]);
    s.eventually("a page up", Duration::from_secs(5), || {
        let text = screen();
        (!text.contains("lines 258–279 of 301")).then_some(text)
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

/// Asks for mouse reports (press and release, SGR), then shows each read it gets.
const MOUSE_ECHO: &str = r#"
import os, tty
os.write(1, b"\x1b[?1000h\x1b[?1006hready\r\n")
tty.setraw(0)
while True:
    b = os.read(0, 1024)
    if not b:
        break
    os.write(1, repr(b).encode() + b"\r\n")
"#;

#[test]
fn the_mouse_picks_terminals_and_reaches_programs_that_ask_for_it() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    inner(&["run", "--bg", "--name", "plain", "--", "sleep", "600"]);
    let clicky = first_field(&inner(&[
        "run", "--bg", "--name", "clicky", "--", "python3", "-c", MOUSE_ECHO,
    ]));
    let tui = tui_on_inner(&s);
    let header = || {
        right_of_sidebar(&s.ok(&["read", &tui]))
            .first()
            .cloned()
            .unwrap_or_default()
    };
    s.eventually("plain selected", Duration::from_secs(6), || {
        let h = header();
        (!h.trim_start().starts_with("plain")).then_some(h)
    });
    // A click on the second terminal in the sidebar (rows 3-4) picks it.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;3M\x1b[<0;5;3m"]);
    s.eventually("clicky selected", Duration::from_secs(5), || {
        let h = header();
        (!h.trim_start().starts_with("clicky")).then_some(h)
    });
    // A click at column 41, row 6 is column 10, row 5 of the program's screen.
    let got = || inner(&["read", &clicky]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;41;6M\x1b[<0;41;6m"]);
    s.eventually("the click", Duration::from_secs(5), || {
        let text = got();
        (!(text.contains("[<0;10;5M") && text.contains("[<0;10;5m"))).then_some(text)
    });
    // Its wheel too; Shift and the wheel stay corral's (nothing to scroll back here).
    s.ok(&["send", &tui, "--no-enter", "\x1b[<64;41;6M"]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<68;41;6M"]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;42;6M"]);
    s.eventually("the wheel", Duration::from_secs(5), || {
        let text = got();
        (!(text.contains("[<64;10;5M") && text.contains("[<0;11;5M"))).then_some(text)
    });
    let text = got();
    assert!(!text.contains("[<68;"), "{text}");
    assert!(
        !s.ok(&["read", &tui]).contains("scrollback ·"),
        "the wheel went to the program, not the scrollback"
    );
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

fn base64_decode(s: &str) -> Vec<u8> {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buf = 0u32;
    let mut bits = 0;
    for c in s.bytes().filter(|c| *c != b'=') {
        buf = (buf << 6) | T.iter().position(|t| *t == c).unwrap() as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    out
}

fn paths(turn: &Value) -> Vec<(String, String)> {
    turn["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap().to_string(),
                f["status"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn each_turn_records_exactly_what_it_changed_and_skips_edits_between_turns() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &id, "add the parser", "--wait", "--timeout", "10"]);
    let t1 = s.settled_turn(&id, 1);
    assert_eq!(t1["input"], "add the parser");
    assert_eq!(t1["review"], "unreviewed");
    assert_eq!(
        paths(&t1),
        vec![
            ("NOTES.fake.md".into(), "A".into()),
            ("fake-out/1.txt".into(), "A".into())
        ]
    );
    assert!(s.ok(&["diff", &id, "1"]).contains("+- add the parser"));
    // An edit by hand between turns is noticed and not blamed on the next turn.
    std::fs::write(repo.join("README.md"), "edited by a person\n").unwrap();
    s.ok(&["send", &id, "write the tests", "--wait", "--timeout", "10"]);
    let t2 = s.settled_turn(&id, 2);
    assert_eq!(t2["gap"], true);
    assert_eq!(
        paths(&t2),
        vec![
            ("NOTES.fake.md".into(), "M".into()),
            ("fake-out/2.txt".into(), "A".into())
        ]
    );
    assert_eq!(s.get(&id)["turns_unreviewed"], 2);
    // The repository itself was not touched: no new commits, branches, tags or index
    // changes. corral's one ref of its own holds the saved ledger.
    let git = |args: &[&str]| {
        String::from_utf8(
            Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    assert_eq!(git(&["rev-list", "--count", "HEAD"]).trim(), "1");
    let refs = git(&["for-each-ref", "--format=%(refname)"]);
    let refs: Vec<&str> = refs.lines().collect();
    assert_eq!(refs.len(), 2, "{refs:?}");
    assert!(refs.contains(&"refs/corral/ledger"), "{refs:?}");
    assert!(
        git(&["diff", "--cached", "--name-only"]).trim().is_empty(),
        "nothing staged"
    );
}

#[test]
fn undo_restores_a_turn_redo_reapplies_it_and_later_edits_block_it() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &id, "first", "--wait", "--timeout", "10"]);
    s.settled_turn(&id, 1);
    s.ok(&["send", &id, "second", "--wait", "--timeout", "10"]);
    s.settled_turn(&id, 2);
    let notes = || std::fs::read_to_string(repo.join("NOTES.fake.md")).unwrap();
    assert_eq!(notes(), "- first\n- second\n");

    s.ok(&["undo", &id, "2"]);
    assert_eq!(notes(), "- first\n");
    assert!(!repo.join("fake-out/2.txt").exists());
    assert_eq!(s.turns(&[&id])[1]["review"], "undone");

    s.ok(&["redo", &id, "2"]);
    assert_eq!(notes(), "- first\n- second\n");
    assert!(repo.join("fake-out/2.txt").exists());

    // A person edits a file the turn touched: undo refuses and changes nothing.
    std::fs::write(repo.join("NOTES.fake.md"), "- first\n- second\n- mine\n").unwrap();
    let out = s.cli(&["undo", &id, "2"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stdout).contains("NOTES.fake.md"));
    assert_eq!(notes(), "- first\n- second\n- mine\n");
    assert!(
        repo.join("fake-out/2.txt").exists(),
        "not even the untouched file"
    );
    // Forced, it goes through, and the backup still holds the edit.
    let out = s.ok(&["undo", &id, "2", "--force"]);
    assert_eq!(notes(), "- first\n");
    let backup = out
        .split("--source=")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
    let kept = Command::new("git")
        .args(["show", &format!("{backup}:NOTES.fake.md")])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&kept.stdout).contains("- mine"));
}

#[test]
fn concurrent_turns_in_one_checkout_are_flagged_and_undo_waits_for_the_other_agent() {
    let s = Server::start("");
    let repo = s.repo("app");
    let cwd = repo.to_str().unwrap();
    let fast = first_field(&s.ok(&["run", "--bg", "--cwd", cwd, "--", "sh", FAKE]));
    let slow = first_field(
        &s.cmd()
            .env("FAKE_AGENT_STEP", "1.2")
            .args(["run", "--bg", "--cwd", cwd, "--", "sh", FAKE])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &slow, "long refactor"]);
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &fast, "quick fix", "--wait", "--timeout", "10"]);
    s.settled_turn(&fast, 1);
    let refused = s.cli(&["undo", &fast, "1"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("is working in this checkout"));
    s.ok(&["wait", &slow, "--timeout", "10"]);
    let a = s.settled_turn(&fast, 1);
    let b = s.settled_turn(&slow, 1);
    assert_eq!(a["overlaps"], json!([format!("{slow} turn 1")]));
    assert_eq!(b["overlaps"], json!([format!("{fast} turn 1")]));
}

#[test]
fn turns_outside_git_are_recorded_without_snapshots_and_the_ledger_can_be_off() {
    let s = Server::start("");
    let plain = s.dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        plain.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &id, "anything", "--wait", "--timeout", "10"]);
    let t = s.settled_turn(&id, 1);
    assert_eq!(t["review"], "empty");
    assert_eq!(t["error"], "not in a git repository");
    assert_eq!(t["end_state"], "done");

    let repo = s.repo("app");
    let off = first_field(&s.ok(&[
        "run",
        "--bg",
        "--no-ledger",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &off, "anything", "--wait", "--timeout", "10"]);
    assert!(s.turns(&[&off]).is_empty());
}

#[test]
fn the_review_queue_in_the_tui_keeps_and_undoes_turns() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let cwd = repo.to_str().unwrap();
    let a = first_field(&inner(&[
        "run", "--bg", "--name", "alpha", "--cwd", cwd, "--", "sh", FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &a, "one", "--wait", "--timeout", "10"]);
    inner(&["send", &a, "two", "--wait", "--timeout", "10"]);
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x110",
        "--",
        BIN,
        "--session",
        "inner",
        "review",
    ]));
    s.eventually("queue", Duration::from_secs(8), || {
        let text = s.ok(&["read", &tui]);
        (!(text.contains("Review · 2 turns waiting") && text.contains("+- one"))).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "y"]); // keep turn 1
    s.eventually("one left", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Review · 1 turn waiting")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "u"]); // undo turn 2
    s.eventually("empty", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Nothing to review")).then_some(text)
    });
    assert_eq!(
        std::fs::read_to_string(repo.join("NOTES.fake.md")).unwrap(),
        "- one\n"
    );
    let reviews: Vec<String> = serde_json::from_str::<Vec<Value>>(&inner(&["turns", "--json", &a]))
        .unwrap()
        .iter()
        .map(|t| t["review"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(reviews, vec!["kept", "undone"]);
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

#[test]
fn an_answered_prompt_keeps_one_turn_when_the_agent_clears_its_status_first() {
    // Claude Code clears the blocked record once a prompt is answered. Some agents then
    // report working again, some go straight on to done; either way it is one turn.
    let s = Server::start("");
    for mode in ["clear+working", "clear"] {
        let repo = s.repo(&mode.replace('+', "-"));
        let out = s
            .cmd()
            .env("FAKE_AGENT_AFTER_PROMPT", mode)
            .args([
                "run",
                "--bg",
                "--cwd",
                repo.to_str().unwrap(),
                "--",
                "sh",
                FAKE,
            ])
            .output()
            .unwrap();
        let id = first_field(&String::from_utf8_lossy(&out.stdout));
        std::thread::sleep(Duration::from_millis(400));
        s.ok(&["send", &id, "delete the old build"]);
        s.eventually("the prompt", Duration::from_secs(10), || {
            (s.get(&id)["summary"] != "blocked").then(|| "not blocked yet".into())
        });
        s.ok(&["send", &id, "y"]);
        let t = s.settled_turn(&id, 1);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(s.turns(&[&id]).len(), 1, "{mode}: one prompt, one turn");
        assert_eq!(t["end_state"], "done", "{mode}");
        assert_eq!(
            paths(&t),
            vec![
                ("NOTES.fake.md".into(), "A".into()),
                ("fake-out/1.txt".into(), "A".into())
            ],
            "{mode}: the work done after the answer is in the turn"
        );
    }
}

#[test]
fn a_turn_held_after_an_answered_prompt_closes_once_the_agent_goes_silent() {
    let s = Server::start("");
    let repo = s.repo("app");
    // Answered, the agent clears its status and then says and prints nothing more.
    let agent = r#"printf '\033]7501;state=idle\033\\'
read -r task
printf '\033]7501;state=working\033\\working on %s\n' "$task"
printf '\033]7501;state=blocked:kind=permission\033\\Allow? '
read -r answer
printf '\033]7501;state=clear\033\\ok\n'
sleep 60"#;
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        agent,
    ]));
    std::thread::sleep(Duration::from_millis(300));
    s.ok(&["send", &id, "go"]);
    s.eventually("the prompt", Duration::from_secs(10), || {
        (s.get(&id)["summary"] != "blocked").then(|| "not blocked yet".into())
    });
    s.ok(&["send", &id, "y"]);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        s.get(&id)["turn_open"],
        true,
        "held open just after the answer"
    );
    let t = s.settled_turn(&id, 1);
    assert_eq!(t["end_state"], "cleared");
    assert!(t["ended_ms"].as_u64().unwrap() - t["started_ms"].as_u64().unwrap() >= 5000);
}

#[test]
fn a_turn_the_agent_starts_on_its_own_is_recorded_and_labelled() {
    // Claude Code starts a turn by itself when a background task it launched ends.
    let s = Server::start("");
    let repo = s.repo("app");
    let agent = r#"printf '\033]7501;state=idle\033\\'
sleep 1
printf '\033]7501;state=working\033\\'
sleep 0.5
echo hello > self-started.txt
printf '\033]7501;state=done\033\\'
sleep 60"#;
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        agent,
    ]));
    let t = s.settled_turn(&id, 1);
    assert_eq!(t["input"].as_str().unwrap_or(""), "", "no prompt was sent");
    assert_eq!(paths(&t), vec![("self-started.txt".into(), "A".into())]);
    let listing = s.ok(&["turns", &id]);
    assert!(listing.contains("(started by the agent)"), "{listing}");
}

/// Claude Code running under Termaxa's hook, step by step on stdin: a refusal is a
/// desktop notification (the bytes Termaxa puts in `terminalSequence`), and the
/// agent goes on working.
const REFUSING_AGENT: &str = r#"printf '\033]7501;state=idle\033\\'
read -r task
printf '\033]7501;state=working\033\\working on %s\n' "$task"
read -r step
printf '\033]777;notify;Termaxa;refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main)\007'
read -r step
printf '\033]7501;state=blocked:kind=permission\033\\Allow? '
read -r answer
printf '\033]7501;state=clear\033\\\033]7501;state=working\033\\'
echo pushed > notes.txt
read -r step
printf '\033]7501;state=done\033\\'
sleep 60"#;

const REFUSAL: &str = "Termaxa: refused: Force pushes are blocked by policy. Open a PR instead. \
                       (git push --force origin main)";

fn attention(s: &Server, id: &str) -> String {
    s.get(id)["attention"]["reason"]
        .as_str()
        .unwrap_or("none")
        .to_string()
}

#[test]
fn a_refusal_notice_needs_attention_until_acked_and_stays_on_its_turn() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "agent",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        REFUSING_AGENT,
    ]));
    std::thread::sleep(Duration::from_millis(300));
    s.ok(&["send", &id, "tidy up and push"]);
    s.eventually("working", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["summary"] != "working" || t["turn_open"] != true).then(|| t.to_string())
    });
    assert_eq!(attention(&s, &id), "none");

    // `corral wait --until attention` returns on the refusal.
    let waiter = s
        .cmd()
        .args(["wait", &id, "--until", "attention", "--timeout", "10"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(500));
    s.ok(&["send", &id, "x"]);
    let out = waiter.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("attention: working Termaxa: refused: Force pushes are blocked"),
        "{said}"
    );

    // The agent goes on working; the refusal is what needs you.
    let t = s.get(&id);
    assert_eq!(t["summary"], "working");
    assert_eq!(t["attention"]["reason"], "notice");
    assert_eq!(t["attention"]["from"], "notify");
    assert_eq!(t["attention"]["msg"], REFUSAL);
    assert!(t["attention"]["kind"].is_null());
    assert_eq!(t["notice"]["title"], "Termaxa");
    let ls = s.ok(&["ls"]);
    let row = ls.lines().find(|l| l.starts_with(&id)).unwrap();
    assert!(
        row.contains("working!") && row.contains("Termaxa: refused: Force pushes are blocked"),
        "{ls}"
    );

    // A permission prompt outranks it, and once answered the refusal is back.
    s.ok(&["send", &id, "x"]);
    s.eventually("the prompt", Duration::from_secs(5), || {
        (attention(&s, &id) != "blocked").then(|| s.get(&id).to_string())
    });
    s.ok(&["send", &id, "y"]);
    s.eventually("the refusal again", Duration::from_secs(5), || {
        (attention(&s, &id) != "notice").then(|| s.get(&id).to_string())
    });

    // It outranks done too, and it is kept on the turn it happened in.
    s.ok(&["send", &id, "x"]);
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["end_state"], "done");
    assert_eq!(paths(&turn), vec![("notes.txt".into(), "A".into())]);
    let notices = turn["notices"].as_array().unwrap();
    assert_eq!(notices.len(), 1, "{turn}");
    assert_eq!(notices[0]["title"], "Termaxa");
    assert_eq!(
        notices[0]["body"],
        "refused: Force pushes are blocked by policy. Open a PR instead. (git push --force origin main)"
    );
    assert_eq!(attention(&s, &id), "notice");
    let listing = s.ok(&["turns", &id]);
    assert!(listing.contains("⚠1 "), "{listing}");
    assert!(listing.contains(&format!("     ⚠ {REFUSAL}")), "{listing}");

    // Looking at it clears it; the terminal still says what the last notice was.
    s.ok(&["ack", &id]);
    let t = s.get(&id);
    assert!(t["attention"].is_null(), "{t}");
    assert_eq!(t["notice"]["body"], notices[0]["body"]);
}

#[test]
fn a_notice_from_any_program_is_attention_even_outside_a_turn() {
    let s = Server::start("");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        "sh",
        "-c",
        r"printf '\033]777;notify;Build;tests passed\007'; sleep 60",
    ]));
    s.eventually("the notice", Duration::from_secs(5), || {
        (attention(&s, &id) != "notice").then(|| s.get(&id).to_string())
    });
    let t = s.get(&id);
    assert_eq!(t["attention"]["msg"], "Build: tests passed");
    assert!(s.turns(&[&id]).is_empty());
    s.ok(&["ack", &id]);
    assert_eq!(attention(&s, &id), "none");
}

#[test]
fn the_tui_flashes_a_notice_and_acks_it_only_once_you_look() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let repo = s.repo("app");
    inner(&["run", "--bg", "--name", "build", "--", "sleep", "60"]);
    let a = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        "-c",
        REFUSING_AGENT,
    ]));
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!(text.contains("alpha") && text.contains("build"))).then_some(text)
    });
    inner(&["send", &a, "tidy up and push"]);
    s.eventually("working", Duration::from_secs(5), || {
        (in_get(&a)["summary"] != "working").then(|| "not yet".into())
    });
    // The TUI shows build; the refusal comes from alpha.
    inner(&["send", &a, "x"]);
    s.eventually("the flash", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("⚠ alpha")).then_some(text)
    });
    let text = s.ok(&["read", &tui]);
    assert!(
        text.contains("Termaxa: refused: Force pushes are blocked"),
        "{text}"
    );
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        in_get(&a)["attention"]["reason"],
        "notice",
        "not acked unseen"
    );

    // Ctrl-b a goes to it, and that is looking at it.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "a"]);
    s.eventually("acked", Duration::from_secs(5), || {
        let t = in_get(&a);
        (!t["attention"].is_null()).then(|| t.to_string())
    });

    // Finish the turn: the review queue marks it and shows the refusal.
    inner(&["send", &a, "x"]);
    s.eventually("the prompt", Duration::from_secs(5), || {
        (in_get(&a)["summary"] != "blocked").then(|| "not yet".into())
    });
    inner(&["send", &a, "y"]);
    inner(&["send", &a, "x"]);
    s.eventually("turn closed", Duration::from_secs(10), || {
        let turns: Vec<Value> = serde_json::from_str(&inner(&["turns", "--json", &a])).unwrap();
        match turns.first() {
            Some(t) if t["state"] == "finished" => None,
            other => Some(format!("{other:?}")),
        }
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "v"]);
    s.eventually("review", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!(text.contains("⚠1 ") && text.contains("⚠ Termaxa: refused: Force pushes")))
            .then_some(text)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

#[test]
fn a_tui_started_after_a_refusal_shows_it_and_acks_it() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    inner(&["run", "--bg", "--name", "build", "--", "sleep", "60"]);
    let a = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--",
        "sh",
        "-c",
        REFUSING_AGENT,
    ]));
    std::thread::sleep(Duration::from_millis(300));
    inner(&["send", &a, "tidy up and push"]);
    s.eventually("working", Duration::from_secs(5), || {
        (in_get(&a)["summary"] != "working").then(|| "not yet".into())
    });
    inner(&["send", &a, "x"]);
    s.eventually("the notice", Duration::from_secs(5), || {
        (in_get(&a)["attention"]["reason"] != "notice").then(|| "not yet".into())
    });
    // It opens on the terminal that needs you, says why, and that counts as seen.
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("the flash", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Termaxa: refused: Force pushes are blocked")).then_some(text)
    });
    s.eventually("acked", Duration::from_secs(5), || {
        let t = in_get(&a);
        (!t["attention"].is_null()).then(|| t.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

#[test]
fn a_notice_on_the_terminal_you_are_on_waits_until_you_type_or_pick_it() {
    // You may be away with the agent focused: having it on screen is not seeing it.
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let agent = r#"printf '\033]7501;state=idle\033\\'
read -r task
printf '\033]7501;state=working\033\\working on %s\n' "$task"
while read -r call; do
  printf '\033]777;notify;Termaxa;refused: not here. (%s)\007' "$call"
done"#;
    let a = first_field(&inner(&[
        "run", "--bg", "--name", "alpha", "--", "sh", "-c", agent,
    ]));
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("alpha")).then_some(text)
    });
    inner(&["send", &a, "tidy up"]);
    s.eventually("working", Duration::from_secs(5), || {
        (in_get(&a)["summary"] != "working").then(|| "not yet".into())
    });
    inner(&["send", &a, "git push"]);
    s.eventually("the flash", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Termaxa: refused: not here. (git push)")).then_some(text)
    });
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        in_get(&a)["attention"]["reason"],
        "notice",
        "on screen is not seen"
    );

    // Typing into it is looking at it.
    s.ok(&["send", &tui, "--no-enter", "x"]);
    s.eventually("acked by typing", Duration::from_secs(5), || {
        let t = in_get(&a);
        (!t["attention"].is_null()).then(|| t.to_string())
    });

    // So is picking it again with Ctrl-b a. (The typed "x" starts this line.)
    inner(&["send", &a, "again"]);
    s.eventually("a second notice", Duration::from_secs(5), || {
        let t = in_get(&a);
        (t["attention"]["msg"] != "Termaxa: refused: not here. (xagain)").then(|| t.to_string())
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "a"]);
    s.eventually("acked by Ctrl-b a", Duration::from_secs(5), || {
        let t = in_get(&a);
        (!t["attention"].is_null()).then(|| t.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

fn wrap_note(method: &str, id: &str, data: &[u8]) -> String {
    use base64::Engine;
    let data = base64::engine::general_purpose::STANDARD.encode(data);
    json!({"jsonrpc": "2.0", "method": method, "params": {"id": id, "data": data}}).to_string()
}

fn decoded(note: &Value) -> String {
    use base64::Engine;
    let data = note["params"]["data"].as_str().unwrap();
    String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn the_wrap_api_feeds_a_terminal_whose_program_runs_elsewhere() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut w = Rpc::connect(&s);
    let opened = w.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "agent", "rows": 20, "cols": 90}),
    );
    let id = opened["result"]["id"].as_str().unwrap().to_string();
    assert_eq!(opened["result"]["wrapped"], true);
    w.call("wrap.started", json!({"id": id, "pid": 0}));

    // The program reports, the person types a task in the other terminal, files change.
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=idle:app=fake\x1b\\> ",
    ));
    w.send_line(&wrap_note("wrap.typed", &id, b"fix the bug\r"));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
    // Edit once the turn's start snapshot exists, as an agent does after reading.
    s.eventually("the turn's start snapshot", Duration::from_secs(5), || {
        let turns = s.turns(&[&id]);
        (turns.first().is_none_or(|t| t["base"].is_null())).then(|| format!("{turns:?}"))
    });
    std::fs::write(repo.join("fix.txt"), "fixed\n").unwrap();
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=done:app=fake\x1b\\",
    ));
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "fix the bug");
    assert_eq!(paths(&turn), vec![("fix.txt".into(), "A".into())]);

    // Input sent through corral goes back to the wrapper, for the program.
    s.ok(&["send", &id, "--no-enter", "hello"]);
    assert_eq!(decoded(&w.note("wrap.input")), "hello");

    // The terminal it runs in decides its size: other clients can't change it.
    let mut other = Rpc::connect(&s);
    let r = other.call("terminal.resize", json!({"id": id, "rows": 10, "cols": 40}));
    assert_eq!(
        (r["result"]["rows"].clone(), r["result"]["cols"].clone()),
        (json!(20), json!(90))
    );
    w.call("wrap.resize", json!({"id": id, "rows": 30, "cols": 100}));
    assert_eq!(
        (s.get(&id)["rows"].clone(), s.get(&id)["cols"].clone()),
        (json!(30), json!(100))
    );

    // Only the wrapper feeds it, and it can't be restarted from here.
    let r = other.call("wrap.output", json!({"id": id, "data": ""}));
    assert!(
        r["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not wrapped by this connection"),
        "{r}"
    );
    let out = s.cli(&["restart", &id]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("corral wrap"));

    // A wrapper that disappears took the program's terminal: a hangup ends the turn.
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
    s.eventually("second turn", Duration::from_secs(5), || {
        (s.get(&id)["turn_open"] != true).then(|| s.get(&id).to_string())
    });
    drop(w);
    s.eventually("hangup", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["life"] != "exited" || t["exit_signal"] != "Hangup").then(|| t.to_string())
    });
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["end_state"], "exited");
}

#[test]
fn a_long_pasted_prompt_is_the_turns_whole_input() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut w = Rpc::connect(&s);
    let opened = w.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "agent", "rows": 20, "cols": 90}),
    );
    let id = opened["result"]["id"].as_str().unwrap().to_string();
    w.call("wrap.started", json!({"id": id, "pid": 0}));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=idle:app=fake\x1b\\> ",
    ));

    // A draft thrown away with Ctrl-C, then a task of about 2,500 characters pasted
    // in the way a terminal sends it: bracketed, in pieces, with carriage returns for
    // its line breaks.
    w.send_line(&wrap_note("wrap.typed", &id, b"a draft\x03"));
    let task: String = (1..=40)
        .map(|n| format!("Step {n}: measure it, change it, test it, and measure it again.\n"))
        .collect();
    let body = task.replace('\n', "\r");
    let pieces: Vec<&[u8]> = body.as_bytes().chunks(1000).collect();
    for (i, piece) in pieces.iter().enumerate() {
        let mut data = Vec::new();
        if i == 0 {
            data.extend_from_slice(b"\x1b[200~");
        }
        data.extend_from_slice(piece);
        if i == pieces.len() - 1 {
            data.extend_from_slice(b"\x1b[201~\r");
        }
        w.send_line(&wrap_note("wrap.typed", &id, &data));
    }

    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=done:app=fake\x1b\\",
    ));
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], task.trim_end());
}

/// A turn through the wrap API that adds `file` with `body`: what an agent does.
fn wrapped_turn(
    s: &Server,
    w: &mut Rpc,
    id: &str,
    repo: &std::path::Path,
    prompt: &str,
    file: &str,
    body: &str,
) {
    let n = s.turns(&[id]).len() + 1;
    w.send_line(&wrap_note(
        "wrap.output",
        id,
        b"\x1b]7501;state=idle:app=fake\x1b\\> ",
    ));
    w.send_line(&wrap_note(
        "wrap.typed",
        id,
        format!("{prompt}\r").as_bytes(),
    ));
    w.send_line(&wrap_note(
        "wrap.output",
        id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
    // Edit once the turn's start snapshot exists, as an agent does after reading.
    s.eventually("the turn's start snapshot", Duration::from_secs(5), || {
        let turns = s.turns(&[id]);
        (turns.get(n - 1).is_none_or(|t| t["base"].is_null())).then(|| format!("{turns:?}"))
    });
    std::fs::write(repo.join(file), body).unwrap();
    w.send_line(&wrap_note(
        "wrap.output",
        id,
        b"\x1b]7501;state=done:app=fake\x1b\\",
    ));
}

#[test]
fn turns_and_their_snapshots_survive_a_server_restart() {
    let s = Server::start("");
    let repo = s.repo("app");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let mut w = Rpc::connect(&s);
    let opened = w.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "agent", "rows": 20, "cols": 90}),
    );
    let id = opened["result"]["id"].as_str().unwrap().to_string();
    w.call("wrap.started", json!({"id": id, "pid": 0}));

    // Two turns: one kept, one left for review.
    wrapped_turn(
        &s,
        &mut w,
        &id,
        &repo,
        "write the notes",
        "notes.txt",
        "notes\n",
    );
    s.settled_turn(&id, 1);
    s.ok(&["keep", &id, "1"]);
    wrapped_turn(
        &s,
        &mut w,
        &id,
        &repo,
        "add the parser",
        "parser.rs",
        "fn parse() {}\n",
    );
    let before = s.settled_turn(&id, 2);
    assert_eq!(before["review"], "unreviewed");
    // The ref holds the ledger; branches and the log don't show it.
    assert!(git(&["for-each-ref"]).contains("refs/corral/ledger"));
    assert_eq!(git(&["log", "--all", "--oneline"]).lines().count(), 1);

    // The agent's terminal goes, the server restarts, and git prunes all it can.
    drop(w);
    s.restart();
    git(&["gc", "-q", "--prune=now"]);

    // The run comes back as a restored terminal, out of the way of `ls`.
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json", "--all"])).unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(
        (all[0]["name"].clone(), all[0]["restored"].clone()),
        (json!("agent"), json!(true))
    );
    let listed: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    assert!(listed.is_empty(), "{listed:?}");
    let restored = all[0]["id"].as_str().unwrap().to_string();

    // Its turns, as they were, and the one waiting for review is still waiting.
    let turns = s.turns(&[&restored]);
    let seen: Vec<(Value, Value, Value)> = turns
        .iter()
        .map(|t| (t["input"].clone(), t["review"].clone(), json!(paths(t))))
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                json!("write the notes"),
                json!("kept"),
                json!([["notes.txt", "A"]])
            ),
            (
                json!("add the parser"),
                json!("unreviewed"),
                json!([["parser.rs", "A"]])
            ),
        ]
    );
    let waiting = s.turns(&[]);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(
        (waiting[0]["base"].clone(), waiting[0]["head"].clone()),
        (before["base"].clone(), before["head"].clone())
    );

    // Its snapshots survived the gc: the diff is there, and undo and redo work.
    assert!(s.ok(&["diff", &restored, "2"]).contains("+fn parse() {}"));
    s.ok(&["undo", &restored, "2"]);
    assert!(!repo.join("parser.rs").exists());
    s.ok(&["redo", &restored, "2"]);
    assert_eq!(
        std::fs::read_to_string(repo.join("parser.rs")).unwrap(),
        "fn parse() {}\n"
    );

    // A new agent's terminal takes the name the earlier run had.
    let mut w2 = Rpc::connect(&s);
    let opened = w2.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "agent", "rows": 20, "cols": 90}),
    );
    assert_eq!(opened["result"]["name"], "agent", "{opened}");
    assert!(!s.cli(&["restart", &restored]).status.success());

    // And what the restored run's review changed was saved too.
    drop(w2);
    s.restart();
    let after = s.turns(&["--all"]);
    let reviews: Vec<&Value> = after.iter().map(|t| &t["review"]).collect();
    assert_eq!(reviews, vec!["kept", "kept"], "{after:?}");
}

#[test]
fn a_turn_open_when_the_server_stops_is_closed_when_it_starts_again() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut w = Rpc::connect(&s);
    let opened = w.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "agent", "rows": 20, "cols": 90}),
    );
    let id = opened["result"]["id"].as_str().unwrap().to_string();
    w.call("wrap.started", json!({"id": id, "pid": 0}));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=idle:app=fake\x1b\\> ",
    ));
    w.send_line(&wrap_note("wrap.typed", &id, b"refactor everything\r"));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
    s.eventually("the turn's start snapshot", Duration::from_secs(5), || {
        let turns = s.turns(&[&id]);
        (turns.first().is_none_or(|t| t["base"].is_null())).then(|| format!("{turns:?}"))
    });
    std::fs::write(repo.join("half.rs"), "// half done\n").unwrap();

    // The server stops in the middle of the turn, and starts again.
    s.restart();
    let turns = s.turns(&["--all"]);
    assert_eq!(turns.len(), 1, "{turns:?}");
    let t = &turns[0];
    assert_eq!(
        (
            t["state"].clone(),
            t["end_state"].clone(),
            t["review"].clone()
        ),
        (json!("finished"), json!("stopped"), json!("unreviewed"))
    );
    assert_eq!(t["input"], "refactor everything");
    assert_eq!(paths(t), vec![("half.rs".into(), "A".into())]);
    assert!(
        t["error"].as_str().unwrap().contains("server stopped"),
        "{t}"
    );
    drop(w);
}

#[test]
fn corral_wrap_runs_an_agent_in_another_terminal_and_records_its_turns() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    // The outer terminal stands in for a tmux or herdr pane.
    let pane = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "pane",
        "--cwd",
        repo.to_str().unwrap(),
        "--size",
        "20x90",
        "--",
        BIN,
        "--session",
        "inner",
        "wrap",
        "--name",
        "agent",
        "--",
        "sh",
        FAKE,
    ]));
    let mut id = String::new();
    s.eventually("the wrapped agent", Duration::from_secs(10), || {
        let list: Vec<Value> = serde_json::from_str(&inner(&["ls", "--json"])).ok()?;
        match list.iter().find(|t| t["name"] == "agent") {
            Some(t) if t["summary"] == "idle" && t["wrapped"] == true => {
                id = t["id"].as_str().unwrap().to_string();
                None
            }
            other => Some(format!("{other:?}")),
        }
    });
    assert_eq!(in_get(&id)["cwd"], repo.to_str().unwrap());
    assert!(in_get(&id)["pid"].as_u64().unwrap() > 0);
    // The pane's own process goes by the agent's name, so a multiplexer that picks
    // agents by process name (herdr) sees the agent. Its command line is corral's.
    let wrapper = s.get(&pane)["pid"].as_u64().unwrap();
    let comm = std::fs::read_to_string(format!("/proc/{wrapper}/comm")).unwrap();
    assert_eq!(comm.trim(), "sh");
    let cmdline = std::fs::read(format!("/proc/{wrapper}/cmdline")).unwrap();
    assert!(
        cmdline.starts_with(BIN.as_bytes()),
        "{}",
        String::from_utf8_lossy(&cmdline)
    );

    // Typed in the pane: the agent works, the pane shows it, corral records the turn.
    s.ok(&["send", &pane, "fix the bug"]);
    let inner_turn = |n: usize| {
        let mut last = Value::Null;
        s.eventually("turn recorded", Duration::from_secs(10), || {
            let turns: Vec<Value> =
                serde_json::from_str(&inner(&["turns", "--json", &id])).unwrap();
            match turns.get(n - 1) {
                Some(t) if t["state"] == "finished" && t["review"] != "open" => {
                    last = t.clone();
                    None
                }
                other => Some(format!("{other:?}")),
            }
        });
        last
    };
    let t1 = inner_turn(1);
    assert_eq!(t1["input"], "fix the bug");
    assert_eq!(
        paths(&t1),
        vec![
            ("NOTES.fake.md".into(), "A".into()),
            ("fake-out/1.txt".into(), "A".into())
        ]
    );
    s.eventually("passthrough", Duration::from_secs(5), || {
        let text = s.ok(&["read", &pane]);
        (!text.contains("Done: fix the bug")).then_some(text)
    });

    // Sent through corral instead: it reaches the agent in the pane.
    inner(&["send", &id, "second task"]);
    let t2 = inner_turn(2);
    assert_eq!(t2["input"], "second task");

    // Ctrl-D in the pane ends the agent; both sides see its exit code.
    s.ok(&["keys", &pane, "ctrl-d"]);
    s.eventually("exited", Duration::from_secs(10), || {
        let (a, p) = (in_get(&id), s.get(&pane));
        (a["life"] != "exited"
            || a["exit_code"] != 0
            || p["life"] != "exited"
            || p["exit_code"] != 0)
            .then(|| format!("{a} {p}"))
    });
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

#[test]
fn corral_wrap_passes_exit_codes_and_just_runs_when_it_cannot_record() {
    let s = Server::start("");
    let exited = |id: &str, code: i64| {
        s.eventually("exit", Duration::from_secs(10), || {
            let t = s.get(id);
            (t["life"] != "exited" || t["exit_code"] != code).then(|| t.to_string())
        });
    };
    // The program's exit code is the wrapper's, and corral records it too.
    let pane = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        BIN,
        "--session",
        "inner",
        "wrap",
        "--name",
        "three",
        "--",
        "sh",
        "-c",
        "exit 3",
    ]));
    exited(&pane, 3);
    let list: Vec<Value> =
        serde_json::from_str(&s.ok(&["--session", "inner", "ls", "--json"])).unwrap();
    let three = list.iter().find(|t| t["name"] == "three").unwrap();
    assert_eq!(
        (three["life"].clone(), three["exit_code"].clone()),
        (json!("exited"), json!(3))
    );

    // Inside one of corral's own terminals the server records it anyway: no second terminal.
    let before = s.ok(&["ls"]).lines().count();
    let pane = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        BIN,
        "wrap",
        "--",
        "sh",
        "-c",
        "echo plain; exit 4",
    ]));
    exited(&pane, 4);
    assert!(s.ok(&["read", &pane]).contains("plain"));
    assert_eq!(
        s.ok(&["ls"]).lines().count(),
        before + 1,
        "only the pane itself"
    );

    // No server can be reached: say so once, and run the program anyway.
    let script = format!(
        "CORRAL_RUNTIME_DIR=/proc/nope {BIN} --session nope wrap -- sh -c 'echo still runs; exit 5'"
    );
    let pane = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", &script]));
    exited(&pane, 5);
    let text = s.ok(&["read", &pane]);
    assert!(
        text.contains("without recording it") && text.contains("still runs"),
        "{text}"
    );
    let _ = s.cli(&["--session", "inner", "server", "stop"]);
}

/// The answers to `CSI c` and to the status probe in `data`, in order.
fn answers(data: &[u8]) -> Vec<&'static str> {
    let mut seen = Vec::new();
    for (i, _) in data.iter().enumerate().filter(|(_, b)| **b == 0x1b) {
        let rest = &data[i..];
        if rest.starts_with(b"\x1b]7501;?") {
            seen.push("probe");
        } else if let Some(params) = rest.strip_prefix(b"\x1b[?") {
            let n = params
                .iter()
                .position(|b| !matches!(b, b'0'..=b'9' | b';'))
                .unwrap_or(params.len());
            if params.get(n) == Some(&b'c') {
                seen.push("csi c");
            }
        }
    }
    seen
}

/// Inside tmux, which doesn't know OSC 7501, a wrapped program asking the usual way
/// gets the probe's answer from corral, in its place among tmux's own answers, and
/// every answer exactly once. Skipped where tmux isn't installed.
#[test]
fn corral_wrap_answers_the_status_probe_in_order_inside_tmux() {
    if Command::new("tmux").arg("-V").output().is_err() {
        eprintln!("skipped: tmux isn't installed");
        return;
    }
    let s = Server::start("");
    let out = s.dir.join("answers");
    // What Claude Code asks first: background colour, kitty keyboard, the status
    // probe, each followed by CSI c.
    let script = s.dir.join("ask.py");
    std::fs::write(
        &script,
        format!(
            r#"import os, select, tty
tty.setraw(0)
os.write(1, b"\x1b]11;?\x07\x1b[c\x1b[?u\x1b[c\x1b]7501;?\x07\x1b[c")
got = b""
while select.select([0], [], [], 1.5)[0]:
    got += os.read(0, 1024)
open({out:?} + ".part", "wb").write(got)
os.rename({out:?} + ".part", {out:?})
"#,
            out = out.to_str().unwrap()
        ),
    )
    .unwrap();
    let socket = format!("corral-e2e-{}", rand_suffix());
    let tmux = |args: &[&str]| {
        Command::new("tmux")
            .args(["-L", &socket, "-f", "/dev/null"])
            .args(args)
            .env("CORRAL_RUNTIME_DIR", &s.dir)
            .env("CORRAL_CONFIG", s.dir.join("config.toml"))
            .env_remove("CORRAL_SOCKET")
            .env_remove("CORRAL_TERMINAL_ID")
            .env_remove("TMUX")
            .output()
            .unwrap()
    };
    let started = tmux(&[
        "new-session",
        "-d",
        "-x",
        "100",
        "-y",
        "30",
        &format!("{BIN} wrap --name ask -- python3 {}", script.display()),
    ]);
    assert!(
        started.status.success(),
        "tmux: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    let mut got = Vec::new();
    s.eventually(
        "the answers",
        Duration::from_secs(15),
        || match std::fs::read(&out) {
            Ok(b) => {
                got = b;
                None
            }
            Err(e) => Some(e.to_string()),
        },
    );
    let _ = tmux(&["kill-server"]);
    assert_eq!(
        answers(&got),
        ["csi c", "csi c", "probe", "csi c"],
        "{:?}",
        String::from_utf8_lossy(&got)
    );
    let list: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    assert!(
        list.iter()
            .any(|t| t["name"] == "ask" && t["wrapped"] == true),
        "{list:?}"
    );
}

/// What a turn's agent ran, from `ran`: (what, ok) for each call.
fn calls(turn: &Value) -> Vec<(String, Value)> {
    turn["ran"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    (
                        r["what"].as_str().unwrap_or("").to_string(),
                        r["ok"].clone(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn each_turn_lists_what_its_agent_ran_from_the_agents_session_log() {
    let s = Server::start("");
    let repo = s.repo("app");
    let config = s.dir.join("claude-config");
    // Only the agent's environment says where its config is, so the server has to
    // look there for the session log.
    let out = s
        .cmd()
        .env("CLAUDE_CONFIG_DIR", &config)
        .args([
            "run",
            "--bg",
            "--cwd",
            repo.to_str().unwrap(),
            "--",
            "python3",
            FAKE_CLAUDE,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let id = first_field(&String::from_utf8_lossy(&out.stdout));
    std::thread::sleep(Duration::from_millis(600));

    // The log is written a moment after the fact, as Claude Code writes it; the turn is
    // read again once it has caught up.
    let until = |n: usize, want: Vec<(&str, Value)>| {
        let want: Vec<(String, Value)> = want
            .into_iter()
            .map(|(w, ok)| (w.to_string(), ok))
            .collect();
        let mut turn = Value::Null;
        s.eventually("the turn's calls", Duration::from_secs(10), || {
            let t = s.settled_turn(&id, n);
            if calls(&t) == want {
                turn = t;
                None
            } else {
                Some(format!("{:?}", calls(&t)))
            }
        });
        turn
    };
    s.ok(&[
        "send",
        &id,
        "make notes: `echo hi > notes.txt` then `ls /nope`",
        "--wait",
        "--timeout",
        "10",
    ]);
    let t1 = until(
        1,
        vec![
            ("echo hi > notes.txt", json!(true)),
            ("ls /nope", json!(false)),
        ],
    );
    assert_eq!(t1["ran"][0]["tool"], "Bash");
    assert!(
        t1["ran"][1]["error"]
            .as_str()
            .unwrap()
            .starts_with("Exit code "),
        "{}",
        t1["ran"][1]
    );
    assert!(
        t1["log"]
            .as_str()
            .unwrap()
            .starts_with(config.to_str().unwrap()),
        "{}",
        t1["log"]
    );
    let shown = s.ok(&["ran", &id, "1"]);
    assert!(shown.contains("ran 2 commands · 1 failed"), "{shown}");
    assert!(shown.contains("$ echo hi > notes.txt"), "{shown}");
    assert!(shown.contains("✗ $ ls /nope"), "{shown}");
    let listed = s.ok(&["turns", &id]);
    assert!(listed.contains("✗ $ ls /nope → Exit code "), "{listed}");

    // A prompt answered no is a call that failed, and a subagent's calls are named by
    // the task it was given.
    let out = s.ok(&[
        "send",
        &id,
        "deny, then a subagent: `touch denied.txt`",
        "--wait",
        "--timeout",
        "10",
    ]);
    assert!(out.contains("turn: blocked"), "{out}");
    s.ok(&["send", &id, "n", "--wait", "--timeout", "10"]);
    let t2 = until(
        2,
        vec![
            ("touch denied.txt", json!(false)),
            ("Look around", json!(true)),
            ("ls", json!(true)),
        ],
    );
    assert!(!repo.join("denied.txt").exists());
    assert!(
        t2["ran"][0]["error"]
            .as_str()
            .unwrap()
            .starts_with("The user doesn't want to proceed")
    );
    assert_eq!(t2["ran"][1]["tool"], "Agent");
    assert_eq!(t2["ran"][2]["by"], "agent: Look around");
    assert_eq!(
        t1["ran"].as_array().unwrap().len(),
        2,
        "turn 1 keeps only its own calls"
    );

    // What ran is saved with the turn and comes back after a restart.
    s.restart();
    let restored: Vec<Value> = s.turns(&["--all"]);
    let t1 = restored
        .iter()
        .find(|t| t["input"].as_str().unwrap_or("").starts_with("make notes"))
        .expect("turn 1 restored");
    assert_eq!(
        calls(t1),
        vec![
            ("echo hi > notes.txt".to_string(), json!(true)),
            ("ls /nope".to_string(), json!(false))
        ]
    );
}

/// Each changed file of a turn with the agents credited for it: (path, by).
fn credits(turn: &Value) -> Vec<(String, Value)> {
    turn["files"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|f| {
                    let by = f.get("by").cloned().unwrap_or(json!([]));
                    (f["path"].as_str().unwrap_or("").to_string(), by)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn in_a_shared_checkout_each_file_is_credited_and_undo_leaves_the_other_agents_alone() {
    let s = Server::start("");
    let repo = s.repo("app");
    let config = s.dir.join("claude-config");
    let start = |name: &str| {
        let out = s
            .cmd()
            .env("CLAUDE_CONFIG_DIR", &config)
            .args([
                "run",
                "--bg",
                "--name",
                name,
                "--cwd",
                repo.to_str().unwrap(),
            ])
            .args(["--", "python3", FAKE_CLAUDE])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        first_field(&String::from_utf8_lossy(&out.stdout))
    };
    let alpha = start("alpha");
    let beta = start("beta");
    std::thread::sleep(Duration::from_millis(600));

    // alpha writes two files and works on. Meanwhile beta writes one of its own, and
    // one that alpha wrote too.
    s.ok(&[
        "send",
        &alpha,
        "[write a.txt: from alpha] [write c.txt: alpha's] `sleep 2`",
    ]);
    std::thread::sleep(Duration::from_millis(900));
    s.ok(&[
        "send",
        &beta,
        "[write b.txt: from beta] [write c.txt: beta's]",
        "--wait",
        "--timeout",
        "10",
    ]);
    let credited = |id: &str, want: Vec<(&str, Value)>| {
        let want: Vec<(String, Value)> =
            want.into_iter().map(|(p, b)| (p.to_string(), b)).collect();
        s.eventually("the turn's credits", Duration::from_secs(12), || {
            let got = credits(&s.settled_turn(id, 1));
            if got == want {
                None
            } else {
                Some(format!("{got:?}"))
            }
        });
    };
    credited(
        &alpha,
        vec![
            ("a.txt", json!(["alpha"])),
            ("b.txt", json!(["beta"])),
            ("c.txt", json!(["alpha", "beta"])),
        ],
    );
    // alpha wrote nothing while beta's turn was open.
    credited(
        &beta,
        vec![("b.txt", json!(["beta"])), ("c.txt", json!(["beta"]))],
    );
    let listed = s.ok(&["turns", &alpha]);
    assert!(
        listed.contains("b.txt by beta, not this agent; undo leaves it alone"),
        "{listed}"
    );
    assert!(
        listed.contains("c.txt by this agent and another; undo needs force"),
        "{listed}"
    );

    // Undo stops at the file both wrote, and with force leaves beta's own file alone.
    let out = s.cli(&["undo", &alpha, "1"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{said}");
    assert!(
        said.contains("Another agent wrote these files too: c.txt (beta)"),
        "{said}"
    );
    assert!(repo.join("a.txt").exists(), "nothing was touched");
    let said = s.ok(&["undo", &alpha, "1", "--force"]);
    assert!(
        said.contains("left as they are, written by another agent: b.txt (beta)"),
        "{said}"
    );
    assert!(
        !repo.join("a.txt").exists() && !repo.join("c.txt").exists(),
        "{said}"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("b.txt")).unwrap(),
        "from beta\n"
    );
}

/// Files a turn changed, as `path status` pairs.
fn changed(turn: &Value) -> Vec<String> {
    paths(turn)
        .into_iter()
        .map(|(p, st)| format!("{p} {st}"))
        .collect()
}

/// Start the stand-in for an agent that reports nothing, in `repo`, and wait for it.
fn quiet_agent(s: &Server, repo: &std::path::Path, extra: &[&str]) -> String {
    let mut args = vec!["run", "--bg", "--cwd", repo.to_str().unwrap()];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["--", "python3", FAKE_QUIET]);
    let id = first_field(&s.ok(&args));
    s.eventually("the stand-in's prompt", Duration::from_secs(5), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("ready")).then_some(text)
    });
    id
}

#[test]
fn a_program_that_reports_nothing_gets_turns_inferred_from_typing_and_quiet() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = quiet_agent(&s, &repo, &["--infer-turns"]);
    assert_eq!(s.get(&id)["infer_turns"], true);
    s.ok(&["send", &id, "write a note [write note.txt: hello]"]);
    s.eventually("an open turn", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["turn_open"] != true).then(|| t.to_string())
    });
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["inferred"], true);
    assert_eq!(turn["input"], "write a note [write note.txt: hello]");
    assert_eq!(turn["end_state"], "quiet");
    assert_eq!(turn["review"], "unreviewed");
    assert_eq!(changed(&turn), ["note.txt A"]);
    // The status stays inferred, and nothing is made up as a record.
    let t = s.get(&id);
    assert_eq!(t["reported"], false);
    assert!(t["records"].as_array().unwrap().is_empty(), "{t}");
    assert!(t["attention"].is_null(), "{t}");
    let list = s.ok(&["turns", &id]);
    assert!(list.contains("turn 1~"), "{list}");
    // Typing without Enter opens nothing; the next Enter on text opens turn 2.
    s.ok(&["send", &id, "[write second.txt: two]", "--no-enter"]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.turns(&[&id]).len(), 1);
    s.ok(&["keys", &id, "enter"]);
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["input"], "[write second.txt: two]");
    assert_eq!(changed(&turn), ["second.txt A"]);
}

#[test]
fn an_inferred_turn_waiting_on_a_menu_carries_on_once_it_is_answered() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = quiet_agent(&s, &repo, &["--infer-turns"]);
    s.ok(&["send", &id, "ask first, then [write b.txt: yes]"]);
    // The menu waits in silence, so the turn ends on quiet...
    s.eventually(
        "the turn to end at the menu",
        Duration::from_secs(8),
        || {
            let turns = s.turns(&[&id]);
            (turns.len() != 1 || turns[0]["state"] != "finished").then(|| format!("{turns:?}"))
        },
    );
    assert!(s.ok(&["read", &id]).contains("Allow it?"));
    // ...and the answer, a key with no Enter, sets the agent working on the same turn.
    s.ok(&["send", &id, "1", "--no-enter"]);
    s.eventually("the turn to carry on", Duration::from_secs(5), || {
        let t = s.turns(&[&id]);
        (t[0]["state"] != "open").then(|| format!("{t:?}"))
    });
    let turn = s.settled_turn(&id, 1);
    assert_eq!(changed(&turn), ["b.txt A"]);
    assert_eq!(turn["input"], "ask first, then [write b.txt: yes]");
    assert_eq!(s.turns(&[&id]).len(), 1);
    // Undo works on an inferred turn like on any other.
    s.ok(&["undo", &id, "1"]);
    assert!(!repo.join("b.txt").exists());
}

#[test]
fn gemini_cli_gets_inferred_turns_by_itself_and_other_programs_do_not() {
    let s = Server::start("");
    let repo = s.repo("app");
    // A program named gemini, as Gemini CLI's own command is.
    let gemini = s.dir.join("gemini");
    std::fs::write(&gemini, format!("#!/bin/sh\nexec python3 {FAKE_QUIET}\n")).unwrap();
    std::fs::set_permissions(&gemini, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        gemini.to_str().unwrap(),
    ]));
    assert_eq!(s.get(&id)["infer_turns"], true);
    s.eventually("its prompt", Duration::from_secs(5), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("ready")).then_some(text)
    });
    s.ok(&["send", &id, "[write g.txt: gemini]"]);
    assert_eq!(changed(&s.settled_turn(&id, 1)), ["g.txt A"]);
    // The same program under another name infers nothing unless asked.
    let other = quiet_agent(&s, &repo, &[]);
    assert!(s.get(&other)["infer_turns"].is_null());
    s.ok(&["send", &other, "[write h.txt: other]"]);
    std::thread::sleep(Duration::from_millis(2500));
    assert!(s.turns(&[&other]).is_empty());
    // And an agent that reports status keeps turns that follow its reports.
    let reporting = first_field(&s.ok(&["run", "--bg", "--infer-turns", "--", "sh", FAKE]));
    s.eventually("its idle report", Duration::from_secs(5), || {
        let t = s.get(&reporting);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    assert!(s.get(&reporting)["infer_turns"].is_null());
}
