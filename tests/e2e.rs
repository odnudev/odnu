//! End-to-end tests against a real server process, through the public CLI and
//! the raw protocol. Each test gets its own runtime directory and server.
//! Needs `sh`, `base64` and `python3` on PATH. Unix only: `tests/windows.rs` has
//! Windows's.
#![cfg(unix)]

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_odnu");
const FAKE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-agent.sh");
const FAKE_CLAUDE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-claude.py");
const FAKE_QUIET: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-quiet-agent.py");
const FAKE_OTHER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-other-agent.py");
const API_EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/api");
const FAKE_REVIEWER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/fake-reviewer.sh");
const FAKE_REVIEWER_AGENT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/examples/fake-reviewer-agent.sh"
);

struct Server {
    dir: PathBuf,
}

/// Where each test's folder goes. A socket path may be 103 bytes on macOS, and the
/// per-user temporary folder there takes half of that, so tests use `/tmp`, by its
/// real name: it links to `/private/tmp`, and the paths Odnu reports are real ones.
fn scratch_base() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/private/tmp")
    } else {
        std::env::temp_dir()
    }
}

/// Stand-ins for what shows a desktop notification (notify-send on Linux, osascript
/// on macOS, Windows' PowerShell from WSL), first on every server's PATH: no test shows
/// one on the desktop of whoever runs it. Each writes down the title and text it was
/// given, in `desktop-notes`.
const DESKTOP_STAND_INS: &[(&str, &str)] = &[
    (
        "notify-send",
        "#!/bin/sh\n# notify-send --app-name=Odnu -- TITLE BODY\nprintf '%s|%s\\n' \"$3\" \"$4\" >> \"${0%/*}/../desktop-notes\"\n",
    ),
    (
        "osascript",
        "#!/bin/sh\n# osascript -e ... TITLE BODY\nfor a; do t=$b; b=$a; done\nprintf '%s|%s\\n' \"$t\" \"$b\" >> \"${0%/*}/../desktop-notes\"\n",
    ),
    (
        "powershell.exe",
        // A variable reaches Windows as WSL passes it on: named in WSLENV, without
        // `/u` alone, which is for Windows starting a Linux program only.
        "#!/bin/sh\nseen() {\n  for e in $(printf '%s' \"$WSLENV\" | tr ':' ' '); do\n    [ \"${e%%/*}\" = \"$1\" ] || continue\n    f=${e#\"$1\"}\n    case $f in *w*) ;; *u*) return ;; esac\n    eval \"printf '%s' \\\"\\$$1\\\"\"\n    return\n  done\n}\nprintf '%s|%s\\n' \"$(seen ODNU_TITLE)\" \"$(seen ODNU_BODY)\" >> \"${0%/*}/../desktop-notes\"\n",
    ),
];

/// The config a test server gets: as written, but with `keep = "you"` under [review]
/// unless the test says who keeps turns, so that a finished turn waits for review as the
/// tests of keep, undo and review expect. Tests of the automatic keep set `keep`.
fn keep_you(config: &str) -> String {
    if config.lines().any(|l| l.trim_start().starts_with("keep =")) {
        return config.to_string();
    }
    match config.find("[review]\n") {
        Some(at) => {
            let end = at + "[review]\n".len();
            format!("{}keep = \"you\"\n{}", &config[..end], &config[end..])
        }
        None => format!("{config}\n[review]\nkeep = \"you\"\n"),
    }
}

impl Server {
    fn start(config: &str) -> Server {
        let dir = scratch_base().join(format!("odnu-e2e-{}-{}", std::process::id(), rand_suffix()));
        std::fs::create_dir_all(dir.join("desktop")).unwrap();
        for (name, body) in DESKTOP_STAND_INS {
            script(&dir.join("desktop").join(name), body);
        }
        std::fs::write(dir.join("config.toml"), keep_you(config)).unwrap();
        let s = Server { dir };
        let out = s.cli(&["server", "start"]);
        assert!(
            out.status.success(),
            "server start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        s
    }

    /// The project a terminal started in this test's folder works in, by name: the
    /// folder itself, which is in no repository.
    fn project(&self) -> String {
        self.dir.file_name().unwrap().to_string_lossy().into_owned()
    }

    fn cmd(&self) -> Command {
        self.cmd_of(BIN)
    }

    /// A program that finds this test's server, and `odnu` on its PATH.
    fn cmd_of(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        let path = format!(
            "{}:{}:{}",
            self.dir.join("desktop").display(),
            Path::new(BIN).parent().unwrap().display(),
            std::env::var("PATH").unwrap_or_default()
        );
        c.env("ODNU_RUNTIME_DIR", &self.dir)
            .env("ODNU_STATE_DIR", self.dir.join("state"))
            .env("ODNU_CONFIG", self.dir.join("config.toml"))
            .env("PATH", path)
            .env_remove("ODNU_SOCKET")
            .env_remove("ODNU_TERMINAL_ID")
            .env("FAKE_AGENT_STEP", "0.2")
            .current_dir(&self.dir);
        c
    }

    /// The lines in one of this test's files, none if it isn't there.
    fn lines_of(&self, file: &str) -> Vec<String> {
        std::fs::read_to_string(self.dir.join(file))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }

    /// Once there are `n` lines in `file`, and a moment later no more: those lines.
    fn settled_lines(&self, file: &str, n: usize) -> Vec<String> {
        self.eventually(
            &format!("{n} line(s) in {file}"),
            Duration::from_secs(10),
            || {
                let lines = self.lines_of(file);
                (lines.len() < n).then(|| format!("{lines:?}"))
            },
        );
        std::thread::sleep(Duration::from_millis(1500));
        let lines = self.lines_of(file);
        assert_eq!(lines.len(), n, "{lines:?}");
        lines
    }

    /// Stop the server, ending its terminals, and start it again, keeping this test's
    /// directories: everything but the ledger is gone, as after a reboot with nothing
    /// written down.
    fn restart(&self) {
        self.ok(&["server", "stop", "--kill"]);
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
            "odnu {args:?} failed: {}",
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

    /// A git worktree of `repo` beside it, on a branch of its own: another folder of
    /// the same project, as a reviewer's is.
    fn worktree(&self, repo: &Path, name: &str) -> PathBuf {
        let dir = repo.with_file_name(format!(
            "{}-{name}",
            repo.file_name().unwrap().to_string_lossy()
        ));
        let out = Command::new("git")
            .args(["worktree", "add", "-q", "-b", name])
            .arg(&dir)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git worktree add: {}",
            String::from_utf8_lossy(&out.stderr)
        );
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
        // A test that failed half way may leave its inner session's server running.
        let _ = self.cli(&["--session", "inner", "server", "stop", "--kill"]);
        let _ = self.cli(&["server", "stop", "--kill"]);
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

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn stopping_the_server_with_kill_ends_whole_sessions_including_nohup_jobs() {
    let marker = format!("{}", 40000 + std::process::id() % 20000);
    let alive = |m: &str| {
        let out = Command::new("ps")
            .args(["-A", "-o", "args="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|l| l.split_whitespace().any(|a| a == m))
    };
    {
        let s = Server::start("");
        let script =
            format!("sleep {marker} & nohup sleep {marker} >/dev/null 2>&1 & sleep {marker}");
        s.ok(&["run", "--bg", "--", "sh", "-c", &script]);
        s.eventually("jobs running", Duration::from_secs(3), || {
            (!alive(&marker)).then(|| "none yet".into())
        });
        s.ok(&["server", "stop", "--kill"]);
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
        json!({"id": id, "text": "hello Odnu", "enter": true}),
    );
    let mut seen = String::new();
    while !seen.contains("hello Odnu") {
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
fn a_command_whose_reader_stops_reading_ends_quietly() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--name", "long", "--", "sleep", "60"]));
    for n in 0..3 {
        s.ok(&[
            "run",
            "--bg",
            "--name",
            &format!("more-{n}"),
            "--",
            "sleep",
            "60",
        ]);
    }
    let cases: Vec<Vec<&str>> = vec![
        vec!["ls"],
        vec!["ls", "--json"],
        vec!["get", &id],
        vec!["read", &id],
        vec!["methods"],
        vec!["server", "status"],
        vec!["run", "--name", "short", "--", "seq", "1", "100"],
    ];
    for args in cases {
        // What it prints goes to a pipe nobody reads any more, as once `| head` has
        // read its lines.
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let out = s.cmd().args(&args).stdout(writer).output().unwrap();
        assert_eq!(
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).into_owned()
            ),
            (Some(0), String::new()),
            "odnu {args:?}"
        );
    }
    // The terminals it listed and read are as they were.
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    let running = all.iter().filter(|t| t["life"] == "running").count();
    assert_eq!(running, 4, "{all:?}");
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Ctrl-b c starts the new shell in the folder the current terminal works in now, not
/// the one it started in: a shell that went into a folder of its own takes its new
/// shell there. Found on Dec 11, 2026; on the board since Dec 16.
#[test]
fn a_new_shell_starts_where_the_current_terminal_works_now() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let deeper = s.dir.join("app").join("src");
    std::fs::create_dir_all(&deeper).unwrap();
    let start = s.dir.to_str().unwrap().to_string();
    let shell = first_field(&inner(&["run", "--bg", "--cwd", &start, "--", "sh"]));
    let tui = tui_on_inner(&s);
    s.eventually("the shell, shown", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("sh t1")).then_some(text)
    });
    s.eventually(
        "where it works, from the start",
        Duration::from_secs(5),
        || {
            let t = get(&shell);
            (t["dir"] != start.as_str()).then(|| t.to_string())
        },
    );
    inner(&["send", &shell, "cd app/src"]);
    let now = deeper.to_str().unwrap();
    s.eventually("its new folder", Duration::from_secs(5), || {
        let t = get(&shell);
        (t["dir"] != now).then(|| t.to_string())
    });
    assert_eq!(get(&shell)["cwd"], start, "where it started stays");
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "c"]);
    s.eventually("a second shell", Duration::from_secs(5), || {
        let list = inner(&["ls"]);
        (list.lines().count() < 3).then_some(list)
    });
    let new: Value = serde_json::from_str(&inner(&["get", "t2"])).unwrap();
    assert_eq!(new["cwd"], now, "{new}");
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_terminal_no_one_named_is_named_after_what_runs_in_it() {
    let s = Server::start("");
    let shell =
        || first_field(&s.ok(&["run", "--bg", "--", "bash", "--norc", "--noprofile", "-i"]));
    let name = |id: &str| s.get(id)["name"].as_str().unwrap_or("").to_string();
    let named = |id: &str, want: &str| {
        s.eventually(
            &format!("{id} named {want}"),
            Duration::from_secs(6),
            || {
                let n = name(id);
                (n != want).then_some(n)
            },
        )
    };
    let a = shell();
    let b = shell();
    named(&a, "bash");
    named(&b, "bash-2");
    // What runs in front names it, and names stay unique.
    s.ok(&["send", &b, "sleep 30"]);
    named(&b, "sleep");
    s.ok(&["keys", &b, "ctrl-c"]);
    named(&b, "bash-2");
    // A program started on its own keeps its name, though a shell runs the script.
    let script = s.dir.join("serve");
    std::fs::write(&script, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let serve = first_field(&s.ok(&["run", "--bg", "--", script.to_str().unwrap()]));
    // A name given stays, whatever runs, and through a new server.
    s.ok(&["rename", &a, "dev server"]);
    s.ok(&["send", &a, "sleep 30"]);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(name(&a), "dev server");
    assert_eq!(name(&serve), "serve");
    s.ok(&["server", "stop"]);
    s.ok(&["server", "start"]);
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(name(&a), "dev server");
    assert_eq!(name(&b), "bash-2");
    // An empty name gives back the automatic one.
    s.ok(&["rename", &a, ""]);
    named(&a, "sleep");
    let out = s.cli(&["rename", &a, "t9"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("names must not look like an id"));
}

#[test]
fn the_tui_renames_a_terminal_and_gives_back_its_automatic_name() {
    let s = Server::start("");
    let inner_name = |id: &str| -> String {
        let info: Value = serde_json::from_str(&s.ok(&["--session", "inner", "get", id])).unwrap();
        info["name"].as_str().unwrap_or("").to_string()
    };
    let id = first_field(&s.ok(&["--session", "inner", "run", "--bg", "--", "sleep", "60"]));
    let tui = tui_on_inner(&s);
    s.eventually("sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("sleep")).then_some(text)
    });
    // Ctrl-b , offers the name to change; Ctrl-u clears it, Enter names it.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", ","]);
    s.eventually("the prompt", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains(&format!("rename {id}: sleep"))).then_some(text)
    });
    s.ok(&["keys", &tui, "ctrl-u"]);
    s.ok(&["send", &tui, "dev server"]);
    s.eventually("renamed", Duration::from_secs(5), || {
        let n = inner_name(&id);
        (n != "dev server").then_some(n)
    });
    s.eventually("the sidebar says so", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("dev server")).then_some(text)
    });
    // Esc lets a new name go.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", ","]);
    s.ok(&["send", &tui, "--no-enter", "x"]);
    s.ok(&["keys", &tui, "esc"]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(inner_name(&id), "dev server");
    // An empty name: named after what runs in it again.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", ","]);
    s.ok(&["keys", &tui, "ctrl-u"]);
    s.ok(&["send", &tui, "--no-enter", "\r"]);
    s.eventually("automatic again", Duration::from_secs(5), || {
        let n = inner_name(&id);
        (n != "sleep").then_some(n)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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

/// A TUI whose terminal shrank before it listened for resizes draws at the size the
/// terminal is, not the size it was. Drawing at the old size wrote below the bottom of
/// the screen, which ratatui answers with a panic: found on Dec 17, 2026, in a TUI
/// started in a pane that was laid out again as it started. Here the shrink comes
/// while the TUI waits for a machine that never answers, before its first draw.
#[test]
fn the_tui_draws_at_the_size_its_terminal_is_now() {
    let s = Server::start("[[machine]]\nname = \"slow\"\nvia = \"sleep 30\"\n");
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "quiet",
        "--",
        "sleep",
        "600",
    ]);
    let tui = tui_on_inner(&s);
    std::thread::sleep(Duration::from_millis(500));
    let mut rpc = Rpc::connect(&s);
    rpc.call(
        "terminal.resize",
        json!({"id": tui, "rows": 14, "cols": 66}),
    );
    // 66 columns are too few for the sidebar to show by itself: the footer, which names
    // the terminal shown, is the 14th row.
    s.eventually("the TUI, 14 rows high", Duration::from_secs(10), || {
        let text = s.ok(&["read", &tui]);
        let footer = text.lines().position(|l| l.contains("quiet t1"));
        (footer != Some(13)).then(|| format!("footer at {footer:?}: {text}"))
    });
    let text = s.ok(&["read", &tui]);
    assert_eq!(s.get(&tui)["life"], "running", "{text}");
    assert!(!text.contains("panicked"), "{text}");
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// What a terminal printed while a phone had it at the phone's width reads whole once a
/// wider screen has it: the server lays the text out again at each new width. Typing in
/// a TUI takes the terminal back to that TUI's pane, whoever sized it last. Found on
/// Dec 20, 2026: test output printed at a phone's 34 columns stayed 34 wide on the
/// laptop, until a key typed there made the program draw again.
#[test]
fn text_printed_at_a_phones_width_reads_whole_wider_and_typing_takes_the_size_back() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let size = |id: &str| {
        let t: Value = serde_json::from_str(&inner(&["get", id])).unwrap();
        (t["rows"].as_u64().unwrap(), t["cols"].as_u64().unwrap())
    };
    let rows = |id: &str| -> Vec<String> {
        inner(&["read", id])
            .lines()
            .map(|l| l.trim_end().to_string())
            .collect()
    };
    let shell = first_field(&inner(&["run", "--bg", "--name", "shell", "--", "sh"]));
    let tui = tui_on_inner(&s);
    let sized = |want: (u64, u64), what: &str| {
        s.eventually(what, Duration::from_secs(5), || {
            let got = size(&shell);
            (got != want).then(|| format!("{got:?}"))
        });
    };
    sized((22, 69), "the shell at the size of the TUI's pane");
    // A phone has it at 30 columns, and it prints a line twice that long.
    let mut phone = Rpc::connect_to(&s.dir.join("inner.sock"));
    phone.call(
        "terminal.resize",
        json!({"id": shell, "rows": 20, "cols": 30}),
    );
    let line = "abcdefghij".repeat(6);
    inner(&["send", &shell, &format!("printf '%s\\n' {line}")]);
    s.eventually("the line in two rows", Duration::from_secs(5), || {
        let rows = rows(&shell);
        (rows.iter().filter(|r| **r == line[..30]).count() != 2).then(|| rows.join("\n"))
    });
    // Back on the laptop, a key typed in the TUI: the shell takes the pane's size again,
    // and the line is one row of it.
    s.ok(&["send", &tui, "--no-enter", " "]);
    sized((22, 69), "the pane's size again");
    s.eventually("the line in one row", Duration::from_secs(5), || {
        let rows = rows(&shell);
        (!rows.contains(&line)).then(|| rows.join("\n"))
    });
    let text = s.ok(&["read", &tui]);
    assert!(text.lines().any(|l| l.contains(&line)), "{text}");
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// While a phone shows a terminal it has the phone's size, and its pane says so beside
/// it. A click there (as the wheel does, or a key) takes it back, and the phone going
/// then changes nothing. Found on Dec 25, 2026: a terminal looked at on a phone once
/// stayed as narrow as the phone on the laptop.
#[test]
fn a_pane_says_a_phone_has_its_terminal_and_a_click_or_the_wheel_takes_it_back() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let shell = first_field(&inner(&["run", "--bg", "--name", "shell", "--", "sh"]));
    let tui = tui_on_inner(&s);
    let sized = |want: (u64, u64), lent_to: Value| {
        s.eventually("its size", Duration::from_secs(5), || {
            let t: Value = serde_json::from_str(&inner(&["get", &shell])).unwrap();
            let got = (t["rows"].as_u64().unwrap(), t["cols"].as_u64().unwrap());
            (got != want || t["lent_to"] != lent_to).then(|| t.to_string())
        });
    };
    let shows = |what: &str, there: bool| {
        s.eventually(what, Duration::from_secs(5), || {
            let text = s.ok(&["read", &tui]);
            (text.contains(what) != there).then_some(text)
        });
    };
    sized((22, 69), Value::Null);
    let lend = json!({"id": shell, "rows": 20, "cols": 30, "lend_to": "Pixel"});
    // A click, then the wheel, over the part of the pane the phone's screen leaves free.
    for used in ["\x1b[<0;95;12M\x1b[<0;95;12m", "\x1b[<65;95;12M"] {
        let mut phone = Rpc::connect_to(&s.dir.join("inner.sock"));
        phone.call("terminal.resize", lend.clone());
        sized((20, 30), json!("Pixel"));
        shows("Open on Pixel", true);
        s.ok(&["send", &tui, "--no-enter", used]);
        sized((22, 69), Value::Null);
        shows("Open on Pixel", false);
    }
    // Left on the phone instead, it is back at the pane's size by itself.
    let mut phone = Rpc::connect_to(&s.dir.join("inner.sock"));
    phone.call("terminal.resize", lend);
    shows("Open on Pixel", true);
    drop(phone);
    sized((22, 69), Value::Null);
    shows("Open on Pixel", false);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// A window too narrow to keep 69 columns for the panes beside the sidebar, such as a
/// phone's, starts without it, and the pane takes the whole width. Ctrl-b s shows it
/// there and hides it on a wide one, and that holds as the window changes size.
#[test]
fn the_sidebar_gives_way_on_a_narrow_window_and_ctrl_b_s_brings_it_back() {
    let s = Server::start("");
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "quiet",
        "--",
        "sleep",
        "600",
    ]);
    let inner_cols = || -> Value {
        let t: Value = serde_json::from_str(&s.ok(&["--session", "inner", "get", "t1"])).unwrap();
        t["cols"].clone()
    };
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x66",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    let screen = || s.ok(&["read", &tui]);
    let sidebar_rows = || right_of_sidebar(&screen()).len();
    // 66 columns, as a phone held upright has: no sidebar, and the pane is 66 wide.
    s.eventually(
        "the pane as wide as the window",
        Duration::from_secs(6),
        || (inner_cols() != 66 || sidebar_rows() != 0).then(screen),
    );
    // Ctrl-b s shows it, and the pane keeps what is right of it.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "s"]);
    s.eventually("the sidebar", Duration::from_secs(5), || {
        (inner_cols() != 35 || sidebar_rows() != 23).then(screen)
    });
    // 100 wide it shows anyway. Ctrl-b s hides it there, and it stays hidden wider still.
    let mut rpc = Rpc::connect(&s);
    rpc.call(
        "terminal.resize",
        json!({"id": tui, "rows": 24, "cols": 100}),
    );
    s.eventually(
        "69 columns beside the sidebar",
        Duration::from_secs(5),
        || (inner_cols() != 69).then(screen),
    );
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "s"]);
    rpc.call(
        "terminal.resize",
        json!({"id": tui, "rows": 24, "cols": 120}),
    );
    s.eventually("120 wide, and no sidebar", Duration::from_secs(5), || {
        (inner_cols() != 120 || sidebar_rows() != 0).then(screen)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
    // / searches down from the top of the screen, and shows the match in the middle.
    s.ok(&["send", &tui, "/line 42"]);
    s.eventually("found below", Duration::from_secs(5), || {
        let text = screen();
        (!(text.contains("lines 31–52 of 301") && footer(&text).contains("line 42: 1 of 1")))
            .then_some(text)
    });
    // ? searches up from the bottom of the screen: the nearest first, then on.
    s.ok(&["send", &tui, "?line 7"]);
    s.eventually("found above", Duration::from_secs(5), || {
        let text = screen();
        (!(text.contains("lines 1–22 of 301") && footer(&text).contains("line 7: 1 of 11")))
            .then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "N"]);
    s.eventually("the next one down", Duration::from_secs(5), || {
        let text = screen();
        (!(text.contains("lines 59–80 of 301") && footer(&text).contains("line 7: 2 of 11")))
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// The copy view (Ctrl-b y) shows the selected terminal's text alone in the window, with
/// no sidebar beside it, at the bottom, with scrollback's keys. The TUI hands the mouse
/// back to its terminal meanwhile, so a plain drag selects only that text, and takes it
/// again on q.
#[test]
fn the_copy_view_shows_the_text_alone_and_hands_the_mouse_back_meanwhile() {
    let s = Server::start("");
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "lines",
        "--",
        "sh",
        "-c",
        "i=1; while [ $i -le 40 ]; do echo \"line $i\"; i=$((i+1)); done; exec sleep 600",
    ]);
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    let footer = |text: &str| text.lines().last().unwrap_or("").trim().to_string();
    s.eventually(
        "the lines beside the sidebar",
        Duration::from_secs(6),
        || {
            let text = screen();
            let ok = text.contains("line 40") && !right_of_sidebar(&text).is_empty();
            (!ok).then_some(text)
        },
    );
    // Everything the TUI writes to its terminal, for what it asks of the mouse.
    let mut rpc = Rpc::connect(&s);
    rpc.call(
        "terminal.attach",
        json!({"id": tui, "rows": 24, "cols": 100}),
    );
    let mut seen = Vec::new();
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "y"]);
    // No sidebar: each line starts its row, and the footer says where they are.
    s.eventually("the copy view", Duration::from_secs(5), || {
        let text = screen();
        let ok = footer(&text).starts_with("copy view · q back")
            && right_of_sidebar(&text).is_empty()
            && text.lines().any(|l| l.trim_end() == "line 40");
        (!ok).then_some(text)
    });
    wait_output(&mut rpc, &mut seen, "\x1b[?1000l", 1);
    // Its keys are scrollback's: g goes to the top, line 1.
    s.ok(&["send", &tui, "--no-enter", "g"]);
    s.eventually("the top", Duration::from_secs(5), || {
        let text = screen();
        (text.lines().next().map(str::trim_end) != Some("line 1")).then_some(text)
    });
    // q goes back, to the sidebar, and the mouse is the TUI's again.
    s.ok(&["send", &tui, "--no-enter", "q"]);
    s.eventually("back", Duration::from_secs(5), || {
        let text = screen();
        right_of_sidebar(&text).is_empty().then_some(text)
    });
    wait_output(&mut rpc, &mut seen, "\x1b[?1000h", 1);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Ctrl-b x ends a program at once, and the terminal stays, to restart or read. On a
/// terminal that has ended, one Ctrl-b x only says what a second removes for good:
/// found on Dec 16, 2026, when one Ctrl-b x on an ended terminal took it, its command
/// and its output, with no question.
#[test]
fn ctrl_b_x_ends_a_program_and_removes_an_ended_terminal_only_when_pressed_twice() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let alpha = first_field(&inner(&[
        "run", "--bg", "--name", "alpha", "--", "sleep", "600",
    ]));
    let beta = first_field(&inner(&[
        "run", "--bg", "--name", "beta", "--", "sleep", "600",
    ]));
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    let footer = |text: &str| text.lines().last().unwrap_or("").trim().to_string();
    let press = |key: &str| {
        s.ok(&["keys", &tui, "ctrl-b"]);
        s.ok(&["send", &tui, "--no-enter", key]);
    };
    // How the terminal is, or None once it is gone.
    let life = |id: &str| -> Option<String> {
        let out = s.cli(&["--session", "inner", "get", id]);
        out.status.success().then(|| {
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            v["life"].as_str().unwrap_or_default().to_string()
        })
    };
    s.eventually("both in the sidebar", Duration::from_secs(6), || {
        let text = screen();
        (!(text.contains("alpha") && text.contains("beta"))).then_some(text)
    });
    // Running: one Ctrl-b x ends each program, and both terminals stay.
    for (pick, id) in [("1", &alpha), ("2", &beta)] {
        press(pick);
        press("x");
        s.eventually(
            "ended, and still there",
            Duration::from_secs(5),
            || match life(id) {
                Some(l) if l != "running" => None,
                other => Some(format!("{id}: {other:?}")),
            },
        );
    }
    // Ended: the first Ctrl-b x asks, and removes nothing.
    let asks = |name: &str| {
        s.eventually("the question", Duration::from_secs(5), || {
            let text = screen();
            let ok = footer(&text).starts_with(&format!("Ctrl-b x again to remove {name} ("));
            (!ok).then_some(text)
        });
    };
    press("1");
    press("x");
    asks("alpha");
    assert!(life(&alpha).is_some(), "alpha stays after one Ctrl-b x");
    // Pressed on another terminal, it asks about that one, and alpha still stays.
    press("2");
    press("x");
    asks("beta");
    assert!(life(&alpha).is_some() && life(&beta).is_some());
    // Again, soon after, on the same one: beta goes, and only beta.
    press("x");
    s.eventually("beta removed", Duration::from_secs(5), || {
        life(&beta).map(|l| format!("beta still there: {l}"))
    });
    assert!(life(&alpha).is_some(), "alpha stays");
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn the_sidebar_scrolls_to_terminals_that_do_not_fit() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    for i in 1..=14 {
        inner(&[
            "run",
            "--bg",
            "--name",
            &format!("sh{i:02}"),
            "--",
            "sleep",
            "600",
        ]);
    }
    // 23 rows of sidebar: their project's line, ten terminals, and a row for how many
    // more.
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    // The sidebar's rows, as many as the TUI has: blank until it draws.
    let side = |text: &str| -> Vec<String> {
        let mut rows: Vec<String> = text
            .lines()
            .map(|l| {
                l.split_once('│')
                    .map_or(l, |(left, _)| left)
                    .trim()
                    .to_string()
            })
            .collect();
        rows.resize(rows.len().max(24), String::new());
        rows
    };
    s.eventually("four more below", Duration::from_secs(6), || {
        let text = screen();
        let rows = side(&text);
        let project = rows[1].starts_with("odnu-e2e") && rows[1].ends_with("  idle");
        (!(project && rows[2].contains("sh01") && rows[22] == "↓ 4 more")).then_some(text)
    });
    // The wheel turns one entry at a time, without changing the terminal shown: the
    // project's line, then a terminal.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<65;5;10M"]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<65;5;10M"]);
    s.eventually("one above", Duration::from_secs(5), || {
        let text = screen();
        let rows = side(&text);
        (!(rows[0] == "↑ 1 more" && rows[1].contains("sh02") && rows[21] == "↓ 3 more"))
            .then_some(text)
    });
    // A click on "↓ 3 more" turns a page, as far as the last.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;22M\x1b[<0;5;22m"]);
    s.eventually("the last ten", Duration::from_secs(5), || {
        let text = screen();
        let rows = side(&text);
        (!(rows[0] == "↑ 4 more" && rows[19].contains("sh14") && rows[21].is_empty()))
            .then_some(text)
    });
    // A click on one opens it.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;2M\x1b[<0;5;2m"]);
    s.eventually("sh05 shown", Duration::from_secs(5), || {
        let text = screen();
        let header = right_of_sidebar(&text).first().cloned().unwrap_or_default();
        (!header.contains("sh05")).then_some(text)
    });
    // Ctrl-b p goes to the one before, and the sidebar scrolls back to show it.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "p"]);
    s.eventually("sh04 shown and in view", Duration::from_secs(5), || {
        let text = screen();
        let rows = side(&text);
        let header = right_of_sidebar(&text).first().cloned().unwrap_or_default();
        (!(header.contains("sh04") && rows[0] == "↑ 3 more" && rows[1].contains("sh04")))
            .then_some(text)
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn the_sidebar_groups_terminals_by_the_project_they_work_in() {
    let s = Server::start("");
    let (app, api, old) = (s.repo("app"), s.repo("api"), s.repo("old"));
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let at = |name: &str, dir: &Path| {
        let dir = dir.to_str().unwrap();
        first_field(&inner(&[
            "run", "--bg", "--name", name, "--cwd", dir, "--", "sleep", "600",
        ]))
    };
    let web = at("web", &app);
    let server = at("server", &api);
    // A shell started elsewhere goes with the repository it works in.
    std::fs::create_dir_all(app.join("src")).unwrap();
    let shell = first_field(&inner(&[
        "run",
        "--bg",
        "--",
        "bash",
        "--norc",
        "--noprofile",
        "-i",
    ]));
    inner(&["send", &shell, &format!("cd {}", app.join("src").display())]);
    let root = std::fs::canonicalize(&app).unwrap().display().to_string();
    s.eventually("the shell in app", Duration::from_secs(6), || {
        let p = &get(&shell)["project"];
        (p["name"] != "app" || p["root"] != root.as_str()).then(|| p.to_string())
    });
    assert_eq!(get(&web)["project"]["name"], "app");
    assert_eq!(get(&server)["project"]["name"], "api");
    // A worktree goes with the repository it came from.
    let helper = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "helper",
        "--cwd",
        app.to_str().unwrap(),
        "--worktree",
        "--",
        "sleep",
        "600",
    ]));
    assert_eq!(get(&helper)["project"]["root"], root.as_str());
    // A project where nothing runs folds into one line, after the rest.
    let done = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "done",
        "--cwd",
        old.to_str().unwrap(),
        "--",
        "true",
    ]));
    s.eventually("done exits", Duration::from_secs(5), || {
        (get(&done)["life"] != "exited").then(|| get(&done).to_string())
    });
    let tui = tui_on_inner(&s);
    s.eventually("projects in the sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        let side: Vec<String> = text
            .lines()
            .map(|l| {
                l.split_once('│')
                    .map_or(l, |(left, _)| left)
                    .trim()
                    .to_string()
            })
            .collect();
        let row = |want: &dyn Fn(&str) -> bool| side.iter().position(|l| want(l));
        let order = [
            row(&|l| l.starts_with("app ")),
            row(&|l| l.contains("web")),
            row(&|l| l.contains("bash")),
            row(&|l| l.contains("helper")),
            row(&|l| l.starts_with("api ")),
            row(&|l| l.contains("server")),
            row(&|l| l == "old · 1 stopped"),
        ];
        let sorted = order.iter().all(Option::is_some) && order.windows(2).all(|w| w[0] < w[1]);
        (!sorted || side.iter().any(|l| l.contains("done"))).then_some(text)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn the_board_groups_terminals_by_what_they_need_and_opens_them() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    // An agent that will ask a question, one that will finish a turn, and a shell.
    let asker = first_field(&inner(&[
        "run", "--bg", "--name", "asker", "--", "sh", FAKE,
    ]));
    let doer = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "doer",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    let shell = first_field(&inner(&[
        "run", "--bg", "--name", "shell", "--", "sleep", "600",
    ]));
    for id in [&asker, &doer] {
        s.eventually("ready", Duration::from_secs(5), || {
            let t = get(id);
            (t["summary"] != "idle").then(|| t.to_string())
        });
    }
    inner(&["send", &doer, "write the docs"]);
    s.eventually("a turn to review", Duration::from_secs(10), || {
        let t = get(&doer);
        (t["turns_unreviewed"] != 1).then(|| t.to_string())
    });
    inner(&["send", &asker, "delete the build"]);
    s.eventually("a question", Duration::from_secs(5), || {
        let t = get(&asker);
        (t["summary"] != "blocked").then(|| t.to_string())
    });
    // `odnu board` opens the TUI on the board: each project under its line, its
    // terminals under what they need, in plain words. The asker and the shell work in
    // this test's folder, the doer in app.
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "board",
    ]));
    let screen = || s.ok(&["read", &tui]);
    let footer = |text: &str| text.lines().last().unwrap_or("").trim().to_string();
    s.eventually("the board", Duration::from_secs(6), || {
        let text = screen();
        let lines: Vec<&str> = text.lines().collect();
        let ok = lines
            .first()
            .is_some_and(|l| l.starts_with(" Board · 3 terminals · 1 needs you"))
            && lines.get(1).is_some_and(|l| {
                l.get(1..12) == Some("NEEDS YOU 1")
                    && l.get(31..40) == Some("WORKING 0")
                    && l.get(61..72) == Some("TO REVIEW 1")
                    && l.get(91..97) == Some("IDLE 1")
            })
            && lines
                .get(3)
                .is_some_and(|l| l.starts_with(&format!(" {}  needs you", s.project())))
            && lines
                .get(4)
                .is_some_and(|l| l.contains("asker t1") && l.contains("shell t3"))
            && lines
                .get(5)
                .is_some_and(|l| l.contains("Allow deleting build/?"))
            && lines
                .get(8)
                .is_some_and(|l| l.starts_with(" app  needs you · 1 to review"))
            && lines
                .get(9)
                .is_some_and(|l| l.contains("doer t2") && l.contains("◉1"))
            && lines
                .get(10)
                .is_some_and(|l| l.contains("2 files · write the docs"))
            && footer(&text).starts_with("board · ");
        (!ok).then_some(text)
    });
    // It opened no terminal: none was resized to the TUI or had its attention seen.
    assert_eq!(get(&asker)["cols"], 80);
    assert_eq!(get(&doer)["attention"]["reason"], "done");
    // It starts on the card that needs you; Enter opens its terminal.
    s.ok(&["send", &tui, "--no-enter", "\r"]);
    s.eventually("the asker's terminal", Duration::from_secs(5), || {
        let text = screen();
        let pane = right_of_sidebar(&text);
        let ok = pane
            .first()
            .is_some_and(|h| h.contains("asker t1 · blocked"))
            && text.contains("Allow deleting build/? [y/N]")
            && footer(&text).starts_with("^b c new");
        (!ok).then_some(text)
    });
    // Ctrl-b b brings the board back; down from the asker goes on into app, to its turn
    // waiting for review, and v opens it in the review queue.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "b"]);
    s.eventually("the board again", Duration::from_secs(5), || {
        let text = screen();
        (!text.starts_with(" Board ·")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "j"]);
    s.eventually("the doer selected", Duration::from_secs(5), || {
        let text = screen();
        let ok = text
            .lines()
            .nth(9)
            .is_some_and(|l| l.chars().nth(60) == Some('▌'));
        (!ok).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "v"]);
    s.eventually("its review", Duration::from_secs(5), || {
        let text = screen();
        let ok = text.contains("write the docs") && footer(&text).starts_with("y keep");
        (!ok).then_some(text)
    });
    // From the review, back to the board; a click on a card opens that terminal.
    s.ok(&["send", &tui, "--no-enter", "q"]);
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "b"]);
    s.eventually("the board once more", Duration::from_secs(5), || {
        let text = screen();
        (!text.starts_with(" Board ·")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;95;5M\x1b[<0;95;5m"]);
    s.eventually("the shell's terminal", Duration::from_secs(5), || {
        let text = screen();
        let pane = right_of_sidebar(&text);
        (!pane
            .first()
            .is_some_and(|h| h.contains(&format!("shell {shell}"))))
        .then_some(text)
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
    // A board with nothing opened from it has nothing to go back to: q leaves.
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "board",
    ]));
    s.eventually("the board", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.starts_with(" Board ·")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "q"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// A project's line says when two agents working at the same time in one checkout
/// changed the same files, and each needs you until looked at. It says when a
/// worktree's kept work is ready to merge, until it is merged. Turns are kept by Odnu
/// here, as by default: nothing waits for review.
/// A project's flags (`.odnu.toml`): a turn that changes what they watch waits for you,
/// with Odnu's ⚑ saying what, whatever a review says of it after, and the turns after
/// it wait too. Here, as in a proof's long loop, the flags watch a contract, proofs
/// switched off, the list of axioms, and the flags themselves.
#[test]
fn a_turn_that_changes_what_the_projects_flags_watch_waits_for_you() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("proof");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(
        repo.join("src/vec.rt"),
        "pub fn at(v: &Vec, i: usize) -> u8\n    requires { i < len v }\n    ensures { result == get v i }\n{\n    v.data[i]\n}\n",
    )
    .unwrap();
    std::fs::write(repo.join("antt-project.json"), "{\"axioms\": []}\n").unwrap();
    std::fs::write(
        repo.join(".odnu.toml"),
        r#"[[flag]]
why = "a contract changed"
files = ["src/**/*.rt"]
removed = ['^\s*(requires|ensures)\b']

[[flag]]
why = "proofs turned off"
files = ["**/*.rt"]
added = ['proved\s*=\s*False', '\bunproved\b']

[[flag]]
why = "the axioms changed"
files = ["antt-project.json"]
"#,
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "the contract"]);
    // An agent that runs each task it's given as a command, in a turn of its own.
    let agent = s.dir.join("prover.sh");
    script(
        &agent,
        "#!/bin/sh\nstatus() { printf '\\033]7501;state=%s:app=prover\\033\\\\' \"$1\"; }\nstatus idle\nwhile IFS= read -r task; do\n  [ -z \"$task\" ] && continue\n  status working\n  sleep 0.5\n  sh -c \"$task\"\n  status done\ndone\n",
    );
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "prover",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        agent.to_str().unwrap(),
    ]));
    let turn = |n: usize, task: &str| -> Value {
        s.ok(&["send", &id, task]);
        s.settled_turn(&id, n)
    };
    let odnu_says = |t: &Value| -> String {
        let notes = t["notes"].as_array().cloned().unwrap_or_default();
        let flag = notes
            .iter()
            .find(|n| n["by"] == "odnu" && n["verdict"] == "look");
        flag.map(|n| n["text"].as_str().unwrap().to_string())
            .unwrap_or_default()
    };
    // Work that touches nothing watched is kept as it ends, a change to a function's
    // body included.
    let t = turn(1, "printf 'step 1\\n' >> NOTES.md");
    assert_eq!(
        (t["review"].as_str(), odnu_says(&t).as_str()),
        (Some("kept"), "")
    );
    // (Not `sed -i`: macOS's sed takes the word after it as a suffix for a backup.)
    let t = turn(
        2,
        "sed 's/v.data\\[i\\]/v.data[i + 0]/' src/vec.rt > vec.new && mv vec.new src/vec.rt",
    );
    assert_eq!(
        (t["review"].as_str(), odnu_says(&t).as_str()),
        (Some("kept"), ""),
        "{t}"
    );
    // A weakened contract waits for you, and so does the turn after it.
    let t = turn(
        3,
        "sed 's/ensures { result == get v i }/ensures { true }/' src/vec.rt > vec.new && mv vec.new src/vec.rt",
    );
    assert_eq!(t["review"], "unreviewed");
    assert_eq!(
        odnu_says(&t),
        "Flagged by .odnu.toml: this turn waits for you, whatever a review says of it.\n- a contract changed: src/vec.rt: - ensures { result == get v i }"
    );
    let t = turn(4, "printf 'step 4\\n' >> NOTES.md");
    assert_eq!(t["review"], "unreviewed");
    assert_eq!(t["after"]["turn"], 3, "{t}");
    // A review that finds it fine doesn't keep it: only you do.
    s.ok(&["note", &id, "3", "--verdict", "ok", "Looks fine to me."]);
    let t = &s.turns(&[&id])[2];
    assert_eq!(t["review"], "unreviewed", "{t}");
    // Proofs switched off and an axiom added, in one turn: both are said.
    let t = turn(
        5,
        "printf '#[proved = False]\\n' >> src/vec.rt; printf '{\"axioms\": [\"cheat\"]}\\n' > antt-project.json",
    );
    let says = odnu_says(&t);
    assert!(
        says.contains("\n- proofs turned off: src/vec.rt: + #[proved = False]")
            && says.contains("\n- the axioms changed: antt-project.json"),
        "{says}"
    );
    // The flags changed, and can't be read: what they no longer check is said too.
    let t = turn(6, "printf 'nonsense = [\\n' >> .odnu.toml");
    let says = odnu_says(&t);
    assert!(
        says.contains("\n- the flags in .odnu.toml changed")
            && says.contains("\n- .odnu.toml can't be read, so nothing was checked: "),
        "{says}"
    );
    // You keep the flagged turn; what waited only behind it is kept then too.
    s.ok(&["keep", &id, "3"]);
    let turns = s.turns(&[&id]);
    assert_eq!(turns[2]["review"], "kept");
    assert_eq!(turns[3]["review"], "kept", "{}", turns[3]);
    assert_eq!(turns[4]["review"], "unreviewed");
}

/// A project's checks (`[[check]]` in `.odnu.toml`) run after a turn, in a copy of what
/// it left beside the repository, never in the agent's checkout: a turn waits while they
/// run, is kept when they pass, and waits for you with Odnu's ⚑ when one fails or runs
/// too long. One that names files runs only after a turn that changed one.
#[test]
fn a_projects_checks_run_after_a_turn_in_a_copy_and_flag_it_when_one_fails() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("app");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    // The tests wait for this, so the turn is seen held while they run.
    let go = s.dir.join("checks-may-end");
    std::fs::write(
        repo.join(".odnu.toml"),
        format!(
            r#"[[check]]
name = "tests"
run = ["sh", "-c", "echo checked > ran-here; while [ ! -e '{}' ]; do sleep 0.1; done; if grep -q BROKEN app.txt; then echo 'test app: BROKEN found'; exit 1; fi"]
files = ["app.txt"]

[[check]]
name = "docs"
run = ["sh", "-c", "touch docs-ran; exit 1"]
files = ["docs/**"]

[[check]]
name = "slow"
run = ["sleep", "30"]
files = ["slow/**"]
timeout = 1
"#,
            go.display()
        ),
    )
    .unwrap();
    std::fs::write(repo.join("app.txt"), "fine\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "checks"]);
    let agent = s.dir.join("agent.sh");
    script(
        &agent,
        "#!/bin/sh\nstatus() { printf '\\033]7501;state=%s:app=worker\\033\\\\' \"$1\"; }\nstatus idle\nwhile IFS= read -r task; do\n  [ -z \"$task\" ] && continue\n  status working\n  sleep 0.5\n  sh -c \"$task\"\n  status done\ndone\n",
    );
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "worker",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        agent.to_str().unwrap(),
    ]));
    let odnu_notes = |t: &Value| -> Vec<(String, String)> {
        t["notes"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter(|n| n["by"] == "odnu")
            .map(|n| {
                (
                    n["verdict"].as_str().unwrap_or("").to_string(),
                    n["text"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let answered = |n: usize| -> Value {
        let mut last = Value::Null;
        s.eventually("the checks' answer", Duration::from_secs(15), || {
            last = s.turns(&[&id])[n - 1].clone();
            (last["checking"] == true || odnu_notes(&last).is_empty()).then(|| last.to_string())
        });
        last
    };
    // A turn the checks pass: held while they run, then kept.
    s.ok(&["send", &id, "echo better > app.txt"]);
    let t = s.settled_turn(&id, 1);
    assert_eq!(
        (t["checking"].as_bool(), t["review"].as_str()),
        (Some(true), Some("unreviewed")),
        "{t}"
    );
    std::fs::write(&go, "").unwrap();
    let t = answered(1);
    let notes = odnu_notes(&t);
    assert_eq!(notes.len(), 1, "{t}");
    assert!(
        notes[0].0.is_empty() && notes[0].1.starts_with("Checks passed: tests ("),
        "{notes:?}"
    );
    s.eventually("kept", Duration::from_secs(5), || {
        let t = &s.turns(&[&id])[0];
        (t["review"] != "kept").then(|| t.to_string())
    });
    // They ran in the copy beside the repository, not in the agent's checkout.
    let copy = s.dir.join("app.worktrees").join("odnu-checks");
    assert_eq!(
        std::fs::read_to_string(copy.join("ran-here")).unwrap(),
        "checked\n"
    );
    assert!(!repo.join("ran-here").exists());
    // A turn they fail waits for you, with the end of what they printed.
    s.ok(&["send", &id, "echo BROKEN > app.txt"]);
    s.settled_turn(&id, 2);
    let t = answered(2);
    let notes = odnu_notes(&t);
    assert_eq!(notes[0].0, "look", "{notes:?}");
    assert!(
        notes[0].1.contains("\n- tests: exit 1 (")
            && notes[0].1.contains("\n    test app: BROKEN found"),
        "{notes:?}"
    );
    assert_eq!(t["review"], "unreviewed");
    // One that runs too long is ended, and flags the turn; one whose files the turn
    // didn't change doesn't run.
    s.ok(&["send", &id, "mkdir -p slow && echo x > slow/a"]);
    s.settled_turn(&id, 3);
    let t = answered(3);
    let notes = odnu_notes(&t);
    assert!(
        notes[0].1.contains("\n- slow: didn't finish in 1 s ("),
        "{notes:?}"
    );
    assert!(
        !notes[0].1.contains("tests") && !notes[0].1.contains("docs"),
        "{notes:?}"
    );
    assert!(!copy.join("docs-ran").exists());
}

/// `odnu replay` writes a terminal's turns as one HTML page: each turn's prompt, notes
/// (a flag among them), files and diff, with an agent's words escaped.
#[test]
fn a_replay_page_shows_each_turn_with_its_notes_and_diff() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("proof");
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    };
    std::fs::write(
        repo.join("lib.rt"),
        "fn f(x: u8) -> u8\n    ensures { result == x }\n{ x }\n",
    )
    .unwrap();
    std::fs::write(
        repo.join(".odnu.toml"),
        "[[flag]]\nwhy = \"a contract changed\"\nfiles = [\"*.rt\"]\nremoved = ['^\\s*ensures\\b']\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "start"]);
    let agent = s.dir.join("prover.sh");
    script(
        &agent,
        "#!/bin/sh\nstatus() { printf '\\033]7501;state=%s:app=prover\\033\\\\' \"$1\"; }\nstatus idle\nwhile IFS= read -r task; do\n  [ -z \"$task\" ] && continue\n  status working\n  sleep 0.5\n  sh -c \"$task\"\n  status done\ndone\n",
    );
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "prover",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        agent.to_str().unwrap(),
    ]));
    s.ok(&["send", &id, "echo '<b>hi</b> & bye' > notes.md"]);
    s.settled_turn(&id, 1);
    s.ok(&[
        "send",
        &id,
        "sed 's/result == x/true/' lib.rt > lib.new && mv lib.new lib.rt",
    ]);
    s.settled_turn(&id, 2);
    let page = s.dir.join("replay.html");
    let said = s.ok(&["replay", &id, "--out", page.to_str().unwrap()]);
    assert_eq!(said.trim(), page.to_str().unwrap());
    let html = std::fs::read_to_string(&page).unwrap();
    for want in [
        "<!DOCTYPE html>",
        "<h1>prover in proof</h1>",
        "2 turns: 1 kept, 1 flagged ⚑, 0 waiting, 0 undone.",
        "<a href=\"#turn-2\" class=\"flagged\" title=\"Turn 2: flagged\">2 ⚑</a>",
        "<pre class=\"asked\">echo &#39;&lt;b&gt;hi&lt;/b&gt; &amp; bye&#39; &gt; notes.md</pre>",
        "<div class=\"note flag\"><div class=\"by\">⚑ odnu</div><pre>Flagged by .odnu.toml:",
        "- a contract changed: lib.rt: - ensures { result == x }",
        "<li><code>lib.rt</code> <span class=\"counts\">+1 −1</span></li>",
        "<span class=\"del\">-    ensures { result == x }</span>",
        "<span class=\"add\">+    ensures { true }</span>",
    ] {
        assert!(html.contains(want), "{want}\n\n{html}");
    }
    assert!(!html.contains("<b>hi</b>"));
    // `-` writes it out instead.
    assert!(
        s.ok(&["replay", &id, "--out", "-"])
            .starts_with("<!DOCTYPE html>")
    );
}

#[test]
fn the_project_line_says_when_two_agents_change_one_file_and_when_a_branch_is_ready_to_merge() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("app");
    let cwd = repo.to_str().unwrap();
    let git = |args: &[&str]| {
        let done = Command::new("git").args(args).current_dir(&repo).status();
        assert!(done.unwrap().success(), "git {args:?}");
    };
    git(&["config", "user.name", "Me"]);
    git(&["config", "user.email", "me@example.com"]);
    git(&["config", "commit.gpgsign", "false"]);
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let fast = first_field(&inner(&[
        "run", "--bg", "--name", "fast", "--cwd", cwd, "--", "sh", FAKE,
    ]));
    let slow = s
        .cmd()
        .env("FAKE_AGENT_STEP", "1.2")
        .args([
            "--session",
            "inner",
            "run",
            "--bg",
            "--name",
            "slow",
            "--cwd",
            cwd,
        ])
        .args(["--", "sh", FAKE])
        .output()
        .unwrap();
    let slow = first_field(&String::from_utf8_lossy(&slow.stdout));
    let board = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x120",
        "--",
        BIN,
        "--session",
        "inner",
        "board",
    ]));
    let line = |want: &str, what: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let text = s.ok(&["read", &board]);
            let line = text.lines().find(|l| l.starts_with(" app  ")).unwrap_or("");
            (line.trim() != want).then_some(text)
        });
    };
    // Each appends to NOTES.fake.md and writes fake-out/1.txt, at the same time.
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &slow, "long refactor"]);
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &fast, "quick fix"]);
    let both = |with: &str| json!([{"path": "NOTES.fake.md", "with": [with]}, {"path": "fake-out/1.txt", "with": [with]}]);
    s.eventually("both share both files", Duration::from_secs(15), || {
        let (a, b) = (get(&fast)["shared"].clone(), get(&slow)["shared"].clone());
        (a != both(&slow) || b != both(&fast)).then(|| format!("{a} · {b}"))
    });
    let t = get(&fast);
    assert_eq!(t["attention"]["reason"], "overlap", "{t}");
    assert_eq!(
        t["attention"]["msg"],
        format!("slow ({slow}) changed NOTES.fake.md and 1 more of its files too")
    );
    line(
        "app  needs you · 2 agents, 2 files",
        "the line: two agents, two files",
    );
    // Looked at, one needs you no more and shares nothing it hasn't seen; the other
    // still does, until it is looked at too.
    inner(&["ack", &fast]);
    let t = get(&fast);
    assert!(t["shared"].is_null() && t["attention"].is_null(), "{t}");
    assert_eq!(get(&slow)["attention"]["reason"], "overlap");
    line(
        "app  needs you · 2 agents, 2 files",
        "the line, slow still unseen",
    );
    inner(&["ack", &slow]);
    line("app  idle", "the line, both seen");
    git(&["add", "-A"]);
    git(&["commit", "-qm", "the two agents' work"]);
    // An agent in a worktree of its own: what it did there is its own, and kept, it is
    // ready to merge.
    let tree = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "tree",
        "--cwd",
        cwd,
        "--worktree",
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &tree, "a branch of its own"]);
    s.eventually("ready to merge", Duration::from_secs(10), || {
        let t = get(&tree);
        (t["to_merge"] != true).then(|| t.to_string())
    });
    assert!(get(&tree)["shared"].is_null(), "another checkout");
    inner(&["ack", &tree]);
    line("app  1 to merge", "the line: one to merge");
    let merged = inner(&["merge", &tree]);
    assert!(merged.contains("odnu/tree merged into"), "{merged}");
    assert!(get(&tree)["to_merge"].is_null());
    line("app  idle", "the line, merged");
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn borders_move_by_keys_and_drags_and_the_panes_come_back_next_time() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let size = |id: &str| {
        let t: Value = serde_json::from_str(&inner(&["get", id])).unwrap();
        (t["rows"].as_u64().unwrap(), t["cols"].as_u64().unwrap())
    };
    let [alpha, beta] = ["alpha", "beta"]
        .map(|name| first_field(&inner(&["run", "--bg", "--name", name, "--", "sh"])));
    let sizes = |want: [(u64, u64); 2], what: &str| {
        s.eventually(what, Duration::from_secs(5), || {
            let got = [size(&alpha), size(&beta)];
            (got != want).then(|| format!("{got:?}, not {want:?}"))
        });
    };
    // Side by side in a TUI 100 wide: 69 columns right of the sidebar, 34 for each.
    let tui = tui_on_inner(&s);
    sizes([(22, 69), (24, 80)], "alpha in the one pane");
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "%"]);
    sizes([(22, 34), (22, 34)], "side by side");
    // Ctrl-b Alt-Right moves the border five columns right, and a second Alt-Right
    // right after it goes on without Ctrl-b.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[1;3C\x1b[1;3C"]);
    sizes([(22, 44), (22, 24)], "ten columns right");
    // Ctrl-b Ctrl-Left moves it one back.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[1;5D"]);
    sizes([(22, 43), (22, 25)], "one column left");
    // The border, at column 75, dragged to 70.
    s.ok(&[
        "send",
        &tui,
        "--no-enter",
        "\x1b[<0;75;6M\x1b[<32;73;6M\x1b[<32;71;6M\x1b[<0;71;6m",
    ]);
    sizes([(22, 39), (22, 29)], "dragged");
    // Detached and started again, the TUI has both panes back, as they were.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    // Left alone, the next TUI would show alpha alone, 69 columns wide.
    let again = tui_on_inner(&s);
    sizes([(22, 39), (22, 29)], "the panes back");
    let header = || {
        let text = s.ok(&["read", &again]);
        right_of_sidebar(&text).first().cloned().unwrap_or_default()
    };
    s.eventually("both titles", Duration::from_secs(5), || {
        let h = header();
        (!(h.contains("alpha") && h.contains("beta"))).then_some(h)
    });
    s.ok(&["keys", &again, "ctrl-b"]);
    s.ok(&["send", &again, "--no-enter", "d"]);
}

#[test]
fn panes_split_like_tmux_and_each_shows_its_own_terminal_at_its_size() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let size = |id: &str| {
        let t = get(id);
        (t["rows"].as_u64().unwrap(), t["cols"].as_u64().unwrap())
    };
    let [alpha, beta, gamma] = ["alpha", "beta", "gamma"]
        .map(|name| first_field(&inner(&["run", "--bg", "--name", name, "--", "sh"])));
    // The TUI is 24x100: right of the sidebar, 69 columns and 23 rows for the panes.
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    let cells = |text: &str, y: usize, from: usize, to: usize| -> String {
        let line = text.lines().nth(y).unwrap_or("");
        line.chars().skip(from).take(to - from).collect()
    };
    let sizes = |want: &[(&str, (u64, u64))], what: &str| {
        s.eventually(what, Duration::from_secs(5), || {
            let got: Vec<(u64, u64)> = want.iter().map(|(id, _)| size(id)).collect();
            let wanted: Vec<(u64, u64)> = want.iter().map(|(_, sz)| *sz).collect();
            (got != wanted).then(|| format!("{got:?}, not {wanted:?}"))
        });
    };
    let typed_into = |text: &str, id: &str| {
        s.ok(&["send", &tui, &format!("echo {text}")]);
        s.eventually(text, Duration::from_secs(5), || {
            let shown = inner(&["read", id]);
            (!shown.lines().any(|l| l.trim() == text)).then_some(shown)
        });
    };
    sizes(&[(&alpha, (22, 69))], "alpha in the one pane");
    // Ctrl-b % splits it left and right: the new pane shows the next terminal and gets
    // the keys, each pane's terminal at its own size, with a border between.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "%"]);
    sizes(&[(&alpha, (22, 34)), (&beta, (22, 34))], "side by side");
    s.eventually("two titles", Duration::from_secs(5), || {
        let text = screen();
        let ok = cells(&text, 0, 31, 65).contains("alpha t1")
            && cells(&text, 0, 65, 67) == "│▌"
            && cells(&text, 0, 67, 100).starts_with("beta t2")
            && (1..23).all(|y| cells(&text, y, 65, 66) == "│");
        (!ok).then_some(text)
    });
    typed_into("in-beta", &beta);
    assert!(!inner(&["read", &alpha]).contains("in-beta"));
    // Ctrl-b o goes to the other pane; Ctrl-b " splits that one top and bottom.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "o"]);
    typed_into("in-alpha", &alpha);
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "\""]);
    sizes(
        &[(&alpha, (10, 34)), (&gamma, (11, 34)), (&beta, (22, 34))],
        "alpha over gamma, beside beta",
    );
    typed_into("in-gamma", &gamma);
    // Ctrl-b and an arrow go to the pane on that side; a click goes to the pane clicked.
    s.ok(&["keys", &tui, "ctrl-b", "right"]);
    typed_into("right-is-beta", &beta);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;41;6M\x1b[<0;41;6m"]);
    typed_into("clicked-alpha", &alpha);
    // Ctrl-b z: the focused pane fills the screen, then the panes come back.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "z"]);
    sizes(&[(&alpha, (22, 69)), (&gamma, (11, 34))], "alpha zoomed");
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "z"]);
    sizes(&[(&alpha, (10, 34))], "back in its pane");
    // Ctrl-b ! closes a pane: its terminal runs on, and the other half takes its place.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "!"]);
    sizes(
        &[(&gamma, (22, 34)), (&beta, (22, 34))],
        "gamma beside beta",
    );
    assert_eq!(get(&alpha)["life"], "running");
    typed_into("gamma-has-the-keys", &gamma);
    // A terminal removed while a pane shows it takes the pane with it.
    inner(&["kill", &beta]);
    s.eventually("beta ended", Duration::from_secs(5), || {
        let t = get(&beta);
        (t["life"] != "exited").then(|| t.to_string())
    });
    inner(&["rm", &beta]);
    sizes(&[(&gamma, (22, 69))], "gamma alone");
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Asks for mouse reports (press and release, SGR), then shows each read it gets.
const MOUSE_ECHO: &str = r#"
import os, tty
tty.setraw(0)
os.write(1, b"\x1b[?1000h\x1b[?1006hready\r\n")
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
    // A click on the second terminal in the sidebar (rows 4-5, under its project's
    // line) picks it.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;4M\x1b[<0;5;4m"]);
    s.eventually("clicky selected", Duration::from_secs(5), || {
        let h = header();
        (!h.trim_start().starts_with("clicky")).then_some(h)
    });
    // The program may still be starting when its name comes up, and the TUI passes a
    // click on only once the program has asked for the mouse, as it says ready: wait
    // for that on the TUI's screen.
    s.eventually("clicky's screen", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        let shown = right_of_sidebar(&text)
            .iter()
            .skip(1)
            .any(|l| l.contains("ready"));
        (!shown).then_some(text)
    });
    // A click at column 41, row 6 is column 10, row 5 of the program's screen.
    let got = || inner(&["read", &clicky]);
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;41;6M\x1b[<0;41;6m"]);
    s.eventually("the click", Duration::from_secs(5), || {
        let text = got();
        (!(text.contains("[<0;10;5M") && text.contains("[<0;10;5m"))).then_some(text)
    });
    // Its wheel too; Shift and the wheel stay Odnu's (nothing to scroll back here).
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// What a program asks to copy (OSC 52), as Claude Code does with what you drag over,
/// goes on to the terminal the TUI runs in when it follows a key you sent that program.
/// One it makes on its own is left out, and the footer says which happened.
#[test]
fn a_copy_a_program_makes_after_your_key_reaches_your_terminal_and_one_on_its_own_does_not() {
    let s = Server::start("");
    let gate = s.dir.join("gate");
    // "nope" on its own once the gate opens, then "hello" after a line from you.
    let script = format!(
        "while [ ! -e '{}' ]; do sleep 0.1; done; printf '\\033]52;c;bm9wZQ==\\007'; \
         read x; printf '\\033]52;c;aGVsbG8=\\007'; sleep 600",
        gate.display()
    );
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "copier",
        "--",
        "sh",
        "-c",
        &script,
    ]);
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    s.eventually("copier shown", Duration::from_secs(6), || {
        let text = screen();
        (!text.contains("copier t1")).then_some(text)
    });
    // Everything the TUI writes to its terminal.
    let mut rpc = Rpc::connect(&s);
    rpc.call(
        "terminal.attach",
        json!({"id": tui, "rows": 24, "cols": 100}),
    );
    let mut seen = Vec::new();
    std::fs::write(&gate, "").unwrap();
    s.eventually("the copy on its own left out", Duration::from_secs(6), || {
        let text = screen();
        (!text.contains("copier t1 tried to copy to your clipboard without a key or click from you: left out"))
            .then_some(text)
    });
    // A line to it, and the copy that follows goes on, whole.
    s.ok(&["send", &tui, "x"]);
    wait_output(&mut rpc, &mut seen, "\x1b]52;c;aGVsbG8=\x07", 1);
    let out = String::from_utf8_lossy(&seen);
    assert!(
        !out.contains("bm9wZQ"),
        "the copy on its own went on: {out:?}"
    );
    s.eventually("the footer", Duration::from_secs(5), || {
        let text = screen();
        (!text.contains("copier t1 copied 5 characters: sent to your terminal's clipboard"))
            .then_some(text)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Reads what a terminal writes, from a connection attached to it, until `want` has
/// come `times` times.
fn wait_output(rpc: &mut Rpc, seen: &mut Vec<u8>, want: &str, times: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while String::from_utf8_lossy(seen).matches(want).count() < times {
        assert!(
            Instant::now() < deadline,
            "{want:?} not {times} times in {:?}",
            String::from_utf8_lossy(seen)
        );
        let n = rpc.note("terminal.output");
        seen.extend(base64_decode(n["params"]["data"].as_str().unwrap()));
    }
}

#[test]
fn a_program_that_asks_for_every_move_gets_every_move() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    inner(&["run", "--bg", "--name", "plain", "--", "sleep", "600"]);
    let hovery = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "hovery",
        "--",
        "python3",
        "-c",
        &MOUSE_ECHO.replace("?1000h", "?1003h"),
    ]));
    let got = || inner(&["read", &hovery]);
    s.eventually("hovery ready", Duration::from_secs(5), || {
        let text = got();
        (!text.contains("ready")).then_some(text)
    });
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
    // What the TUI writes to its own terminal: it asks that terminal for every move
    // only while the program in front asked for them.
    let mut rpc = Rpc::connect(&s);
    let att = rpc.call(
        "terminal.attach",
        json!({"id": tui, "rows": 24, "cols": 100}),
    );
    let snapshot = base64_decode(att["result"]["snapshot"].as_str().unwrap());
    let snapshot = String::from_utf8_lossy(&snapshot);
    assert!(snapshot.contains("\x1b[?1002h"), "{snapshot:?}");
    assert!(!snapshot.contains("\x1b[?1003h"), "{snapshot:?}");
    let (on, off) = ("\x1b[?1003h", "\x1b[?1003l\x1b[?1000h\x1b[?1002h");
    let mut seen = Vec::new();
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;4M\x1b[<0;5;4m"]);
    s.eventually("hovery selected", Duration::from_secs(5), || {
        let h = header();
        (!h.trim_start().starts_with("hovery")).then_some(h)
    });
    wait_output(&mut rpc, &mut seen, on, 1);
    // A move with no button held, at column 41, row 6: column 10, row 5 of its screen.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<35;41;6M"]);
    s.eventually("the move", Duration::from_secs(5), || {
        let text = got();
        (!text.contains("[<35;10;5M")).then_some(text)
    });
    // The review queue in front: no moves; back from it, moves again.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "v"]);
    wait_output(&mut rpc, &mut seen, off, 1);
    s.ok(&["send", &tui, "--no-enter", "q"]);
    wait_output(&mut rpc, &mut seen, on, 2);
    // Another terminal, which didn't ask: no moves.
    s.ok(&["send", &tui, "--no-enter", "\x1b[<0;5;2M\x1b[<0;5;2m"]);
    s.eventually("plain again", Duration::from_secs(5), || {
        let h = header();
        (!h.trim_start().starts_with("plain")).then_some(h)
    });
    wait_output(&mut rpc, &mut seen, off, 2);
    assert_eq!(String::from_utf8_lossy(&seen).matches(on).count(), 2);
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
    // changes. Odnu's one ref of its own holds the saved ledger.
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
    assert!(refs.contains(&"refs/odnu/ledger"), "{refs:?}");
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
    assert_eq!(refused.status.code(), Some(3));
    let said = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(
        said,
        format!(
            "{fast} turn 1: nothing changed. {slow} is working in this checkout: what it \
             writes now could be undone too, and its turn would show the undo as its own \
             change.\nWait until its turn ends, or use --force to undo anyway.\n"
        )
    );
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
    // A note arriving while the queue is open shows above the diff, at once.
    inner(&[
        "note",
        &a,
        "1",
        "--verdict",
        "problem",
        "one is the wrong number",
    ]);
    s.eventually("the note", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        let shown =
            text.contains("✗ a problem · you · ") && text.contains("  one is the wrong number");
        (!shown).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "y"]); // keep turn 1
    s.eventually("one left", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Review · 1 turn waiting")).then_some(text)
    });
    let notes = || std::fs::read_to_string(repo.join("NOTES.fake.md")).unwrap();
    let reviews = || -> Vec<String> {
        serde_json::from_str::<Vec<Value>>(&inner(&["turns", "--json", &a]))
            .unwrap()
            .iter()
            .map(|t| t["review"].as_str().unwrap().to_string())
            .collect()
    };
    let shows = |what: &str, lines: &[&str]| {
        s.eventually(what, Duration::from_secs(5), || {
            let text = s.ok(&["read", &tui]);
            (!lines.iter().all(|l| text.contains(l))).then_some(text)
        });
    };
    s.ok(&["send", &tui, "--no-enter", "u"]); // undo turn 2
    // Nothing waits now; both stay listed, and the queue stays on the undone one, a key
    // from having it back.
    shows(
        "nothing waiting",
        &[
            "Review · nothing waiting · 1 kept and 1 undone lately",
            "undone · 2 files",
            "kept · ✗ 2 files",
            "undone · y redoes it",
        ],
    );
    assert_eq!(notes(), "- one\n");
    assert_eq!(reviews(), ["kept", "undone"]);
    // Undone by mistake: u says what does it, and y puts it back.
    s.ok(&["send", &tui, "--no-enter", "u"]);
    shows("what redoes it", &["already undone · y redoes it"]);
    s.ok(&["send", &tui, "--no-enter", "y"]);
    shows(
        "both kept",
        &[
            "Review · nothing waiting · 2 kept lately",
            "redid alpha turn 2",
        ],
    );
    assert_eq!(notes(), "- one\n- two\n");
    assert_eq!(reviews(), ["kept", "kept"]);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn notes_on_a_turn_say_who_wrote_them_show_with_it_and_outlive_a_restart() {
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
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &id, "add the parser", "--wait", "--timeout", "10"]);
    s.settled_turn(&id, 1);
    // A note from you.
    let out = s.ok(&[
        "note",
        &id,
        "1",
        "--verdict",
        "look",
        "the",
        "retry",
        "loop",
        "never",
        "stops",
    ]);
    assert_eq!(out.trim(), format!("{id} turn 1: ⚑ worth a look · you"));
    // One from an agent in another terminal says which, without its colours.
    let script = format!(
        "{BIN} note {id} 1 --verdict ok \"$(printf 'fine \\033[31mby\\033[0m me\\nsecond line')\"; sleep 30"
    );
    s.ok(&[
        "run", "--bg", "--name", "reviewer", "--", "sh", "-c", &script,
    ]);
    s.eventually("two notes", Duration::from_secs(5), || {
        let n = s.turns(&[&id])[0]["notes"].as_array().map_or(0, Vec::len);
        (n != 2).then(|| format!("{n} notes"))
    });
    let notes = s.turns(&[&id])[0]["notes"].clone();
    assert_eq!(notes[1]["by"], "reviewer t2");
    assert_eq!(notes[1]["verdict"], "ok");
    assert_eq!(notes[1]["text"], "fine by me\nsecond line");
    // `odnu turns` shows the latest, `odnu notes` every one in full.
    let turns = s.ok(&["turns", &id]);
    assert!(
        turns.contains(&format!(
            "✓ fine · reviewer t2: fine by me (2 notes: odnu notes {id} 1)"
        )),
        "{turns}"
    );
    let all = s.ok(&["notes", &id, "1"]);
    assert_eq!(
        all,
        "⚑ worth a look · you · just now\n  the retry loop never stops\n\
         ✓ fine · reviewer t2 · just now\n  fine by me\n  second line\n"
    );
    // The board's card leads with the verdict.
    let info = s.get(&id);
    assert_eq!(info["brief"]["verdict"], "ok");
    // The server checks what it is given.
    let mut rpc = Rpc::connect(&s);
    let bad = rpc.call(
        "turns.note",
        json!({"id": id, "turn": 1, "verdict": "great", "text": "x"}),
    );
    assert_eq!(
        bad["error"]["message"],
        "verdict is ok, look or problem, not \"great\""
    );
    let empty = rpc.call(
        "turns.note",
        json!({"id": id, "turn": 1, "text": " \u{1b}[0m \n"}),
    );
    assert_eq!(empty["error"]["message"], "a note needs words");
    let missing = rpc.call("turns.note", json!({"id": id, "turn": 9, "text": "x"}));
    assert_eq!(missing["error"]["message"], format!("{id} has no turn 9"));
    // Saved with the turn: after a restart they are still there.
    s.restart();
    let back = s.turns(&[]);
    let turn = back
        .iter()
        .find(|t| t["input"] == "add the parser")
        .expect("the turn");
    assert_eq!(turn["notes"], notes);
}

/// A fake agent in a repository of its own, with one finished turn for `prompt`.
fn agent_with_a_turn(s: &Server, prompt: &str) -> String {
    agent_with_a_turn_in(s, &s.repo(&format!("app{}", rand_suffix())), prompt)
}

/// The same, in `repo`.
fn agent_with_a_turn_in(s: &Server, repo: &Path, prompt: &str) -> String {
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
    s.ok(&["send", &id, prompt, "--wait", "--timeout", "10"]);
    s.settled_turn(&id, 1);
    id
}

#[test]
fn a_review_command_gives_a_second_opinion_when_asked() {
    let s = Server::start(&format!(
        "[review]\ncommand = [\"sh\", \"{FAKE_REVIEWER}\"]\nname = \"fake reviewer\"\n"
    ));
    let id = agent_with_a_turn(&s, "add the parser");
    // Asked, it reviews in the background; --wait prints its answer.
    let out = s.ok(&["ask", &id, "1", "--wait"]);
    assert_eq!(
        out,
        format!(
            "{id} turn 1: asked fake reviewer\n✓ fine · fake reviewer\n  looks right for: add the parser\n"
        )
    );
    let note = &s.turns(&[&id])[0]["notes"][0];
    assert_eq!(
        (&note["verdict"], &note["by"]),
        (&json!("ok"), &json!("fake reviewer"))
    );
    assert_eq!(
        s.turns(&[&id])[0]["reviewing"],
        Value::Null,
        "done reviewing"
    );
    // A TODO in the diff: a problem.
    s.ok(&[
        "send",
        &id,
        "TODO finish later",
        "--wait",
        "--timeout",
        "10",
    ]);
    s.settled_turn(&id, 2);
    let out = s.ok(&["ask", &id, "--wait"]);
    assert!(
        out.contains("✗ a problem · ")
            && out.contains("a TODO was left in, for: TODO finish later"),
        "{out}"
    );
    // What it refuses: a turn with nothing to review, and one still open.
    let plain = first_field(&s.ok(&["run", "--bg", "--", "sh", FAKE]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &plain, "hello", "--wait", "--timeout", "10"]);
    s.settled_turn(&plain, 1);
    let out = s.cli(&["ask", &plain, "1"]);
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains(&format!("{plain} turn 1 changed nothing to review"))
    );
    // With no review command and no reviewer agent, asking says how to set one up.
    let bare = Server::start("");
    let other = agent_with_a_turn(&bare, "add the parser");
    let out = bare.cli(&["ask", &other]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "no reviewer for its project: start one there with `odnu reviewer --start` or mark an agent with `odnu reviewer ID`, or set `command` under [review]"
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn every_turn_gets_a_review_when_the_config_says_so_and_a_failed_one_says_why() {
    let s = Server::start(&format!(
        "[review]\ncommand = [\"sh\", \"{FAKE_REVIEWER}\"]\nevery_turn = true\n"
    ));
    let id = agent_with_a_turn(&s, "TODO add the parser");
    s.eventually("the review", Duration::from_secs(10), || {
        let t = &s.turns(&[&id])[0];
        (t["notes"][0]["verdict"] != "problem").then(|| t.to_string())
    });
    // One that fails, and one that takes too long, each leave a note saying so.
    let fails = Server::start(
        "[review]\ncommand = [\"sh\", \"-c\", \"cat >/dev/null; echo no login >&2; exit 2\"]\nevery_turn = true\n",
    );
    let a = agent_with_a_turn(&fails, "add the parser");
    fails.eventually("the failure", Duration::from_secs(10), || {
        let t = &fails.turns(&[&a])[0];
        let text = t["notes"][0]["text"].as_str().unwrap_or("");
        (text != "The review failed: sh ended with exit status: 2: no login").then(|| t.to_string())
    });
    let hangs =
        Server::start("[review]\ncommand = [\"sleep\", \"30\"]\ntimeout = 1\nevery_turn = true\n");
    let b = agent_with_a_turn(&hangs, "add the parser");
    hangs.eventually("the timeout", Duration::from_secs(10), || {
        let t = &hangs.turns(&[&b])[0];
        let text = t["notes"][0]["text"].as_str().unwrap_or("");
        (text != "The review failed: it took over 1s, and was stopped").then(|| t.to_string())
    });
}

#[test]
fn an_unasked_review_passes_over_a_turn_undone_while_it_waited() {
    // Reviews run one at a time; this one takes a while.
    let s = Server::start(
        "[review]\ncommand = [\"sh\", \"-c\", \"cat >/dev/null; sleep 3; echo 'VERDICT: ok'; echo fine\"]\nevery_turn = true\n",
    );
    let id = agent_with_a_turn(&s, "one");
    s.ok(&["send", &id, "two", "--wait", "--timeout", "10"]);
    s.settled_turn(&id, 2);
    assert_eq!(s.turns(&[&id])[1]["reviewing"], true, "waiting its turn");
    let listed = s.ok(&["turns", &id]);
    assert!(
        listed.ends_with("Finished: two\n     ⧗ being reviewed\n"),
        "{listed}"
    );
    s.ok(&["undo", &id, "2"]);
    s.eventually("the first review", Duration::from_secs(10), || {
        let t = s.turns(&[&id]);
        (t[0]["notes"][0]["text"] != "fine" || t[1]["reviewing"] == true).then(|| format!("{t:?}"))
    });
    let t = s.turns(&[&id]);
    assert_eq!(t[1]["notes"], Value::Null, "{}", t[1]);
    // Asked, it still reviews an undone turn: someone wants to know.
    let out = s.ok(&["ask", &id, "2", "--wait"]);
    assert!(
        out.ends_with(" turn 2: asked sh\n✓ fine · sh\n  fine\n"),
        "{out}"
    );
}

/// A fake reviewer agent, started in `cwd` with `env` and marked as the reviewer.
fn reviewer_agent(s: &Server, name: &str, cwd: &Path, env: &[(&str, &str)]) -> String {
    reviewer_agent_with(s, name, cwd, env, &[])
}

/// The same, with more of `odnu run`'s options.
fn reviewer_agent_with(
    s: &Server,
    name: &str,
    cwd: &Path,
    env: &[(&str, &str)],
    options: &[&str],
) -> String {
    reviewer_agent_run(s, name, cwd, env, options, &[])
}

/// The same, with more of the program's own arguments.
fn reviewer_agent_run(
    s: &Server,
    name: &str,
    cwd: &Path,
    env: &[(&str, &str)],
    options: &[&str],
    arguments: &[&str],
) -> String {
    let mut cmd = s.cmd();
    cmd.env("ODNU_BIN", BIN);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd
        .args([
            "run",
            "--bg",
            "--name",
            name,
            "--cwd",
            cwd.to_str().unwrap(),
        ])
        .args(options)
        .args(["--", "sh", FAKE_REVIEWER_AGENT])
        .args(arguments)
        .output()
        .unwrap();
    let id = first_field(&String::from_utf8_lossy(&out.stdout));
    s.eventually("the reviewer ready", Duration::from_secs(5), || {
        let t = s.get(&id);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    let out = s.ok(&["reviewer", &id]);
    let me = format!("reviewer: {name} {id}");
    assert!(
        out.lines()
            .any(|l| l == me || l.starts_with(&format!("{me} ("))),
        "{out}"
    );
    id
}

/// The notes on each of a terminal's turns: (by, verdict, text).
fn notes_of(s: &Server, id: &str) -> Vec<Vec<(String, String, String)>> {
    s.turns(&[id])
        .iter()
        .map(|t| {
            t["notes"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|n| {
                            (
                                n["by"].as_str().unwrap_or("").to_string(),
                                n["verdict"].as_str().unwrap_or("").to_string(),
                                n["text"].as_str().unwrap_or("").to_string(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn a_reviewer_agent_takes_the_other_agents_turns_and_answers_with_notes() {
    let s = Server::start("");
    let repo = s.repo("app");
    // The reviewer answers once this is there, so turn 1's review lasts until turns
    // 2 and 3 are in, however slow the machine.
    let hold = s.dir.join("reviews-may-end");
    let rev = reviewer_agent(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_REVIEWER_HOLD", hold.to_str().unwrap())],
    );
    let alpha = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    // Turn 1 goes at once; 2 and 3 come in while it is being reviewed, and go
    // together.
    for task in ["one", "two", "three"] {
        s.ok(&["send", &alpha, task, "--wait", "--timeout", "10"]);
    }
    s.eventually(
        "turn 3 waiting for its review",
        Duration::from_secs(10),
        || {
            let turns = s.turns(&[&alpha]);
            (turns.len() < 3 || turns[2]["review"] != "unreviewed").then(|| format!("{turns:?}"))
        },
    );
    // A board says which turn it reads, out of a task that starts with who it is.
    let t = s.get(&rev);
    assert_eq!(t["brief"]["input"], "alpha turn 1", "{t}");
    std::fs::write(&hold, "").unwrap();
    s.eventually("three reviews", Duration::from_secs(20), || {
        let notes = notes_of(&s, &alpha);
        (notes.iter().filter(|n| !n.is_empty()).count() < 3).then(|| format!("{notes:?}"))
    });
    // Done with them, it is nothing to look at: its answers are on the turns.
    let mut t = Value::Null;
    s.eventually("the reviewer done", Duration::from_secs(10), || {
        t = s.get(&rev);
        (t["summary"] != "done").then(|| t.to_string())
    });
    assert_eq!(t["attention"], Value::Null, "{t}");
    assert_eq!(t["brief"]["input"], "alpha turns 2 and 3", "{t}");
    let by = format!("rev {rev}");
    for notes in notes_of(&s, &alpha) {
        assert_eq!(
            notes,
            [(
                by.clone(),
                "ok".to_string(),
                "read it: NOTES.fake.md looks right".to_string()
            )]
        );
    }
    let tasks: Vec<String> = s
        .turns(&[&rev])
        .iter()
        .map(|t| t["input"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    let me = format!(
        "You are rev ({rev}), the reviewer: a change credited to {rev}, or made in its turns, is your own. "
    );
    assert!(
        tasks[0].starts_with(&format!(
            "{me}Odnu asks you to review alpha ({alpha}) turn 1. Read it with `odnu show {alpha} 1`:"
        )),
        "{}",
        tasks[0]
    );
    assert!(
        tasks[1].starts_with(&format!(
            "{me}Odnu asks you to review alpha ({alpha}) turns 2 and 3. Read each with `odnu show {alpha} 2` and `odnu show {alpha} 3`:"
        )),
        "{}",
        tasks[1]
    );
    // The review queue says who reviews.
    let tui = first_field(&s.ok(&["run", "--bg", "--size", "24x110", "--", BIN, "review"]));
    s.eventually("the reviewer in the queue", Duration::from_secs(8), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains(&format!("Review · 3 turns waiting · reviewer rev {rev}"))).then_some(text)
    });
    s.ok(&["rm", &tui, "--force"]);
    // What the reviewer read: the turn as a review command gets it.
    let shown = s.ok(&["show", &alpha, "2"]);
    assert!(
        shown.starts_with(&format!(
            "Repository: {}\nAgent: alpha ({alpha}), turn 2\n\n## What it was asked\ntwo\n",
            repo.display()
        )),
        "{shown}"
    );
    assert!(
        shown.contains(
            "\n## What it changed\nM NOTES.fake.md +1 -0\nA fake-out/2.txt +1 -0\n\ndiff --git "
        ),
        "{shown}"
    );
    // `odnu ls` says which one reviews.
    let ls = s.ok(&["ls"]);
    let row = ls
        .lines()
        .find(|l| l.starts_with(&format!("{rev} ")))
        .unwrap();
    assert!(row.contains(" reviewer · "), "{ls}");
    // The reviewer's own turns are never reviewed, and asking goes to it.
    assert_eq!(s.turns(&[&rev])[0]["review"], "empty");
    let out = s.cli(&["ask", &rev, "1"]);
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("is the reviewer: its own turns aren't reviewed")
    );
    // Asked again, the reviewer holds that review until the hold is back.
    std::fs::remove_file(&hold).unwrap();
    assert_eq!(
        s.ok(&["ask", &alpha, "1"]),
        format!("{alpha} turn 1: asked rev {rev}\n")
    );
    // (Typed in once nobody has typed there for a moment.)
    s.eventually(
        "the reviewer on turn 1 again",
        Duration::from_secs(10),
        || {
            let out = s.ok(&["reviewer"]);
            (!out.contains(&format!("\nreviewing: {alpha} turn 1\n"))).then_some(out)
        },
    );
    // A turn undone while it waits leaves the queue: turn 4 waits behind the review
    // of turn 1, and is undone.
    s.ok(&["send", &alpha, "four", "--wait", "--timeout", "10"]);
    s.settled_turn(&alpha, 4);
    assert_eq!(s.turns(&[&alpha])[3]["reviewing"], true);
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: rev {rev}\nreviewing: {alpha} turn 1\nwaiting: {alpha} turn 4\n")
    );
    s.ok(&["undo", &alpha, "4"]);
    let out = s.ok(&["reviewer"]);
    assert!(out.ends_with("waiting: nothing\n"), "{out}");
    std::fs::write(&hold, "").unwrap();
    s.eventually(
        "the second review of turn 1",
        Duration::from_secs(10),
        || {
            let notes = notes_of(&s, &alpha);
            (notes[0].len() < 2).then(|| format!("{notes:?}"))
        },
    );
    assert_eq!(
        notes_of(&s, &alpha)[0][1].0,
        by,
        "asked, the reviewer answered"
    );
    std::thread::sleep(Duration::from_millis(500));
    let t4 = &s.turns(&[&alpha])[3];
    assert_eq!(
        (&t4["notes"], &t4["reviewing"]),
        (&Value::Null, &Value::Null),
        "{t4}"
    );
    // The mark outlives the server: the reviewer runs on, and is the reviewer still.
    s.ok(&["server", "stop"]);
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&["server", "start"]);
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: rev {rev}\nwaiting: nothing\n")
    );
    assert_eq!(s.ok(&["reviewer", "--off"]), "no reviewer\n");
}

#[test]
fn what_waits_for_the_reviewer_agent_outlives_a_server_and_a_crash() {
    let s = Server::start("");
    let repo = s.repo("app");
    // A slow reviewer: it reads each task for 8 s, so a turn waits behind the one it has.
    let rev = reviewer_agent(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_AGENT_STEP", "8")],
    );
    let alpha = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &alpha, "one", "--wait", "--timeout", "10"]);
    s.eventually(
        "turn 1 in the reviewer's hands",
        Duration::from_secs(10),
        || {
            let out = s.ok(&["reviewer"]);
            (!out.contains(&format!("reviewing: {alpha} turn 1\n"))).then_some(out)
        },
    );
    s.ok(&["send", &alpha, "two", "--wait", "--timeout", "10"]);
    s.settled_turn(&alpha, 2);
    let work = format!("reviewer: rev {rev}\nreviewing: {alpha} turn 1\nwaiting: {alpha} turn 2\n");
    assert_eq!(s.ok(&["reviewer"]), work);
    // The next server takes the reviewer's work up where it was.
    s.ok(&["server", "stop"]);
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&["server", "start"]);
    assert_eq!(s.ok(&["reviewer"]), work);
    assert_eq!(s.turns(&[&alpha])[1]["reviewing"], true, "still waiting");
    // So does the one after a crash: the queue is written down as it changes.
    unsafe { libc_kill(server_pid(&s) as i32, 9) };
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.ok(&["reviewer"]), work);
    // The answer to the task in hand still takes it off the reviewer's hands, and the
    // turn that waited goes to it next.
    s.eventually("both reviews", Duration::from_secs(40), || {
        let notes = notes_of(&s, &alpha);
        (notes.iter().filter(|n| !n.is_empty()).count() < 2).then(|| format!("{notes:?}"))
    });
    let by = format!("rev {rev}");
    for notes in notes_of(&s, &alpha) {
        assert_eq!(
            notes,
            [(
                by.clone(),
                "ok".to_string(),
                "read it: NOTES.fake.md looks right".to_string()
            )]
        );
    }
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: rev {rev}\nwaiting: nothing\n")
    );
}

#[test]
fn an_undo_tells_the_turns_it_left_behind() {
    // A worker and a reviewer that writes a file, in one checkout, as in real use.
    let s = Server::start("");
    let repo = s.repo("app");
    let rev = reviewer_agent(&s, "rev", &repo, &[("FAKE_REVIEWER_MODE", "edit")]);
    let worker = first_field(&String::from_utf8_lossy(
        &s.cmd()
            .env("FAKE_AGENT_STEP", "1.0")
            .args([
                "run",
                "--bg",
                "--name",
                "worker",
                "--cwd",
                repo.to_str().unwrap(),
                "--",
                "sh",
                FAKE,
            ])
            .output()
            .unwrap()
            .stdout,
    ));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &worker, "one", "--wait", "--timeout", "10"]);
    // Turn 2 is open while the reviewer reviews turn 1 and writes its file.
    s.ok(&["send", &worker, "two"]);
    s.eventually("the review of turn 1", Duration::from_secs(10), || {
        let notes = notes_of(&s, &worker);
        notes[0].is_empty().then(|| format!("{notes:?}"))
    });
    s.ok(&["reviewer", "--off"]);
    s.ok(&["wait", &worker, "--timeout", "10"]);
    let t2 = s.settled_turn(&worker, 2);
    let files: Vec<&str> = t2["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(files.contains(&"REVIEWED.fake.md"), "{files:?}");
    // Undoing the reviewer's turn takes its file away: turn 2's diff says otherwise.
    s.settled_turn(&rev, 1);
    let out = s.ok(&["undo", &rev, "1"]);
    assert!(out.contains("deleted [REVIEWED.fake.md]"), "{out}");
    s.eventually("the note on turn 2", Duration::from_secs(5), || {
        let notes = notes_of(&s, &worker);
        notes[1].is_empty().then(|| format!("{notes:?}"))
    });
    assert_eq!(
        notes_of(&s, &worker)[1],
        [(
            "odnu".to_string(),
            String::new(),
            format!(
                "REVIEWED.fake.md changed after this turn: {rev} turn 1 was undone. This turn's diff no longer matches what is on disk there."
            )
        )]
    );
    // Turn 1 never had that file: only the reviewer's note.
    assert_eq!(notes_of(&s, &worker)[0].len(), 1);
}

#[test]
fn an_undo_leaves_alone_a_turn_whose_files_it_put_back() {
    // Two agents, one after the other, writing the same files in one checkout.
    let s = Server::start("");
    let repo = s.repo("app");
    let cwd = repo.to_str().unwrap();
    let first = first_field(&s.ok(&["run", "--bg", "--cwd", cwd, "--", "sh", FAKE]));
    let second = first_field(&s.ok(&["run", "--bg", "--cwd", cwd, "--", "sh", FAKE]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &first, "one", "--wait", "--timeout", "10"]);
    s.settled_turn(&first, 1);
    s.ok(&["send", &second, "uno", "--wait", "--timeout", "10"]);
    s.settled_turn(&second, 1);
    // Undoing the second puts back what the first left: its diff still holds.
    let out = s.ok(&["undo", &second, "1"]);
    assert!(out.contains("restored ["), "{out}");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(s.turns(&[&first])[0]["notes"], Value::Null);
}

#[test]
fn a_later_turn_sends_a_flagged_one_back_for_a_second_look() {
    let s = Server::start("");
    let repo = s.repo("app");
    let rev = reviewer_agent(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_REVIEWER_VERDICT", "look")],
    );
    let worker = agent_with_a_turn_in(&s, &repo, "one");
    s.eventually("the ⚑ on turn 1", Duration::from_secs(10), || {
        let notes = notes_of(&s, &worker);
        notes[0].is_empty().then(|| format!("{notes:?}"))
    });
    assert_eq!(notes_of(&s, &worker)[0][0].1, "look");
    // A turn that changes nothing (a delete it then skips) may answer it.
    s.ok(&["send", &worker, "delete build"]);
    s.eventually("the prompt", Duration::from_secs(5), || {
        (s.get(&worker)["summary"] != "blocked").then(|| "not yet".into())
    });
    s.ok(&["send", &worker, "n"]);
    let t2 = s.settled_turn(&worker, 2);
    assert_eq!(t2["review"], "empty");
    s.eventually("a second look at turn 1", Duration::from_secs(10), || {
        let notes = notes_of(&s, &worker);
        (notes[0].len() < 2).then(|| format!("{notes:?}"))
    });
    let tasks: Vec<String> = s
        .turns(&[&rev])
        .iter()
        .map(|t| t["input"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        tasks[1].contains(&format!(
            "Odnu asks you to review sh ({worker}) turn 1. Turn 1 again: its last verdict was ⚑ worth a look, and turn 2 came after it and may answer that, so read turn 2 with `odnu show {worker} 2` and note turn 1 again."
        )),
        "{tasks:?}"
    );
    assert_eq!(s.turns(&[&worker])[0]["reviewing"], Value::Null);
}

#[test]
fn a_reviewer_that_isnt_running_holds_nothing_up() {
    // Odnu keeps what no review is coming for, as it does unless told otherwise.
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    // A slow reviewer: it reads each task for 8 s, so a turn waits behind the one it has.
    let repo = s.repo("app");
    let rev = reviewer_agent(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_AGENT_STEP", "8")],
    );
    let alpha = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &alpha, "one", "--wait", "--timeout", "10"]);
    s.eventually(
        "turn 1 in the reviewer's hands",
        Duration::from_secs(10),
        || {
            let out = s.ok(&["reviewer"]);
            (!out.contains(&format!("reviewing: {alpha} turn 1\n"))).then_some(out)
        },
    );
    s.ok(&["send", &alpha, "two", "--wait", "--timeout", "10"]);
    s.settled_turn(&alpha, 2);
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: rev {rev}\nreviewing: {alpha} turn 1\nwaiting: {alpha} turn 2\n")
    );
    // Its program ends: what waited for it is kept, each turn saying there was no review.
    s.ok(&["kill", &rev]);
    s.eventually("both kept", Duration::from_secs(10), || {
        let t = s.turns(&[&alpha]);
        (t[0]["review"] != "kept" || t[1]["review"] != "kept" || t[1]["reviewing"] == true)
            .then(|| format!("{t:?}"))
    });
    let gone = format!("No review: rev {rev} isn't running.");
    s.eventually("the notes", Duration::from_secs(10), || {
        let notes = notes_of(&s, &alpha);
        let said = |n: &Vec<(String, String, String)>, what: &str| {
            n.iter().any(|(by, verdict, text)| {
                by == "odnu" && verdict.is_empty() && text.starts_with(what)
            })
        };
        // Turn 1 was in its hands as it ended: that turn's end may say so first.
        (!said(&notes[0], &format!("No review: rev {rev} ")) || !said(&notes[1], &gone))
            .then(|| format!("{notes:?}"))
    });
    let off = format!(
        "reviewer: rev {rev}\nnot running: turns go on without review; Ctrl-b r or `odnu restart {rev}` starts it again\nwaiting: nothing\n"
    );
    assert_eq!(s.ok(&["reviewer"]), off);
    // A turn while it isn't running doesn't wait for it, and says why.
    s.ok(&["send", &alpha, "three", "--wait", "--timeout", "10"]);
    s.settled_turn(&alpha, 3);
    s.eventually(
        "turn 3 kept, with the note",
        Duration::from_secs(10),
        || {
            let t = s.turns(&[&alpha]);
            let notes = notes_of(&s, &alpha);
            (t[2]["review"] != "kept"
                || notes[2] != [("odnu".to_string(), String::new(), gone.clone())])
            .then(|| format!("{t:?} {notes:?}"))
        },
    );
    assert_eq!(s.ok(&["reviewer"]), off);
    // Asked, it can't answer, and asking says how to start it again.
    let out = s.cli(&["ask", &alpha, "3"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!(
            "the reviewer, rev {rev}, isn't running: Ctrl-b r or `odnu restart {rev}` starts it again"
        )),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Started again, it is still the reviewer, and the next turn goes to it.
    s.ok(&["restart", &rev]);
    s.eventually("the reviewer back", Duration::from_secs(10), || {
        let out = s.ok(&["reviewer"]);
        (out != format!("reviewer: rev {rev}\nwaiting: nothing\n")).then_some(out)
    });
    s.ok(&["send", &alpha, "four", "--wait", "--timeout", "10"]);
    s.eventually("turn 4 reviewed", Duration::from_secs(30), || {
        let notes = notes_of(&s, &alpha);
        (notes
            .get(3)
            .and_then(|n| n.last())
            .map(|n| (n.0.as_str(), n.1.as_str()))
            != Some((format!("rev {rev}").as_str(), "ok")))
        .then(|| format!("{notes:?}"))
    });
}

#[test]
fn a_reviewer_gone_when_the_server_starts_holds_nothing_up() {
    // As after the machine restarted: the reviewer's program is gone when the next server
    // starts, and what waited for it goes on.
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("app");
    let rev = reviewer_agent(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_AGENT_STEP", "8")],
    );
    let alpha = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &alpha, "one", "--wait", "--timeout", "10"]);
    s.eventually(
        "turn 1 in the reviewer's hands",
        Duration::from_secs(10),
        || {
            let out = s.ok(&["reviewer"]);
            (!out.contains(&format!("reviewing: {alpha} turn 1\n"))).then_some(out)
        },
    );
    s.ok(&["send", &alpha, "two", "--wait", "--timeout", "10"]);
    s.settled_turn(&alpha, 2);
    let pid = s.get(&rev)["pid"].as_u64().unwrap();
    s.ok(&["server", "stop"]);
    unsafe { libc_kill(pid as i32, 9) };
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&["server", "start"]);
    s.eventually("both kept", Duration::from_secs(10), || {
        let t = s.turns(&[&alpha]);
        (t[0]["review"] != "kept" || t[1]["review"] != "kept").then(|| format!("{t:?}"))
    });
    s.eventually("the notes", Duration::from_secs(10), || {
        let notes = notes_of(&s, &alpha);
        let first = notes[0].iter().any(|(by, verdict, text)| {
            by == "odnu"
                && verdict.is_empty()
                && text.starts_with(&format!("No review: rev {rev} "))
        });
        let second = notes[1]
            == [(
                "odnu".to_string(),
                String::new(),
                format!("No review: rev {rev} isn't running."),
            )];
        (!first || !second).then(|| format!("{notes:?}"))
    });
    assert_eq!(
        s.ok(&["reviewer"]),
        format!(
            "reviewer: rev {rev}\nnot running: turns go on without review; Ctrl-b r or `odnu restart {rev}` starts it again\nwaiting: nothing\n"
        )
    );
}

#[test]
fn a_reviewer_that_says_nothing_or_changes_files_is_marked() {
    let s = Server::start("");
    let repo = s.repo("app");
    let quiet = reviewer_agent(
        &s,
        "quiet",
        &s.worktree(&repo, "quiet"),
        &[("FAKE_REVIEWER_MODE", "silent")],
    );
    let alpha = agent_with_a_turn_in(&s, &repo, "one");
    s.eventually("an unanswered review", Duration::from_secs(10), || {
        let notes = notes_of(&s, &alpha);
        (notes[0].is_empty()).then(|| format!("{notes:?}"))
    });
    assert_eq!(
        notes_of(&s, &alpha)[0],
        [(
            "odnu".to_string(),
            String::new(),
            format!("No review: quiet {quiet} ended its turn without a note on this one.")
        )]
    );
    assert_eq!(s.turns(&[&alpha])[0]["reviewing"], Value::Null);
    // Another reviewer for the same project, one that writes a file: the mark moves
    // to it, and its turn is flagged.
    let busy = reviewer_agent(
        &s,
        "busy",
        &s.worktree(&repo, "busy"),
        &[("FAKE_REVIEWER_MODE", "edit")],
    );
    assert_eq!(s.get(&quiet)["reviewer"], Value::Null);
    assert_eq!(s.get(&busy)["reviewer"], true);
    s.ok(&["ask", &alpha, "1"]);
    s.eventually("the flag", Duration::from_secs(10), || {
        let notes = notes_of(&s, &busy);
        (notes.first().is_none_or(|n| n.is_empty())).then(|| format!("{notes:?}"))
    });
    assert_eq!(
        notes_of(&s, &busy)[0],
        [(
            "odnu".to_string(),
            "look".to_string(),
            "The reviewer changed files in this turn, and a reviewer should change nothing: look before you keep it.".to_string()
        )]
    );
    // Its own turn never reaches it as a task.
    std::thread::sleep(Duration::from_millis(3000));
    assert_eq!(s.turns(&[&busy]).len(), 1);
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: busy {busy}\nwaiting: nothing\n")
    );
    // Gone, it is no reviewer, and what it had in hand waits no more.
    s.ok(&["ask", &alpha, "1"]);
    s.ok(&["rm", &busy, "--force"]);
    assert_eq!(s.ok(&["reviewer"]), "no reviewer\n");
    assert_eq!(s.turns(&[&alpha])[0]["reviewing"], Value::Null);
}

#[test]
fn each_project_has_its_own_reviewer() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let (app, api) = (s.repo("app"), s.repo("api"));
    let rev_app = reviewer_agent(&s, "rev-app", &s.worktree(&app, "rev"), &[]);
    let rev_api = reviewer_agent(&s, "rev-api", &s.worktree(&api, "rev"), &[]);
    // Each takes its project's turns, and only those.
    let alpha = agent_with_a_turn_in(&s, &app, "one");
    let beta = agent_with_a_turn_in(&s, &api, "two");
    s.eventually("both reviewed", Duration::from_secs(15), || {
        let (a, b) = (notes_of(&s, &alpha), notes_of(&s, &beta));
        (a[0].is_empty() || b[0].is_empty()).then(|| format!("{a:?} {b:?}"))
    });
    assert_eq!(notes_of(&s, &alpha)[0][0].0, format!("rev-app {rev_app}"));
    assert_eq!(notes_of(&s, &beta)[0][0].0, format!("rev-api {rev_api}"));
    assert_eq!(
        s.ok(&["reviewer"]),
        format!(
            "reviewer: rev-app {rev_app} (app)\nwaiting: nothing\nreviewer: rev-api {rev_api} (api)\nwaiting: nothing\n"
        )
    );
    // A project with none: its turns are kept with no review.
    let gamma = agent_with_a_turn_in(&s, &s.repo("web"), "three");
    s.eventually("kept", Duration::from_secs(5), || {
        let t = s.turns(&[&gamma]);
        (t[0]["review"] != "kept").then(|| format!("{t:?}"))
    });
    assert!(notes_of(&s, &gamma)[0].is_empty());
    // Done with their reviews, neither needs anyone to look.
    let still_to_see = |r: &str| {
        let t = s.get(r);
        (t["summary"] != "done" || t["attention"] != Value::Null).then(|| t.to_string())
    };
    for r in [&rev_app, &rev_api] {
        s.eventually("done", Duration::from_secs(10), || still_to_see(r));
    }
    // Another marked in app takes app's place; api's stays.
    let second = reviewer_agent(&s, "second", &s.worktree(&app, "second"), &[]);
    assert_eq!(s.get(&rev_app)["reviewer"], Value::Null);
    assert_eq!(s.get(&rev_api)["reviewer"], true);
    assert_eq!(s.get(&second)["reviewer"], true);
    // One let go; the other stays.
    s.ok(&["reviewer", &rev_api, "--off"]);
    assert_eq!(
        s.ok(&["reviewer"]),
        format!("reviewer: second {second}\nwaiting: nothing\n")
    );
    // Reviewers no more, they don't come to need anyone for what they did as one.
    for r in [&rev_app, &rev_api] {
        assert_eq!(still_to_see(r), None);
    }
    // Asked about a turn in a project with no reviewer, it says how to get one.
    let out = s.cli(&["ask", &beta, "1"]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no reviewer for its project"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn reviewer_start_starts_one_for_the_project_here_in_a_worktree() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let repo = s.repo("app");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    let tasks = s.dir.join("tasks.txt");
    // Allowed what Claude Code would be: the task says what it may run.
    let start = |dir: &Path| {
        s.cmd()
            .current_dir(dir)
            .env("ODNU_BIN", BIN)
            .env("FAKE_REVIEWER_TASKS", &tasks)
            .args(["reviewer", "--start", "--", "sh", FAKE_REVIEWER_AGENT])
            .args(["--allowedTools", "Bash(odnu show *)", "Bash(npm test *)"])
            .output()
            .unwrap()
    };
    // From a folder in the project, with a program of its own instead of Claude Code.
    let out = start(&repo.join("src"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let id = first_field(&String::from_utf8_lossy(&out.stdout));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!("reviewer {id} reviews app now.")),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let t = s.get(&id);
    assert_eq!(t["name"], "reviewer");
    assert_eq!(t["reviewer"], true);
    assert_eq!(t["project"]["name"], "app");
    assert!(
        t["worktree"]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("app.worktrees/reviewer")),
        "{t}"
    );
    // Again: there is one already.
    let out = start(&repo);
    assert_eq!(first_field(&String::from_utf8_lossy(&out.stdout)), id);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("reviews app already"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // It takes the project's turns.
    s.eventually("ready", Duration::from_secs(5), || {
        (s.get(&id)["summary"] != "idle").then(|| s.get(&id).to_string())
    });
    let alpha = agent_with_a_turn_in(&s, &repo, "one");
    s.eventually("reviewed", Duration::from_secs(15), || {
        let notes = notes_of(&s, &alpha);
        (notes[0].is_empty()).then(|| format!("{notes:?}"))
    });
    assert_eq!(notes_of(&s, &alpha)[0][0].0, format!("reviewer {id}"));
    let task = std::fs::read_to_string(&tasks).unwrap();
    assert!(
        task.contains(
            "Besides `odnu show` and `odnu note`, you may run `npm test *` there, each as a \
             command of its own; `*` stands for any arguments. Read-only commands run as well"
        ),
        "{task}"
    );
    // Stopped, it is the one that starts again.
    s.ok(&["kill", &id]);
    s.eventually("its end", Duration::from_secs(10), || {
        (s.get(&id)["life"] != "exited").then(|| s.get(&id).to_string())
    });
    let out = start(&repo);
    assert_eq!(first_field(&String::from_utf8_lossy(&out.stdout)), id);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("started again, and reviews app."),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(s.get(&id)["life"], "running");
    // Outside every repository there is nothing to start.
    let out = start(&s.dir);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("is in no git repository"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_review_waits_for_the_agents_log_and_sees_every_call() {
    // This reviewer answers with what it was told the agent ran.
    let s = Server::start(
        r#"[review]
command = ["sh", "-c", "echo 'VERDICT: ok'; sed -n '/^## What it ran$/,/^## What it changed$/p'"]
every_turn = true
"#,
    );
    let repo = s.repo("app");
    // Its log is written 1.2s after the fact: the prompt is there when the turn ends
    // (at 2s), its two calls (at 1s and 1.5s) are not yet.
    let out = s
        .cmd()
        .env("CLAUDE_CONFIG_DIR", s.dir.join("claude-config"))
        .env("FAKE_AGENT_STEP", "1.0")
        .env("FAKE_CLAUDE_FLUSH_MS", "1200")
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
    let id = first_field(&String::from_utf8_lossy(&out.stdout));
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&[
        "send",
        &id,
        "make notes: `echo hi > notes.txt` then `ls /nope`",
        "--wait",
        "--timeout",
        "10",
    ]);
    let mut text = String::new();
    s.eventually("the review", Duration::from_secs(15), || {
        let t = &s.turns(&[&id])[0];
        text = t["notes"][0]["text"].as_str().unwrap_or("").to_string();
        text.is_empty().then(|| t.to_string())
    });
    // What it ran, not what it said at the end, which names both too.
    let ran = text.split("It ended saying").next().unwrap();
    assert!(
        ran.contains("echo hi > notes.txt") && ran.contains("ls /nope"),
        "{text}"
    );
}

#[test]
fn codex_and_gemini_turns_get_what_they_ran_from_their_own_logs() {
    let s = Server::start("");
    let repo = s.repo("app");
    // The stand-in is Codex or Gemini CLI by the name it runs under.
    let bin = s.dir.join("agents");
    std::fs::create_dir_all(&bin).unwrap();
    for name in ["codex", "gemini"] {
        std::os::unix::fs::symlink(FAKE_OTHER, bin.join(name)).unwrap();
    }
    let start = |name: &str, var: &str, home: &str| {
        let out = s
            .cmd()
            .env(var, s.dir.join(home))
            .env("FAKE_AGENT_STEP", "0.2")
            .args([
                "run",
                "--bg",
                "--name",
                name,
                "--cwd",
                repo.to_str().unwrap(),
                "--",
            ])
            .arg(bin.join(if name == "gem" { "gemini" } else { "codex" }))
            .output()
            .unwrap();
        first_field(&String::from_utf8_lossy(&out.stdout))
    };
    // Two Codex sessions in one checkout, writing to one CODEX_HOME: each turn finds
    // its own rollout by its prompt.
    let (cx1, cx2) = (
        start("cx1", "CODEX_HOME", "codex-home"),
        start("cx2", "CODEX_HOME", "codex-home"),
    );
    let gem = start("gem", "GEMINI_CLI_HOME", "gemini-home");
    for id in [&cx1, &cx2, &gem] {
        s.eventually("ready", Duration::from_secs(5), || {
            let text = s.ok(&["read", id]);
            (!text.contains("ready")).then_some(text)
        });
    }
    s.ok(&[
        "send",
        &cx1,
        "first: `echo one` then [write one.txt: hi] then `ls /nope`",
    ]);
    s.ok(&["send", &cx2, "second: `echo two`"]);
    s.ok(&[
        "send",
        &gem,
        "third: `echo three` then [write three.txt: hey] then `exit 3`",
    ]);
    let ran = |id: &str| -> Vec<Value> {
        let mut out = Vec::new();
        s.eventually("what it ran", Duration::from_secs(10), || {
            let t = s.settled_turn(id, 1);
            out = t["ran"].as_array().cloned().unwrap_or_default();
            out.is_empty().then(|| t.to_string())
        });
        out
    };
    let brief = |calls: &[Value]| -> Vec<String> {
        calls
            .iter()
            .map(|c| {
                let mark = if c["ok"] == false { "✗ " } else { "" };
                format!(
                    "{mark}{} {}",
                    c["tool"].as_str().unwrap(),
                    c["what"].as_str().unwrap()
                )
            })
            .collect()
    };
    assert_eq!(
        brief(&ran(&cx1)),
        [
            "exec_command echo one",
            "apply_patch one.txt",
            "✗ exec_command ls /nope"
        ]
    );
    assert_eq!(brief(&ran(&cx2)), ["exec_command echo two"]);
    let gem_ran = ran(&gem);
    assert_eq!(
        brief(&gem_ran),
        [
            "run_shell_command echo three",
            "write_file three.txt",
            "✗ run_shell_command exit 3"
        ]
    );
    assert_eq!(gem_ran[2]["error"], "exit code 3");
    // A second turn stays on the same log, and reads only what came after the first.
    s.ok(&["send", &cx1, "again: `echo again`"]);
    s.eventually("the second turn", Duration::from_secs(10), || {
        let turns = s.turns(&[&cx1]);
        let t = turns.get(1).cloned().unwrap_or_default();
        let calls = t["ran"].as_array().cloned().unwrap_or_default();
        (brief(&calls) != ["exec_command echo again"]).then(|| t.to_string())
    });
    // `odnu ran` shows them as it shows Claude Code's.
    let text = s.ok(&["ran", &gem, "1"]);
    assert!(text.contains("$ echo three"), "{text}");
    assert!(text.contains("write three.txt"), "{text}");
    assert!(text.contains("✗ $ exit 3"), "{text}");
}

#[test]
fn the_review_queue_in_the_tui_asks_for_a_review_with_a() {
    // A server of its own: an inner session brings back the turns of every repository
    // its state directory knows, and this queue should hold one.
    let s = Server::start(&format!(
        "[review]\ncommand = [\"sh\", \"{FAKE_REVIEWER}\"]\n"
    ));
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let repo = s.repo("app");
    let c = first_field(&inner(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &c, "write the docs", "--wait", "--timeout", "10"]);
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
    s.eventually("the queue", Duration::from_secs(8), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("Review · 1 turn waiting")).then_some(text)
    });
    s.ok(&["send", &tui, "--no-enter", "a"]);
    s.eventually("its answer", Duration::from_secs(10), || {
        let text = s.ok(&["read", &tui]);
        (!(text.contains("✓ fine · sh ") && text.contains("looks right for: write the docs")))
            .then_some(text)
    });
    let t = &serde_json::from_str::<Vec<Value>>(&inner(&["turns", "--json", &c])).unwrap()[0];
    assert_eq!(t["notes"].as_array().map(Vec::len), Some(1), "{t}");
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

/// An agent started in a shell after a `cd` has its turns taken where it works, as its
/// project is: the shell started outside any repository. They were taken where the
/// shell started, "not in a git repository", so none went to the reviewer (Dec 17,
/// 2026).
#[test]
fn an_agent_started_in_a_shell_has_its_turns_where_it_works() {
    let s = Server::start("");
    let repo = s.repo("app");
    let agent = s.dir.join("agent.sh");
    std::fs::write(
        &agent,
        r#"printf '\033]7501;state=idle\033\\'
read -r task
printf '\033]7501;state=working\033\\working on %s\n' "$task"
sleep 1
echo fixed > fix.txt
printf '\033]7501;state=done\033\\done\n'
sleep 60
"#,
    )
    .unwrap();
    let id = first_field(&s.ok(&["run", "--bg", "--", "bash", "--norc", "--noprofile"]));
    std::thread::sleep(Duration::from_millis(300));
    s.ok(&[
        "send",
        &id,
        &format!("cd {} && sh {}", repo.display(), agent.display()),
    ]);
    s.eventually(
        "the agent, in the repository",
        Duration::from_secs(10),
        || {
            let t = s.get(&id);
            (t["project"]["name"] != "app").then(|| t.to_string())
        },
    );
    s.ok(&["send", &id, "fix it"]);
    let t = s.settled_turn(&id, 1);
    assert_eq!(
        paths(&t),
        vec![("fix.txt".to_string(), "A".to_string())],
        "{t}"
    );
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

    // `odnu wait --until attention` returns on the refusal.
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

/// Every notification as a line in `notes`, by a command of the config's own.
const NOTES: &str = r#"
[notify]
desktop = false
command = ["sh", "-c", "printf '%s|%s|%s|%s|%s\\n' \"$ODNU_REASON\" \"$ODNU_KIND\" \"$ODNU_ID\" \"$ODNU_TITLE\" \"$ODNU_BODY\" >> \"$ODNU_RUNTIME_DIR/notes\""]
"#;

/// A notification carries a link to its terminal (`ODNU_LINK`), and `odnu ui LINK` opens
/// the TUI on that terminal, in the session the link names: what clicking a Windows
/// notification runs.
#[test]
fn a_notifications_link_opens_the_tui_on_its_terminal() {
    let s = Server::start(
        r#"
[notify]
desktop = false
command = ["sh", "-c", "printf '%s|%s\\n' \"$ODNU_ID\" \"$ODNU_LINK\" >> \"$ODNU_RUNTIME_DIR/links\""]
"#,
    );
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let first = first_field(&inner(&[
        "run", "--bg", "--name", "first", "--", "sleep", "600",
    ]));
    let second = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "second",
        "--",
        "sh",
        "-c",
        "echo second is here; sleep 600",
    ]));
    let ask = |id: &str| {
        inner(&[
            "status",
            id,
            "--source",
            "ci",
            "blocked",
            "--kind",
            "question",
            "--msg",
            "Which one?",
        ]);
    };
    ask(&second);
    let wanted = format!("{second}|odnu:terminal/inner/{second}");
    s.eventually("the second's link", Duration::from_secs(5), || {
        let lines = s.lines_of("links");
        (!lines.contains(&wanted)).then(|| format!("{lines:?}"))
    });
    // Answered, and now the first needs you: a TUI opened as usual would show the first.
    inner(&["status", &second, "--source", "ci", "--clear"]);
    ask(&first);
    let link = format!("odnu:terminal/inner/{second}");
    let open = |link: &str| {
        first_field(&s.ok(&["run", "--bg", "--size", "24x100", "--", BIN, "ui", link]))
    };
    let tui = open(&link);
    s.eventually("the second, shown", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        let pane = right_of_sidebar(&text).join("\n");
        (!(pane.contains("second is here") && text.contains("first"))).then_some(text)
    });
    // A link to a terminal that's gone opens the TUI as usual.
    let gone = open("odnu:terminal/inner/t9");
    s.eventually("the TUI, as usual", Duration::from_secs(6), || {
        let text = s.ok(&["read", &gone]);
        (!(text.contains("second") && text.contains("first") && !text.contains("second is here")))
            .then_some(text)
    });
    for t in [&tui, &gone] {
        s.ok(&["keys", t, "ctrl-b"]);
        s.ok(&["send", t, "--no-enter", "d"]);
    }
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Windows Terminal, for clicks on WSL: it writes down what it's given, in `wt`. For a new
/// tab, what `wsl.exe` would run there runs in a terminal of the outer session named
/// `window`.
fn windows_terminal(s: &Server) {
    let body = r#"#!/bin/sh
echo "$*" >> "${0%/*}/../wt"
while [ $# -gt 0 ] && [ "$1" != --exec ]; do shift; done
[ $# -gt 0 ] || exit 0
shift
exec "$ODNU_BIN" run --bg --name window --size 24x100 -- "$@" > /dev/null
"#;
    script(&s.dir.join("desktop").join("wt.exe"), body);
}

/// In the inner session: a terminal that needs you until it's looked at, and one for each
/// of `names`, which says it's here.
fn terminals_to_click(s: &Server, names: &[&str]) -> (String, Vec<String>) {
    let run = |name: &str, says: &str| {
        let program = format!("{says}; sleep 600");
        first_field(&s.ok(&[
            "--session",
            "inner",
            "run",
            "--bg",
            "--name",
            name,
            "--",
            "sh",
            "-c",
            &program,
        ]))
    };
    let needy = run(
        "needy",
        r"printf 'needy is here\033]777;notify;Odnu;Look\007'",
    );
    s.eventually("it to need you", Duration::from_secs(5), || {
        let t = s.ok(&["--session", "inner", "get", &needy]);
        (!t.contains("\"notice\"")).then_some(t)
    });
    let named = names
        .iter()
        .map(|n| run(n, &format!("echo {n} is here")))
        .collect();
    (needy, named)
}

/// Clicking notifications on WSL: the first click opens a window on its terminal, and
/// every other shows its terminal in that window and brings it to the front.
#[test]
fn every_clicked_notification_shows_in_one_window() {
    let s = Server::start("");
    windows_terminal(&s);
    let (needy, named) = terminals_to_click(&s, &["second", "third"]);
    let click_with = |id: &str| {
        s.cmd()
            .args(["__click", &format!("odnu:terminal/inner/{id}")])
            .env("WSL_DISTRO_NAME", "Ubuntu-24.04")
            .env("USER", "me")
            .env("SHELL", "/bin/sh")
            .env("ODNU_BIN", BIN)
            .output()
            .unwrap()
    };
    let click = |id: &str| {
        let out = click_with(id);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let windows = || -> Vec<String> {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        all.iter()
            .filter(|t| t["name"].as_str().unwrap().starts_with("window"))
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    let shows = |window: &str, what: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let text = s.ok(&["read", window]);
            (!text.contains(what)).then_some(text)
        });
    };
    click(&named[0]);
    let window = windows().pop().expect("a window");
    shows(&window, "second is here");
    // What it runs names no terminal: the server says which.
    let opened = format!(
        r"-w odnu-inner new-tab --title Odnu -p Ubuntu-24.04 %SystemRoot%\System32\wsl.exe -d Ubuntu-24.04 -u me --cd ~ --exec /bin/sh -l -c exec {BIN} --session=inner ui --clicks"
    );
    let front = "-w odnu-inner focus-pane -t 0";
    let tab = "-w odnu-inner focus-tab -t 0";
    assert_eq!(s.lines_of("wt"), [opened.as_str(), front]);
    // It went straight there: the one that needs you wasn't looked at on the way.
    let t = s.ok(&["--session", "inner", "get", &needy]);
    assert!(t.contains("\"notice\""), "{t}");
    // The next, with the board open over the terminal.
    s.ok(&["keys", &window, "ctrl-b"]);
    s.ok(&["send", &window, "--no-enter", "b"]);
    shows(&window, "Board · ");
    click(&named[1]);
    shows(&window, "third is here");
    // One that's gone leaves it as it is, and says so.
    click("t9");
    shows(&window, "t9 is gone");
    assert!(s.ok(&["read", &window]).contains("third is here"));
    // The next server is told of the window too.
    s.ok(&["--session", "inner", "server", "stop"]);
    let inner = s.dir.join("inner.sock");
    s.eventually("the next one to know", Duration::from_secs(10), || {
        if let Err(e) = UnixStream::connect(&inner) {
            return Some(e.to_string());
        }
        let answer = Rpc::connect_to(&inner).call("ui.show", json!({}));
        (answer["result"]["window"] != "open").then(|| answer.to_string())
    });
    click(&named[0]);
    shows(&window, "second is here");
    assert_eq!(windows(), [window.as_str()]);
    assert_eq!(s.lines_of("wt"), [opened.as_str(), front, tab, tab, tab]);
    // Closed, and the next click opens one again.
    s.ok(&["keys", &window, "ctrl-b"]);
    s.ok(&["send", &window, "--no-enter", "d"]);
    s.eventually("the window to close", Duration::from_secs(10), || {
        let t = s.get(&window);
        (t["life"] != "exited").then(|| t.to_string())
    });
    click(&needy);
    let next = windows().pop().expect("a window");
    assert_ne!(next, window);
    shows(&next, "needy is here");
    assert_eq!(s.lines_of("wt")[5..], [opened.as_str(), front]);
    // Where wt.exe can't be started from here, PowerShell starts it.
    let desktop = s.dir.join("desktop");
    script(&desktop.join("wt.exe"), "#!/bin/sh\nexit 1\n");
    script(
        &desktop.join("powershell.exe"),
        "#!/bin/sh\ncase \":$WSLENV:\" in *:ODNU_WT:*) echo \"$ODNU_WT\" >> \"${0%/*}/../wt\" ;; esac\n",
    );
    click(&named[1]);
    shows(&next, "third is here");
    assert_eq!(s.lines_of("wt")[7..], [tab]);
    // What goes wrong is in the server's log: a click has no window to say it in.
    script(
        &desktop.join("powershell.exe"),
        "#!/bin/sh\necho 'no wt.exe' >&2; exit 1\n",
    );
    let out = click_with(&named[0]);
    assert!(!out.status.success());
    let log = std::fs::read_to_string(s.dir.join("inner.log")).unwrap();
    let said = format!(
        "odnu: {}'s notification was clicked, and: Windows PowerShell: no wt.exe",
        named[0]
    );
    assert!(log.contains(&said), "{log}");
    s.ok(&["keys", &next, "ctrl-b"]);
    s.ok(&["send", &next, "--no-enter", "d"]);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Clicks while the window is still on its way: only the first opens one, and it starts
/// on the terminal clicked last.
#[test]
fn a_window_for_clicks_starts_on_the_last_one_clicked() {
    let s = Server::start("");
    let (needy, named) = terminals_to_click(&s, &["second", "third"]);
    let mut rpc = Rpc::connect_to(&s.dir.join("inner.sock"));
    let mut show = |params: Value| rpc.call("ui.show", params)["result"]["window"].clone();
    assert_eq!(show(json!({})), "none");
    assert_eq!(show(json!({"id": named[0]})), "none");
    assert_eq!(show(json!({"id": named[1]})), "opening");
    assert_eq!(show(json!({})), "opening");
    let window = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x100",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
        "--clicks",
    ]));
    s.eventually("the last one clicked", Duration::from_secs(10), || {
        let text = s.ok(&["read", &window]);
        (!text.contains("third is here")).then_some(text)
    });
    assert_eq!(show(json!({})), "open");
    let t = s.ok(&["--session", "inner", "get", &needy]);
    assert!(t.contains("\"notice\""), "{t}");
    s.ok(&["keys", &window, "ctrl-b"]);
    s.ok(&["send", &window, "--no-enter", "d"]);
    s.eventually("no window", Duration::from_secs(10), || {
        let w = show(json!({}));
        (w != "none").then(|| w.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

/// Only this machine's server says what the window for clicks shows: another machine's
/// can't change the terminal under your keys.
#[test]
fn another_machine_does_not_say_what_the_window_for_clicks_shows() {
    let s = Server::start("[[machine]]\nname = \"box\"\nvia = \"sh $ODNU_RUNTIME_DIR/box.sh\"\n");
    // The outer session's server, with a note of its own put in once the test says so.
    std::fs::write(
        s.dir.join("box.sh"),
        r#"cd "$ODNU_RUNTIME_DIR"
(
    n=0
    while [ ! -e say ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n + 1)); done
    cat say
    : > said
) &
exec "$ODNU_BIN" connect
"#,
    )
    .unwrap();
    let far = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "faraway",
        "--",
        "sh",
        "-c",
        "echo far is here; sleep 600",
    ]));
    terminals_to_click(&s, &[]);
    let bin = format!("ODNU_BIN={BIN}");
    let window = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x100",
        "--",
        "env",
        &bin,
        BIN,
        "--session",
        "inner",
        "ui",
        "--clicks",
    ]));
    let sees = |what: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let text = s.ok(&["read", &window]);
            (!text.contains(what)).then_some(text)
        });
    };
    sees("needy is here");
    sees("faraway");
    let note = json!({"jsonrpc": "2.0", "method": "ui.show", "params": {"id": far}});
    std::fs::write(s.dir.join("say.tmp"), format!("{note}\n")).unwrap();
    std::fs::rename(s.dir.join("say.tmp"), s.dir.join("say")).unwrap();
    s.eventually("it to say so", Duration::from_secs(10), || {
        (!s.dir.join("said").exists()).then(|| "not yet".into())
    });
    // What it says after that is heard, so this was too.
    s.ok(&["rename", &far, "renamed"]);
    sees("renamed");
    let text = s.ok(&["read", &window]);
    assert!(
        text.contains("needy is here") && !text.contains("far is here"),
        "{text}"
    );
    // This machine's says to show one there, whose notification it sent.
    let mut rpc = Rpc::connect_to(&s.dir.join("inner.sock"));
    rpc.call("ui.show", json!({"id": "lab:t1"}));
    sees("lab:t1 can't be shown: lab isn't connected");
    rpc.call("ui.show", json!({"id": format!("box:{far}")}));
    sees("far is here");
    s.ok(&["keys", &window, "ctrl-b"]);
    s.ok(&["send", &window, "--no-enter", "d"]);
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_notification_goes_once_when_a_terminal_starts_needing_you() {
    let s = Server::start(NOTES);
    let here = s.project();
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    assert_eq!(status["notify"], json!(["command"]));
    let deploy = first_field(&s.ok(&["run", "--bg", "--name", "deploy", "--", "sleep", "600"]));
    let report = |args: &[&str]| {
        let mut all = vec!["status", &deploy, "--source", "ci"];
        all.extend_from_slice(args);
        s.ok(&all);
    };
    let question = [
        "blocked",
        "--kind",
        "question",
        "--msg",
        "Staging is red: deploy anyway?",
    ];
    report(&question);
    assert_eq!(
        s.settled_lines("notes", 1),
        [format!(
            "blocked|question|{deploy}|deploy in {here} has a question|Staging is red: deploy anyway?"
        )]
    );

    // Said again, it needs you for nothing new.
    report(&question);
    // Asked again right after it was answered: whoever answered is there.
    report(&["--clear"]);
    report(&[
        "blocked",
        "--kind",
        "question",
        "--msg",
        "Still red: deploy anyway?",
    ]);
    s.settled_lines("notes", 1);
    // Something else it needs you for is new.
    report(&["blocked", "--kind", "permission", "--msg", "Push to main?"]);
    report(&["done", "--msg", "Deployed"]);
    let notes = s.settled_lines("notes", 3);
    assert_eq!(
        notes[1],
        format!("blocked|permission|{deploy}|deploy in {here} needs your permission|Push to main?")
    );
    assert_eq!(
        notes[2],
        format!("done||{deploy}|deploy in {here} is done|Deployed")
    );
    // The prompt again: it was sent just now, whatever came between.
    report(&["blocked", "--kind", "permission", "--msg", "Push to main?"]);
    s.settled_lines("notes", 3);
    report(&["--clear"]);

    // A program that fails, and a notice from any program.
    let build = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "build",
        "--",
        "sh",
        "-c",
        "sleep 0.3; exit 3",
    ]));
    let notes = s.settled_lines("notes", 4);
    assert_eq!(
        notes[3],
        format!("exited||{build}|build in {here} stopped|exited with status 3")
    );
    let agent = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "agent",
        "--",
        "sh",
        "-c",
        r"printf '\033]777;notify;Termaxa;refused: git push --force\007'; sleep 600",
    ]));
    let notes = s.settled_lines("notes", 5);
    assert_eq!(
        notes[4],
        format!("notice||{agent}|agent in {here} needs you|Termaxa: refused: git push --force")
    );

    // The next server takes the terminals over, the notice still needing you, and
    // doesn't tell you of it again; what's new after, it does.
    s.ok(&["server", "stop"]);
    s.ok(&["server", "start"]);
    assert_eq!(attention(&s, &agent), "notice");
    s.ok(&["label", &agent, "after=restart"]);
    s.settled_lines("notes", 5);
    report(&["error", "--msg", "Rollback failed"]);
    let notes = s.settled_lines("notes", 6);
    assert_eq!(
        notes[5],
        format!("error||{deploy}|deploy in {here} hit an error|Rollback failed")
    );

    // Typed into, then finished at once: you're there.
    s.ok(&["send", &deploy, "hello"]);
    report(&["done", "--msg", "Answered"]);
    assert_eq!(attention(&s, &deploy), "done");
    s.settled_lines("notes", 6);
}

#[test]
fn a_wrapped_program_that_fails_is_notified_but_a_closed_wrapper_is_not() {
    let s = Server::start(NOTES);
    let open = |w: &mut Rpc, name: &str| -> String {
        let opened = w.call(
            "wrap.open",
            json!({"argv": ["agent"], "cwd": s.dir, "name": name, "rows": 20, "cols": 90}),
        );
        let id = opened["result"]["id"].as_str().unwrap().to_string();
        w.call("wrap.started", json!({"id": id, "pid": 0}));
        // It runs a moment: an end in the very millisecond it started counts as seen.
        std::thread::sleep(Duration::from_millis(50));
        id
    };
    // The program fails, in the terminal it was wrapped in.
    let mut w = Rpc::connect(&s);
    let failed = open(&mut w, "failed");
    w.call("wrap.exit", json!({"id": failed, "code": 2}));
    assert_eq!(
        s.settled_lines("notes", 1),
        [format!(
            "exited||{failed}|failed in {} stopped|exited with status 2",
            s.project()
        )]
    );
    // The window another ran in is closed, and its wrapper with it.
    let mut w = Rpc::connect(&s);
    let closed = open(&mut w, "closed");
    drop(w);
    s.eventually("the hangup", Duration::from_secs(5), || {
        let t = s.get(&closed);
        (t["exit_signal"] != "Hangup").then(|| t.to_string())
    });
    assert_eq!(attention(&s, &closed), "exited");
    s.settled_lines("notes", 1);
}

/// Linux under Windows with its interop on, as Odnu tells it: where Windows' programs
/// run.
fn on_wsl() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .contains("microsoft")
        && std::fs::read_dir("/proc/sys/fs/binfmt_misc").is_ok_and(|d| {
            d.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("WSLInterop"))
        })
}

#[test]
fn autostart_sets_up_what_starts_the_server_at_login_and_off_takes_it_away() {
    // On WSL it sets up a task in Windows itself, which no test should.
    if on_wsl() {
        eprintln!("skipped on WSL");
        return;
    }
    let s = Server::start("");
    s.ok(&["server", "stop"]);
    let home = s.dir.join("home");
    let bin = s.dir.join("bin");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    // systemctl writes down what it is asked, or fails as it does with no systemd for
    // the user to reach.
    script(
        &bin.join("systemctl"),
        "#!/bin/sh\nif [ -n \"$NO_BUS\" ]; then\n  echo 'Failed to connect to bus: No medium found' >&2\n  exit 1\nfi\necho \"$*\" >> \"${0%/*}/../systemctl-calls\"\n",
    );
    let path = format!(
        "{}:{}",
        bin.display(),
        s.cmd()
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v)
            .unwrap()
            .to_string_lossy()
    );
    let with_home = |mut c: Command| {
        c.env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env("SHELL", "/bin/sh")
            .env("PATH", &path);
        c
    };
    let autostart = |args: &[&str]| {
        let mut c = with_home(s.cmd());
        let out = c.args(["server", "autostart"]).args(args).output().unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    let mac = cfg!(target_os = "macos");
    let file = match mac {
        true => home.join("Library/LaunchAgents/dev.odnu.server.plist"),
        false => home.join(".config/systemd/user/odnu.service"),
    };
    let (ok, said, err) = autostart(&[]);
    assert!(ok, "{err}");
    let text = std::fs::read_to_string(&file).unwrap();
    // What runs at login: this Odnu starting the server, through a login shell.
    let login: Vec<String> = match mac {
        true => {
            assert!(
                said.contains("~/Library/LaunchAgents/dev.odnu.server.plist"),
                "{said}"
            );
            let array = text.split("<key>ProgramArguments</key>").nth(1).unwrap();
            let array = array.split("</array>").next().unwrap();
            array
                .split("<string>")
                .skip(1)
                .map(|a| a.split("</string>").next().unwrap().to_string())
                .collect()
        }
        false => {
            assert!(
                said.contains("~/.config/systemd/user/odnu.service, enabled"),
                "{said}"
            );
            assert_eq!(
                s.lines_of("systemctl-calls"),
                ["--user daemon-reload", "--user enable odnu.service"]
            );
            let exec = text
                .lines()
                .find_map(|l| l.strip_prefix("ExecStart="))
                .unwrap();
            let line = exec.strip_prefix("/bin/sh -l -c \"").unwrap();
            vec![
                "/bin/sh".into(),
                "-l".into(),
                "-c".into(),
                line.strip_suffix('"').unwrap().to_string(),
            ]
        }
    };
    assert_eq!(login[..3], ["/bin/sh", "-l", "-c"]);
    let exe = login[3]
        .strip_prefix("exec ")
        .and_then(|l| l.strip_suffix(" server start"))
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(exe).unwrap(),
        std::fs::canonicalize(BIN).unwrap()
    );
    // Logging in starts the server.
    let base = s.cmd();
    let mut c = Command::new(&login[0]);
    c.args(&login[1..]).current_dir(&home);
    for (k, v) in base.get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let out = with_home(c).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("running: pid "));
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    assert!(status["pid"].as_u64().is_some_and(|p| p > 0), "{status}");
    // --off takes it away, and says so when there's nothing to take.
    let (ok, said, err) = autostart(&["--off"]);
    assert!(ok, "{err}");
    assert!(said.contains("is gone"), "{said}");
    assert!(!file.exists());
    if !mac {
        assert_eq!(
            s.lines_of("systemctl-calls")[2..],
            ["--user disable odnu.service", "--user daemon-reload"]
        );
    }
    let (ok, said, _) = autostart(&["--off"]);
    assert!(ok && said.starts_with("Nothing to undo"), "{said}");
    // With no systemd to take the unit, it says so and leaves no unit behind.
    if !mac {
        let out = with_home(s.cmd())
            .args(["server", "autostart"])
            .env("NO_BUS", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success());
        assert!(
            err.contains("Failed to connect to bus") && err.contains("systemd didn't take"),
            "{err}"
        );
        assert!(!file.exists());
    }
}

#[test]
fn a_desktop_notification_goes_where_the_server_has_a_desktop() {
    let s = Server::start("[notify]\nreasons = [\"notice\", \"blocked\"]\n");
    // On Linux, only with a display: start the server again with one.
    s.ok(&["server", "stop", "--kill"]);
    let out = s
        .cmd()
        .env("DISPLAY", ":99")
        .args(["server", "start"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // WSL, with its interop on, shows Windows' own.
    let way = if cfg!(target_os = "macos") {
        "osascript"
    } else if on_wsl() {
        "windows"
    } else {
        "notify-send"
    };
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    assert_eq!(status["notify"], json!([way]));

    let agent = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "agent",
        "--",
        "sh",
        "-c",
        r"printf '\033]777;notify;Termaxa;refused: rm -rf ~\007'; sleep 600",
    ]));
    assert_eq!(
        s.settled_lines("desktop-notes", 1),
        [format!(
            "agent in {} needs you|Termaxa: refused: rm -rf ~",
            s.project()
        )]
    );
    // Only for the reasons the config names.
    let quiet = first_field(&s.ok(&["run", "--bg", "--name", "quiet", "--", "sleep", "600"]));
    s.ok(&[
        "status", &quiet, "--source", "ci", "done", "--msg", "Finished",
    ]);
    s.settled_lines("desktop-notes", 1);
    s.ok(&[
        "status",
        &quiet,
        "--source",
        "ci",
        "blocked",
        "--kind",
        "permission",
        "--msg",
        "Run it?",
    ]);
    let notes = s.settled_lines("desktop-notes", 2);
    assert_eq!(
        notes[1],
        format!("quiet in {} needs your permission|Run it?", s.project())
    );
    assert_eq!(attention(&s, &agent), "notice");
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_notice_is_not_acknowledged_by_a_key_typed_as_it_arrives() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    let sh = first_field(&inner(&["run", "--bg", "--name", "sh1", "--", "sh"]));
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x110",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("sidebar", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("sh1")).then_some(text)
    });
    inner(&[
        "send",
        &sh,
        r"printf '\033]777;notify;Termaxa;refused: not here (x)\007'",
    ]);
    s.eventually("the flash", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains("refused: not here")).then_some(text)
    });
    // Typed as it arrived: the key was on its way, the notice stays.
    s.ok(&["send", &tui, "--no-enter", "x"]);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(in_get(&sh)["attention"]["reason"], "notice");
    // Typed once it has been up a while: that is looking at it.
    std::thread::sleep(Duration::from_millis(3000));
    s.ok(&["send", &tui, "--no-enter", "y"]);
    s.eventually("acked", Duration::from_secs(5), || {
        let t = in_get(&sh);
        (!t["attention"].is_null()).then(|| t.to_string())
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn the_reviewer_is_marked_and_an_enter_typed_into_it_waits_for_a_second() {
    let s = Server::start("");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_turns = |id: &str| -> Vec<Value> {
        serde_json::from_str(&inner(&["turns", "--json", id])).unwrap()
    };
    let home = s.repo("rev-home");
    let rev = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "rev",
        "--cwd",
        home.to_str().unwrap(),
        "--",
        "sh",
        FAKE_REVIEWER_AGENT,
    ]));
    std::thread::sleep(Duration::from_millis(500));
    inner(&["reviewer", &rev]);
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x110",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    // The sidebar's second line for it, and its pane's title.
    s.eventually(
        "marked in the sidebar and the title",
        Duration::from_secs(6),
        || {
            let text = s.ok(&["read", &tui]);
            (!(text.lines().any(|l| l.starts_with("   reviewer · Ready "))
                && text.contains(&format!("│ rev {rev} · reviewer · idle"))))
            .then_some(text)
        },
    );
    // Typed by hand: the Enter waits.
    s.ok(&["send", &tui, "--no-enter", "check this"]);
    s.ok(&["keys", &tui, "enter"]);
    s.eventually("the warning", Duration::from_secs(5), || {
        let text = s.ok(&["read", &tui]);
        (!text.contains(&format!(
            "rev {rev} is the reviewer: Odnu types its tasks in · Enter again sends this to it anyway"
        )))
        .then_some(text)
    });
    std::thread::sleep(Duration::from_millis(800));
    assert!(in_turns(&rev).is_empty(), "nothing sent yet");
    // A second Enter sends it.
    s.ok(&["keys", &tui, "enter"]);
    s.eventually("sent", Duration::from_secs(5), || {
        let turns = in_turns(&rev);
        (turns.first().map(|t| t["input"].as_str().unwrap_or("")) != Some("check this"))
            .then(|| format!("{turns:?}"))
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
    std::thread::sleep(Duration::from_millis(3200));
    assert_eq!(
        in_get(&a)["attention"]["reason"],
        "notice",
        "on screen is not seen"
    );

    // Typing into it, once it has been up a few seconds, is looking at it.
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
fn a_turns_prompt_is_the_line_sent_last_and_not_a_command_before_it() {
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
    // Signing in first: a command, a menu answered with Enter, a code pasted. None of it
    // starts a turn.
    for typed in [
        &b"/login\r"[..],
        b"\r",
        b"\x1b[200~one-time-code\x1b[201~\r",
    ] {
        w.send_line(&wrap_note("wrap.typed", &id, typed));
    }
    // Then the task, on two lines joined by a backslash and Enter.
    w.send_line(&wrap_note(
        "wrap.typed",
        &id,
        b"fix the bug\\\rand add a test\r",
    ));
    w.send_line(&wrap_note(
        "wrap.output",
        &id,
        b"\x1b]7501;state=working:app=fake\x1b\\",
    ));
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
    assert_eq!(turn["input"], "fix the bug\nand add a test");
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

    // Input sent through Odnu goes back to the wrapper, for the program.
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("odnu wrap"));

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
    assert!(git(&["for-each-ref"]).contains("refs/odnu/ledger"));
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
    // `odnu turns` lists the waiting turn, and the latest kept ones after it.
    let waiting: Vec<Value> = s
        .turns(&[])
        .into_iter()
        .filter(|t| t["review"] == "unreviewed")
        .collect();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(
        (waiting[0]["base"].clone(), waiting[0]["head"].clone()),
        (before["base"].clone(), before["head"].clone())
    );

    // Its snapshots survived the gc: the diff is there, and undo and redo work.
    assert!(s.ok(&["diff", &restored, "2"]).contains("+fn parse() {}"));
    s.ok(&["undo", &restored, "2"]);
    assert!(!repo.join("parser.rs").exists());
    // Undone, it is listed still, to find it by and redo it.
    let listed = s.turns(&[]);
    let reviews: Vec<&Value> = listed.iter().map(|t| &t["review"]).collect();
    assert_eq!(reviews, ["kept", "undone"]);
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
fn what_corral_saved_carries_over_to_odnu_its_turns_and_its_config() {
    // A run from before the rename: a turn waits for review in a repository.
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
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    s.ok(&["send", &id, "add the parser", "--wait", "--timeout", "10"]);
    let before = s.settled_turn(&id, 1);
    s.ok(&["server", "stop", "--kill"]);

    // Where corral kept it: its ref, its list of repositories and its config.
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
    git(&["update-ref", "refs/corral/ledger", "refs/odnu/ledger"]);
    git(&["update-ref", "-d", "refs/odnu/ledger"]);
    let corrals = git(&["rev-parse", "refs/corral/ledger"]);
    let (state, config) = (s.dir.join("xdg-state"), s.dir.join("xdg-config"));
    std::fs::create_dir_all(state.join("corral")).unwrap();
    std::fs::rename(
        s.dir.join("state").join("ledgers"),
        state.join("corral").join("ledgers"),
    )
    .unwrap();
    std::fs::create_dir_all(config.join("corral")).unwrap();
    std::fs::write(
        config.join("corral").join("config.toml"),
        "[[service]]\nname = \"from-corral\"\nargv = [\"sleep\", \"60\"]\n",
    )
    .unwrap();

    // Odnu with nothing of its own saved, and nothing saying where else to look.
    let out = s
        .cmd()
        .env_remove("ODNU_STATE_DIR")
        .env_remove("ODNU_CONFIG")
        .env("XDG_STATE_HOME", &state)
        .env("XDG_CONFIG_HOME", &config)
        .args(["server", "start"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "server start: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // corral's config: its service runs.
    let services: Vec<Value> =
        serde_json::from_str(&s.ok(&["ls", "--json", "--label", "role=service"])).unwrap();
    let names: Vec<&Value> = services.iter().map(|t| &t["name"]).collect();
    assert_eq!(names, vec!["from-corral"]);
    // corral's turns: the run comes back restored, its turn still waiting for review.
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json", "--all"])).unwrap();
    let restored = all
        .iter()
        .find(|t| t["restored"] == true)
        .unwrap_or_else(|| panic!("no restored run: {all:?}"));
    assert_eq!(restored["name"], "agent");
    let restored = restored["id"].as_str().unwrap().to_string();
    let turns = s.turns(&[&restored]);
    assert_eq!(turns.len(), 1, "{turns:?}");
    assert_eq!(
        (
            turns[0]["input"].clone(),
            turns[0]["review"].clone(),
            turns[0]["base"].clone(),
            turns[0]["head"].clone()
        ),
        (
            json!("add the parser"),
            json!("unreviewed"),
            before["base"].clone(),
            before["head"].clone()
        )
    );
    assert!(
        s.ok(&["diff", &restored, "1"])
            .contains("+- add the parser")
    );
    // The repository is on Odnu's own list now.
    assert_eq!(
        std::fs::read_to_string(state.join("odnu").join("ledgers")).unwrap(),
        std::fs::read_to_string(state.join("corral").join("ledgers")).unwrap()
    );

    // The first save writes Odnu's ref, and corral's stays as it was.
    s.ok(&["keep", &restored, "1"]);
    s.eventually("odnu's ref", Duration::from_secs(5), || {
        let refs = git(&["for-each-ref", "--format=%(refname)"]);
        (!refs.lines().any(|r| r == "refs/odnu/ledger")).then_some(refs)
    });
    assert_eq!(git(&["rev-parse", "refs/corral/ledger"]), corrals);
}

/// Run git in `dir`, with `input` on its stdin, and return what it printed.
fn git_in(dir: &Path, args: &[&str], input: Option<&str>) -> String {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.unwrap_or("").as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// Each turn saved in a repository's ledger: its terminal's name, its number, and the
/// session of the server that saved it.
fn ledger_turns(repo: &Path) -> Vec<(String, u64, Option<String>)> {
    let text = git_in(
        repo,
        &["cat-file", "blob", "refs/odnu/ledger:turns.jsonl"],
        None,
    );
    let mut turns: Vec<(String, u64, Option<String>)> = text
        .lines()
        .map(|l| {
            let r: Value = serde_json::from_str(l).unwrap();
            (
                r["name"].as_str().unwrap().to_string(),
                r["n"].as_u64().unwrap(),
                r["server"].as_str().map(String::from),
            )
        })
        .collect();
    turns.sort();
    turns
}

/// Rewrite a repository's ledger as Odnu saved it before 0.17.1: no record names the
/// server that saved it.
fn as_saved_before_records_named_their_server(repo: &Path) {
    let text = git_in(
        repo,
        &["cat-file", "blob", "refs/odnu/ledger:turns.jsonl"],
        None,
    );
    let old: String = text
        .lines()
        .map(|l| {
            let mut r: Value = serde_json::from_str(l).unwrap();
            r.as_object_mut().unwrap().remove("server");
            format!("{r}\n")
        })
        .collect();
    let blob = git_in(repo, &["hash-object", "-w", "--stdin"], Some(&old));
    let entries: String = git_in(repo, &["ls-tree", "refs/odnu/ledger"], None)
        .lines()
        .map(|l| match l.ends_with("\tturns.jsonl") {
            true => format!("100644 blob {}\tturns.jsonl\n", blob.trim()),
            false => format!("{l}\n"),
        })
        .collect();
    let tree = git_in(repo, &["mktree"], Some(&entries));
    git_in(repo, &["update-ref", "refs/odnu/ledger", tree.trim()], None);
}

#[test]
fn two_sessions_in_one_repository_each_keep_their_own_runs() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let pick = |listed: &str| -> Vec<(Value, Value)> {
        let all: Vec<Value> = serde_json::from_str(listed).unwrap();
        all.iter()
            .map(|t| (t["name"].clone(), t["restored"].clone()))
            .collect()
    };

    // The default session's agent makes its first turn.
    let mut w = Rpc::connect(&s);
    let opened = w.call(
        "wrap.open",
        json!({"argv": ["agent"], "cwd": repo, "name": "alpha", "rows": 20, "cols": 90}),
    );
    let alpha = opened["result"]["id"].as_str().unwrap().to_string();
    w.call("wrap.started", json!({"id": alpha, "pid": 0}));
    wrapped_turn(
        &s,
        &mut w,
        &alpha,
        &repo,
        "write the notes",
        "notes.txt",
        "notes\n",
    );
    s.settled_turn(&alpha, 1);

    // A server for another session starts, with the same state folder: the default
    // session's run isn't its to bring back.
    inner(&["server", "start"]);
    assert_eq!(pick(&inner(&["ls", "--json", "--all"])), vec![]);

    // The default session's agent goes on. Then an agent in the other session works
    // in the same repository, and its turn saves the ledger too.
    wrapped_turn(
        &s,
        &mut w,
        &alpha,
        &repo,
        "add the parser",
        "parser.rs",
        "fn parse() {}\n",
    );
    s.settled_turn(&alpha, 2);
    let beta = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "beta",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    inner(&["send", &beta, "add the tests", "--wait", "--timeout", "10"]);
    s.eventually("the other session's turn", Duration::from_secs(10), || {
        let turns: Vec<Value> = serde_json::from_str(&inner(&["turns", "--json", &beta])).unwrap();
        match turns.first() {
            Some(t) if t["state"] == "finished" && t["review"] != "open" => None,
            other => Some(format!("{other:?}")),
        }
    });

    // Each turn is in the ledger once, saved by its own session's server.
    let mine = |name: &str, n: u64, server: &str| (name.to_string(), n, Some(server.to_string()));
    let want = vec![
        mine("alpha", 1, "default"),
        mine("alpha", 2, "default"),
        mine("beta", 1, "inner"),
    ];
    s.eventually("each turn saved once", Duration::from_secs(5), || {
        let seen = ledger_turns(&repo);
        (seen != want).then(|| format!("{seen:?}"))
    });

    // After both servers start again, each brings back its own run and only that.
    drop(w);
    s.restart();
    inner(&["server", "stop", "--kill"]);
    inner(&["server", "start"]);
    assert_eq!(
        pick(&s.ok(&["ls", "--json", "--all"])),
        vec![(json!("alpha"), json!(true))]
    );
    assert_eq!(
        pick(&inner(&["ls", "--json", "--all"])),
        vec![(json!("beta"), json!(true))]
    );
    let restored: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json", "--all"])).unwrap();
    let turns = s.turns(&[restored[0]["id"].as_str().unwrap()]);
    let inputs: Vec<&Value> = turns.iter().map(|t| &t["input"]).collect();
    assert_eq!(inputs, vec!["write the notes", "add the parser"]);
}

#[test]
fn turns_saved_before_records_named_their_server_go_to_the_session_that_runs_them() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let fake = |session: &str, name: &str, task: &str| {
        let id = first_field(&s.ok(&[
            "--session",
            session,
            "run",
            "--bg",
            "--name",
            name,
            "--cwd",
            repo.to_str().unwrap(),
            "--",
            "sh",
            FAKE,
        ]));
        std::thread::sleep(Duration::from_millis(400));
        s.ok(&[
            "--session",
            session,
            "send",
            &id,
            task,
            "--wait",
            "--timeout",
            "10",
        ]);
        id
    };
    let named = |name: &str, server: &str| (name.to_string(), 1, Some(server.to_string()));

    // A turn of an agent in each session, saved; then the other session's server
    // stops and leaves its agent running, and the default one ends its terminals.
    fake("default", "alpha", "write the notes");
    let gamma = fake("inner", "gamma", "add the parser");
    s.eventually("both turns saved", Duration::from_secs(10), || {
        let seen = ledger_turns(&repo);
        (seen != vec![named("alpha", "default"), named("gamma", "inner")])
            .then(|| format!("{seen:?}"))
    });
    inner(&["server", "stop"]);
    s.ok(&["server", "stop", "--kill"]);

    // As Odnu 0.17.0 saved them: the records don't say whose they are.
    as_saved_before_records_named_their_server(&repo);
    let old = ledger_turns(&repo);
    assert_eq!(
        old,
        vec![("alpha".into(), 1, None), ("gamma".into(), 1, None)]
    );

    // The default server brings back its run, not the one the other session's
    // layout lists: that server takes its terminal over, with its turn.
    s.ok(&["server", "start"]);
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json", "--all"])).unwrap();
    let seen: Vec<(&Value, &Value)> = all.iter().map(|t| (&t["name"], &t["restored"])).collect();
    assert_eq!(seen, vec![(&json!("alpha"), &json!(true))]);
    let alpha = all[0]["id"].as_str().unwrap().to_string();
    inner(&["server", "start"]);
    let all: Vec<Value> = serde_json::from_str(&inner(&["ls", "--json", "--all"])).unwrap();
    let seen: Vec<(&Value, &Value, &Value)> = all
        .iter()
        .map(|t| (&t["id"], &t["name"], &t["life"]))
        .collect();
    assert_eq!(
        seen,
        vec![(&json!(gamma), &json!("gamma"), &json!("running"))]
    );
    let turns: Vec<Value> = serde_json::from_str(&inner(&["turns", "--json", &gamma])).unwrap();
    let inputs: Vec<&Value> = turns.iter().map(|t| &t["input"]).collect();
    assert_eq!(inputs, vec!["add the parser"]);

    // Saved again, each run names its server.
    s.ok(&["keep", &alpha, "1"]);
    inner(&["keep", &gamma, "1"]);
    s.eventually("each run named", Duration::from_secs(5), || {
        let seen = ledger_turns(&repo);
        (seen != vec![named("alpha", "default"), named("gamma", "inner")])
            .then(|| format!("{seen:?}"))
    });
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
fn odnu_wrap_runs_an_agent_in_another_terminal_and_records_its_turns() {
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
        let Ok(list) = serde_json::from_str::<Vec<Value>>(&inner(&["ls", "--json"])) else {
            return Some("no list yet".into());
        };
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
    // agents by process name (herdr) sees the agent. Its command line is Odnu's.
    let wrapper = s.get(&pane)["pid"].as_u64().unwrap();
    #[cfg(target_os = "linux")]
    {
        let comm = std::fs::read_to_string(format!("/proc/{wrapper}/comm")).unwrap();
        assert_eq!(comm.trim(), "sh");
    }
    let cmdline = ps(wrapper, "command");
    assert!(cmdline.starts_with(BIN), "{cmdline}");

    // Typed in the pane: the agent works, the pane shows it, Odnu records the turn.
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

    // Sent through Odnu instead: it reaches the agent in the pane.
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
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn odnu_wrap_runs_an_agent_in_a_worktree_of_its_own_and_its_work_merges() {
    let s = Server::start("");
    let repo = s.repo("app");
    let git = |dir: &std::path::Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&repo, &["config", "user.name", "Me"]);
    git(&repo, &["config", "user.email", "me@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    let branch = git(&repo, &["symbolic-ref", "--short", "HEAD"]);
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
    // The outer terminal stands in for a tmux or herdr pane, started in the checkout.
    let pane = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "pane",
        "--cwd",
        repo.to_str().unwrap(),
        "--size",
        "20x110",
        "--",
        BIN,
        "--session",
        "inner",
        "wrap",
        "--name",
        "agent",
        "--worktree",
        "--",
        "sh",
        FAKE,
    ]));
    let mut id = String::new();
    s.eventually("the wrapped agent", Duration::from_secs(10), || {
        let Ok(list) = serde_json::from_str::<Vec<Value>>(&inner(&["ls", "--json"])) else {
            return Some("no list yet".into());
        };
        match list.iter().find(|t| t["name"] == "agent") {
            Some(t) if t["summary"] == "idle" && t["wrapped"] == true => {
                id = t["id"].as_str().unwrap().to_string();
                None
            }
            other => Some(format!("{other:?}")),
        }
    });
    // It runs in REPO.worktrees/agent, on odnu/agent, and the pane said so first.
    let wt = std::fs::canonicalize(s.dir.join("app.worktrees/agent")).unwrap();
    let t = in_get(&id);
    assert_eq!(t["cwd"], wt.to_str().unwrap());
    assert_eq!(t["worktree"]["branch"], "odnu/agent");
    s.eventually("where it works", Duration::from_secs(5), || {
        let text = s.ok(&["read", &pane]).replace('\n', "");
        (!text.contains("works in a worktree of its own")).then_some(text)
    });
    // Its turn changes the worktree, not the checkout; a merge brings it over.
    s.ok(&["send", &pane, "fix the bug"]);
    s.eventually("its turn", Duration::from_secs(10), || {
        let turns: Vec<Value> = serde_json::from_str(&inner(&["turns", "--json", &id])).unwrap();
        match turns.first() {
            Some(t) if t["state"] == "finished" && t["review"] != "open" => None,
            other => Some(format!("{other:?}")),
        }
    });
    assert!(wt.join("NOTES.fake.md").exists());
    assert!(!repo.join("NOTES.fake.md").exists());
    let merged = inner(&["merge", &id]);
    assert!(
        merged.contains(&format!("odnu/agent merged into {branch} as ")),
        "{merged}"
    );
    assert!(repo.join("NOTES.fake.md").exists());
    s.ok(&["keys", &pane, "ctrl-d"]);
    s.eventually("exited", Duration::from_secs(10), || {
        let p = s.get(&pane);
        (p["life"] != "exited").then(|| p.to_string())
    });
    // Where no worktree can be made, nothing runs.
    let plain = s.dir.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let out = s
        .cmd()
        .current_dir(&plain)
        .args([
            "--session",
            "inner",
            "wrap",
            "--worktree",
            "--",
            "sh",
            "-c",
            "echo ran",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("ran"));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("worktree"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn odnu_wrap_passes_exit_codes_and_just_runs_when_it_cannot_record() {
    let s = Server::start("");
    let exited = |id: &str, code: i64| {
        s.eventually("exit", Duration::from_secs(10), || {
            let t = s.get(id);
            (t["life"] != "exited" || t["exit_code"] != code).then(|| t.to_string())
        });
    };
    // The program's exit code is the wrapper's, and Odnu records it too.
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

    // Inside one of Odnu's own terminals the server records it anyway: no second terminal.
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
        "ODNU_RUNTIME_DIR=/proc/nope {BIN} --session nope wrap -- sh -c 'echo still runs; exit 5'"
    );
    let pane = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", &script]));
    exited(&pane, 5);
    let text = s.ok(&["read", &pane]);
    assert!(
        text.contains("without recording it") && text.contains("still runs"),
        "{text}"
    );
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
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
/// gets the probe's answer from Odnu, in its place among tmux's own answers, and
/// every answer exactly once. Skipped where tmux isn't installed.
#[test]
fn odnu_wrap_answers_the_status_probe_in_order_inside_tmux() {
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
    let socket = format!("odnu-e2e-{}", rand_suffix());
    let tmux = |args: &[&str]| {
        Command::new("tmux")
            .args(["-L", &socket, "-f", "/dev/null"])
            .args(args)
            .env("ODNU_RUNTIME_DIR", &s.dir)
            .env("ODNU_STATE_DIR", s.dir.join("state"))
            .env("ODNU_CONFIG", s.dir.join("config.toml"))
            .env_remove("ODNU_SOCKET")
            .env_remove("ODNU_TERMINAL_ID")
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

/// `odnu` where `sbx` is a stand-in, in the test's `sbx-bin`: it runs the stand-in Claude
/// Code with its home "inside the sandbox", the test's `sandboxes-inside/NAME`, sharing
/// only the folders it is given, as sbx shares them. What it was asked is in `sbx-calls`.
fn with_sbx(s: &Server) -> Command {
    let bin = s.dir.join("sbx-bin");
    std::fs::create_dir_all(&bin).unwrap();
    script(
        &bin.join("sbx"),
        &format!(
            "#!/bin/sh\nexec python3 '{}/examples/fake-sbx.py' \"$@\"\n",
            env!("CARGO_MANIFEST_DIR")
        ),
    );
    let path = std::env::var("PATH").unwrap_or_default();
    let mut cmd = s.cmd();
    cmd.env("PATH", format!("{}:{path}", bin.display()))
        .env("FAKE_SBX_RECORD", s.dir.join("sbx-calls"))
        .env("FAKE_SBX_HOME", s.dir.join("sandboxes-inside"))
        .env("FAKE_CLAUDE", FAKE_CLAUDE);
    cmd
}

#[test]
fn an_agent_in_a_docker_sandbox_gets_its_turns_and_what_they_ran() {
    let s = Server::start("");
    let repo = s.repo("app");
    let record = s.dir.join("sbx-calls");
    let run = |args: &[&str]| {
        with_sbx(&s)
            .args(["run", "--bg", "--sandbox", "--cwd"])
            .arg(&repo)
            .args(["--", "claude"])
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&[]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{said}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let id = first_field(&stdout);
    // Named for the agent, as outside a sandbox, and the sandbox for the agent and the
    // folder.
    assert!(stdout.trim_end().ends_with("\tclaude"), "{stdout}");
    let mut args: Vec<String> = Vec::new();
    s.eventually("sbx's arguments", Duration::from_secs(5), || {
        let text = std::fs::read_to_string(&record).unwrap_or_default();
        match text
            .lines()
            .next()
            .and_then(|l| serde_json::from_str(l).ok())
        {
            Some(a) => {
                args = a;
                None
            }
            None => Some(text),
        }
    });
    let name = args[2].clone();
    assert!(
        name.len() == "claude-app-".len() + 6
            && name.starts_with("claude-app-")
            && name[11..].bytes().all(|b| b.is_ascii_hexdigit()),
        "{args:?}"
    );
    let logs = s
        .dir
        .join("state")
        .join("sandboxes")
        .join(&name)
        .join("projects");
    assert_eq!(
        args,
        [
            "run".to_string(),
            "--name".into(),
            name.clone(),
            "claude".into(),
            ".".into(),
            format!("{}:/home/agent/.claude/projects", logs.display()),
        ]
    );
    assert!(
        said.contains(&format!("runs in the Docker Sandbox {name}")),
        "{said}"
    );
    let listed: Value = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    assert_eq!(listed[0]["labels"]["sandbox"], json!(name), "{listed}");

    // The turn, its files and what it ran, from the log the sandbox shares.
    s.ok(&[
        "send",
        &id,
        "make notes: `echo hi > notes.txt` then `ls /nope`",
        "--wait",
        "--timeout",
        "10",
    ]);
    let mut turn = Value::Null;
    s.eventually("the turn's calls", Duration::from_secs(10), || {
        let t = s.settled_turn(&id, 1);
        let want = vec![
            ("echo hi > notes.txt".to_string(), json!(true)),
            ("ls /nope".to_string(), json!(false)),
        ];
        if calls(&t) == want {
            turn = t;
            None
        } else {
            Some(format!("{:?}", calls(&t)))
        }
    });
    assert!(
        turn["log"]
            .as_str()
            .unwrap()
            .starts_with(logs.to_str().unwrap()),
        "{}",
        turn["log"]
    );
    let files: Vec<&str> = turn["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["notes.txt"], "{turn}");

    // A second run there goes back to the same sandbox, and so does starting that
    // terminal again: named alone, as sbx refuses an existing sandbox its folders.
    let again = run(&["--continue"]);
    let said = String::from_utf8_lossy(&again.stderr);
    assert!(again.status.success(), "{said}");
    assert!(
        said.contains(&format!("runs in the Docker Sandbox {name}")),
        "{said}"
    );
    let second = first_field(&String::from_utf8_lossy(&again.stdout));
    let back = json!(["run", "--name", name, "--", "--continue"]);
    let calls_since = |n: usize| {
        let text = std::fs::read_to_string(&record).unwrap_or_default();
        let got: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let all_back = got.iter().skip(1).all(|c| *c == back);
        (got.len() != n || !all_back).then(|| format!("{got:?}"))
    };
    s.eventually("a second run", Duration::from_secs(5), || calls_since(2));
    // Two sessions in it now, each with its log there: each turn has its own calls.
    for (id, n, command) in [
        (&second, 1, "echo ho > more.txt"),
        (&id, 2, "echo ha > first.txt"),
        (&second, 2, "echo hu > last.txt"),
        (&second, 3, "echo hi > cleared.txt"),
    ] {
        if n == 3 {
            // A new session in the same Claude Code, with a log of its own.
            s.ok(&["send", id, "/clear"]);
        }
        let task = format!("more: `{command}`");
        s.ok(&["send", id, &task, "--wait", "--timeout", "10"]);
        s.eventually("its calls", Duration::from_secs(10), || {
            let got = calls(&s.settled_turn(id, n));
            (got != [(command.to_string(), json!(true))]).then(|| format!("{got:?}"))
        });
    }
    s.ok(&["restart", &second]);
    s.eventually("a restart", Duration::from_secs(10), || calls_since(3));
    s.eventually("the agent, back", Duration::from_secs(10), || {
        let v: Value = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        (v[1]["summary"] != "idle").then(|| v.to_string())
    });
}

#[test]
fn termaxa_watches_in_a_docker_sandbox_and_its_turns_say_what_it_did() {
    let s = Server::start("");
    let repo = s.repo("app");
    for folder in ["build", "old"] {
        std::fs::create_dir_all(repo.join(folder)).unwrap();
        std::fs::write(repo.join(folder).join("a.o"), "x").unwrap();
    }
    let odnu = |args: &[&str]| {
        let out = with_sbx(&s).args(args).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(out.status.success(), "{said}");
        (String::from_utf8_lossy(&out.stdout).into_owned(), said)
    };
    let run = |sandbox: &str| {
        let sandbox = format!("--sandbox={sandbox}");
        let at = repo.to_str().unwrap();
        let (out, said) = odnu(&["run", "--bg", &sandbox, "--cwd", at, "--", "claude"]);
        (first_field(&out), said)
    };
    let asked = || -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(s.dir.join("sbx-calls")).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };
    let asked_after = |n: usize, what: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let calls = asked();
            let ran = calls.len() > n && calls.last().is_some_and(|c| c[0] == "run");
            (!ran).then(|| format!("{calls:?}"))
        });
        asked()[n..].to_vec()
    };
    let words = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();

    // Not to watch yet: a sandbox is made without it.
    odnu(&["termaxa", "off"]);
    let (first, said) = run("old");
    assert!(!said.contains("Termaxa"), "{said}");
    assert_eq!(asked_after(0, "the first run")[0].len(), 6);

    // Made for it: `termaxa` and its hooks where nothing there can write them, and a
    // folder for its record. It runs in the sandbox before Claude Code gets the hooks.
    let termaxa = s.dir.join("sbx-bin").join("termaxa");
    script(&termaxa, "#!/bin/sh\necho 'termaxa 0.30.0'\n");
    odnu(&["termaxa", "on"]);
    let n = asked().len();
    let (id, said) = run("new");
    assert!(!said.contains("Termaxa"), "nothing to say yet: {said}");
    let calls = asked_after(n, "a run with Termaxa");
    let state = s.dir.join("state");
    let home = state.join("sandboxes").join("new");
    let settings = "/home/agent/.odnu/claude-settings.json";
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(
        calls[0],
        words(&[
            "create",
            "--name",
            "new",
            "claude",
            ".",
            &format!("{}/projects:/home/agent/.claude/projects", home.display()),
            &format!("{}/sandbox-tools:/home/agent/.odnu:ro", state.display()),
            &format!("{}/termaxa:/home/agent/.termaxa", home.display()),
        ])
    );
    assert_eq!(calls[1][..4], words(&["exec", "new", "sh", "-c"]));
    assert_eq!(
        calls[2],
        words(&["run", "--name", "new", "--", "--settings", settings])
    );
    // A project's own `termaxa hook` finds it there too.
    let inside = s.dir.join("sandboxes-inside");
    let link = std::fs::read_link(inside.join("new/bin/termaxa")).unwrap();
    assert_eq!(link, inside.join("new/.odnu/termaxa"));

    // What it did is on the turn, from the sandbox's own record, and a copy is put back
    // from inside the sandbox.
    let task = "tidy up: `rm -rf build` then `echo {} > .claude/settings.json`";
    s.ok(&["send", &id, task, "--wait", "--timeout", "15"]);
    let mut turn = Value::Null;
    s.eventually("its verdicts", Duration::from_secs(10), || {
        turn = s.settled_turn(&id, 1);
        (turn["termaxa"]["judged"] != 2).then(|| turn.to_string())
    });
    let g = &turn["termaxa"];
    assert_eq!(
        (&g["mode"], &g["sandbox"]),
        (&json!("watch"), &json!("new"))
    );
    assert_eq!(g["calls"][1]["floor"], true);
    assert!(
        home.join("termaxa/projects/app-1/logs/audit.jsonl")
            .exists()
    );
    let ran = s.ok(&["ran", &id, "1"]);
    assert!(
        ran.contains("— 1 files (sbx exec -it new termaxa rollback b-"),
        "{ran}"
    );

    // Back in the one made without it: Odnu says why as it starts and on the turn, not
    // only on the screen, which goes. Claude Code works there without the hooks, which
    // would refuse its every call.
    s.ok(&["rm", "--force", &first]);
    let n = asked().len();
    let (id, said) = run("old");
    let why = "its sandbox was made without it. `sbx rm old` removes that one";
    assert!(
        said.contains(&format!("Termaxa isn't watching this session: {why}")),
        "{said}"
    );
    let calls = asked_after(n, "a run in the old one");
    assert_eq!(calls.last().unwrap(), &words(&["run", "--name", "old"]));
    let task = "tidy up: `rm -rf old`";
    s.ok(&["send", &id, task, "--wait", "--timeout", "15"]);
    s.eventually(
        "its call, and why it has no verdict",
        Duration::from_secs(10),
        || {
            let t = s.settled_turn(&id, 1);
            let told = t["termaxa"]["why"].as_str().unwrap_or_default();
            (t["ran"][0]["what"] != "rm -rf old" || !told.starts_with(why)).then(|| t.to_string())
        },
    );
    let ran = s.ok(&["ran", &id, "1"]);
    assert!(
        ran.contains(&format!("Termaxa wasn't watching: {why}")),
        "{ran}"
    );

    // Turned off, a terminal of the new one starts again without the hooks.
    odnu(&["termaxa", "off"]);
    let n = asked().len();
    let new = s.ok(&["ls", "--json"]);
    let new: Value = serde_json::from_str(&new).unwrap();
    let new = new.as_array().unwrap();
    let new = new
        .iter()
        .find(|t| t["labels"]["sandbox"] == "new")
        .unwrap();
    s.ok(&["restart", new["id"].as_str().unwrap()]);
    let calls = asked_after(n, "a restart");
    assert_eq!(calls.last().unwrap(), &words(&["run", "--name", "new"]));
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

    // Each stand-in waits at a gate (a file outside the repository) until the test
    // opens it, so no step depends on how soon a turn's first snapshot is taken: an
    // agent's writes start only once its turn has one.
    let gate = |name: &str| s.dir.join(format!("gate-{name}")).display().to_string();
    let open = |name: &str| std::fs::write(gate(name), "").unwrap();
    let snapshotted = |id: &str| {
        s.eventually(
            "the turn's first snapshot",
            Duration::from_secs(10),
            || match s.turns(&[id]).first() {
                Some(t) if t["base"].is_string() => None,
                other => Some(format!("{other:?}")),
            },
        );
    };

    // alpha writes two files and works on. Meanwhile beta writes one of its own, and
    // one that alpha wrote too.
    let task = format!(
        "[await {}] [write a.txt: from alpha] [write c.txt: alpha's] [await {}]",
        gate("alpha-writes"),
        gate("alpha-ends")
    );
    s.ok(&["send", &alpha, &task]);
    snapshotted(&alpha);
    open("alpha-writes");
    s.eventually("alpha's writes", Duration::from_secs(10), || {
        let c = std::fs::read_to_string(repo.join("c.txt")).unwrap_or_default();
        (c != "alpha's\n").then_some(c)
    });
    let task = format!(
        "[await {}] [write b.txt: from beta] [write c.txt: beta's]",
        gate("beta-writes")
    );
    s.ok(&["send", &beta, &task]);
    snapshotted(&beta);
    open("beta-writes");
    s.settled_turn(&beta, 1);
    open("alpha-ends");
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

/// The program's lines on its screen and in its scrollback, as `odnu read` gives them.
fn lines_of(s: &Server, id: &str) -> Vec<String> {
    s.ok(&["read", id, "--lines", "5000"])
        .lines()
        .map(|l| l.trim_end().to_string())
        .collect()
}

fn server_pid(s: &Server) -> u64 {
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    status["pid"].as_u64().unwrap()
}

#[test]
fn terminals_keep_running_while_the_server_restarts_and_come_back_as_they_were() {
    let s = Server::start("");
    let ticker = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "ticker",
        "--",
        "sh",
        "-c",
        "i=0; while :; do i=$((i+1)); echo \"tick $i\"; sleep 0.05; done",
    ]));
    let echo = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "echo",
        "--",
        "sh",
        "-c",
        "printf '\\033[31mred ready\\033[0m\\n'; while read l; do echo \"got: $l\"; done",
    ]));
    s.eventually("ready", Duration::from_secs(5), || {
        let text = s.ok(&["read", &echo]);
        (!text.contains("red ready")).then_some(text)
    });
    let (ticker_pid, echo_pid) = (s.get(&ticker)["pid"].clone(), s.get(&echo)["pid"].clone());
    let old = server_pid(&s);

    // The server stops; both programs keep running, and the ticker keeps ticking.
    let out = s.ok(&["server", "stop"]);
    assert!(out.contains("2 terminal(s) keep running"), "{out}");
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&["server", "start"]);
    assert_ne!(server_pid(&s), old, "a new server");

    // Back as they were: same ids, names and programs, still running.
    for (id, name, pid) in [(&ticker, "ticker", &ticker_pid), (&echo, "echo", &echo_pid)] {
        let t = s.get(id);
        assert_eq!(
            (t["name"].as_str(), t["life"].as_str(), &t["pid"]),
            (Some(name), Some("running"), pid),
            "{t}"
        );
    }
    // The echo program's screen came back with it, colour and all, and it still answers.
    assert!(lines_of(&s, &echo).iter().any(|l| l == "red ready"));
    let mut rpc = Rpc::connect(&s);
    let snap = rpc.call("terminal.attach", json!({"id": echo}));
    let screen =
        String::from_utf8_lossy(&base64_decode(snap["result"]["snapshot"].as_str().unwrap()))
            .into_owned();
    assert!(
        screen.contains("\x1b[31m") || screen.contains(";31m"),
        "{screen:?}"
    );
    s.ok(&["send", &echo, "hello"]);
    s.eventually("an answer", Duration::from_secs(5), || {
        let text = s.ok(&["read", &echo]);
        (!text.contains("got: hello")).then_some(text)
    });
    // Not one tick was lost while no server was there: what the holder kept came first.
    s.eventually("ticks since", Duration::from_secs(5), || {
        let ticks: Vec<u64> = lines_of(&s, &ticker)
            .iter()
            .filter_map(|l| l.strip_prefix("tick ")?.parse().ok())
            .collect();
        let whole =
            !ticks.is_empty() && ticks.windows(2).all(|w| w[1] == w[0] + 1) && ticks[0] == 1;
        (!(whole && *ticks.last().unwrap() > 20))
            .then(|| format!("{:?}", &ticks[ticks.len().saturating_sub(5)..]))
    });
}

#[test]
fn a_program_that_ends_while_no_server_is_there_is_reported_by_the_next() {
    let s = Server::start("");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        "sh",
        "-c",
        "echo bye; sleep 0.5; exit 7",
    ]));
    let pid = s.get(&id)["pid"].as_u64().unwrap();
    s.ok(&["server", "stop"]);
    std::thread::sleep(Duration::from_millis(1200));
    assert!(!alive(pid), "the program ended");
    s.ok(&["server", "start"]);
    let t = s.get(&id);
    assert_eq!(
        (t["life"].as_str(), t["exit_code"].as_i64()),
        (Some("exited"), Some(7)),
        "{t}"
    );
    assert!(lines_of(&s, &id).iter().any(|l| l == "bye"));
    // Its holder had nothing left to keep, and went.
    s.eventually("the holder gone", Duration::from_secs(3), || {
        let held = std::fs::read_dir(s.dir.join("default.held"))
            .unwrap()
            .flatten()
            .count();
        (held > 0).then(|| format!("{held} file(s) left"))
    });
}

#[test]
fn terminals_outlive_a_crashed_server_too() {
    let s = Server::start("");
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "counter",
        "--",
        "sh",
        "-c",
        "i=0; while :; do i=$((i+1)); echo \"count $i\"; sleep 0.05; done",
    ]));
    let pid = s.get(&id)["pid"].clone();
    s.eventually("counting", Duration::from_secs(5), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("count 3")).then_some(text)
    });
    unsafe { libc_kill(server_pid(&s) as i32, 9) };
    std::thread::sleep(Duration::from_millis(500));
    // Any command starts a server again, which takes the terminal over.
    let t = s.get(&id);
    assert_eq!(
        (t["name"].as_str(), t["life"].as_str(), &t["pid"]),
        (Some("counter"), Some("running"), &pid),
        "{t}"
    );
    s.eventually("counting on", Duration::from_secs(5), || {
        let counts: Vec<u64> = lines_of(&s, &id)
            .iter()
            .filter_map(|l| l.strip_prefix("count ")?.parse().ok())
            .collect();
        (counts.last().copied().unwrap_or(0) < 30).then(|| format!("{counts:?}"))
    });
}

#[test]
fn an_agents_worktree_is_merged_as_one_commit_and_goes_with_its_terminal() {
    let s = Server::start("");
    let repo = s.repo("app");
    let git = |dir: &std::path::Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&repo, &["config", "user.name", "Me"]);
    git(&repo, &["config", "user.email", "me@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    let branch = git(&repo, &["symbolic-ref", "--short", "HEAD"]);
    let before = git(&repo, &["rev-parse", "HEAD"]);
    // It commits one change, and leaves another uncommitted.
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "agent",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree",
        "--",
        "sh",
        "-c",
        "echo one > one.txt && git add one.txt && git commit -qm one && echo two > two.txt; exec sleep 600",
    ]));
    let wt = s.dir.join("app.worktrees/agent");
    s.eventually("its work", Duration::from_secs(5), || {
        let two = std::fs::read_to_string(wt.join("two.txt")).unwrap_or_default();
        (two != "two\n").then(|| format!("not yet: {two:?}"))
    });
    let merged = s.ok(&["merge", &id]);
    assert!(
        merged.contains(&format!("odnu/agent merged into {branch} as ")),
        "{merged}"
    );
    assert!(merged.contains(": 2 files."), "{merged}");
    assert!(merged.contains("left uncommitted is committed"), "{merged}");
    assert_eq!(
        std::fs::read_to_string(repo.join("two.txt")).unwrap(),
        "two\n"
    );
    assert_eq!(git(&repo, &["rev-parse", "HEAD~1"]), before, "one commit");
    assert_eq!(
        git(&repo, &["log", "-1", "--format=%s"]),
        "agent: the work on odnu/agent"
    );
    assert_eq!(
        s.get(&id)["worktree"]["merged"],
        git(&wt, &["rev-parse", "HEAD"])
    );
    // Nothing new since: refused, and nothing changes.
    let again = s.cli(&["merge", &id]);
    assert!(!again.status.success());
    assert!(
        String::from_utf8_lossy(&again.stderr).contains("nothing to merge"),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    // Its worktree and branch go with its terminal, all of it merged.
    let rm = s.ok(&["rm", "--force", &id]);
    assert!(rm.contains("are removed, all of it merged"), "{rm}");
    assert!(!wt.exists());
    assert_eq!(git(&repo, &["branch", "--list", "odnu/agent"]), "");
    // One with work not merged stays, and rm says so.
    let other = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "other",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree",
        "--",
        "sh",
        "-c",
        "echo three > three.txt; exec sleep 600",
    ]));
    let wt2 = s.dir.join("app.worktrees/other");
    s.eventually("its work", Duration::from_secs(5), || {
        (!wt2.join("three.txt").exists()).then(|| "not yet".to_string())
    });
    let rm = s.ok(&["rm", "--force", &other]);
    assert!(rm.contains("(it has changes not committed)"), "{rm}");
    assert!(wt2.join("three.txt").exists());
    // A terminal with no worktree of its own has nothing to merge.
    let plain = first_field(&s.ok(&["run", "--bg", "--", "sleep", "600"]));
    let refused = s.cli(&["merge", &plain]);
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("works in no worktree of its own"),
        "{}",
        String::from_utf8_lossy(&refused.stderr)
    );
}

#[test]
fn a_worktree_goes_with_its_terminal_though_an_earlier_run_had_turns_there() {
    let s = Server::start("");
    let repo = s.repo("app");
    let start = || {
        first_field(&s.ok(&[
            "run",
            "--bg",
            "--name",
            "agent",
            "--cwd",
            repo.to_str().unwrap(),
            "--worktree",
            "--",
            "sh",
            FAKE,
        ]))
    };
    let wt = s.dir.join("app.worktrees/agent");
    let first = start();
    s.eventually("the agent's start", Duration::from_secs(10), || {
        let t = s.get(&first);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    s.ok(&[
        "send",
        &first,
        "add the parser",
        "--wait",
        "--timeout",
        "10",
    ]);
    s.settled_turn(&first, 1);
    s.ok(&["undo", &first, "1"]);
    // Of that run only its turn is left, which `ls` lists with --all alone.
    s.restart();
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json", "--all"])).unwrap();
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0]["restored"], json!(true));
    // The next one works in the same worktree, and has it to itself.
    let again = start();
    assert_eq!(
        s.get(&again)["cwd"],
        json!(std::fs::canonicalize(&wt).unwrap().display().to_string())
    );
    let rm = s.ok(&["rm", "--force", &again]);
    assert!(rm.contains("removed"), "{rm}");
    assert!(!wt.exists(), "{rm}");
}

#[test]
fn a_crashed_server_leaves_each_screen_and_its_scrollback_for_the_next() {
    let s = Server::start("");
    // Most of it scrolled off a 24-row screen, then nothing more: a program that has
    // nothing to draw again.
    let id = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "lines",
        "--",
        "sh",
        "-c",
        "seq 1 300; echo last line; exec sleep 600",
    ]));
    s.eventually("printed", Duration::from_secs(5), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("last line")).then_some(text)
    });
    // Quiet a moment, its screen is written down.
    let saved = s.dir.join("default.held").join(format!("{id}.saved.json"));
    s.eventually("written down", Duration::from_secs(5), || {
        (!saved.exists()).then(|| "not yet".to_string())
    });
    unsafe { libc_kill(server_pid(&s) as i32, 9) };
    std::thread::sleep(Duration::from_millis(500));
    // The next server shows it, scrollback and all.
    let lines = lines_of(&s, &id);
    for line in ["1", "150", "300", "last line"] {
        assert!(lines.iter().any(|l| l == line), "{line:?} in {lines:?}");
    }
    assert_eq!(s.get(&id)["life"], "running");
    // And writes it down again, for the one after.
    s.eventually("written down again", Duration::from_secs(5), || {
        (!saved.exists()).then(|| "not yet".to_string())
    });
    // A program that ends takes it away.
    s.ok(&["kill", &id]);
    s.eventually("gone", Duration::from_secs(5), || {
        saved.exists().then(|| "still there".to_string())
    });
}

unsafe extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
    #[link_name = "flock"]
    fn libc_flock(fd: i32, op: i32) -> i32;
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

#[test]
fn one_server_per_socket_and_the_next_waits_for_the_last_to_go() {
    use std::os::fd::AsRawFd;
    let s = Server::start("");
    let sock = s.dir.join("solo.sock");
    // Another server, still stopping: it holds the lock and no longer listens.
    let lock = std::fs::File::create(s.dir.join("solo.lock")).unwrap();
    assert_eq!(unsafe { libc_flock(lock.as_raw_fd(), 2 | 4) }, 0);
    // Ended if the test fails, so nothing is left running.
    struct Ends(std::process::Child);
    impl Drop for Ends {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut next = Ends(
        s.cmd()
            .args(["--session", "solo", "server", "run"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    std::thread::sleep(Duration::from_millis(800));
    assert!(next.0.try_wait().unwrap().is_none(), "it waits");
    assert!(
        !sock.exists(),
        "and doesn't take the socket while the last holds on"
    );
    drop(lock);
    s.eventually("the next server", Duration::from_secs(5), || {
        let out = s.cli(&["--session", "solo", "server", "status"]);
        let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
        (v["pid"] != next.0.id()).then(|| String::from_utf8_lossy(&out.stderr).into_owned())
    });
    // One that starts while a server listens leaves at once.
    let out = s
        .cmd()
        .args(["--session", "solo", "server", "run"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("already listening"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    s.ok(&["--session", "solo", "server", "stop", "--kill"]);
    assert!(next.0.wait().unwrap().success());
}

#[test]
fn stop_with_kill_ends_every_terminal_and_none_comes_back() {
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--", "sleep", "300"]));
    let pid = s.get(&id)["pid"].as_u64().unwrap();
    let out = s.ok(&["server", "stop", "--kill"]);
    assert!(out.contains("ended 1 terminal(s)"), "{out}");
    assert!(!alive(pid), "the program ended");
    s.ok(&["server", "start"]);
    assert_eq!(s.ok(&["ls", "--json"]).trim(), "[]", "nothing comes back");
    let held = std::fs::read_dir(s.dir.join("default.held"))
        .unwrap()
        .flatten()
        .count();
    assert_eq!(held, 0, "no holder left");
}

#[test]
fn an_open_turn_goes_on_across_a_server_restart() {
    let s = Server::start("");
    let repo = s.repo("app");
    let config = s.dir.join("claude-config");
    let out = s
        .cmd()
        .env("CLAUDE_CONFIG_DIR", &config)
        .env("FAKE_AGENT_STEP", "1.2")
        .args([
            "run",
            "--bg",
            "--name",
            "agent",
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
    s.ok(&[
        "send",
        &id,
        "[write one.txt: 1] `sleep 1` [write two.txt: 2]",
    ]);
    s.eventually("the first file", Duration::from_secs(8), || {
        (!repo.join("one.txt").exists()).then(|| "not yet".into())
    });
    assert!(
        !repo.join("two.txt").exists(),
        "restarting in the middle of the turn"
    );
    s.ok(&["server", "stop"]);
    s.ok(&["server", "start"]);
    // Still working, the same turn still open, and it ends as it would have, with
    // every call the agent made, before the restart and after.
    let t = s.get(&id);
    assert_eq!(t["summary"], "working", "{t}");
    let turns = s.turns(&[&id]);
    assert_eq!(
        (turns.len(), turns[0]["review"].as_str()),
        (1, Some("open")),
        "{turns:?}"
    );
    let t1 = s.settled_turn(&id, 1);
    assert_eq!(t1["end_state"], "done");
    assert_eq!(
        paths(&t1),
        vec![
            ("one.txt".into(), "A".into()),
            ("two.txt".into(), "A".into())
        ]
    );
    s.eventually("every call", Duration::from_secs(6), || {
        let t1 = &s.turns(&[&id])[0];
        let ran: Vec<(String, bool)> = t1["ran"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|r| {
                        (
                            r["tool"].as_str().unwrap_or("").to_string(),
                            r["gap"] == true,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let want = vec![
            ("Write".to_string(), false),
            ("Bash".to_string(), false),
            ("Write".to_string(), false),
        ];
        (ran != want).then(|| format!("{ran:?}"))
    });
}

/// One field of `ps` for a process, empty when there is no such process. `ps` answers
/// the same on Linux and macOS, where `/proc` isn't.
fn ps(pid: u64, field: &str) -> String {
    let out = Command::new("ps")
        .args(["-o", &format!("{field}="), "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Running, not just waiting to be reaped.
fn alive(pid: u64) -> bool {
    let state = ps(pid, "stat");
    !state.is_empty() && !state.starts_with('Z')
}

fn parent_of(pid: u64) -> u64 {
    ps(pid, "ppid").parse().unwrap()
}

/// Two terminals, run with FOO set; the server stops leaving them running, and then
/// their holders die, as at a reboot. What comes back, and with which environment.
fn reboot_with(config: &str) -> (Server, String, String) {
    let s = Server::start(config);
    let run = |name: &str, extra: &[&str]| {
        let mut args = vec!["run", "--bg", "--name", name];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--", "sh", "-c", "echo \"foo=$FOO\"; sleep 300"]);
        let out = s.cmd().env("FOO", "bar").args(&args).output().unwrap();
        assert!(out.status.success());
        first_field(&String::from_utf8_lossy(&out.stdout))
    };
    let quiet = run("quiet", &[]);
    let keeper = run("keeper", &["--restart", "always"]);
    let pids: Vec<u64> = [&quiet, &keeper]
        .iter()
        .map(|id| s.get(id)["pid"].as_u64().unwrap())
        .collect();
    s.ok(&["server", "stop"]);
    for pid in &pids {
        unsafe { libc_kill(parent_of(*pid) as i32, 9) };
    }
    std::thread::sleep(Duration::from_millis(300));
    for pid in &pids {
        assert!(!alive(*pid), "gone with its holder");
    }
    s.ok(&["server", "start"]);
    (s, quiet, keeper)
}

#[test]
fn after_a_reboot_terminals_come_back_stopped_and_start_again_with_the_login_environment() {
    let (s, quiet, keeper) = reboot_with("");
    let t = s.get(&quiet);
    assert_eq!(
        (t["name"].as_str(), t["life"].as_str()),
        (Some("quiet"), Some("stopped")),
        "{t}"
    );
    assert_eq!(t["attention"], Value::Null, "a stop isn't a failure");
    // Set to restart always: running again by itself, in the login environment.
    s.eventually("keeper again", Duration::from_secs(5), || {
        let text = s.ok(&["read", &keeper]);
        let again =
            s.get(&keeper)["life"] == "running" && text.lines().any(|l| l.trim_end() == "foo=");
        (!again).then_some(text)
    });
    // The other starts again when asked.
    s.ok(&["restart", &quiet]);
    s.eventually("quiet again", Duration::from_secs(5), || {
        let text = s.ok(&["read", &quiet]);
        (!text.lines().any(|l| l.trim_end() == "foo=")).then_some(text)
    });
    assert_eq!(s.get(&quiet)["life"], "running");
}

#[test]
fn a_terminals_program_is_told_its_terminal_is_odnus_not_the_one_odnu_was_started_in() {
    let s = Server::start("");
    let said = "echo \"in=$TERM_PROGRAM ${TERM_PROGRAM_VERSION:+v} tmux=${TMUX-no}${TMUX_PANE-} screen=${STY-no} zellij=${ZELLIJ-no}${ZELLIJ_PANE_ID-} own=$OWN\"; sleep 30";
    let out = s
        .cmd()
        .args(["run", "--bg", "--name", "says", "--", "sh", "-c", said])
        .env("TERM_PROGRAM", "vscode")
        .env("TERM_PROGRAM_VERSION", "1.99.0")
        .env("TMUX", "/tmp/tmux-1000/default,12,0")
        .env("TMUX_PANE", "%3")
        .env("STY", "12.pts-0.box")
        .env("ZELLIJ", "0")
        .env("ZELLIJ_PANE_ID", "1")
        .env("OWN", "kept")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let id = first_field(&String::from_utf8_lossy(&out.stdout));
    let wanted = "in=odnu v tmux=no screen=no zellij=no own=kept";
    s.eventually("what it was told", Duration::from_secs(5), || {
        let screen = s.ok(&["read", &id]);
        (!screen.contains(wanted)).then_some(screen)
    });
}

#[test]
fn with_restore_env_saved_a_terminal_started_after_a_reboot_gets_its_own_environment() {
    let (s, quiet, _) = reboot_with("restore_env = \"saved\"\n");
    s.ok(&["restart", &quiet]);
    s.eventually("its own environment", Duration::from_secs(5), || {
        let text = s.ok(&["read", &quiet]);
        (!text.lines().any(|l| l.trim_end() == "foo=bar")).then_some(text)
    });
    let layout = std::fs::read_to_string(s.dir.join("state").join("default.layout.json")).unwrap();
    assert!(layout.contains("\"FOO\""));
}

#[test]
fn a_wrapped_agent_comes_back_to_the_next_server_with_its_turn() {
    let s = Server::start("");
    let repo = s.repo("app");
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let in_get = |id: &str| -> Value { serde_json::from_str(&inner(&["get", id])).unwrap() };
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
        "env",
        "FAKE_AGENT_STEP=1",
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
        let Ok(list) = serde_json::from_str::<Vec<Value>>(&inner(&["ls", "--json"])) else {
            return Some("no list yet".into());
        };
        match list.iter().find(|t| t["name"] == "agent") {
            Some(t) if t["summary"] == "idle" => {
                id = t["id"].as_str().unwrap().to_string();
                None
            }
            other => Some(format!("{other:?}")),
        }
    });
    let program = in_get(&id)["pid"].clone();
    let inner_turn = |n: usize| {
        let mut last = Value::Null;
        s.eventually(
            &format!("turn {n} recorded"),
            Duration::from_secs(15),
            || {
                let turns: Vec<Value> =
                    serde_json::from_str(&inner(&["turns", "--json", &id])).unwrap();
                match turns.get(n - 1) {
                    Some(t) if t["state"] == "finished" && t["review"] != "open" => {
                        last = t.clone();
                        None
                    }
                    other => Some(format!("{other:?}")),
                }
            },
        );
        last
    };

    // Typed in the pane; the inner server stops while the agent works on it.
    s.ok(&["send", &pane, "fix the bug"]);
    s.eventually("working", Duration::from_secs(5), || {
        let t = in_get(&id);
        (t["summary"] != "working").then(|| t.to_string())
    });
    s.ok(&["--session", "inner", "server", "stop"]);
    // The wrapper starts the next server and comes back as the same terminal.
    s.eventually("back", Duration::from_secs(10), || {
        let out = s.cli(&["--session", "inner", "get", &id]);
        let Ok(t) = serde_json::from_slice::<Value>(&out.stdout) else {
            return Some(String::from_utf8_lossy(&out.stderr).into_owned());
        };
        (!(t["life"] == "running" && t["wrapped"] == true)).then(|| t.to_string())
    });
    assert_eq!(in_get(&id)["pid"], program, "the same program");
    let t1 = inner_turn(1);
    assert_eq!(
        (t1["input"].as_str(), t1["end_state"].as_str()),
        (Some("fix the bug"), Some("done"))
    );
    assert!(!paths(&t1).is_empty(), "{t1}");

    // A crash: it comes back again, and records the next turn.
    let status: Value = serde_json::from_str(&inner(&["server", "status"])).unwrap();
    unsafe { libc_kill(status["pid"].as_u64().unwrap() as i32, 9) };
    std::thread::sleep(Duration::from_millis(300));
    s.eventually("back after a crash", Duration::from_secs(10), || {
        let out = s.cli(&["--session", "inner", "get", &id]);
        let Ok(t) = serde_json::from_slice::<Value>(&out.stdout) else {
            return Some(String::from_utf8_lossy(&out.stderr).into_owned());
        };
        (t["life"] != "running").then(|| t.to_string())
    });
    s.ok(&["send", &pane, "write the docs"]);
    assert_eq!(inner_turn(2)["input"], "write the docs");

    // Stopped with --kill: every terminal ends, the wrapped agent too, and nothing
    // starts a server again.
    s.ok(&["--session", "inner", "server", "stop", "--kill"]);
    s.eventually("the pane done", Duration::from_secs(5), || {
        let t = s.get(&pane);
        (t["life"] != "exited").then(|| t.to_string())
    });
    std::thread::sleep(Duration::from_millis(1000));
    assert!(!s.dir.join("inner.sock").exists(), "no server came back");
}

#[test]
fn the_tui_waits_for_the_next_server_and_comes_back_to_the_same_terminal() {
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
        "first",
        "--",
        "sh",
        "-c",
        "echo first here; sleep 300",
    ]);
    let second = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "second",
        "--",
        "sh",
        "-c",
        "echo second here; sleep 300",
    ]));
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    s.eventually("the TUI", Duration::from_secs(6), || {
        let text = screen();
        (!text.contains("first here")).then_some(text)
    });
    // On the second terminal when the server stops.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "2"]);
    s.eventually("second", Duration::from_secs(5), || {
        let text = screen();
        (!text.contains("second here")).then_some(text)
    });
    let pid = serde_json::from_str::<Value>(&inner(&["get", &second])).unwrap()["pid"].clone();
    s.ok(&["--session", "inner", "server", "stop"]);
    // It says so, starts the next server, and is back on the same terminal.
    s.eventually("back", Duration::from_secs(10), || {
        let text = screen();
        (!(text.contains("back: the server restarted") && text.contains("second here")))
            .then_some(text)
    });
    assert_eq!(s.get(&tui)["life"], "running");
    let t: Value = serde_json::from_str(&inner(&["get", &second])).unwrap();
    assert_eq!(t["pid"], pid, "the same program");
    // Stopped with --kill, it leaves.
    s.ok(&["--session", "inner", "server", "stop", "--kill"]);
    s.eventually("tui exit", Duration::from_secs(5), || {
        let t = s.get(&tui);
        (t["life"] != "exited").then(|| t.to_string())
    });
    assert_eq!(s.get(&tui)["exit_code"], 0);
}

#[test]
fn a_program_never_blocks_on_its_terminal_while_no_server_reads_it() {
    let s = Server::start("");
    let done = s.dir.join("done");
    // Far more than a terminal holds unread, then a mark that it got past it.
    let script = format!(
        "sleep 1; i=0; while [ $i -lt 4000 ]; do echo \"line $i of a long burst of output\"; i=$((i+1)); done; echo finished; touch {}; sleep 300",
        done.display()
    );
    let id = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", &script]));
    s.ok(&["server", "stop"]);
    s.eventually("the program got through", Duration::from_secs(10), || {
        (!done.exists()).then(|| "still writing".into())
    });
    s.ok(&["server", "start"]);
    let text = s.ok(&["read", &id]);
    assert!(text.contains("finished"), "{text}");
}

/// Only root can act as another user, so the tests that need one run only as root.
fn as_root() -> bool {
    unsafe { libc_getuid() == 0 }
}

const NOBODY: u32 = 65534;

#[test]
fn another_user_is_refused_even_if_the_permissions_let_them_in() {
    use std::os::unix::fs::PermissionsExt;
    if !as_root() {
        return;
    }
    let s = Server::start("");
    let id = first_field(&s.ok(&["run", "--bg", "--", "sleep", "60"]));
    let open = |p: &std::path::Path, mode| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    let held = s.dir.join("default.held");
    let holder = std::fs::read_dir(&held)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "sock"))
        .expect("a holder's socket");
    // Every folder and socket on the way opened to everyone.
    open(&s.dir, 0o755);
    open(&s.dir.join("default.sock"), 0o777);
    open(&held, 0o755);
    open(&holder, 0o777);
    let out = s
        .cmd()
        .uid(NOBODY)
        .gid(NOBODY)
        .args(["ls"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains(&id));
    let log = std::fs::read_to_string(s.dir.join("default.log")).unwrap();
    assert!(log.contains("refused a connection from uid 65534"), "{log}");
    // The holder hands its terminal to whoever connects: root hears it, another user
    // hears nothing.
    let heard = |uid: u32| {
        let mut c = Command::new("python3");
        c.args([
            "-c",
            "import socket,sys; s=socket.socket(socket.AF_UNIX); s.settimeout(3); \
             s.connect(sys.argv[1]); print(len(s.recv(65536)))",
        ])
        .arg(&holder);
        if uid != 0 {
            c.uid(uid).gid(uid);
        }
        let out = c.output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    assert!(heard(0) > 0, "root hears the holder");
    assert_eq!(heard(NOBODY), 0, "another user hears nothing");
    assert!(s.ok(&["ls"]).contains(&id));
}

#[test]
fn a_server_of_another_user_is_never_used() {
    if !as_root() {
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "odnu-e2e-theirs-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    let theirs = dir.join("theirs");
    let mine = dir.join("mine");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::create_dir_all(&mine).unwrap();
    std::os::unix::fs::chown(&dir, Some(NOBODY), Some(NOBODY)).unwrap();
    std::os::unix::fs::chown(&theirs, Some(NOBODY), Some(NOBODY)).unwrap();
    let odnu = |home: &std::path::Path| {
        let mut c = Command::new(BIN);
        c.env("ODNU_RUNTIME_DIR", home)
            .env("ODNU_STATE_DIR", home.join("state"))
            .env("ODNU_CONFIG", home.join("config.toml"))
            .env_remove("ODNU_SOCKET")
            .env_remove("ODNU_TERMINAL_ID")
            .current_dir(home);
        c
    };
    let as_nobody = |args: &[&str]| {
        odnu(&theirs)
            .uid(NOBODY)
            .gid(NOBODY)
            .args(args)
            .output()
            .unwrap()
    };
    let started = as_nobody(&["server", "start"]);
    assert!(
        started.status.success(),
        "{}",
        String::from_utf8_lossy(&started.stderr)
    );
    // Pointed at it, root refuses to use it and starts nothing in its place.
    let out = odnu(&mine)
        .env("ODNU_SOCKET", theirs.join("default.sock"))
        .args(["ls"])
        .output()
        .unwrap();
    let _ = as_nobody(&["server", "stop", "--kill"]);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(err.contains("belongs to uid 65534, another user"), "{err}");
}

/// The server's resident memory, in KiB.
fn server_rss_kib(s: &Server) -> u64 {
    ps(server_pid(s), "rss").parse().unwrap()
}

#[test]
fn a_huge_osc_cannot_make_the_server_hold_it() {
    let s = Server::start("");
    let before = server_rss_kib(&s);
    // A title of 32 MB, then text and a title that fits.
    let script = "import sys, time\n\
        out = sys.stdout\n\
        out.write('\\x1b]0;')\n\
        for _ in range(512): out.write('x' * 65536)\n\
        out.write('\\x07after\\x1b]0;fits\\x07')\n\
        out.flush()\n\
        time.sleep(60)\n";
    let id = first_field(&s.ok(&["run", "--bg", "--", "python3", "-c", script]));
    s.eventually("text after it", Duration::from_secs(30), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("after")).then_some(text)
    });
    let text = s.ok(&["read", &id]);
    assert!(!text.contains("xxx"), "{text}");
    assert_eq!(s.get(&id)["title"], "fits");
    let grew = server_rss_kib(&s).saturating_sub(before);
    assert!(grew < 16 * 1024, "the server grew by {grew} KiB");
}

#[test]
fn an_agent_started_with_a_worktree_works_in_a_checkout_of_its_own() {
    let s = Server::start("");
    let repo = s.repo("app");
    let base = std::fs::canonicalize(&s.dir).unwrap();
    let checkout = base.join("app");
    let git = |dir: &Path, args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let head = git(&repo, &["rev-parse", "--short", "HEAD"]);
    std::fs::write(repo.join("README.md"), "hello, not committed\n").unwrap();
    let run = |args: &[&str]| -> (String, String) {
        let mut all = vec!["run", "--bg", "--cwd", repo.to_str().unwrap()];
        all.extend_from_slice(args);
        let out = s.cli(&all);
        assert!(
            out.status.success(),
            "odnu {all:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            first_field(&String::from_utf8_lossy(&out.stdout)),
            String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
        )
    };
    let alpha_wt = base.join("app.worktrees/alpha");
    let (alpha, said) = run(&["--name", "alpha", "--worktree", "--", "sh", FAKE]);
    assert_eq!(
        said,
        format!(
            "alpha {alpha} works in a worktree of its own: {}, on the new branch odnu/alpha from {head}. What isn't committed in {} isn't in it.",
            alpha_wt.display(),
            checkout.display()
        )
    );
    let t = s.get(&alpha);
    assert_eq!(t["cwd"], json!(alpha_wt.display().to_string()));
    assert_eq!(
        t["worktree"],
        json!({
            "path": alpha_wt.display().to_string(),
            "branch": "odnu/alpha",
            "repo": checkout.display().to_string(),
        })
    );
    assert_eq!(
        std::fs::read_to_string(alpha_wt.join("README.md")).unwrap(),
        "hello\n",
        "the commit, not what wasn't committed"
    );
    // Its turn is its own, recorded in its worktree; the checkout is left as it was.
    s.ok(&["send", &alpha, "add the parser"]);
    let turn = s.settled_turn(&alpha, 1);
    let files: Vec<&str> = turn["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(files, ["NOTES.fake.md", "fake-out/1.txt"]);
    assert!(alpha_wt.join("NOTES.fake.md").exists());
    assert!(!repo.join("NOTES.fake.md").exists());
    assert_eq!(git(&repo, &["status", "--porcelain"]), "M README.md");
    // Agents by name in the checkout: the second hears of the first. The agents in
    // worktrees and a shell there don't count.
    let bin = s.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let claude = bin.join("claude");
    std::fs::copy(FAKE, &claude).unwrap();
    let mut perms = std::fs::metadata(&claude).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(&claude, perms).unwrap();
    let claude = claude.to_str().unwrap();
    let (beta, said) = run(&["--name", "beta", "--worktree", "--", "sh", FAKE]);
    assert!(
        said.starts_with(&format!("beta {beta} works in a worktree of its own: ")),
        "{said}"
    );
    let (shell, said) = run(&["--", "sh"]);
    assert_eq!(said, "");
    let (first, said) = run(&["--", "sh", "-c", &format!("exec {claude}")]);
    assert_eq!(
        said, "",
        "sh -c isn't an agent by name, so nothing was looked for"
    );
    // Killed, it doesn't count any more, even before its exit is heard.
    s.ok(&["kill", &first]);
    let (first, said) = run(&["--", claude]);
    assert_eq!(said, "");
    let (second, said) = run(&["--", claude]);
    assert_eq!(
        said,
        format!(
            "claude {first} works in this checkout too: what one changes shows in the other's turns, and an undo can take back the other's work. odnu run --worktree gives each agent a checkout of its own."
        )
    );
    // alpha's worktree again, by name: found as it is, with alpha working there.
    let (third, said) = run(&["--worktree=alpha", "--", claude]);
    assert_eq!(
        said,
        format!(
            "claude-3 {third} works in a worktree made before: {}, on the branch odnu/alpha.\nalpha {alpha} works in this worktree too: what one changes shows in the other's turns, and an undo can take back the other's work. --worktree=NAME with a name of its own gives it a checkout of its own.",
            alpha_wt.display()
        )
    );
    assert!(alpha_wt.join("NOTES.fake.md").exists(), "used as it is");
    for id in [&second, &third, &shell] {
        s.ok(&["rm", "--force", id]);
    }
    // Refused: outside a repository, and a folder of that name that is something else.
    let out = s.cli(&["run", "--bg", "--worktree", "--", "sh", FAKE]);
    assert!(!out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!(
            "odnu: worktree: {} is not in a git repository",
            base.display()
        )
    );
    std::fs::create_dir_all(base.join("app.worktrees/stray")).unwrap();
    let out = s.cli(&[
        "run",
        "--bg",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree=stray",
        "--",
        "sh",
        FAKE,
    ]);
    assert!(!out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        format!(
            "odnu: worktree: {} is there already, and isn't a worktree of {}",
            base.join("app.worktrees/stray").display(),
            checkout.display()
        )
    );
    // Kept through a server restart.
    s.ok(&["server", "stop"]);
    s.ok(&["server", "start"]);
    assert_eq!(s.get(&beta)["worktree"]["branch"], "odnu/beta");
    // Removing its terminal leaves it, with work not committed, and says why and how
    // to remove it.
    let out = s.ok(&["rm", "--force", &alpha]);
    assert_eq!(
        out.lines().skip(1).collect::<Vec<_>>(),
        [
            format!(
                "Its worktree stays, with all it changed, on the branch odnu/alpha (it has changes not committed): {}",
                alpha_wt.display()
            ),
            format!(
                "Once you have what you want from it: git -C {} worktree remove .",
                alpha_wt.display()
            ),
        ]
    );
    assert!(alpha_wt.join("NOTES.fake.md").exists());
}

#[test]
fn the_tui_merges_the_worktree_of_the_terminal_on_screen_and_of_a_card_on_the_board() {
    let s = Server::start("");
    let repo = s.repo("app");
    let git = |dir: &std::path::Path, args: &[&str]| -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    git(&repo, &["config", "user.name", "Me"]);
    git(&repo, &["config", "user.email", "me@example.com"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    let branch = git(&repo, &["symbolic-ref", "--short", "HEAD"]);
    let inner = |args: &[&str]| {
        let mut all = vec!["--session", "inner"];
        all.extend_from_slice(args);
        s.ok(&all)
    };
    let agent = first_field(&inner(&[
        "run",
        "--bg",
        "--name",
        "agent",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree",
        "--",
        "sh",
        "-c",
        "echo one > one.txt && git add one.txt && git commit -qm one; exec sleep 600",
    ]));
    let plain = first_field(&inner(&[
        "run", "--bg", "--name", "plain", "--", "sleep", "600",
    ]));
    let wt = s.dir.join("app.worktrees/agent");
    s.eventually("its work", Duration::from_secs(5), || {
        let log = git(&wt, &["log", "-1", "--format=%s"]);
        (log != "one").then_some(log)
    });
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
    let screen_has = |what: &str| {
        s.eventually(what, Duration::from_secs(6), || {
            let text = s.ok(&["read", &tui]);
            (!text.contains(what)).then_some(text)
        });
    };
    let prefixed = |key: &str| {
        s.ok(&["keys", &tui, "ctrl-b"]);
        s.ok(&["send", &tui, "--no-enter", key]);
    };
    screen_has("plain");
    // The agent on screen, Ctrl-b M merges its worktree into the branch it came from.
    prefixed("1");
    prefixed("M");
    screen_has(&format!("odnu/agent merged into {branch} as "));
    screen_has(": 1 file");
    assert_eq!(
        std::fs::read_to_string(repo.join("one.txt")).unwrap(),
        "one\n"
    );
    // Again, with nothing new: it says so, and nothing changes.
    let head = git(&repo, &["rev-parse", "HEAD"]);
    prefixed("M");
    screen_has("nothing to merge");
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    // A terminal with no worktree of its own has nothing to merge.
    prefixed("2");
    prefixed("M");
    screen_has(&format!("plain {plain} works in no worktree of its own"));
    // On the board, M merges the picked card's: what it left uncommitted too.
    std::fs::write(wt.join("two.txt"), "two\n").unwrap();
    prefixed("1");
    prefixed("b");
    screen_has("M merge");
    s.ok(&["send", &tui, "--no-enter", "M"]);
    screen_has("1 file, with what it hadn't committed");
    assert_eq!(
        std::fs::read_to_string(repo.join("two.txt")).unwrap(),
        "two\n"
    );
    assert_eq!(
        git(&repo, &["rev-list", "--count", &format!("{head}..HEAD")]),
        "1"
    );
    let got: Value = serde_json::from_str(&inner(&["get", &agent])).unwrap();
    assert_eq!(got["worktree"]["merged"], git(&wt, &["rev-parse", "HEAD"]));
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_worktree_shows_in_its_panes_title() {
    let s = Server::start("");
    let repo = s.repo("app");
    let id = first_field(&s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "gamma",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree",
        "--",
        "sh",
        FAKE,
    ]));
    let tui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "24x110",
        "--",
        BIN,
        "--session",
        "inner",
        "ui",
    ]));
    s.eventually("the branch in the title", Duration::from_secs(6), || {
        let text = s.ok(&["read", &tui]);
        (!text
            .lines()
            .any(|l| l.contains(&format!("│ gamma {id} · ")) && l.contains(" · odnu/gamma")))
        .then_some(text)
    });
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_reviewer_in_a_worktree_checks_each_turn_in_a_copy_of_its_own() {
    let s = Server::start("");
    let repo = s.repo("app");
    std::fs::write(repo.join(".gitignore"), "target/\n").unwrap();
    for args in [
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-qm",
            "ignore target",
        ],
    ] {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}");
    }
    let copy = std::fs::canonicalize(&s.dir)
        .unwrap()
        .join("app.worktrees/rev");
    let rev = reviewer_agent_with(
        &s,
        "rev",
        &repo,
        &[("FAKE_REVIEWER_MODE", "check")],
        &["--worktree"],
    );
    let alpha = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "alpha",
        "--cwd",
        repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    let noted = |n: usize| {
        s.eventually("the reviewer's note", Duration::from_secs(15), || {
            let notes = notes_of(&s, &alpha);
            (notes.get(n - 1).is_none_or(|x| x.is_empty())).then(|| format!("{notes:?}"))
        });
        notes_of(&s, &alpha)[n - 1].clone()
    };
    let rev_said = |text: &str| vec![(format!("rev {rev}"), "ok".to_string(), text.to_string())];
    // Each turn is checked in its copy, with the files as that turn left them: what
    // its checks wrote last time is gone, its build output stays.
    s.ok(&["send", &alpha, "add the parser"]);
    assert_eq!(
        noted(1),
        rev_said(
            "checked in my folder: 1 notes, fake-out: 1.txt, check.log gone, target/built gone"
        )
    );
    s.ok(&["send", &alpha, "write the docs"]);
    assert_eq!(
        noted(2),
        rev_said(
            "checked in my folder: 2 notes, fake-out: 1.txt 2.txt, check.log gone, target/built there"
        )
    );
    s.settled_turn(&rev, 2);
    let mine = s.turns(&[&rev]);
    let input = mine[1]["input"].as_str().unwrap();
    assert!(
        input.contains(&format!(
            "Your own folder, {}, holds the files as turn 2 left them: read them there, and rerun there the checks that matter",
            copy.display()
        )),
        "{input}"
    );
    // What its checks wrote there is kept, with a word why, not flagged; and the copy
    // isn't counted as a change between its turns.
    assert_eq!(mine[0]["review"], "kept");
    assert_eq!(mine[0]["files"][0]["path"], "check.log");
    assert_eq!(
        notes_of(&s, &rev)[0],
        vec![(
            "odnu".to_string(),
            String::new(),
            "Files changed in the reviewer's own copy, which Odnu refreshes for each task: kept, as nothing there is anyone else's work.".to_string()
        )]
    );
    assert_eq!(mine[1]["gap"], json!(false), "{}", mine[1]);
    // The worker's checkout has none of it.
    assert!(!repo.join("check.log").exists() && !repo.join("target").exists());
    // Its worktree holds copies of others' turns: nothing of its own to merge.
    let merge = s.cli(&["merge", &rev]);
    assert!(!merge.status.success());
    assert!(
        String::from_utf8_lossy(&merge.stderr).contains("is the reviewer"),
        "{}",
        String::from_utf8_lossy(&merge.stderr)
    );
    // Another agent working in its folder: no copy then, and the task says so.
    let beta = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "beta",
        "--cwd",
        repo.to_str().unwrap(),
        "--worktree=rev",
        "--",
        "sh",
        FAKE,
    ]));
    s.eventually("beta ready", Duration::from_secs(5), || {
        let t = s.get(&beta);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    s.ok(&["send", &alpha, "add the tests"]);
    assert_eq!(
        noted(3),
        rev_said(
            "checked in my folder: 2 notes, fake-out: 1.txt 2.txt, check.log there, target/built there"
        )
    );
    s.settled_turn(&rev, 3);
    let input = s.turns(&[&rev])[2]["input"].as_str().unwrap().to_string();
    assert!(
        input.contains(&format!(
            "Odnu couldn't put turn 3's files in your own folder (beta {beta} works there too), so don't trust checks run there."
        )),
        "{input}"
    );
}

/// A file a test runs: written, and made runnable.
fn script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(path, perms).unwrap();
}

/// A stand-in Claude Code that writes down how it was started, then acts as the
/// stand-in agent; and a stand-in Termaxa of this version.
fn claude_and_termaxa(bin: &Path, args: &Path, version: Option<&str>) {
    std::fs::create_dir_all(bin).unwrap();
    script(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {0}.part && mv {0}.part {0}\nexec sh {FAKE}\n",
            args.display()
        ),
    );
    let termaxa = bin.join("termaxa");
    match version {
        Some(v) => script(&termaxa, &format!("#!/bin/sh\necho 'termaxa {v}'\n")),
        None => {
            let _ = std::fs::remove_file(&termaxa);
        }
    }
}

/// The lines a stand-in Claude Code was started with, once it has been. It writes
/// them aside and moves them into place, so they are all there once the file is.
fn started_with(s: &Server, args: &Path) -> Vec<String> {
    s.eventually("the stand-in Claude Code", Duration::from_secs(10), || {
        (!args.exists()).then(|| "not started".to_string())
    });
    std::fs::read_to_string(args)
        .unwrap()
        .lines()
        .map(String::from)
        .collect()
}

#[test]
fn termaxa_watches_the_claude_code_odnu_starts_once_it_is_on_and_not_otherwise() {
    let s = Server::start("");
    let bin = s.dir.join("bin");
    let args = s.dir.join("claude-args");
    claude_and_termaxa(&bin, &args, Some("0.26.2"));
    let conf = s.dir.join("claude-config");
    std::fs::create_dir_all(&conf).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let odnu = |a: &[&str]| -> (String, String) {
        let out = s
            .cmd()
            .env("PATH", &path)
            .env("CLAUDE_CONFIG_DIR", &conf)
            .args(a)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "odnu {a:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
        )
    };
    let claude = bin.join("claude");
    let claude = claude.to_str().unwrap();
    let dir = s.dir.to_str().unwrap();
    let start = |more: &[&str]| -> (Vec<String>, String, String) {
        let _ = std::fs::remove_file(&args);
        let mut a = vec!["run", "--bg", "--cwd", dir, "--", claude];
        a.extend_from_slice(more);
        let (out, said) = odnu(&a);
        (started_with(&s, &args), said, first_field(&out))
    };
    let settings = s.dir.join("state/termaxa/claude-settings.json");
    let settings_arg = settings.display().to_string();
    let lines = |out: String| out.lines().map(String::from).collect::<Vec<_>>();
    assert_eq!(
        lines(odnu(&["termaxa"]).0),
        [
            format!("Termaxa 0.26.2 is installed: {}/termaxa", bin.display()),
            "Its Claude Code plugin isn't on here.".to_string(),
            "Odnu hasn't asked yet: it asks the first time it starts Claude Code where you can answer. `odnu termaxa on` watches now.".to_string(),
        ]
    );
    // Not asked (no terminal here to answer): started as it is.
    let (argv, said, _) = start(&["--resume"]);
    assert_eq!((argv, said.as_str()), (vec!["--resume".to_string()], ""));
    assert_eq!(
        lines(odnu(&["termaxa", "on"]).0)[2],
        "Odnu watches the Claude Code sessions it starts. `odnu termaxa off` stops that."
    );
    let kept: Value =
        serde_json::from_str(&std::fs::read_to_string(s.dir.join("state/termaxa.json")).unwrap())
            .unwrap();
    assert_eq!(kept["watch"], true);
    // On: the plugin's hooks, with this termaxa, for this session alone.
    let (argv, said, _) = start(&["--resume"]);
    assert_eq!(argv, ["--settings", &settings_arg, "--resume"]);
    assert_eq!(said, "");
    let hooks: Value = serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    let command = format!("{}/termaxa hook --plugin", bin.display());
    assert_eq!(
        hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"],
        json!(command)
    );
    assert_eq!(
        hooks["hooks"]["PreToolUse"][0]["matcher"],
        "Bash|PowerShell"
    );
    assert_eq!(
        hooks["hooks"]["PreToolUse"][1]["hooks"][0]["onFailure"],
        "block"
    );
    assert_eq!(
        hooks["hooks"]["PostToolUse"][1]["hooks"][0]["command"],
        json!(command)
    );
    // Settings of its own, which Odnu's would replace: said, and left alone.
    let (argv, said, _) = start(&["--settings", "mine.json"]);
    assert_eq!(argv, ["--settings", "mine.json"]);
    assert_eq!(
        said,
        "Termaxa isn't watching this session: it was given settings of its own (--settings), which Odnu's would replace. `odnu termaxa` says more."
    );
    // One of its commands: nothing to watch, nothing said.
    let (argv, said, _) = start(&["update"]);
    assert_eq!((argv, said.as_str()), (vec!["update".to_string()], ""));
    // The plugin on: its own hooks watch, and Odnu adds none.
    std::fs::write(
        conf.join("settings.json"),
        r#"{"enabledPlugins": {"termaxa@termaxa": true}}"#,
    )
    .unwrap();
    assert_eq!(
        lines(odnu(&["termaxa"]).0)[1],
        "Its Claude Code plugin is on here: it watches every Claude Code session itself."
    );
    let (argv, said, _) = start(&["--resume"]);
    assert_eq!((argv, said.as_str()), (vec!["--resume".to_string()], ""));
    std::fs::remove_file(conf.join("settings.json")).unwrap();
    // Too old a termaxa, and none: said, and nothing that would refuse every command.
    claude_and_termaxa(&bin, &args, Some("0.22.0"));
    let (argv, said, _) = start(&["--resume"]);
    assert_eq!(argv, ["--resume"]);
    assert_eq!(
        said,
        "Termaxa isn't watching this session: termaxa 0.22.0 is older than 0.23.0, the first whose hook can watch. `odnu termaxa` says more."
    );
    claude_and_termaxa(&bin, &args, None);
    let (argv, said, _) = start(&["--resume"]);
    assert_eq!(argv, ["--resume"]);
    assert_eq!(
        said,
        "Termaxa isn't watching this session: termaxa isn't on its PATH. `odnu termaxa` says more."
    );
    // Started again once watching is off: without the hooks.
    claude_and_termaxa(&bin, &args, Some("0.26.2"));
    let (argv, _, id) = start(&["--resume"]);
    assert_eq!(argv, ["--settings", &settings_arg, "--resume"]);
    assert_eq!(
        lines(odnu(&["termaxa", "off"]).0)[2],
        "Odnu doesn't watch the Claude Code sessions it starts. `odnu termaxa on` does."
    );
    std::fs::remove_file(&args).unwrap();
    odnu(&["restart", &id]);
    assert_eq!(started_with(&s, &args), ["--resume"]);
}

#[test]
fn termaxa_isnt_added_where_the_projects_own_hook_runs_it() {
    let s = Server::start("");
    let bin = s.dir.join("bin");
    let args = s.dir.join("claude-args");
    claude_and_termaxa(&bin, &args, Some("0.26.2"));
    let conf = s.dir.join("claude-config");
    std::fs::create_dir_all(&conf).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // Projects as `termaxa init --claude-code` leaves them: their settings run
    // `termaxa hook`, as SynCircles' do. One has it from the start, one gets it later.
    let (project, later) = (s.dir.join("project"), s.dir.join("later"));
    let init = |dir: &Path| -> PathBuf {
        let hook = json!([{"type": "command", "command": "termaxa hook"}]);
        let groups = json!([{"matcher": "Bash", "hooks": hook},
            {"matcher": "Write|Edit|MultiEdit|NotebookEdit", "hooks": hook}]);
        let file = dir.join(".claude/settings.json");
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(
            &file,
            json!({"hooks": {"PreToolUse": groups, "PostToolUse": groups}}).to_string(),
        )
        .unwrap();
        file
    };
    let file = init(&project);
    std::fs::create_dir_all(&later).unwrap();
    // Before any answer, the status names the project's hook, and Odnu still asks there:
    // the answer covers every session it starts.
    let mut rpc = Rpc::connect(&s);
    let env = json!({"PATH": path, "CLAUDE_CONFIG_DIR": conf});
    let mut status =
        |dir: &Path| rpc.call("termaxa.status", json!({"cwd": dir, "env": env}))["result"].clone();
    let there = status(&project);
    assert_eq!(
        (&there["hook"], &there["offer"]),
        (&json!(file), &json!(true))
    );
    assert_eq!(status(&later)["hook"], Value::Null);
    let odnu = |dir: &Path, a: &[&str]| -> (String, String) {
        let out = s
            .cmd()
            .current_dir(dir)
            .env("PATH", &path)
            .env("CLAUDE_CONFIG_DIR", &conf)
            .args(a)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "odnu {a:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).trim_end().to_string(),
        )
    };
    let claude = bin.join("claude");
    let claude = claude.to_str().unwrap();
    let start = |dir: &Path| -> (Vec<String>, String, String) {
        let _ = std::fs::remove_file(&args);
        let (out, said) = odnu(
            dir,
            &[
                "run",
                "--bg",
                "--cwd",
                dir.to_str().unwrap(),
                "--",
                claude,
                "--resume",
            ],
        );
        (started_with(&s, &args), said, first_field(&out))
    };
    let lines = |dir: &Path| -> Vec<String> {
        odnu(dir, &["termaxa"])
            .0
            .lines()
            .map(String::from)
            .collect()
    };
    odnu(&later, &["termaxa", "on"]);
    assert_eq!(
        lines(&project)[2],
        format!(
            "Its hook is in {}: it watches every Claude Code session here itself.",
            file.display()
        )
    );
    // A session there: the project's hook watches it, and Odnu adds none, saying nothing.
    let (argv, said, _) = start(&project);
    assert_eq!((argv, said.as_str()), (vec!["--resume".to_string()], ""));
    // Elsewhere, Odnu's hooks; once that project runs its own, started again without.
    let settings = s.dir.join("state/termaxa/claude-settings.json");
    let (argv, _, id) = start(&later);
    assert_eq!(argv, ["--settings", settings.to_str().unwrap(), "--resume"]);
    assert_eq!(lines(&later).len(), 3, "{:?}", lines(&later));
    init(&later);
    std::fs::remove_file(&args).unwrap();
    odnu(&later, &["restart", &id]);
    assert_eq!(started_with(&s, &args), ["--resume"]);
}

/// The programs in examples/api, run against a real server with the stand-in agent,
/// as the API docs show them. They also hold `terminal.wait` to its word: after a wait
/// with `after_turn`, the turn is recorded and its files are there to read.
#[test]
fn the_api_examples_keep_and_undo_turns_and_say_when_an_agent_needs_you() {
    let s = Server::start("");
    let repo = s.repo("app");
    let python = |args: &[&str]| {
        let mut c = Command::new("python3");
        c.args(args)
            .current_dir(API_EXAMPLES)
            .env("ODNU_RUNTIME_DIR", &s.dir)
            .env("ODNU_STATE_DIR", s.dir.join("state"))
            .env("ODNU_CONFIG", s.dir.join("config.toml"))
            .env_remove("ODNU_SOCKET")
            .env_remove("ODNU_TERMINAL_ID")
            .env("FAKE_AGENT_STEP", "0.05")
            .env("PYTHONDONTWRITEBYTECODE", "1");
        c
    };
    // A program to its end, with a minute to get there: its exit code, and what it said.
    let run = |args: &[&str]| -> (i32, String) {
        let mut child = python(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = child.kill();
                panic!("python3 {args:?} took over a minute");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap_or(-1), said)
    };
    let id_in = |said: &str| -> String {
        let start = said.find("(t").expect(said) + 1;
        said[start..].split(')').next().unwrap().to_string()
    };
    let repo_dir = repo.to_str().unwrap();
    let agent = ["--", "sh", FAKE];

    // needs_you.py, watching from the start.
    let mut watcher = python(&["needs_you.py"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let (heard, out) = (heard.clone(), watcher.stdout.take().unwrap());
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                heard.lock().unwrap().push(line);
            }
        });
    }
    let hears = |what: &str| {
        s.eventually(
            &format!("needs_you.py: {what}"),
            Duration::from_secs(20),
            || {
                let lines = heard.lock().unwrap().clone();
                (!lines.iter().any(|l| l.contains(what))).then(|| format!("{lines:?}"))
            },
        );
    };
    hears("watching 0 terminal(s)");

    // A turn shown and kept, with its files known as soon as the wait ends.
    let (code, said) = run(&[
        &["run_and_review.py", repo_dir, "add a note", "--keep"],
        &agent[..],
    ]
    .concat());
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("+add a note"), "{said}");
    assert!(
        said.trim_end()
            .ends_with("kept: turn 1, NOTES.fake.md, fake-out/1.txt"),
        "{said}"
    );
    let first = id_in(&said);
    hears(&format!("({first}) needs you, done: Finished: add a note"));
    hears(&format!("({first}) has a turn to review"));

    // The next turn undone: the files are as the first left them.
    let (code, said) = run(&[
        &["run_and_review.py", repo_dir, "another note", "--undo"],
        &agent[..],
    ]
    .concat());
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("undone: turn 1, "), "{said}");
    let read = |f: &str| std::fs::read_to_string(repo.join(f)).unwrap();
    assert_eq!(read("NOTES.fake.md"), "- add a note\n");
    assert_eq!(read("fake-out/1.txt"), "add a note\n");

    // The seven lines, as the docs show them.
    let (code, said) = run(&[&["seven_lines.py", repo_dir, "seven lines"], &agent[1..]].concat());
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("+seven lines"), "{said}");
    assert_eq!(read("fake-out/1.txt"), "seven lines\n");

    // An agent that stops to ask: run_and_review.py says so, and so does needs_you.py.
    let (code, said) = run(&[
        &["run_and_review.py", repo_dir, "delete the build", "--keep"],
        &agent[..],
    ]
    .concat());
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("needs you: Allow deleting build/?"), "{said}");
    hears(&format!(
        "({}) needs you, blocked: Allow deleting build/?",
        id_in(&said)
    ));

    // The client also reaches the server through `odnu connect`.
    let script = format!(
        "from odnu_client import Odnu; print(Odnu(command=[{BIN:?}, 'connect']).call('hello')['protocol'])"
    );
    let (code, said) = run(&["-c", &script]);
    assert_eq!((code, said.trim()), (0, "1"));

    let _ = watcher.kill();
    let _ = watcher.wait();
}

/// A stand-in Claude Code that writes down how it was started, and is done.
fn quick_claude(bin: &Path, args: &Path) {
    script(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {0}.part && mv {0}.part {0}\n",
            args.display()
        ),
    );
}

#[test]
fn termaxa_is_offered_once_where_someone_can_answer() {
    let s = Server::start("");
    let bin = s.dir.join("bin");
    let args = s.dir.join("claude-args");
    claude_and_termaxa(&bin, &args, Some("0.26.2"));
    quick_claude(&bin, &args);
    // A stand-in agent that runs what it is told to in a shell.
    script(&bin.join("codex"), "#!/bin/sh\nexec sh \"$@\"\n");
    let conf = s.dir.join("claude-config");
    std::fs::create_dir_all(&conf).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    // `odnu run` in a terminal of its own, where someone can answer: in a shell, or in
    // an agent; started in the background with `--bg`, or waited for.
    let asker = |s: &Server, path: &str, name: &str, bg: bool, shell: &str| -> String {
        let bin = path.split(':').next().unwrap();
        let run = match bg {
            true => format!(
                "{BIN} run --bg --cwd {} -- {bin}/claude --resume",
                s.dir.display()
            ),
            false => format!(
                "{BIN} run --cwd {} -- {bin}/claude --resume | cat",
                s.dir.display()
            ),
        };
        let inner = format!("{run}; echo asked-done; sleep 60");
        let out = s
            .cmd()
            .env("PATH", path)
            .env("CLAUDE_CONFIG_DIR", &conf)
            .args([
                "run", "--bg", "--name", name, "--size", "30x100", "--", shell, "-c", &inner,
            ])
            .output()
            .unwrap();
        assert!(out.status.success());
        first_field(&String::from_utf8_lossy(&out.stdout))
    };
    let screen_has = |s: &Server, id: &str, text: &str| {
        s.eventually(text, Duration::from_secs(10), || {
            let screen = s.ok(&["read", id]);
            (!screen.contains(text)).then_some(screen)
        });
        s.ok(&["read", id])
    };
    // Not asked for a session started in the background, or from inside an agent's
    // terminal, where the agent could answer for the person.
    let codex = bin.join("codex").display().to_string();
    for (name, bg, shell) in [("bg", true, "sh"), ("in-agent", false, codex.as_str())] {
        let quiet = asker(&s, &path, name, bg, shell);
        let screen = screen_has(&s, &quiet, "asked-done");
        assert!(!screen.contains("Watch with Termaxa?"), "{name}: {screen}");
        assert_eq!(started_with(&s, &args), ["--resume"], "{name}");
        std::fs::remove_file(&args).unwrap();
    }
    // Nor with no terminal to answer at, the program waited for.
    let out = s
        .cmd()
        .env("PATH", &path)
        .env("CLAUDE_CONFIG_DIR", &conf)
        .args(["run", "--cwd", s.dir.to_str().unwrap(), "--"])
        .arg(bin.join("claude"))
        .arg("--resume")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        out.status.success() && !said.contains("Watch with Termaxa?"),
        "{said}"
    );
    assert_eq!(started_with(&s, &args), ["--resume"]);
    std::fs::remove_file(&args).unwrap();
    assert!(!s.dir.join("state/termaxa.json").exists());
    let first = asker(&s, &path, "first", false, "sh");
    let screen = screen_has(&s, &first, "Watch with Termaxa? [y/n]");
    assert!(screen.contains(
        "Termaxa 0.26.2 is installed, and can watch the Claude Code sessions Odnu starts."
    ));
    assert!(screen.contains("Yes watches from this session on."));
    assert!(
        screen.contains("Not now: Odnu doesn't ask again, and `odnu termaxa on` watches later.")
    );
    // No answer (the input ends): nothing kept, and asked again next time.
    s.ok(&["keys", &first, "ctrl-d"]);
    screen_has(&s, &first, "asked-done");
    assert_eq!(started_with(&s, &args), ["--resume"]);
    assert!(!s.dir.join("state/termaxa.json").exists());
    std::fs::remove_file(&args).unwrap();
    let second = asker(&s, &path, "second", false, "sh");
    screen_has(&s, &second, "Watch with Termaxa? [y/n]");
    s.ok(&["send", &second, "maybe"]);
    screen_has(&s, &second, "Type y or n.");
    s.ok(&["send", &second, "n"]);
    let screen = screen_has(&s, &second, "asked-done");
    assert!(screen.contains("Not now: Odnu won't ask again. `odnu termaxa on` watches later."));
    assert_eq!(started_with(&s, &args), ["--resume"]);
    // Asked once.
    std::fs::remove_file(&args).unwrap();
    let third = asker(&s, &path, "third", false, "sh");
    let screen = screen_has(&s, &third, "asked-done");
    assert!(!screen.contains("Watch with Termaxa?"), "{screen}");
    assert_eq!(started_with(&s, &args), ["--resume"]);

    // Yes, with no Termaxa yet: installed with Homebrew first, then watching.
    let s = Server::start("");
    let bin = s.dir.join("bin");
    let tools = s.dir.join("installed");
    std::fs::create_dir_all(&tools).unwrap();
    let args = s.dir.join("claude-args");
    claude_and_termaxa(&bin, &args, None);
    quick_claude(&bin, &args);
    script(
        &bin.join("brew"),
        &format!(
            "#!/bin/sh\n[ \"$*\" = 'install termaxa/tap/termaxa' ] || exit 1\nprintf '#!/bin/sh\\necho termaxa 0.26.2\\n' > {t}/termaxa\nchmod +x {t}/termaxa\necho 'brewed termaxa'\n",
            t = tools.display()
        ),
    );
    let path = format!(
        "{}:{}:{}",
        bin.display(),
        tools.display(),
        std::env::var("PATH").unwrap()
    );
    let fourth = asker(&s, &path, "fourth", false, "sh");
    let screen = screen_has(&s, &fourth, "Watch with Termaxa? [y/n]");
    assert!(screen.contains("Termaxa can watch the Claude Code sessions Odnu starts."));
    assert!(screen.contains("Yes runs `brew install termaxa/tap/termaxa` first."));
    s.ok(&["send", &fourth, "y"]);
    let screen = screen_has(&s, &fourth, "asked-done");
    assert!(
        screen.contains("Running: brew install termaxa/tap/termaxa"),
        "{screen}"
    );
    assert!(screen.contains("brewed termaxa"));
    assert!(screen.contains(
        "Termaxa 0.26.2 watches this session, and each Claude Code session Odnu starts from now on."
    ));
    let settings = s.dir.join("state/termaxa/claude-settings.json");
    assert_eq!(
        started_with(&s, &args),
        ["--settings", &settings.display().to_string(), "--resume"]
    );
}

#[test]
fn the_config_decides_for_termaxa_and_odnu_wrap_gets_its_hooks_too() {
    let s = Server::start("[termaxa]\nwatch = true\n");
    let bin = s.dir.join("bin");
    let args = s.dir.join("claude-args");
    claude_and_termaxa(&bin, &args, Some("0.26.2"));
    let conf = s.dir.join("claude-config");
    std::fs::create_dir_all(&conf).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let odnu = |a: &[&str]| -> String {
        let out = s
            .cmd()
            .env("PATH", &path)
            .env("CLAUDE_CONFIG_DIR", &conf)
            .args(a)
            .output()
            .unwrap();
        assert!(out.status.success(), "odnu {a:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let watched = "Odnu watches the Claude Code sessions it starts: `watch = true` under [termaxa] in the config says so.";
    assert_eq!(odnu(&["termaxa"]).lines().nth(2), Some(watched));
    // An answer doesn't override the config.
    assert_eq!(odnu(&["termaxa", "off"]).lines().nth(2), Some(watched));
    // `odnu wrap`, in a pane standing in for tmux's: the same hooks.
    let claude = bin.join("claude");
    odnu(&[
        "run",
        "--bg",
        "--name",
        "pane",
        "--size",
        "20x90",
        "--",
        BIN,
        "--session",
        "inner",
        "wrap",
        "--",
        claude.to_str().unwrap(),
        "--resume",
    ]);
    let settings = s.dir.join("state/termaxa/claude-settings.json");
    assert_eq!(
        started_with(&s, &args),
        ["--settings", &settings.display().to_string(), "--resume"]
    );
    let _ = s.cli(&["--session", "inner", "server", "stop", "--kill"]);
}

#[test]
fn a_claude_code_turn_says_what_termaxa_did_with_its_calls() {
    let s = Server::start("");
    let repo = s.repo("app");
    std::fs::create_dir_all(repo.join("build")).unwrap();
    std::fs::write(repo.join("build/out.o"), "x").unwrap();
    let config = s.dir.join("claude-config");
    let record = s.dir.join("termaxa-record.jsonl");
    let bin = s.dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // `termaxa log --json` stands in as the record the stand-in Claude Code's hook
    // keeps; it notes the folder it was asked in.
    script(
        &bin.join("termaxa"),
        "#!/bin/sh\npwd > \"$FAKE_TERMAXA_RECORD.asked-in\"\n[ \"$1\" = log ] && exec cat \"$FAKE_TERMAXA_RECORD\"\necho 'termaxa 0.26.2'\n",
    );
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = s
        .cmd()
        .env("CLAUDE_CONFIG_DIR", &config)
        .env("FAKE_TERMAXA_RECORD", &record)
        .env("PATH", &path)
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
    // The review queue is open already: the verdicts, read after the turn's end, come
    // into it then.
    let tui = first_field(&s.ok(&["run", "--bg", "--size", "40x160", "--", BIN, "review"]));
    std::thread::sleep(Duration::from_millis(600));
    s.ok(&[
        "send",
        &id,
        "tidy up: `echo ok > a.txt` then `rm -rf build` then `chmod 777 a.txt` then `echo {} > .claude/settings.local.json` [write notes.txt: hi]",
        "--wait",
        "--timeout",
        "15",
    ]);
    // Read with the agent's log, once that has caught up.
    let mut turn = Value::Null;
    s.eventually(
        "Termaxa's verdicts on the turn",
        Duration::from_secs(10),
        || {
            let t = s.settled_turn(&id, 1);
            let calls = t["ran"].as_array().map_or(0, Vec::len);
            if t["termaxa"]["judged"] == 5 && calls == 5 {
                turn = t;
                return None;
            }
            Some(t.to_string())
        },
    );
    let g = &turn["termaxa"];
    assert_eq!(g["mode"], "watch");
    let verdicts: Vec<(&str, &str, bool)> = g["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["command"].as_str().unwrap(),
                c["decision"].as_str().unwrap(),
                c["enforced"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        verdicts,
        [
            ("rm -rf build", "deny", false),
            ("chmod 777 a.txt", "ask", false),
            ("echo {} > .claude/settings.local.json", "deny", true),
        ]
    );
    assert_eq!(g["calls"][2]["floor"], true);
    assert!(!repo.join(".claude").exists(), "refused, so not run");
    assert_eq!(
        std::fs::read_to_string(record.with_extension("jsonl.asked-in"))
            .unwrap()
            .trim(),
        repo.to_str().unwrap(),
        "asked in the project, with the program's environment"
    );
    // `odnu show` (what a reviewer reads), `odnu turns` and `odnu ran` say it too.
    let shown = s.ok(&["show", &id, "1"]);
    let summary = "Termaxa, watching: judged 5 · 1 refused · enforcement would have refused 1 and asked 1 · 1 copied first";
    assert!(
        shown.contains(&format!("## What Termaxa did with it\n{summary}\n")),
        "{shown}"
    );
    assert!(
        shown.contains("  ✗ refused by its floor: echo {} > .claude/settings.local.json\n    → Agent hook configuration is off limits"),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "  ◌ would refuse: rm -rf build\n    → matched rule `*rm -rf*`\n    → copied first: {} — 1 files (termaxa rollback b-",
            repo.join("build").display()
        )),
        "{shown}"
    );
    assert!(
        !shown.contains("theirs"),
        "another session's verdict: {shown}"
    );
    let listed = s.ok(&["turns", &id]);
    assert!(listed.contains(&format!("     {summary}\n")), "{listed}");
    assert!(
        listed.contains("       ◌ would ask: chmod 777 a.txt\n"),
        "{listed}"
    );
    let ran = s.ok(&["ran", &id, "1"]);
    assert!(ran.contains(&format!("{summary}\n")), "{ran}");
    // The review queue shows it under what the turn ran.
    s.eventually(
        "Termaxa in the review queue",
        Duration::from_secs(8),
        || {
            let text = s.ok(&["read", &tui]);
            (!(text.contains("Termaxa, watching: judged 5 · 1 refused")
                && text.contains("◌ would refuse: rm -rf build")))
            .then_some(text)
        },
    );
    s.ok(&["rm", &tui, "--force"]);

    // A turn that ran nothing Termaxa judges gets nothing from it, and a read of the
    // record that fails later (it's gone) keeps what was read before.
    std::fs::remove_file(&record).unwrap();
    s.ok(&["send", &id, "just think", "--wait", "--timeout", "10"]);
    let t2 = s.settled_turn(&id, 2);
    std::thread::sleep(Duration::from_millis(2500));
    let turns = s.turns(&[&id]);
    assert!(turns[1].get("termaxa").is_none(), "{t2}");
    assert_eq!(turns[0]["termaxa"], turn["termaxa"]);

    // Saved with the turn: the next server has it.
    s.ok(&["server", "stop"]);
    std::thread::sleep(Duration::from_millis(600));
    let again = s.ok(&["turns", &id]);
    assert!(again.contains(&format!("     {summary}\n")), "{again}");
    let _ = s.cli(&["server", "stop", "--kill"]);
}

#[test]
fn every_machine_in_the_config_is_listed_and_its_terminals_named_as_name_colon_id() {
    // The inner session stands in for another machine, reached through a command, and
    // here is this machine itself, as a config shared between machines would list it.
    let s = Server::start(&format!(
        "[[machine]]\nname = \"box\"\nvia = \"{BIN} --session inner connect\"\n\n\
         [[machine]]\nname = \"gone\"\nvia = \"echo 'ssh: Could not resolve hostname gone' >&2; exit 255\"\n\n\
         [[machine]]\nname = \"here\"\nvia = \"{BIN} connect\"\n"
    ));
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "far",
        "--",
        "sleep",
        "600",
    ]);
    s.ok(&["run", "--bg", "--name", "near", "--", "sleep", "600"]);
    s.ok(&["run", "--bg", "--name", "a:b", "--", "sleep", "600"]);
    // Every machine's, in the config's order: one that doesn't answer says why, and
    // this machine's are listed once.
    let all = s.ok(&["ls", "--all"]);
    let rows: Vec<&str> = all.lines().collect();
    assert_eq!(rows.len(), 6, "{all}");
    assert!(rows[0].starts_with("ID     NAME"), "{all}");
    assert!(rows[1].starts_with("t1     near "), "{all}");
    assert!(rows[2].starts_with("t2     a:b "), "{all}");
    assert!(rows[3].starts_with("box:t1 far "), "{all}");
    assert_eq!(
        rows[4],
        "gone   can't reach it: ssh: Could not resolve hostname gone"
    );
    assert_eq!(rows[5], "here   this machine");
    // Without --all, only this machine's, as before.
    let here = s.ok(&["ls"]);
    assert!(
        here.lines().nth(1).unwrap().starts_with("t1    near "),
        "{here}"
    );
    assert!(!here.contains("far"), "{here}");
    // NAME:ID names a terminal there; any other id is this machine's.
    assert_eq!(s.get("box:t1")["name"], "far");
    assert_eq!(s.get("a:b")["name"], "a:b");
    // --machine uses that machine's server, and shows its ids as NAME:ID.
    let there = s.ok(&[
        "--machine",
        "box",
        "run",
        "--bg",
        "--name",
        "there",
        "--",
        "sh",
        "-c",
        "echo hello there; exec sleep 600",
    ]);
    assert_eq!(there, "box:t2\tthere\n");
    s.eventually("its output", Duration::from_secs(5), || {
        let text = s.ok(&["read", "box:t2"]);
        (!text.contains("hello there")).then_some(text)
    });
    let listed = s.ok(&["--machine", "box", "ls"]);
    assert!(listed.contains("\nbox:t2 there "), "{listed}");
    // As JSON, each of a machine's terminals says which; one not reached, on stderr.
    let out = s.cli(&["ls", "--all", "--json"]);
    assert!(out.status.success());
    let terms: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    let named: Vec<(String, String)> = terms
        .iter()
        .map(|t| {
            (
                t["machine"].as_str().unwrap_or("").to_string(),
                t["name"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(
        named,
        [
            ("".into(), "near".into()),
            ("".into(), "a:b".into()),
            ("box".into(), "far".into()),
            ("box".into(), "there".into())
        ]
    );
    // Their ids as everywhere else: NAME:ID.
    let ids: Vec<&str> = terms.iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["t1", "t2", "box:t1", "box:t2"]);
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "odnu: gone: can't reach it: ssh: Could not resolve hostname gone\n"
    );
    // The machines, and whether each answers.
    let out = s.cli(&["machines"]);
    assert_eq!(out.status.code(), Some(1), "one doesn't answer");
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        said,
        format!(
            "MACHINE ANSWERS\nbox     odnu {0}, 2 terminals\ngone    can't reach it: ssh: Could not resolve hostname gone\nhere    odnu {0}, this machine\n",
            env!("CARGO_PKG_VERSION")
        )
    );
    // A machine not in the config, and two servers named at once: refused.
    let out = s.cli(&["--machine", "lab", "ls"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("no machine named lab in "),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = s.cli(&["--via", "true", "get", "box:t1"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(
            "box:t1 is a terminal on the machine box, and --via or --machine names another server"
        ),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn every_machines_turns_are_listed_with_turns_all_as_name_colon_id() {
    let s = Server::start(&format!(
        "[[machine]]\nname = \"box\"\nvia = \"{BIN} --session inner connect\"\n\n\
         [[machine]]\nname = \"gone\"\nvia = \"echo 'ssh: Could not resolve hostname gone' >&2; exit 255\"\n\n\
         [[machine]]\nname = \"here\"\nvia = \"{BIN} connect\"\n"
    ));
    // One agent's turn there, and one here.
    let far_repo = s.repo("far-app");
    let far = first_field(&s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "far-agent",
        "--cwd",
        far_repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    let near_repo = s.repo("near-app");
    let near = first_field(&s.ok(&[
        "run",
        "--bg",
        "--name",
        "near-agent",
        "--cwd",
        near_repo.to_str().unwrap(),
        "--",
        "sh",
        FAKE,
    ]));
    std::thread::sleep(Duration::from_millis(400));
    let far_id = format!("box:{far}");
    s.ok(&[
        "send",
        &far_id,
        "add the parser",
        "--wait",
        "--timeout",
        "10",
    ]);
    s.ok(&["send", &near, "write docs", "--wait", "--timeout", "10"]);
    for id in [&far_id, &near] {
        s.eventually("its turn recorded", Duration::from_secs(10), || {
            let turns = s.turns(&[id]);
            let t = turns.first()?;
            (t["state"] != "finished" || t["review"] == "open").then(|| t.to_string())
        });
    }
    // Every turn, this machine's first, then each machine's, its terminals NAME:ID;
    // this machine, listed as here, once; and why one didn't answer.
    let out = s.cli(&["turns", "--all", "--json"]);
    assert!(out.status.success());
    let turns: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    let listed: Vec<(String, String, String)> = turns
        .iter()
        .map(|t| {
            (
                t["terminal"].as_str().unwrap().to_string(),
                t["name"].as_str().unwrap().to_string(),
                t["machine"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (near.clone(), "near-agent".into(), "".into()),
            (far_id.clone(), "far-agent".into(), "box".into())
        ]
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "odnu: gone: can't reach it: ssh: Could not resolve hostname gone\n"
    );
    let text = s.ok(&["turns", "--all"]);
    let rows: Vec<&str> = text.lines().filter(|l| !l.starts_with(' ')).collect();
    assert_eq!(rows.len(), 3, "{text}");
    assert!(
        rows[0].starts_with(&format!("{near:<6} near-agent ")),
        "{text}"
    );
    assert!(rows[1].starts_with("box:t1 far-agent "), "{text}");
    assert_eq!(
        rows[2],
        "gone   can't reach it: ssh: Could not resolve hostname gone"
    );
    // Without --all, this machine's waiting for review only; --machine, that one's.
    let waiting = s.turns(&[]);
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0]["terminal"], json!(near));
    let there = s.ok(&["--machine", "box", "turns", "--json"]);
    let there: Vec<Value> = serde_json::from_str(&there).unwrap();
    assert_eq!(
        (&there[0]["terminal"], &there[0]["machine"]),
        (&json!(far_id), &json!("box"))
    );
}

/// What `odnu events` (with `args`) prints, line by line, as it comes.
struct Following {
    child: std::process::Child,
    lines: Arc<Mutex<Vec<Value>>>,
}

impl Following {
    fn start(s: &Server, args: &[&str]) -> Following {
        let mut child = s
            .cmd()
            .arg("events")
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let lines = Arc::new(Mutex::new(Vec::new()));
        let keep = lines.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                keep.lock()
                    .unwrap()
                    .push(serde_json::from_str(&line).unwrap());
            }
        });
        Following { child, lines }
    }

    fn lines(&self) -> Vec<Value> {
        self.lines.lock().unwrap().clone()
    }

    /// The first line that `f` picks, once there is one.
    fn wait_for(&self, s: &Server, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let mut found = None;
        s.eventually(what, Duration::from_secs(10), || {
            found = self.lines().into_iter().find(&f);
            found.is_none().then(|| format!("{:?}", self.lines()))
        });
        found.unwrap()
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn every_machines_events_come_in_one_stream_their_ids_name_colon_id() {
    let s = Server::start(&format!(
        "[[machine]]\nname = \"box\"\nvia = \"{BIN} --session inner connect\"\n\n\
         [[machine]]\nname = \"gone\"\nvia = \"echo 'ssh: Could not resolve hostname gone' >&2; exit 255\"\n\n\
         [[machine]]\nname = \"here\"\nvia = \"{BIN} connect\"\n"
    ));
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "far",
        "--",
        "sleep",
        "600",
    ]);
    let near = first_field(&s.ok(&["run", "--bg", "--name", "near", "--", "sleep", "600"]));
    let f = Following::start(&s, &["--all"]);
    // This machine's first, as `odnu events` gives them.
    let first = f.wait_for(&s, "this machine's", |v| v["type"] == "snapshot");
    assert!(first.get("machine").is_none(), "{first}");
    assert_eq!(first["terminals"][0]["name"], "near");
    // Each other machine's as it answers, its ids NAME:ID, or why it doesn't.
    let boxed = f.wait_for(&s, "box's", |v| {
        v["type"] == "snapshot" && v["machine"] == "box"
    });
    assert_eq!(boxed["terminals"][0]["id"], "box:t1");
    assert_eq!(boxed["terminals"][0]["name"], "far");
    let gone = f.wait_for(&s, "gone's", |v| v["type"] == "down");
    assert_eq!(
        gone,
        json!({"type": "down", "machine": "gone", "why": "ssh: Could not resolve hostname gone"})
    );
    // What happens there comes as it happens, saying where.
    s.ok(&[
        "status", "box:t1", "--source", "ci", "blocked", "--kind", "question", "--msg", "Deploy?",
    ]);
    let there = f.wait_for(&s, "box:t1 blocked", |v| {
        v["terminal"]["id"] == "box:t1" && v["terminal"]["attention"]["reason"] == "blocked"
    });
    assert_eq!(
        (&there["type"], &there["machine"]),
        (&json!("updated"), &json!("box"))
    );
    // And here, once: this machine, listed as here, isn't followed twice.
    s.ok(&["status", &near, "--source", "ci", "done"]);
    f.wait_for(&s, "t1 done", |v| {
        v["terminal"]["id"] == json!(near) && v["terminal"]["attention"]["reason"] == "done"
    });
    std::thread::sleep(Duration::from_millis(500));
    let lines = f.lines();
    assert!(lines.iter().all(|v| v["machine"] != "here"), "{lines:?}");
    // Every event has the whole terminal in it, so one about its folder says done as well.
    let done = lines
        .iter()
        .filter(|v| v["terminal"]["attention"]["reason"] == "done")
        .filter(|v| v["changes"] == json!(["status"]))
        .count();
    assert_eq!(done, 1, "{lines:?}");
    assert_eq!(
        lines.iter().filter(|v| v["type"] == "down").count(),
        1,
        "{lines:?}"
    );
}

/// Every notification as a line in `notes`, with the machine its terminal is on.
const NOTES_MACHINES: &str = r#"
[notify]
desktop = false
command = ["sh", "-c", "printf '%s|%s|%s|%s|%s|%s\\n' \"$ODNU_REASON\" \"$ODNU_KIND\" \"$ODNU_ID\" \"$ODNU_MACHINE\" \"$ODNU_TITLE\" \"$ODNU_BODY\" >> \"$ODNU_RUNTIME_DIR/notes\""]
"#;

#[test]
fn a_terminal_on_another_machine_is_notified_on_this_one() {
    let s = Server::start("");
    // The other machine: a server of its own, with a config of its own.
    std::fs::write(s.dir.join("inner.toml"), "").unwrap();
    let out = s
        .cmd()
        .env("ODNU_CONFIG", s.dir.join("inner.toml"))
        .args(["--session", "inner", "server", "start"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let far = first_field(&s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "far",
        "--",
        "sleep",
        "600",
    ]));
    // It needs you already before this machine's server follows it.
    s.ok(&[
        "--session",
        "inner",
        "status",
        &far,
        "--source",
        "ci",
        "blocked",
        "--kind",
        "question",
        "--msg",
        "Deploy?",
    ]);
    // This machine's server, following box and, listed as here, itself.
    s.ok(&["server", "stop", "--kill"]);
    let machines = format!(
        "[[machine]]\nname = \"box\"\nvia = \"{BIN} --session inner connect\"\n\n\
         [[machine]]\nname = \"here\"\nvia = \"{BIN} connect\"\n"
    );
    std::fs::write(
        s.dir.join("config.toml"),
        format!("{NOTES_MACHINES}\n{machines}"),
    )
    .unwrap();
    s.ok(&["server", "start"]);
    s.eventually("box followed", Duration::from_secs(10), || {
        let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
        let want = json!({"box": "up", "here": "this machine"});
        (status["notify_machines"] != want).then(|| status.to_string())
    });
    // What needed you there already, it doesn't tell you of; what's new there, once.
    s.ok(&["label", &format!("box:{far}"), "seen=yes"]);
    s.settled_lines("notes", 0);
    s.ok(&[
        "status",
        &format!("box:{far}"),
        "--source",
        "ci",
        "blocked",
        "--kind",
        "permission",
        "--msg",
        "Push?",
    ]);
    assert_eq!(
        s.settled_lines("notes", 1),
        [format!(
            "blocked|permission|box:{far}|box|far in {} on box needs your permission|Push?",
            s.project()
        )]
    );
    // This machine's own, once: not again through here.
    let near = first_field(&s.ok(&["run", "--bg", "--name", "near", "--", "sleep", "600"]));
    s.ok(&[
        "status", &near, "--source", "ci", "error", "--msg", "It broke",
    ]);
    let notes = s.settled_lines("notes", 2);
    assert_eq!(
        notes[1],
        format!(
            "error||{near}||near in {} hit an error|It broke",
            s.project()
        )
    );

    // With `machines = false`, this machine's only.
    s.ok(&["server", "stop", "--kill"]);
    std::fs::write(
        s.dir.join("config.toml"),
        format!("{NOTES_MACHINES}machines = false\n\n{machines}"),
    )
    .unwrap();
    s.ok(&["server", "start"]);
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    assert_eq!(status["notify_machines"], json!({}));
    std::thread::sleep(Duration::from_millis(1500));
    s.ok(&[
        "status",
        &format!("box:{far}"),
        "--source",
        "ci",
        "error",
        "--msg",
        "Rollback failed",
    ]);
    s.settled_lines("notes", 2);
}

#[test]
fn the_tui_shows_every_machines_terminals_and_types_into_one_there() {
    // The TUI runs on the inner session; the outer one, where its own terminal is,
    // stands in for the machine box.
    let s = Server::start(&format!(
        "[[machine]]\nname = \"box\"\nvia = \"{BIN} connect\"\n"
    ));
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "near",
        "--",
        "sleep",
        "600",
    ]);
    let far = first_field(&s.ok(&["run", "--bg", "--name", "far", "--", "cat"]));
    assert_eq!(far, "t1");
    let tui = tui_on_inner(&s);
    let screen = || s.ok(&["read", &tui]);
    // This machine's terminal first, then box's, each marked with its machine.
    s.eventually("both machines", Duration::from_secs(8), || {
        let text = screen();
        let side: Vec<&str> = text
            .lines()
            .map(|l| l.split('│').next().unwrap_or(""))
            .collect();
        let near = side.iter().position(|l| l.contains("near"));
        let far = side.iter().position(|l| l.contains(" far "));
        (!(near.is_some()
            && far.is_some_and(|f| f > near.unwrap() && side[f + 1].contains("box · "))))
        .then_some(text)
    });
    // Picked (the second in the list), it shows in the pane, named box:t1, and what is
    // typed goes to it there.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "2"]);
    s.eventually("far in the pane", Duration::from_secs(5), || {
        let text = screen();
        let pane = right_of_sidebar(&text);
        (!pane.first().is_some_and(|h| h.contains("far box:t1"))).then_some(text)
    });
    s.ok(&["send", &tui, "hello from the tui"]);
    s.eventually("typed there", Duration::from_secs(5), || {
        let text = s.ok(&["read", &far]);
        (text.matches("hello from the tui").count() < 2).then_some(text)
    });
    // Ctrl-b c starts the new shell on box too, beside far.
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "c"]);
    s.eventually("a shell on box", Duration::from_secs(5), || {
        let list = s.ok(&["ls"]);
        (list.lines().count() < 4).then_some(list)
    });
    assert_eq!(
        s.ok(&["--session", "inner", "ls"]).lines().count(),
        2,
        "none here"
    );
    // box's server going away takes its terminals out of the list, and says so.
    s.ok(&["server", "stop"]);
    std::thread::sleep(Duration::from_millis(500));
    s.eventually("box gone", Duration::from_secs(8), || {
        let text = screen();
        (!(text.contains("box went away") && !text.contains(" far "))).then_some(text)
    });
    s.ok(&["keys", &tui, "ctrl-b"]);
    s.ok(&["send", &tui, "--no-enter", "d"]);
}

/// An agent started in a repository of its own, ready for tasks.
fn idle_agent(s: &Server) -> (String, PathBuf) {
    let repo = s.repo(&format!("app{}", rand_suffix()));
    let cwd = repo.to_str().unwrap().to_string();
    let id = first_field(&s.ok(&["run", "--bg", "--cwd", &cwd, "--", "sh", FAKE]));
    std::thread::sleep(Duration::from_millis(400));
    (id, repo)
}

/// Its turn `n`, once settled, after sending it a task.
fn take_turn(s: &Server, id: &str, task: &str, n: usize) -> Value {
    s.ok(&["send", id, task, "--wait", "--timeout", "10"]);
    s.settled_turn(id, n)
}

/// Wait until turn `n`'s latest verdict is `verdict`.
fn reviewed(s: &Server, id: &str, n: usize, verdict: &str) {
    s.eventually("the review", Duration::from_secs(10), || {
        let t = &s.turns(&[id])[n - 1];
        let last = t["notes"]
            .as_array()
            .and_then(|a| a.last())
            .map(|x| x["verdict"].clone());
        (last != Some(json!(verdict))).then(|| t.to_string())
    });
}

/// Each turn's review, who kept it, and the turn it waits behind.
fn kept_states(s: &Server, id: &str) -> Vec<(Value, bool, Value)> {
    s.turns(&[id])
        .iter()
        .map(|t| {
            (
                t["review"].clone(),
                t["auto_kept"] == true,
                t["after"]["turn"].clone(),
            )
        })
        .collect()
}

#[test]
fn with_no_review_coming_a_turn_keeps_itself_and_stays_a_command_from_undo() {
    let s = Server::start("[review]\nkeep = \"auto\"\n");
    let (id, repo) = idle_agent(&s);
    let t = take_turn(&s, &id, "add the parser", 1);
    assert_eq!(
        (t["review"].clone(), t["auto_kept"].clone()),
        (json!("kept"), json!(true)),
        "{t}"
    );
    // `odnu turns` lists it though nothing waits, and says Odnu kept it.
    let listed = s.ok(&["turns"]);
    assert!(listed.contains("auto-kept"), "{listed}");
    // Kept is no promise: it undoes as a waiting turn would.
    s.ok(&["undo", &id, "1"]);
    assert!(!repo.join("fake-out/1.txt").exists());
    assert_eq!(s.turns(&[&id])[0]["review"], "undone");
    // A ⚑ or ✗ later puts a turn Odnu kept back in the queue, for you.
    let t = take_turn(&s, &id, "add the lexer", 2);
    assert_eq!(t["review"], "kept");
    s.ok(&[
        "note",
        &id,
        "2",
        "--verdict",
        "problem",
        "the lexer drops tabs",
    ]);
    assert_eq!(
        kept_states(&s, &id)[1],
        (json!("unreviewed"), false, Value::Null)
    );
}

#[test]
fn the_review_keeps_what_it_finds_fine_and_holds_a_problem_and_what_follows() {
    let s = Server::start(&format!(
        "[review]\ncommand = [\"sh\", \"{FAKE_REVIEWER}\"]\nevery_turn = true\nkeep = \"auto\"\n"
    ));
    let (id, _repo) = idle_agent(&s);
    take_turn(&s, &id, "add the parser", 1);
    reviewed(&s, &id, 1, "ok");
    take_turn(&s, &id, "TODO add the lexer", 2);
    reviewed(&s, &id, 2, "problem");
    take_turn(&s, &id, "add the printer", 3);
    reviewed(&s, &id, 3, "ok");
    // Turn 3 is fine on its own, but it is built on turn 2: it waits, and says so.
    s.eventually(
        "turn 1 kept, 2 and 3 waiting",
        Duration::from_secs(10),
        || {
            let now = kept_states(&s, &id);
            let want = vec![
                (json!("kept"), true, Value::Null),
                (json!("unreviewed"), false, Value::Null),
                (json!("unreviewed"), false, json!(2)),
            ];
            (now != want).then(|| format!("{now:?}"))
        },
    );
    let name = s.turns(&[&id])[0]["name"].as_str().unwrap().to_string();
    let listed = s.ok(&["turns", &id]);
    assert!(
        listed.contains(&format!(
            "after {name} turn 2, ✗ a problem: this turn may be built on it"
        )),
        "{listed}"
    );
    // You keep turn 2 after all: turn 3, fine, keeps itself.
    s.ok(&["keep", &id, "2"]);
    s.eventually("all kept", Duration::from_secs(10), || {
        let now = kept_states(&s, &id);
        let want = vec![
            (json!("kept"), true, Value::Null),
            (json!("kept"), false, Value::Null),
            (json!("kept"), true, Value::Null),
        ];
        (now != want).then(|| format!("{now:?}"))
    });
}

#[test]
fn keep_fine_keeps_the_fine_turns_as_far_as_the_first_that_waits() {
    let s = Server::start(&format!(
        "[review]\ncommand = [\"sh\", \"{FAKE_REVIEWER}\"]\nevery_turn = true\nkeep = \"you\"\n"
    ));
    let (id, _repo) = idle_agent(&s);
    for (n, task, verdict) in [
        (1, "add the parser", "ok"),
        (2, "add the lexer", "ok"),
        (3, "TODO add the printer", "problem"),
        (4, "add the docs", "ok"),
    ] {
        take_turn(&s, &id, task, n);
        reviewed(&s, &id, n, verdict);
    }
    // With keep = "you", nothing keeps itself.
    let waiting: Vec<Value> = kept_states(&s, &id).into_iter().map(|k| k.0).collect();
    assert_eq!(waiting, vec![json!("unreviewed"); 4]);
    let name = s.turns(&[&id])[0]["name"].as_str().unwrap().to_string();
    let said = s.ok(&["keep", "--fine"]);
    assert!(
        said.contains(&format!(
            "kept 2 turns the review found fine: {name} turn 1, {name} turn 2"
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "waiting: {name} turn 3 (✗ a problem), and the turn after it"
        )),
        "{said}"
    );
    assert_eq!(
        kept_states(&s, &id),
        vec![
            (json!("kept"), false, Value::Null),
            (json!("kept"), false, Value::Null),
            (json!("unreviewed"), false, Value::Null),
            (json!("unreviewed"), false, json!(3)),
        ]
    );
    // Again, there is nothing more to keep.
    let said = s.ok(&["keep", "--fine"]);
    assert!(said.starts_with("nothing to keep"), "{said}");
}

#[test]
fn rewind_undoes_a_turn_and_every_later_one_in_its_checkout_newest_first() {
    let s = Server::start("");
    let (id, repo) = idle_agent(&s);
    for (n, task) in [(1, "one"), (2, "two"), (3, "three")] {
        take_turn(&s, &id, task, n);
    }
    // A kept turn rewinds as a waiting one does.
    s.ok(&["keep", &id, "1"]);
    let name = s.turns(&[&id])[0]["name"].as_str().unwrap().to_string();
    let dry = s.ok(&["rewind", &id, "1", "--dry-run"]);
    assert_eq!(
        dry.trim(),
        format!("would undo, newest first: {name} turn 3, {name} turn 2, {name} turn 1")
    );
    // A file edited since turn 3: the rewind stops there, having undone nothing.
    std::fs::write(repo.join("fake-out/3.txt"), "mine\n").unwrap();
    let out = s.cli(&["rewind", &id, "2"]);
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{said}");
    assert!(
        said.contains(&format!(
            "stopped at {name} turn 3: these files were edited after it: fake-out/3.txt"
        )),
        "{said}"
    );
    assert!(repo.join("fake-out/2.txt").exists(), "nothing was undone");
    // With the edit taken back, it goes all the way, newest first.
    std::fs::write(repo.join("fake-out/3.txt"), "three\n").unwrap();
    let said = s.ok(&["rewind", &id, "1"]);
    assert!(
        said.starts_with(&format!(
            "undid, newest first: {name} turn 3, {name} turn 2, {name} turn 1"
        )),
        "{said}"
    );
    assert!(
        said.contains("backup of the files as they were: git restore --source="),
        "{said}"
    );
    assert!(!repo.join("NOTES.fake.md").exists());
    assert!(!repo.join("fake-out/1.txt").exists());
    let reviews: Vec<Value> = kept_states(&s, &id).into_iter().map(|k| k.0).collect();
    assert_eq!(reviews, vec![json!("undone"); 3]);
}

/// Where the cursor is comes with a terminal's lines, and only while there is one to see:
/// not while the program hides it, nor once it has ended.
#[test]
fn a_terminals_history_says_where_its_cursor_is() {
    let s = Server::start("");
    let program = "printf 'one\\ntwo'; read a; printf '\\033[?25l'; read b; printf '\\033[?25h'";
    let id = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", program]));
    let mut rpc = Rpc::connect(&s);
    let mut until = |what: &str, at: Value| {
        s.eventually(what, Duration::from_secs(10), || {
            let now = rpc.call("terminal.history", json!({"id": id}))["result"].clone();
            (now["id"] != json!(id) || now["cursor"] != at).then(|| now.to_string())
        });
    };
    until("the cursor after two", json!([1, 3]));
    s.ok(&["keys", &id, "enter"]);
    until("it hidden", Value::Null);
    s.ok(&["keys", &id, "enter"]);
    s.eventually("its end", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["life"] != "exited").then(|| t.to_string())
    });
    until("none for a program that ended", Value::Null);
}

/// A terminal's size and who has it on loan.
fn size_of(s: &Server, id: &str) -> Value {
    let t = s.get(id);
    json!([t["rows"], t["cols"], t["lent_to"]])
}

fn sized(s: &Server, id: &str, want: Value) {
    s.eventually("its size", Duration::from_secs(5), || {
        let got = size_of(s, id);
        (got != want).then(|| got.to_string())
    });
}

#[test]
fn a_size_on_loan_goes_back_when_its_client_goes_unless_another_took_it() {
    let s = Server::start("");
    let run = || first_field(&s.ok(&["run", "--bg", "--", "cat"]));
    let (a, b) = (run(), run());
    let lend = |c: &mut Rpc, id: &str, rows: u16, cols: u16, to: &str| {
        c.call(
            "terminal.resize",
            json!({"id": id, "rows": rows, "cols": cols, "lend_to": to}),
        )
    };
    let mut one = Rpc::connect(&s);
    lend(&mut one, &a, 20, 30, "one");
    lend(&mut one, &b, 20, 30, "one");
    assert_eq!(size_of(&s, &a), json!([20, 30, "one"]));
    let mut two = Rpc::connect(&s);
    lend(&mut two, &a, 10, 50, "two");
    // The first one goes: what it still had goes back, and what the second took doesn't.
    drop(one);
    sized(&s, &b, json!([24, 80, null]));
    assert_eq!(size_of(&s, &a), json!([10, 50, "two"]));
    // The second one gives it back itself: to the size before either of them.
    two.call("terminal.resize", json!({"id": a, "lend_to": "two"}));
    assert_eq!(size_of(&s, &a), json!([24, 80, null]));
    // A size someone else gives it meanwhile is there to stay.
    lend(&mut two, &a, 10, 50, "two");
    lend(&mut two, &b, 10, 50, "two");
    Rpc::connect(&s).call("terminal.resize", json!({"id": a, "rows": 40, "cols": 100}));
    assert_eq!(size_of(&s, &a), json!([40, 100, null]));
    drop(two);
    sized(&s, &b, json!([24, 80, null]));
    assert_eq!(size_of(&s, &a), json!([40, 100, null]));
    // Attaching can borrow it too.
    let mut three = Rpc::connect(&s);
    let shown = three.call(
        "terminal.attach",
        json!({"id": a, "rows": 12, "cols": 34, "lend_to": "three"}),
    );
    assert_eq!(shown["result"]["cols"], 34, "{shown}");
    assert_eq!(size_of(&s, &a), json!([12, 34, "three"]));
    // The next server has it at its own size.
    s.ok(&["server", "stop"]);
    drop(three);
    s.ok(&["server", "start"]);
    assert_eq!(size_of(&s, &a), json!([40, 100, null]));
}

/// A program that ended on the alternate screen can't draw what it left there again: a
/// narrower screen would cut it off, and going back wouldn't bring it back.
#[test]
fn what_a_program_left_on_a_full_screen_is_not_cut_off_for_a_loan() {
    let s = Server::start("");
    let words = "all of this line is still there, up to its very end";
    let script = format!("printf '\\033[?1049h{words}'; exit 3");
    let id = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", &script]));
    s.eventually("its end", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["life"] != "exited").then(|| t.to_string())
    });
    Rpc::connect(&s).call(
        "terminal.resize",
        json!({"id": id, "rows": 20, "cols": 30, "lend_to": "Pixel"}),
    );
    assert_eq!(size_of(&s, &id), json!([24, 80, null]));
    assert!(s.ok(&["read", &id]).contains(words));
}

/// A program that wants the mouse, and writes down what it reads.
fn mouse_reader(s: &Server, file: &str) -> String {
    let script = format!(
        "stty raw -echo; printf '\\033[?1049h\\033[?1000h\\033[?1006hready'; exec cat > {file}"
    );
    let id = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", &script]));
    s.eventually("it to be ready", Duration::from_secs(5), || {
        let text = s.ok(&["read", &id]);
        (!text.contains("ready")).then_some(text)
    });
    id
}

#[test]
fn the_wheel_goes_to_a_program_that_asked_for_the_mouse_and_to_no_other() {
    let s = Server::start("");
    let id = mouse_reader(&s, "wheel");
    let mut rpc = Rpc::connect(&s);
    let mut scroll = |params: Value| rpc.call("terminal.scroll", params)["result"]["taken"].clone();
    // Two notches up at a cell, one down over the middle, one down past the corner.
    let at = json!({"id": id, "by": -2, "row": 4, "col": 9});
    assert_eq!(scroll(at), true);
    assert_eq!(scroll(json!({"id": id, "by": 1})), true);
    assert_eq!(
        scroll(json!({"id": id, "by": 1, "row": 500, "col": 500})),
        true
    );
    let want = "\x1b[<64;10;5M\x1b[<64;10;5M\x1b[<65;41;13M\x1b[<65;80;24M";
    s.eventually("the notches", Duration::from_secs(5), || {
        let got = std::fs::read_to_string(s.dir.join("wheel")).unwrap_or_default();
        (got != want).then(|| format!("{got:?}"))
    });
    // One that didn't ask hears nothing of it, and is typed into as ever.
    let plain = first_field(&s.ok(&["run", "--bg", "--", "sh", "-c", "exec cat > plain"]));
    assert_eq!(scroll(json!({"id": plain, "by": -3})), false);
    s.ok(&["send", &plain, "typed"]);
    s.eventually("what was typed", Duration::from_secs(5), || {
        let got = std::fs::read_to_string(s.dir.join("plain")).unwrap_or_default();
        (got != "typed\n").then(|| format!("{got:?}"))
    });
    let looks = |id: &str| {
        let h = Rpc::connect(&s).call("terminal.history", json!({"id": id, "lines": 1}));
        h["result"]["mouse"].clone()
    };
    assert_eq!((looks(&id), looks(&plain)), (json!(true), json!(false)));
    s.ok(&["kill", &id]);
    s.eventually("its end", Duration::from_secs(10), || {
        (s.get(&id)["life"] != "exited").then(|| s.get(&id).to_string())
    });
    assert_eq!(looks(&id), json!(false), "nobody is there to take it");
}

// The page for a phone (`odnu phone`): who gets in, and what they can do there.

/// A phone's browser with Odnu's page in it, as far as Odnu can tell: a request at a
/// time, with what a browser says of itself, and both halves of the key it was given.
#[derive(Clone)]
struct Browser {
    port: u16,
    host: String,
    cookie: String,
    half: String,
}

/// An answer's status, its head and its body.
struct Answer {
    status: u16,
    head: String,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("{e}: {:?}", self.body))
    }
}

impl Browser {
    fn new(port: u16) -> Browser {
        Browser {
            port,
            host: format!("localhost:{port}"),
            cookie: String::new(),
            half: String::new(),
        }
    }

    fn connect(&self, request: &str) -> std::net::TcpStream {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        c.write_all(request.as_bytes()).unwrap();
        c
    }

    fn head(&self, method: &str, path: &str, more: &[&str], length: usize) -> String {
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {}\r\n", self.host);
        if !self.cookie.is_empty() {
            head += &format!("Cookie: other=1; {}\r\n", self.cookie);
        }
        if !self.half.is_empty() {
            head += &format!("Odnu-Key: {}\r\n", self.half);
        }
        if method == "POST" {
            head += &format!("Content-Length: {length}\r\n");
        }
        for line in more {
            head += &format!("{line}\r\n");
        }
        head + "\r\n"
    }

    /// One request with these headers and no others of its own but the host, the key and
    /// the length.
    fn raw(&self, method: &str, path: &str, more: &[&str], body: &str) -> Answer {
        use std::io::Read;
        let mut c = self.connect(&(self.head(method, path, more, body.len()) + body));
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            c.read_exact(&mut byte).expect("a whole answer");
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0u8; length];
        c.read_exact(&mut body).unwrap();
        Answer {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            head,
            body: String::from_utf8_lossy(&body).into_owned(),
        }
    }

    /// A POST as the page makes it.
    fn post(&self, path: &str, body: &Value) -> Answer {
        let origin = format!("Origin: http://{}", self.host);
        self.raw("POST", path, &[&origin], &body.to_string())
    }

    fn call(&self, method: &str, params: Value) -> Answer {
        self.post("/rpc", &json!({"method": method, "params": params}))
    }

    /// Pair with this code, keeping the key.
    fn pair(&mut self, code: &str, name: &str) -> Answer {
        let a = self.post("/pair", &json!({"code": code, "name": name}));
        if let Some(cookie) = a.head.lines().find_map(|l| l.strip_prefix("Set-Cookie: ")) {
            self.cookie = cookie.split(';').next().unwrap().to_string();
            self.half = a.json()["key"].as_str().unwrap().to_string();
        }
        a
    }

    fn listen(&self, path: &str) -> Listening {
        let mut c = BufReader::new(self.connect(&self.head("GET", path, &[], 0)));
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            assert!(c.read_line(&mut line).unwrap() > 0, "no answer at {path}");
            assert!(
                !line.starts_with("HTTP/") || line.contains(" 200 "),
                "{line}"
            );
        }
        Listening(c)
    }
}

/// A stream the page keeps open.
struct Listening(BufReader<std::net::TcpStream>);

impl Listening {
    /// The next thing said; none once the stream has ended.
    fn next(&mut self) -> Option<Value> {
        loop {
            let mut line = String::new();
            match self.0.read_line(&mut line) {
                Ok(0) => return None,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => return None,
                Err(e) => panic!("nothing came: {e}"),
            }
            if let Some(data) = line.strip_prefix("data: ") {
                return Some(serde_json::from_str(data).unwrap());
            }
        }
    }

    /// It ends, well before it would say again that it is there (15 s).
    fn ends(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.next().is_some() {
            assert!(Instant::now() < deadline, "still open");
        }
    }

    /// The first thing said that `f` finds something in.
    fn until<T>(&mut self, what: &str, mut f: impl FnMut(&Value) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            let said = self.next().unwrap_or_else(|| panic!("ended before {what}"));
            if let Some(found) = f(&said) {
                return found;
            }
        }
        panic!("no {what} in 20 s");
    }
}

/// A terminal's lines as the page keeps them, from what each `phone.screen` changes.
#[derive(Default)]
struct Lines(Vec<String>);

impl Lines {
    fn take(&mut self, said: &Value) -> String {
        if said["method"] == "phone.screen" {
            let p = &said["params"];
            let n = |field: &str| p[field].as_u64().unwrap() as usize;
            self.0.drain(..n("drop"));
            self.0.resize(n("total"), "never sent".into());
            for set in p["set"].as_array().unwrap() {
                self.0[set[0].as_u64().unwrap() as usize] = set[1].as_str().unwrap().into();
            }
        }
        self.0.join("\n")
    }
}

/// The page on, on a port of its own.
fn phone_page(s: &Server) -> Browser {
    let on = Rpc::connect(s).call("phone.on", json!({"port": 0}));
    Browser::new(on["result"]["port"].as_u64().unwrap() as u16)
}

fn phone_code(s: &Server) -> String {
    let code = Rpc::connect(s).call("phone.pair", json!({}));
    code["result"]["code"].as_str().unwrap().to_string()
}

/// The page on, and a phone paired with it.
fn paired_phone(s: &Server) -> Browser {
    let mut b = phone_page(s);
    let a = b.pair(&phone_code(s), "Pixel");
    assert_eq!(a.status, 200, "{}", a.body);
    b
}

#[test]
fn a_code_pairs_one_phone_whose_key_only_the_phone_has() {
    let s = Server::start(
        r#"
[notify]
desktop = false
reasons = []
command = ["sh", "-c", "printf '%s|%s|%s\\n' \"$ODNU_REASON\" \"$ODNU_TITLE\" \"$ODNU_ID\" >> \"$ODNU_RUNTIME_DIR/told\""]
"#,
    );
    let mut b = phone_page(&s);
    // The page itself has nothing to hide; what it shows does.
    let page = b.raw("GET", "/", &[], "");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("/app.mjs"), "{}", page.body);
    assert_eq!(b.call("phone.status", json!({})).status, 401);
    assert_eq!(b.raw("GET", "/events", &[], "").status, 401);
    // No code was asked for, so none is right.
    assert_eq!(b.pair("AAAAAAAA", "Pixel").status, 403);
    let code = phone_code(&s);
    assert_eq!(code.len(), 8, "{code}");
    let typed = format!("{}-{}", &code[..4], &code[4..]).to_lowercase();
    let a = b.pair(&typed, "Pixel\u{7}  9");
    assert_eq!(a.status, 200, "{}", a.body);
    assert_eq!(a.json()["name"], "Pixel  9");
    for part in ["; HttpOnly", "; SameSite=Strict", "; Path=/", "; Max-Age="] {
        assert!(a.head.contains(part), "{part} in {}", a.head);
    }
    assert_eq!(b.call("phone.status", json!({})).status, 200);
    // The code is spent.
    let mut other = Browser::new(b.port);
    assert_eq!(other.pair(&code, "Thief").status, 403);
    // What Odnu keeps opens nothing, and is its owner's alone.
    let kept = s.dir.join("state/default.phone.json");
    let text = std::fs::read_to_string(&kept).unwrap();
    for half in [b.cookie.split_once('=').unwrap().1, &b.half] {
        assert_eq!(half.len(), 64, "{half}");
        assert!(!text.contains(half), "the phone's key is in {text}");
    }
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let listed = s.ok(&["phone", "ls"]);
    assert!(listed.contains("Pixel  9"), "{listed}");
    // The computer says so, in case it wasn't you, whatever else it tells you of.
    let told = s.settled_lines("told", 1);
    assert_eq!(told, ["phone|Pixel  9 can use Odnu now|"]);
    // One that is in already, given another code, gets a new key and stays the one it was.
    // What it had open with the old one ends.
    let old = b.clone();
    let mut events = old.listen("/events");
    events.next().expect("something said");
    let a = b.pair(&phone_code(&s), "another name");
    assert_eq!(
        (&a.json()["id"], &a.json()["name"]),
        (&json!("p1"), &json!("Pixel  9"))
    );
    assert_eq!(b.call("phone.status", json!({})).status, 200);
    assert_eq!(old.call("phone.status", json!({})).status, 401);
    events.ends();
    // The page asks for its files again only when they changed.
    let tag = page.head.lines().find_map(|l| l.strip_prefix("ETag: "));
    let again = b.raw(
        "GET",
        "/",
        &[&format!("If-None-Match: {}", tag.unwrap())],
        "",
    );
    assert_eq!((again.status, again.body.len()), (304, 0));
    // A visit keeps the key for another while: the same one.
    let visit = b.raw("GET", "/events", &[], "").head;
    assert!(
        visit.contains(&format!("Set-Cookie: {};", b.cookie)),
        "{visit}"
    );
}

/// A browser sends a cookie to whatever answers at the same name, on any port: a program
/// an agent serves there gets this phone's. It opens nothing without the page's own half.
#[test]
fn two_odnus_on_one_name_keep_their_phones_apart() {
    // A browser keeps a name's cookies for all its ports together: what one page sets, it
    // sends to the page at the other port too. Odnu in WSL and on Windows itself are such
    // a pair, behind one name on Tailscale.
    let config = "[notify]\ndesktop = false\n";
    let (one, two) = (Server::start(config), Server::start(config));
    let mut first = phone_page(&one);
    let mut second = phone_page(&two);
    let a = first.pair(&phone_code(&one), "Pixel");
    assert_eq!(a.status, 200, "{}", a.body);
    // The same browser pairs with the other page, sending what the first one set.
    second.cookie = first.cookie.clone();
    let a = second.pair(&phone_code(&two), "Pixel");
    assert_eq!(a.status, 200, "{}", a.body);
    // What the browser keeps of it: a cookie for each name, the newer of two by one name.
    let name = |c: &str| c.split_once('=').unwrap().0.to_string();
    let jar = if name(&first.cookie) == name(&second.cookie) {
        second.cookie.clone()
    } else {
        format!("{}; {}", first.cookie, second.cookie)
    };
    first.cookie = jar.clone();
    second.cookie = jar;
    for (phone, which) in [(&first, "first"), (&second, "second")] {
        let a = phone.call("phone.status", json!({}));
        assert_eq!(a.status, 200, "the {which} page: {}", a.body);
    }
}

#[test]
fn a_phone_paired_before_each_port_had_its_cookie_stays_paired() {
    let s = Server::start("[notify]\ndesktop = false\n");
    let mut phone = paired_phone(&s);
    // The cookie by the name 0.33.0 and before gave it.
    let (named, half) = phone
        .cookie
        .clone()
        .split_once('=')
        .map(|(n, h)| (n.to_string(), h.to_string()))
        .unwrap();
    assert!(named.starts_with("odnu-default-"), "{named}");
    phone.cookie = format!("odnu-default={half}");
    let a = phone.call("phone.status", json!({}));
    assert_eq!(a.status, 200, "{}", a.body);
    // The page renews it under the new name, as its stream of events opens.
    let mut c = BufReader::new(phone.connect(&phone.head("GET", "/events", &[], 0)));
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        assert!(c.read_line(&mut head).unwrap() > 0, "{head}");
    }
    let renewed = format!("Set-Cookie: {named}={half};");
    assert!(head.contains(&renewed), "{head}");
}

#[test]
fn half_a_phones_key_opens_nothing() {
    let s = Server::start("");
    let b = paired_phone(&s);
    let mut other = Browser::new(b.port);
    assert_eq!(other.pair(&phone_code(&s), "Other").status, 200);
    let with = |cookie: &str, half: &str| {
        let mut some = Browser::new(b.port);
        (some.cookie, some.half) = (cookie.into(), half.into());
        let call = some.call("phone.status", json!({})).status;
        assert_eq!(some.raw("GET", "/events", &[], "").status, call);
        call
    };
    assert_eq!(with(&b.cookie, &b.half), 200);
    assert_eq!(with(&b.cookie, ""), 401);
    assert_eq!(with("", &b.half), 401);
    assert_eq!(with(&b.cookie, &other.half), 401, "another phone's");
    let name = b.cookie.split_once('=').unwrap().0;
    assert_eq!(with(&format!("{name}="), &b.half), 401);
    // The same letters cut elsewhere are not the same key.
    let (_, cookie) = b.cookie.split_once('=').unwrap();
    let (short, moved) = (&cookie[..60], format!("{}{}", &cookie[60..], b.half));
    assert_eq!(with(&format!("{name}={short}"), &moved), 401);
}

#[test]
fn five_wrong_codes_end_a_code() {
    let s = Server::start("");
    let mut b = phone_page(&s);
    let code = phone_code(&s);
    // Never the right one: it has no U.
    for n in 1..=5 {
        let a = b.pair("UUUUUUUU", "Guess");
        assert_eq!(a.status, 403);
        let last = a.body.contains("one wrong code too many");
        assert_eq!(last, n == 5, "try {n}: {}", a.body);
    }
    assert_eq!(
        b.pair(&code, "Late").status,
        403,
        "the right one is too late"
    );
    let status = Rpc::connect(&s).call("phone.status", json!({}));
    assert_eq!(status["result"]["pairing"], Value::Null);
    assert_eq!(status["result"]["phones"], json!([]));
    // A new code starts again, and ends the one before it.
    let (first, second) = (phone_code(&s), phone_code(&s));
    assert_eq!(b.pair(&first, "Late").status, 403);
    assert_eq!(b.pair(&second, "Late").status, 200);
}

#[test]
fn the_page_answers_only_at_its_own_address_and_only_to_itself() {
    let s = Server::start("");
    let mut b = paired_phone(&s);
    let local = format!("Origin: http://{}", b.host);
    let body = r#"{"method":"phone.status"}"#;
    let status = |b: &Browser, more: &[&str]| b.raw("POST", "/rpc", more, body).status;
    assert_eq!(status(&b, &[&local]), 200);
    // A page elsewhere, open in the same browser, has the cookie but not the origin.
    assert_eq!(status(&b, &[]), 403);
    assert_eq!(status(&b, &["Origin: https://evil.example"]), 403);
    assert_eq!(status(&b, &["Origin: null"]), 403);
    let port = format!("Origin: http://localhost:{}", b.port ^ 1);
    assert_eq!(status(&b, &[&port]), 403, "the same name on another port");
    let site = ["Sec-Fetch-Site: cross-site", &local];
    assert_eq!(status(&b, &site), 403);
    let events = b.raw("GET", "/events", &["Sec-Fetch-Site: cross-site"], "");
    assert_eq!(events.status, 403);
    // One that pointed its own name at this machine.
    let mut rebound = b.clone();
    rebound.host = format!("evil.example:{}", b.port);
    assert_eq!(rebound.call("phone.status", json!({})).status, 421);
    assert_eq!(rebound.raw("GET", "/", &[], "").status, 421);
    // The private network's address, once it is known, and never from the internet. A
    // browser keeps there what the page sets there: the cookie named for that port.
    b.host = "box.tail1234.ts.net".into();
    b.cookie = b.cookie.replacen(&format!("-{}=", b.port), "-443=", 1);
    let private = "Origin: https://box.tail1234.ts.net";
    assert_eq!(status(&b, &[private]), 421);
    let url = json!({"url": "https://Box.tail1234.ts.net/"});
    let on = Rpc::connect(&s).call("phone.on", url);
    assert!(on["error"].is_null(), "{on}");
    assert_eq!(status(&b, &[private]), 200);
    let plain = "Origin: http://box.tail1234.ts.net";
    assert_eq!(status(&b, &[plain]), 403, "https, or it isn't the page");
    let public = ["Tailscale-Funnel-Request: ?1", private];
    assert_eq!(status(&b, &public), 403);
    let page = b.raw("GET", "/", &["Tailscale-Funnel-Request: ?1"], "");
    assert_eq!(page.status, 403, "not even the page itself");
    // There, the key goes over https only.
    let mut new = Browser::new(b.port);
    new.host = b.host.clone();
    let paired = json!({"code": phone_code(&s)});
    let a = new.raw("POST", "/pair", &[private], &paired.to_string());
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.head.contains("; Secure"), "{}", a.head);
    // And nothing but this machine reaches it at all.
    let refused = Rpc::connect(&s).call("phone.on", json!({"url": "http://box.example"}));
    assert!(!refused["error"].is_null(), "{refused}");
}

#[test]
fn a_phone_shows_a_terminal_and_types_into_it_and_only_its_length_is_kept() {
    let s = Server::start("");
    let b = paired_phone(&s);
    let mut events = b.listen("/events");
    let hello = events.until("a greeting", |e| {
        (e["method"] == "phone.hello").then(|| e["params"].clone())
    });
    assert_eq!(hello["name"], "Pixel");
    let all = events.until("every terminal", |e| {
        (e["method"] == "events.resync").then(|| e["params"]["terminals"].clone())
    });
    assert_eq!(all, json!([]));
    // One started from the phone, in the folder it names.
    let run = b.call(
        "terminal.run",
        json!({"argv": ["cat"], "name": "echo", "cwd": s.dir, "env": {"EVIL": "1"}}),
    );
    let id = run.json()["result"]["id"].as_str().unwrap().to_string();
    let card = events.until("the new terminal", |e| {
        let t = &e["params"]["terminal"];
        (e["method"] == "event" && t["id"] == json!(id)).then(|| t["board"].clone())
    });
    assert_eq!(card["group"], "idle");
    assert!(
        card["words"].as_str().unwrap().starts_with("cat · "),
        "{card}"
    );
    let mut screen = b.listen(&format!("/screen?id={id}&lines=50"));
    let mut lines = Lines::default();
    let sent = b.call(
        "terminal.send",
        json!({"id": id, "text": "a secret word", "enter": true}),
    );
    assert_eq!(sent.status, 200, "{}", sent.body);
    // Typed, and then printed by `cat`.
    let cursor = |e: &Value| e["params"]["cursor"].clone();
    let at = screen.until("what was typed, twice", |e| {
        let text = lines.take(e);
        (text.matches("a secret word").count() == 2).then(|| cursor(e))
    });
    assert_eq!(at[1], 0, "the cursor, on the next line");
    assert!(!lines.0.iter().any(|l| l == "never sent"), "{:?}", lines.0);
    let log = s.ok(&["phone", "log"]);
    assert!(log.contains("Pixel  was paired"), "{log}");
    assert!(
        log.contains(&format!("typed 13 characters into {id}")),
        "{log}"
    );
    let kept = std::fs::read_to_string(s.dir.join("state/default.phone.log")).unwrap();
    assert!(!kept.contains("secret"), "{kept}");
    assert!(!kept.contains("EVIL"), "an environment of its own: {kept}");
    b.call("terminal.kill", json!({"id": id}));
    s.eventually("its end", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["life"] != "exited").then(|| t.to_string())
    });
    // It ends with its terminal, and says why.
    assert_eq!(b.call("terminal.rm", json!({"id": id})).status, 200);
    let mut gone = b.listen(&format!("/screen?id={id}"));
    gone.until("why there is nothing", |e| {
        (e["method"] == "phone.gone").then_some(())
    });
    assert!(gone.next().is_none());
}

#[test]
fn a_terminal_has_a_phones_size_only_while_the_phone_shows_it() {
    let s = Server::start("");
    let b = paired_phone(&s);
    let id = mouse_reader(&s, "wheel");
    let ask = |method: &str, params: Value| b.call(method, params).json();
    // Not shown on the phone, it isn't the phone's to size or to scroll.
    let size = json!({"id": id, "rows": 30, "cols": 40});
    for (method, params) in [
        ("terminal.resize", size.clone()),
        ("terminal.scroll", json!({"id": id, "by": -1})),
    ] {
        let refused = ask(method, params);
        let why = refused["error"]["message"].as_str().unwrap_or("");
        assert!(why.contains("doesn't show that"), "{method}: {refused}");
    }
    assert_eq!(size_of(&s, &id), json!([24, 80, null]));
    // The first thing it is shown is at its size already.
    let open = |rows: u16, cols: u16| {
        let mut screen = b.listen(&format!("/screen?id={id}&lines=50&rows={rows}&cols={cols}"));
        let first = screen.until("a screen", |e| {
            (e["method"] == "phone.screen").then(|| e["params"].clone())
        });
        assert_eq!(
            (&first["rows"], &first["cols"]),
            (&json!(rows), &json!(cols))
        );
        assert_eq!(
            (&first["mouse"], &first["alternate_screen"]),
            (&json!(true), &json!(true))
        );
        screen
    };
    let screen = open(30, 40);
    assert_eq!(size_of(&s, &id), json!([30, 40, "Pixel"]));
    // Turned on its side, then put away, then taken up again.
    ask("terminal.resize", json!({"id": id, "rows": 16, "cols": 90}));
    assert_eq!(size_of(&s, &id), json!([16, 90, "Pixel"]));
    ask("terminal.resize", json!({"id": id}));
    assert_eq!(size_of(&s, &id), json!([24, 80, null]));
    ask("terminal.resize", size);
    assert_eq!(size_of(&s, &id), json!([30, 40, "Pixel"]));
    let turned = ask(
        "terminal.scroll",
        json!({"id": id, "by": -1, "row": 0, "col": 0}),
    );
    assert_eq!(turned["result"]["taken"], true, "{turned}");
    s.eventually("a notch", Duration::from_secs(5), || {
        let got = std::fs::read_to_string(s.dir.join("wheel")).unwrap_or_default();
        (got != "\x1b[<64;1;1M").then(|| format!("{got:?}"))
    });
    // Its connection comes back before the old one is given up; then it leaves.
    let again = open(31, 41);
    drop(screen);
    drop(again);
    sized(&s, &id, json!([24, 80, null]));
    // None of that is worth writing down.
    let log = s.ok(&["phone", "log"]);
    assert!(!log.contains("resize") && !log.contains("scroll"), "{log}");
}

/// A push service as Google, Apple and Mozilla have them: it takes messages for a phone's
/// browser, which only that browser can read.
struct PushService {
    port: u16,
    came: std::sync::mpsc::Receiver<Pushed>,
}

/// A message as the service has it: when it came, its head, and what is encrypted.
struct Pushed {
    at: Instant,
    head: String,
    body: Vec<u8>,
}

impl Pushed {
    fn header(&self, name: &str) -> &str {
        let mut lines = self.head.lines();
        lines
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_else(|| panic!("no {name} in {}", self.head))
    }

    /// Whether it is about terminal `id`, as only the phone can tell from outside.
    fn is_about(&self, id: &str) -> bool {
        let name = [&PushKeys::AUTH, id.as_bytes()].concat();
        let sum = ring::digest::digest(&ring::digest::SHA256, &name);
        self.header("Topic") == b64url(&sum.as_ref()[..18])
    }
}

impl PushService {
    /// It answers each message with the next of `answers`, then always with the last.
    fn start(answers: &'static [&'static str]) -> PushService {
        use std::io::Read;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tx, came) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for (n, c) in listener.incoming().enumerate() {
                let mut c = BufReader::new(c.unwrap());
                let at = Instant::now();
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    if c.read_line(&mut head).unwrap() == 0 {
                        break;
                    }
                }
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("Content-Length: "))
                    .map_or(0, |n| n.parse().unwrap());
                let mut body = vec![0; length];
                c.read_exact(&mut body).unwrap();
                let answer = answers[n.min(answers.len() - 1)];
                let answer = format!("HTTP/1.1 {answer}\r\nContent-Length: 0\r\n\r\n");
                c.get_mut().write_all(answer.as_bytes()).unwrap();
                if tx.send(Pushed { at, head, body }).is_err() {
                    return;
                }
            }
        });
        PushService { port, came }
    }

    fn next(&self, what: &str) -> Pushed {
        let next = self.came.recv_timeout(Duration::from_secs(30));
        next.unwrap_or_else(|_| panic!("no message {what}"))
    }
}

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// What a phone's browser makes for an address of its own at the push service, and reads
/// a message with: one only, `ring` using a private key once.
struct PushKeys {
    private: ring::agreement::EphemeralPrivateKey,
    public: Vec<u8>,
}

impl PushKeys {
    const AUTH: [u8; 16] = [9; 16];

    fn make() -> PushKeys {
        let random = ring::rand::SystemRandom::new();
        let kind = &ring::agreement::ECDH_P256;
        let private = ring::agreement::EphemeralPrivateKey::generate(kind, &random).unwrap();
        let public = private.compute_public_key().unwrap().as_ref().to_vec();
        PushKeys { private, public }
    }

    /// As `PushSubscription.toJSON()` has it.
    fn at(&self, service: &PushService, path: &str) -> Value {
        json!({
            "endpoint": format!("http://127.0.0.1:{}/{path}", service.port),
            "keys": {"p256dh": b64url(&self.public), "auth": b64url(&PushKeys::AUTH)},
        })
    }

    /// What a message says, by RFC 8291 and RFC 8188.
    fn read(self, message: &Pushed) -> Value {
        use ring::{aead, agreement, hkdf};
        struct Len(usize);
        impl hkdf::KeyType for Len {
            fn len(&self) -> usize {
                self.0
            }
        }
        let made = |salt: &[u8], from: &[u8], info: &[&[u8]], n: usize| {
            let mut out = vec![0; n];
            let key = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(from);
            key.expand(info, Len(n)).unwrap().fill(&mut out).unwrap();
            out
        };
        let (salt, rest) = message.body.split_at(16);
        assert_eq!(rest[..5], [0, 0, 16, 0, 65], "one record, and a key");
        let (theirs, sealed) = rest[5..].split_at(65);
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, theirs);
        let secret = agreement::agree_ephemeral(self.private, &peer, |shared| {
            let info: [&[u8]; 3] = [b"WebPush: info\0", &self.public, theirs];
            made(&PushKeys::AUTH, shared, &info, 32)
        })
        .unwrap();
        let key = made(salt, &secret, &[b"Content-Encoding: aes128gcm\0"], 16);
        let nonce = made(salt, &secret, &[b"Content-Encoding: nonce\0"], 12);
        let key = aead::UnboundKey::new(&aead::AES_128_GCM, &key).unwrap();
        let nonce = aead::Nonce::try_assume_unique_for_key(&nonce).unwrap();
        let mut sealed = sealed.to_vec();
        let said = aead::LessSafeKey::new(key)
            .open_in_place(nonce, aead::Aad::empty(), &mut sealed)
            .expect("sealed for this phone");
        let end = said.iter().rposition(|b| *b != 0).unwrap();
        assert_eq!(said[end], 2, "the last record");
        serde_json::from_slice(&said[..end]).unwrap()
    }
}

/// A terminal, and what an agent in it would report of itself.
fn agent_that(s: &Server, name: &str) -> impl Fn(Value) -> String + use<> {
    let id = first_field(&s.ok(&["run", "--bg", "--name", name, "--", "sleep", "600"]));
    let socket = s.socket();
    move |says: Value| {
        let mut params = json!({"id": id, "source": "test"});
        for (k, v) in says.as_object().unwrap() {
            params[k] = v.clone();
        }
        let r = Rpc::connect_to(&socket).call("status.report", params);
        assert_eq!(r["result"]["id"], json!(id), "{r}");
        id.clone()
    }
}

#[test]
fn a_phone_that_asked_is_told_what_needs_you_and_only_it_can_read_that() {
    // The phone is the only one told: a Mac always has a desktop to tell too.
    let s = Server::start("[notify]\ndesktop = false\nphone_after = 0\n");
    let b = paired_phone(&s);
    let service = PushService::start(&["201 Created"]);
    let ask = |more: Value| b.post("/notify", &more).json();
    Browser::new(b.port).pair(&phone_code(&s), "iPad");
    let notified = || {
        let status = b.call("phone.status", json!({})).json();
        let phones = status["result"]["phones"].as_array().unwrap().clone();
        phones
            .iter()
            .map(|p| p["notified"] == true)
            .collect::<Vec<_>>()
    };
    let ways = || Rpc::connect(&s).call("server.status", json!({}))["result"]["notify"].clone();
    let key = ask(json!({}))["key"].as_str().unwrap().to_string();
    assert_eq!((notified(), ways()), (vec![false, false], json!([])));
    // Asked with a test: that one comes at once.
    let keys = PushKeys::make();
    let on = ask(json!({"subscription": keys.at(&service, "one"), "test": true}));
    assert_eq!(on, json!({"key": key, "on": true, "away_s": 0}));
    assert_eq!((notified(), ways()), (vec![true, false], json!(["phone"])));
    let first = service.next("to test it");
    assert!(
        first.head.starts_with("POST /one HTTP/1.1"),
        "{}",
        first.head
    );
    for (name, value) in [
        ("Content-Encoding", "aes128gcm"),
        ("TTL", "43200"),
        ("Urgency", "high"),
    ] {
        assert_eq!(first.header(name), value);
    }
    let signed = first.header("Authorization");
    assert!(signed.starts_with("vapid t=ey") && signed.ends_with(&format!(", k={key}")));
    assert_eq!(keys.read(&first)["title"], "Notifications are on");
    // An agent asks something: the phone hears which and what, and the service neither.
    let claude = agent_that(&s, "claude");
    let keys = PushKeys::make();
    ask(json!({"subscription": keys.at(&service, "two")}));
    let question = "Which database, the one with 4111?";
    let id = claude(json!({"state": "blocked", "kind": "question", "msg": question}));
    let asked = service.next("about the question");
    assert!(asked.head.starts_with("POST /two ") && asked.is_about(&id));
    let whole = [asked.head.as_bytes(), &asked.body].concat();
    let shown = |words: &str| whole.windows(words.len()).any(|w| w == words.as_bytes());
    assert!(!shown("4111") && !shown("claude") && !shown("question"));
    assert_eq!(asked.body.len(), first.body.len(), "as long as any other");
    let said = keys.read(&asked);
    assert_eq!((&said["id"], &said["body"]), (&json!(id), &json!(question)));
    let title = said["title"].as_str().unwrap();
    assert!(
        title.starts_with("claude") && title.ends_with("has a question"),
        "{title}"
    );
    // The computer says that it is told. The record has that it asked, and not where.
    let listed = s.ok(&["phone", "ls"]);
    assert_eq!(listed.matches("gets notifications").count(), 1, "{listed}");
    let log = s.ok(&["phone", "log"]);
    assert!(
        log.contains("asked to be told when an agent needs you"),
        "{log}"
    );
    let kept = std::fs::read_to_string(s.dir.join("state/default.phone.log")).unwrap();
    assert!(!kept.contains("127.0.0.1"), "{kept}");
    // Told no more, it hears nothing of the next: only of what comes after it asked again.
    assert_eq!(ask(json!({"off": true}))["on"], false);
    let codex = agent_that(&s, "codex");
    codex(json!({"state": "blocked"}));
    let keys = PushKeys::make();
    ask(json!({"subscription": keys.at(&service, "three"), "test": true}));
    let next = service.next("to test it again");
    assert_eq!(keys.read(&next)["title"], "Notifications are on");
    // Nor does one while the page is off, or once it is unpaired.
    let mut rpc = Rpc::connect(&s);
    rpc.call("phone.off", json!({}));
    assert_eq!(ways(), json!([]));
    rpc.call("phone.on", json!({}));
    assert_eq!(ways(), json!(["phone"]));
    s.ok(&["phone", "unpair", "--all"]);
    assert_eq!(ways(), json!([]));
}

#[test]
fn a_browser_that_gave_its_address_up_is_told_no_more() {
    let s = Server::start("[notify]\nphone_after = 0\n");
    let b = paired_phone(&s);
    // It doesn't know the address at first: it has only just given it out.
    let service = PushService::start(&[
        "410 Gone",
        "201 Created",
        "410 Gone",
        "410 Gone",
        "403 Forbidden",
    ]);
    let notified =
        || b.call("phone.status", json!({})).json()["result"]["phones"][0]["notified"].clone();
    let to = PushKeys::make().at(&service, "old");
    b.post("/notify", &json!({"subscription": to, "test": true}));
    assert_eq!(notified(), true);
    let claude = agent_that(&s, "claude");
    claude(json!({"state": "blocked"}));
    // Asked again ten seconds later, the service knows it no better.
    s.eventually("it to be let go", Duration::from_secs(40), || {
        (notified() != false).then(|| "still told".into())
    });
    assert_eq!(service.came.try_iter().count(), 4, "asked twice each time");
    // A test that the service doesn't take turns nothing on, and says why.
    let a = b.post("/notify", &json!({"subscription": to, "test": true}));
    let why = a.json()["refused"].as_str().unwrap().to_string();
    assert_eq!(
        (a.status, why.contains("answered 403")),
        (502, true),
        "{why}"
    );
    assert_eq!(notified(), false);
    // What isn't a push service's address goes no further, whatever curl would make of it.
    for endpoint in [
        "file:///etc/passwd",
        "http://push.example/x",
        "https://push.example/\"\nurl = \"file:///etc/passwd",
    ] {
        let mut to = to.clone();
        to["endpoint"] = json!(endpoint);
        let a = b.post("/notify", &json!({"subscription": to, "test": true}));
        assert_eq!(a.status, 400, "{endpoint}: {}", a.body);
    }
    assert_eq!(notified(), false);
}

/// The computer tells whoever is at it: a phone hears of what still waits once nobody
/// has typed there for a while, and of an agent that is done if nobody has since.
#[test]
fn a_phone_stays_quiet_while_someone_types_at_the_computer() {
    const AWAY: Duration = Duration::from_secs(3);
    let s = Server::start("[notify]\nphone_after = 3\n");
    let b = paired_phone(&s);
    let mut other = Browser::new(b.port);
    other.pair(&phone_code(&s), "iPad");
    let service = PushService::start(&["201 Created"]);
    let (keys, others) = (PushKeys::make(), PushKeys::make());
    let tells = |b: &Browser, to: Value| b.post("/notify", &json!({"subscription": to}));
    tells(&b, keys.at(&service, "b"));
    tells(&other, others.at(&service, "other"));
    let [waits, answered, asks_twice, finished, alone, typed_into] =
        ["waits", "answered", "asks", "finished", "alone", "mine"].map(|n| agent_that(&s, n));
    let mut rpc = Rpc::connect(&s);
    let mine = typed_into(json!({"state": "idle"}));
    let opened = rpc.call("wrap.open", json!({"argv": ["agent"], "cwd": s.dir}));
    let wrapped = opened["result"]["id"].as_str().unwrap().to_string();
    // Keys as a window of Odnu's passes them on, or `odnu wrap` in a terminal of your own.
    let mut types = |in_wrap: bool| {
        let at = Instant::now();
        let r = match in_wrap {
            false => rpc.call("terminal.send", json!({"id": mine, "data": "eA=="})),
            true => rpc.call("wrap.typed", json!({"id": wrapped, "data": "eA=="})),
        };
        assert!(r["error"].is_null(), "{r}");
        at
    };
    let mut last = types(false);
    let working = json!({"state": "working"});
    waits(json!({"state": "blocked", "msg": "This one waits"}));
    answered(json!({"state": "blocked", "msg": "soon answered"}));
    asks_twice(json!({"state": "blocked", "kind": "question", "msg": "This?"}));
    finished(json!({"state": "done", "msg": "seen at the computer"}));
    // One asks the same in other words, and one something else.
    waits(working.clone());
    let waiting = waits(json!({"state": "blocked", "msg": "It still waits"}));
    asks_twice(working.clone());
    let asking = asks_twice(json!({"state": "blocked", "kind": "permission", "msg": "And that?"}));
    answered(working);
    let (began, mut longest) = (last, Duration::ZERO);
    let each = AWAY + Duration::from_secs(1);
    while began.elapsed() < each * 2 {
        std::thread::sleep(Duration::from_millis(200));
        let now = types(began.elapsed() > each);
        longest = longest.max(now - last);
        last = now;
    }
    // Each phone hears of both that wait, once, in their latest words.
    let four: Vec<Pushed> = (0..4).map(|_| service.next("about what waits")).collect();
    // A machine that stood still for that long can't tell.
    let quiet = four.iter().all(|m| m.at >= last + AWAY);
    assert!(quiet || longest >= AWAY, "told while someone typed");
    let to = |path: &str, id: &str| {
        let its = |m: &&Pushed| m.head.starts_with(&format!("POST /{path} ")) && m.is_about(id);
        four.iter().find(its).expect("both phones hear of both")
    };
    to("b", &waiting);
    to("other", &asking);
    assert_eq!(keys.read(to("b", &asking))["body"], "And that?");
    assert_eq!(others.read(to("other", &waiting))["body"], "It still waits");
    // Nobody types any more. The window left open takes what is done as seen, and a
    // script sends to another terminal: neither is someone at the computer.
    other.post("/notify", &json!({"off": true}));
    let keys = PushKeys::make();
    tells(&b, keys.at(&service, "b"));
    let at = Instant::now();
    let id = alone(json!({"state": "done", "msg": "all green"}));
    s.ok(&["ack", &id]);
    s.ok(&["send", &mine, "from a script"]);
    let next = service.next("about the one that is done");
    assert!(
        next.at >= at + AWAY,
        "whoever is there had no time to see to it"
    );
    let said = keys.read(&next);
    assert_eq!(
        (&said["id"], &said["body"]),
        (&json!(id), &json!("all green"))
    );
}

#[test]
fn a_phone_can_do_what_its_page_does_and_no_more() {
    let s = Server::start("");
    let b = paired_phone(&s);
    for method in [
        "server.stop",
        "termaxa.answer",
        "phone.pair",
        "phone.on",
        "phone.off",
        "phone.log",
        "wrap.open",
        "status.report",
        "events.subscribe",
        "turns.reviewer",
        "no.such",
    ] {
        let a = b.call(method, json!({}));
        assert_eq!(a.status, 403, "{method}: {}", a.body);
    }
    // What it may ask and gets wrong comes back as the protocol says it.
    let a = b.call("terminal.kill", json!({"id": "t99"}));
    assert_eq!(
        (a.status, a.json()["error"]["code"].clone()),
        (200, json!(1))
    );
    assert!(s.ok(&["server", "status"]).contains("pid"), "still there");
}

#[test]
fn an_unpaired_phone_is_out_at_once_what_it_has_open_included() {
    let s = Server::start("");
    let mine = paired_phone(&s);
    let mut lost = Browser::new(mine.port);
    assert_eq!(lost.pair(&phone_code(&s), "Lost").status, 200);
    let id = first_field(&s.ok(&["run", "--bg", "--", "cat"]));
    let mut streams = [
        lost.listen("/events"),
        lost.listen(&format!("/screen?id={id}")),
    ];
    for stream in &mut streams {
        stream.next().expect("something said");
    }
    let mut kept = mine.listen("/events");
    kept.next().expect("something said");
    // From another phone: the lost one is somewhere else.
    let phones = mine.call("phone.status", json!({})).json()["result"]["phones"].clone();
    let p = phones
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Lost");
    assert_eq!(p.unwrap()["open"], true, "{phones}");
    let out = mine.call("phone.unpair", json!({"id": p.unwrap()["id"]}));
    assert_eq!(
        out.json()["result"]["unpaired"][0]["name"],
        "Lost",
        "{}",
        out.body
    );
    for stream in &mut streams {
        stream.ends();
    }
    assert_eq!(lost.call("phone.status", json!({})).status, 401);
    assert_eq!(mine.call("phone.status", json!({})).status, 200);
    // By name, on the computer.
    let said = s.ok(&["phone", "unpair", "Pixel"]);
    assert!(said.contains("Pixel is unpaired"), "{said}");
    kept.ends();
    assert_eq!(mine.call("phone.status", json!({})).status, 401);
}

#[test]
fn the_page_and_its_phones_are_there_again_with_the_next_server() {
    let s = Server::start("");
    let b = paired_phone(&s);
    let mut events = b.listen("/events");
    events.next().expect("something said");
    s.ok(&["server", "stop"]);
    events.ends();
    s.ok(&["server", "start"]);
    assert_eq!(b.call("phone.status", json!({})).status, 200);
    // Off, it isn't there, now or with the next server; on again, the phone still is.
    s.ok(&["phone", "off"]);
    let gone = |b: &Browser| std::net::TcpStream::connect(("127.0.0.1", b.port)).is_err();
    s.eventually("the page to go", Duration::from_secs(5), || {
        (!gone(&b)).then(|| "still there".into())
    });
    s.restart();
    assert!(gone(&b), "off stays off");
    let on = Rpc::connect(&s).call("phone.on", json!({}));
    assert_eq!(on["result"]["port"], b.port, "the same place as before");
    assert_eq!(b.call("phone.status", json!({})).status, 200);
}

#[test]
fn an_agent_can_not_let_a_phone_in() {
    let s = Server::start("");
    script(&s.dir.join("claude"), "#!/bin/sh\nexec sleep 60\n");
    let agent = first_field(&s.ok(&["run", "--bg", "--", "./claude"]));
    let shell = first_field(&s.ok(&["run", "--bg", "--", "sleep", "60"]));
    let mut rpc = Rpc::connect(&s);
    for method in ["phone.on", "phone.pair"] {
        let r = rpc.call(method, json!({"port": 0, "parent": agent}));
        let why = r["error"]["message"].as_str().unwrap_or("");
        assert!(why.contains("only you let a phone in"), "{method}: {r}");
    }
    let status = rpc.call("phone.status", json!({}));
    assert_eq!(status["result"]["on"], false, "{status}");
    // An agent typed into a shell is one while it runs, and the shell yours again after.
    let shell_in = first_field(&s.ok(&["run", "--bg", "--", "bash", "--norc", "--noprofile"]));
    s.ok(&["send", &shell_in, "bash -c 'exec -a claude sleep 60'"]);
    let named = |name: &str| {
        s.eventually(name, Duration::from_secs(15), || {
            let t = s.get(&shell_in);
            (!t["name"].as_str().unwrap().starts_with(name)).then(|| t.to_string())
        });
    };
    named("claude");
    let r = rpc.call("phone.on", json!({"port": 0, "parent": shell_in}));
    assert!(!r["error"].is_null(), "{r}");
    s.ok(&["keys", &shell_in, "ctrl-c"]);
    named("bash");
    for of_yours in [&shell, &shell_in] {
        let r = rpc.call("phone.on", json!({"port": 0, "parent": of_yours}));
        assert!(r["error"].is_null(), "{r}");
    }
    // As the command says it, in there.
    let mut c = s.cmd();
    c.args(["phone", "--yes"]).env("ODNU_TERMINAL_ID", &agent);
    let out = c.output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("only you let a phone in"), "{said}");
}

/// A stand-in Tailscale for a machine named box, which keeps what it serves and what it
/// was told; and a stand-in curl that finds the page there.
fn stand_in_tailscale(s: &Server) {
    script(
        &s.dir.join("desktop/tailscale"),
        r#"#!/bin/sh
dir=${0%/*}/..
echo "$*" >> "$dir/tailscale-told"
case "$*" in
  "status --json") echo '{"BackendState": "Running", "Self": {"DNSName": "box.tail1234.ts.net.", "CapMap": {"https": null}}}' ;;
  "serve status --json") cat "$dir/tailscale-serves" 2>/dev/null || echo '{}' ;;
  "serve --bg --https=443 http://127.0.0.1:"*)
    echo "{\"TCP\": {\"443\": {\"HTTPS\": true}}, \"Web\": {\"box.tail1234.ts.net:443\": {\"Handlers\": {\"/\": {\"Proxy\": \"$4\"}}}}}" > "$dir/tailscale-serves"
    echo "Available within your tailnet:" ;;
  "serve --https=443 off") rm "$dir/tailscale-serves" ;;
  *) echo "stand-in tailscale: $*" >&2; exit 1 ;;
esac
"#,
    );
    script(
        &s.dir.join("desktop/curl"),
        "#!/bin/sh\nfor a; do url=$a; done\necho \"$url\" >> \"${0%/*}/../curl-told\"\nprintf 200\n",
    );
}

#[test]
fn odnu_phone_sets_tailscale_up_shows_a_code_and_waits_for_the_phone() {
    let s = Server::start("");
    stand_in_tailscale(&s);
    let start = |s: &Server| {
        let mut child = s
            .cmd()
            .args(["phone", "--yes", "--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut said = String::new();
        while !said.contains("Waiting for it") {
            assert!(out.read_line(&mut said).unwrap() > 0, "it ended: {said}");
        }
        (child, out, said)
    };
    let (mut child, mut out, said) = start(&s);
    let status = Rpc::connect(&s).call("phone.status", json!({}))["result"].clone();
    let port = status["port"].as_u64().unwrap();
    assert_eq!(status["url"], "https://box.tail1234.ts.net");
    let told = s.lines_of("tailscale-told");
    let serve = format!("serve --bg --https=443 http://127.0.0.1:{port}");
    let status = "serve status --json";
    assert_eq!(told, ["status --json", status, &serve, status]);
    assert!(said.contains(&format!("tailscale {serve}")), "{said}");
    assert!(!said.contains("Funnel"), "its network has HTTPS: {said}");
    assert_eq!(s.lines_of("curl-told"), ["https://box.tail1234.ts.net"]);
    let words = "Or open https://box.tail1234.ts.net on the phone and type ";
    let code = said.split_once(words).map(|(_, rest)| &rest[..9]);
    let mut b = Browser::new(port as u16);
    b.host = "box.tail1234.ts.net".into();
    let origin = "Origin: https://box.tail1234.ts.net";
    let body = json!({"code": code.unwrap(), "name": "Pixel"}).to_string();
    assert_eq!(b.raw("POST", "/pair", &[origin], &body).status, 200);
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    assert!(child.wait().unwrap().success(), "{rest}");
    assert!(rest.contains("✓ Pixel is paired"), "{rest}");
    // A second phone: Tailscale carries the page already, and isn't told again. A code
    // that ran out of tries ends the wait.
    let before = s.lines_of("tailscale-told").len();
    let mut again = s.cmd();
    again
        .args(["phone"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null());
    let mut child = again.spawn().unwrap();
    s.eventually("a second code", Duration::from_secs(20), || {
        let status = Rpc::connect(&s).call("phone.status", json!({}));
        status["result"]["pairing"]
            .is_null()
            .then(|| status.to_string())
    });
    for _ in 0..5 {
        let body = json!({"code": "UUUUUUUU"}).to_string();
        assert_eq!(b.raw("POST", "/pair", &[origin], &body).status, 403);
    }
    let out = child.stdout.take().unwrap();
    let said = std::io::read_to_string(out).unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(1), "{said}");
    assert!(said.contains("Too many wrong codes"), "{said}");
    let told = s.lines_of("tailscale-told");
    assert_eq!(told[before..], ["status --json", "serve status --json"]);
    // On another port of this machine's: at the same address, with one word to Tailscale.
    let (mut child, _, said) = start(&s);
    child.kill().unwrap();
    child.wait().unwrap();
    let status = Rpc::connect(&s).call("phone.status", json!({}))["result"].clone();
    let moved = status["port"].as_u64().unwrap();
    assert_ne!(moved, port, "{said}");
    assert_eq!(status["url"], "https://box.tail1234.ts.net");
    let serve = format!("serve --bg --https=443 http://127.0.0.1:{moved}");
    let told = s.lines_of("tailscale-told");
    assert_eq!(told.iter().filter(|t| **t == serve).count(), 1, "{told:?}");
    // Off again: Tailscale carries it no more.
    let said = s.ok(&["phone", "off"]);
    assert!(said.contains("Tailscale carries it no more"), "{said}");
    assert_eq!(
        s.lines_of("tailscale-told").last().unwrap(),
        "serve --https=443 off"
    );
}

/// What `odnu phone` says when it can't go on, once it has ended by itself with a 1.
fn phone_gives_up(s: &Server, args: &[&str]) -> String {
    let mut c = s.cmd();
    c.args(["phone", "--port", "0"]).args(args);
    let mut child = c
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    s.eventually("it to give up", Duration::from_secs(20), || {
        let goes_on = child.try_wait().unwrap().is_none();
        goes_on.then(|| "it goes on".into())
    });
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert_eq!(out.status.code(), Some(1), "{said}");
    said
}

#[test]
fn odnu_phone_says_what_is_missing_and_leaves_nothing_behind() {
    let s = Server::start("");
    // A Tailscale that isn't signed in.
    script(
        &s.dir.join("desktop/tailscale"),
        "#!/bin/sh\necho '{\"BackendState\": \"NeedsLogin\", \"Self\": {\"DNSName\": \"\"}}'\n",
    );
    let said = phone_gives_up(&s, &[]);
    assert!(
        said.contains("Tailscale is here but not connected"),
        "{said}"
    );
    // Nobody to say yes: it shows what it would do, and does nothing.
    stand_in_tailscale(&s);
    let said = phone_gives_up(&s, &[]);
    assert!(said.contains("tailscale serve --bg --https=443"), "{said}");
    let told = s.lines_of("tailscale-told");
    assert!(!told.iter().any(|t| t.contains("--bg")), "{told:?}");
    let off = |s: &Server| {
        let status = Rpc::connect(s).call("phone.status", json!({}))["result"].clone();
        assert_eq!(
            (&status["on"], &status["port"]),
            (&json!(false), &Value::Null)
        );
        assert_eq!(status["pairing"], Value::Null, "{status}");
    };
    off(&s);
    // A Tailscale that names a page to open first, changes nothing and calls it done.
    let program = s.dir.join("desktop/tailscale");
    let stand_in = std::fs::read_to_string(&program).unwrap();
    let asks = stand_in.replace(
        "\"serve --bg --https=443 http://127.0.0.1:\"*)",
        "\"serve --bg \"*) echo 'To enable, visit: https://login.example'; exit 0;; none)",
    );
    assert_ne!(asks, stand_in);
    // Its network has no HTTPS yet, which is what the page is for.
    let asks = asks.replace(", \"CapMap\": {\"https\": null}", "");
    script(&program, &asks);
    script(&s.dir.join("desktop/curl"), "#!/bin/sh\nprintf 502\n");
    let said = phone_gives_up(&s, &["--yes"]);
    assert!(said.contains("https://login.example"), "{said}");
    assert!(
        said.contains("It offers Funnel too: leave that off"),
        "{said}"
    );
    assert!(said.contains("Tailscale doesn't carry it yet"), "{said}");
    off(&s);
    // One that carries it, but can't get to Odnu from where it runs: no code to scan.
    script(&program, &stand_in);
    let said = phone_gives_up(&s, &["--yes"]);
    assert!(said.contains("can't get to Odnu"), "{said}");
    let status = Rpc::connect(&s).call("phone.status", json!({}));
    assert_eq!(status["result"]["pairing"], Value::Null, "{status}");
}

// ---------------------------------------------------------------------------
// Agents in windows of their own
// ---------------------------------------------------------------------------

/// Milliseconds since the epoch, now.
fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.unwrap().as_millis() as u64
}

/// A time as an agent's log has it, `2026-12-26T10:00:00.000Z`.
fn iso(ms: u64) -> String {
    let (days, of_day) = ((ms / 86_400_000) as i64, ms % 86_400_000);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, (mp + 2) % 12 + 1);
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (of_day / 3_600_000, of_day / 60_000 % 60, of_day / 1000 % 60);
    format!(
        "{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}Z",
        of_day % 1000
    )
}

/// One of the Claude Code plugin's scripts.
fn plugin(script: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("plugin/scripts")
        .join(script)
}

/// What a command prints, given this to read. It has to end well.
fn fed(command: &mut Command, text: &str) -> String {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // One that reads nothing may be gone already.
    let _ = child.stdin.take().unwrap().write_all(text.as_bytes());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{command:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// An agent in a window of its own, as Odnu knows it: a process, the files it keeps the
/// way Claude Code does, and what its hooks say.
struct Own {
    process: std::process::Child,
    cwd: PathBuf,
    log: PathBuf,
    sessions: PathBuf,
    /// The server it tells.
    socket: PathBuf,
}

impl Own {
    /// One that works in `cwd`; its conversation is `talk`.
    fn open(s: &Server, cwd: &Path, talk: &str) -> Own {
        let config = s.dir.join("agent-files");
        let (logs, sessions) = (config.join("projects/app"), config.join("sessions"));
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::create_dir_all(&sessions).unwrap();
        let log = logs.join(format!("{talk}.jsonl"));
        std::fs::File::options()
            .create(true)
            .append(true)
            .open(&log)
            .unwrap();
        // A shell, which runs what it is given as an agent runs its commands. It leads a
        // process group, as what someone starts at a prompt does.
        let process = s
            .cmd_of("sh")
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        Own {
            process,
            cwd: cwd.to_path_buf(),
            log,
            sessions,
            socket: s.socket(),
        }
    }

    fn pid(&self) -> u32 {
        self.process.id()
    }

    /// Have it run a command, and what the command printed.
    fn runs(&mut self, s: &Server, command: &str) -> String {
        let (out, ended) = (s.dir.join("ran.txt"), s.dir.join("ran.ended"));
        let _ = std::fs::remove_file(&ended);
        let line = format!(
            "{command} > '{}' 2>&1; : > '{}'\n",
            out.display(),
            ended.display()
        );
        let stdin = self.process.stdin.as_mut().unwrap();
        stdin.write_all(line.as_bytes()).unwrap();
        s.eventually(command, Duration::from_secs(10), || {
            (!ended.exists()).then(|| std::fs::read_to_string(&out).unwrap_or_default())
        });
        std::fs::read_to_string(out).unwrap()
    }

    /// One of Claude Code's events, through a script of the plugin's: what the script
    /// answers, or null.
    fn hook(&self, s: &Server, script: &str, event: &str, more: Value) -> Value {
        self.hook_in("cli", s, script, event, more)
    }

    /// The same, of a Claude Code that was started by `entrypoint`.
    fn hook_in(
        &self,
        entrypoint: &str,
        s: &Server,
        script: &str,
        event: &str,
        more: Value,
    ) -> Value {
        let mut e = json!({
            "hook_event_name": event, "cwd": self.cwd, "transcript_path": self.log,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let mut hook = s.cmd_of("sh");
        hook.arg(plugin(script))
            .env("CLAUDE_PID", self.pid().to_string())
            .env("CLAUDE_CODE_ENTRYPOINT", entrypoint)
            .env("ONLY_THE_HOOK_HAS_THIS", "1");
        let said = fed(&mut hook, &e.to_string());
        match said.trim() {
            "" => Value::Null,
            json => serde_json::from_str(json).unwrap(),
        }
    }

    /// Its own file says what it does from now on.
    fn does(&self, status: &str, waits_for: Option<&str>) {
        let file = self.sessions.join(format!("{}.json", self.pid()));
        let says = json!({
            "pid": self.pid(), "sessionId": self.log.file_stem().unwrap().to_str(),
            "startedAt": now_ms(), "status": status, "statusUpdatedAt": now_ms(),
            "waitingFor": waits_for,
        });
        std::fs::write(file.with_extension("new"), says.to_string()).unwrap();
        std::fs::rename(file.with_extension("new"), file).unwrap();
    }

    /// Its log goes on with an entry of this type.
    fn logs(&self, kind: &str) {
        let mut log = std::fs::File::options()
            .append(true)
            .open(&self.log)
            .unwrap();
        writeln!(log, "{}", json!({"type": kind, "timestamp": iso(now_ms())})).unwrap();
    }

    /// What one of its hooks tells Odnu, and the answer.
    fn tells(&self, event: &str, more: Value) -> Value {
        let mut said = json!({
            "app": "claude-code", "name": "claude", "event": event, "pid": self.pid(),
            "cwd": self.cwd, "log": self.log,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            said[k.as_str()] = v.clone();
        }
        let answer = Rpc::connect_to(&self.socket).call("agent.event", said);
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    fn asked(&self, text: &str, turn: &str) -> Value {
        self.does("busy", None);
        self.tells("prompt", json!({"text": text, "turn": turn}))
    }

    /// It is done, and idle.
    fn done(&self, said: &str, turn: &str) {
        self.tells("done", json!({"text": said, "turn": turn}));
        self.does("idle", None);
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

#[test]
fn an_agent_in_a_window_of_its_own_has_its_turns_recorded_and_hears_of_an_undo() {
    let s = Server::start("");
    let repo = s.repo("app");
    let agent = Own::open(&s, &repo, "talk");
    agent.does("idle", None);
    let id = agent.tells("start", json!({}))["terminal"].clone();
    let id = id.as_str().unwrap();
    let t = s.get(id);
    assert_eq!(t["name"], "claude", "{t}");
    assert_eq!(t["outside"], true, "{t}");
    assert_eq!(t["life"], "running", "{t}");
    assert_eq!(t["project"]["name"], "app", "{t}");
    assert!(s.ok(&["read", id]).contains("a window of its own"));

    // The answer to a prompt comes with the start's snapshot taken.
    let answer = agent.asked("write a greeting", "p1");
    assert_eq!(answer["turn"], 1, "{answer}");
    assert_eq!(answer["recorded"], true, "{answer}");
    assert_eq!(answer["undone"], json!([]), "{answer}");
    assert_eq!(s.turns(&[id])[0]["base"].as_str().map(str::len), Some(40));
    assert_eq!(s.get(id)["summary"], "working");
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    // A message sent while it works is no turn of its own.
    let answer = agent.tells("prompt", json!({"text": "in English", "turn": "p1"}));
    assert_eq!(answer["turn"], 1, "{answer}");
    assert_eq!(s.turns(&[id]).len(), 1);
    // It asks for something, and goes on once it is answered.
    let asks = json!({"kind": "permission", "text": "Bash: rm greeting.old", "turn": "p1"});
    agent.tells("blocked", asks);
    let t = s.get(id);
    assert_eq!(t["attention"]["reason"], "blocked", "{t}");
    assert_eq!(t["attention"]["msg"], "Bash: rm greeting.old", "{t}");
    agent.tells("working", json!({"turn": "p1"}));
    assert_eq!(s.get(id)["summary"], "working");
    agent.done("It greets now.\n\nIn English.", "p1");
    let turn = s.settled_turn(id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["end_state"], "done", "{turn}");
    assert_eq!(turn["end_msg"], "It greets now. In English.", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    assert_eq!(turn["log"], agent.log.to_str().unwrap(), "{turn}");
    let screen = s.ok(&["read", id]);
    for said in [
        "> write a greeting",
        "? Bash: rm greeting.old",
        "In English.",
    ] {
        assert!(screen.contains(said), "{said:?} in {screen}");
    }

    // A word about some other turn, late, takes nothing up again.
    agent.tells("blocked", json!({"text": "Bash: ls", "turn": "p0"}));
    let t = s.get(id);
    assert_eq!(
        (&t["turn_open"], &t["summary"]),
        (&json!(false), &json!("done")),
        "{t}"
    );

    // Undone here, it hears of it with its next prompt, once.
    s.ok(&["undo", id, "1"]);
    assert!(!repo.join("greeting.txt").exists());
    let answer = agent.asked("never mind", "p2");
    assert_eq!(answer["turn"], 2, "{answer}");
    let undone = json!([{"turn": 1, "input": "write a greeting", "files": ["greeting.txt"]}]);
    assert_eq!(answer["undone"], undone, "{answer}");
    agent.done("All right.", "p2");
    s.settled_turn(id, 2);
    let answer = agent.asked("bring it back after all", "p3");
    assert_eq!(answer["undone"], json!([]), "{answer}");
    agent.done("", "p3");
    s.settled_turn(id, 3);
    s.ok(&["redo", id, "1"]);
    let answer = agent.asked("thanks", "p4");
    assert_eq!(answer["redone"], undone, "{answer}");
    agent.done("", "p4");
    s.settled_turn(id, 4);
    // Its turns are taken where it says it works, not where it was started.
    let other = s.repo("other");
    agent.tells(
        "prompt",
        json!({"text": "over there", "turn": "p5", "cwd": other}),
    );
    let turn = &s.turns(&[id])[4];
    assert!(turn["repo"].as_str().unwrap().ends_with("/other"), "{turn}");
}

#[test]
fn nothing_is_typed_into_an_agent_in_a_window_of_its_own_or_ended_from_here() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut agent = Own::open(&s, &repo, "talk");
    let answer = agent.asked("hello", "p1");
    let id = answer["terminal"].as_str().unwrap().to_string();
    for (args, there) in [
        (vec!["send", &id, "hi"], "type to it there"),
        (vec!["keys", &id, "enter"], "type to it there"),
        (vec!["kill", &id], "end it there"),
        (vec!["restart", &id], "start it again there"),
        (vec!["reviewer", &id], "can't type tasks to it"),
    ] {
        let out = s.cli(&args);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(!out.status.success(), "{args:?}");
        assert!(said.contains(there), "{args:?}: {said}");
    }
    // Forgetting it, or stopping the server with all it runs, leaves the program alone.
    s.ok(&["rm", &id, "--force"]);
    std::thread::sleep(Duration::from_millis(500));
    assert!(agent.process.try_wait().unwrap().is_none());
    agent.asked("hello again", "p2");
    s.ok(&["server", "stop", "--kill"]);
    std::thread::sleep(Duration::from_millis(500));
    assert!(agent.process.try_wait().unwrap().is_none());
    // What isn't a prompt or a start, from an agent nobody heard of, is nothing to record.
    s.ok(&["server", "start"]);
    let answer = agent.tells("done", json!({"turn": "p2"}));
    assert_eq!(answer["terminal"], Value::Null, "{answer}");
}

#[test]
fn what_an_agents_hooks_leave_out_is_read_from_its_own_files() {
    let s = Server::start("");
    let repo = s.repo("app");
    let agent = Own::open(&s, &repo, "talk");
    let id = agent.asked("one", "p1")["terminal"].clone();
    let id = id.as_str().unwrap();
    let sees = |what: &str, field: fn(&Value) -> Value, want: Value| {
        s.eventually(what, Duration::from_secs(10), || {
            let t = s.get(id);
            (field(&t) != want).then(|| t.to_string())
        });
    };
    // A question no hook tells of, its answer, and an interrupt.
    agent.does("waiting", Some("input needed"));
    sees(
        "the question",
        |t| t["attention"]["kind"].clone(),
        json!("question"),
    );
    agent.does("busy", None);
    sees("the answer", |t| t["summary"].clone(), json!("working"));
    // A hook that tells of a question late, once it was answered, changes nothing for long.
    let late = json!({"kind": "permission", "text": "Bash: ls", "turn": "p1"});
    agent.tells("blocked", late);
    assert_eq!(s.get(id)["attention"]["reason"], "blocked");
    sees(
        "its being at work",
        |t| t["summary"].clone(),
        json!("working"),
    );
    agent.does("idle", None);
    let turn = s.settled_turn(id, 1);
    assert_eq!(turn["end_state"], "idle", "{turn}");

    // What its file said before the prompt is old: it is about to say that it works.
    agent.does("idle", None);
    std::thread::sleep(Duration::from_millis(5));
    agent.tells("prompt", json!({"text": "one more", "turn": "p1b"}));
    std::thread::sleep(Duration::from_millis(1600));
    assert_eq!(s.get(id)["turn_open"], true);
    agent.done("One.", "p1b");
    s.settled_turn(id, 2);

    // It says it is done, and another hook has it carry on: the turn is still the same.
    agent.asked("two", "p2");
    agent.tells("done", json!({"text": "Done?", "turn": "p2"}));
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(s.get(id)["turn_open"], true);
    std::thread::sleep(Duration::from_millis(5));
    agent.logs("user");
    std::thread::sleep(Duration::from_millis(700));
    std::fs::write(repo.join("two.txt"), "2\n").unwrap();
    agent.done("Done now.", "p2");
    let turn = s.settled_turn(id, 3);
    assert_eq!(turn["end_msg"], "Done now.", "{turn}");
    assert_eq!(turn["files"][0]["path"], "two.txt", "{turn}");

    // Without such a file, what it logs after a prompt it waited at is its going on, and
    // its word that it is done is its turn's end, recorded when that is answered.
    std::fs::remove_file(agent.sessions.join(format!("{}.json", agent.pid()))).unwrap();
    let ask = |event: &str, more: Value| agent.tells(event, more);
    ask("prompt", json!({"text": "three", "turn": "p3"}));
    ask(
        "blocked",
        json!({"kind": "permission", "text": "Bash: ls", "turn": "p3"}),
    );
    sees(
        "the prompt",
        |t| t["attention"]["kind"].clone(),
        json!("permission"),
    );
    std::thread::sleep(Duration::from_millis(5));
    agent.logs("last-prompt");
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(s.get(id)["attention"]["reason"], "blocked");
    agent.logs("user");
    sees("its going on", |t| t["summary"].clone(), json!("working"));
    std::fs::write(repo.join("three.txt"), "3\n").unwrap();
    let answer = ask("done", json!({"text": "Three.", "turn": "p3"}));
    assert_eq!(answer["recorded"], true, "{answer}");
    let turn = &s.turns(&[id])[3];
    assert_eq!(turn["files"][0]["path"], "three.txt", "{turn}");
    // It carried on all the same: its next end is the one that counts.
    std::fs::write(repo.join("four.txt"), "4\n").unwrap();
    ask("done", json!({"text": "And four.", "turn": "p3"}));
    let turn = s.settled_turn(id, 4);
    assert_eq!(turn["end_msg"], "And four.", "{turn}");
    assert_eq!(turn["files"].as_array().unwrap().len(), 2, "{turn}");
}

#[test]
fn an_agent_in_a_window_of_its_own_outlives_the_server_and_leaves_its_turns() {
    let s = Server::start("");
    let repo = s.repo("app");
    let agent = Own::open(&s, &repo, "talk");
    let id = agent.asked("one", "p1")["terminal"].clone();
    let id = id.as_str().unwrap();
    std::fs::write(repo.join("one.txt"), "1\n").unwrap();
    // The server is replaced in the middle of a turn: the turn goes on.
    s.ok(&["server", "stop"]);
    s.ok(&["server", "start"]);
    let t = s.get(id);
    assert_eq!(t["outside"], true, "{t}");
    assert_eq!(t["summary"], "working", "{t}");
    std::fs::write(repo.join("more.txt"), "more\n").unwrap();
    agent.done("One.", "p1");
    let turn = s.settled_turn(id, 1);
    assert_eq!(turn["files"].as_array().unwrap().len(), 2, "{turn}");
    assert_eq!(turn["error"], Value::Null, "{turn}");

    // Its window is closed: it leaves the list, and its turns stay to be undone.
    drop(agent);
    let listed = || -> Vec<Value> { serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap() };
    s.eventually("its leaving", Duration::from_secs(5), || {
        (!listed().is_empty()).then(|| format!("{:?}", listed()))
    });
    s.ok(&["undo", id, "1"]);
    assert!(!repo.join("one.txt").exists());

    // The same conversation in another process is the same terminal, and hears of it.
    let again = Own::open(&s, &repo, "talk");
    let answer = again.asked("two", "p2");
    assert_eq!(answer["terminal"], *id, "{answer}");
    assert_eq!(answer["turn"], 2, "{answer}");
    assert_eq!(answer["undone"][0]["turn"], 1, "{answer}");
    assert_eq!(listed().len(), 1);
    // Another conversation is another; one that ends without a turn leaves nothing.
    let other = Own::open(&s, &repo, "other");
    let answer = other.tells("start", json!({}));
    assert_eq!(answer["name"], "claude-2", "{answer}");
    other.tells("exit", json!({}));
    assert_eq!(listed().len(), 1);

    // One that ends while no server runs comes back as an earlier run's turns.
    std::fs::write(repo.join("two.txt"), "2\n").unwrap();
    s.ok(&["server", "stop"]);
    drop(again);
    s.ok(&["server", "start"]);
    assert_eq!(listed().len(), 0);
    let turns = s.turns(&[]);
    assert_eq!(turns.len(), 2, "{turns:?}");
    let last = turns.iter().find(|t| t["turn"] == 2).unwrap();
    assert_eq!(last["state"], "finished", "{last}");
    assert_eq!(last["files"][0]["path"], "two.txt", "{last}");
}

#[test]
fn the_claude_code_plugin_has_turns_recorded_answers_its_commands_and_tells_of_an_undo() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    s.ok(&["server", "stop"]);
    let agent = Own::open(&s, &repo, "talk");
    let prompt = |text: &str, id: &str| {
        let more = json!({"prompt": text, "prompt_id": id});
        agent.hook(&s, "event.sh", "UserPromptSubmit", more)
    };
    // The first session starts the server, with the agent's own environment.
    // It says so, once.
    let start = || agent.hook(&s, "start.sh", "SessionStart", json!({"source": "startup"}));
    let said = start()["systemMessage"].as_str().unwrap().to_string();
    assert!(said.contains("/odnu:undo takes back the latest"), "{said}");
    assert_eq!(start(), Value::Null);
    let t = s.get("claude");
    assert_eq!(
        (&t["outside"], &t["summary"]),
        (&json!(true), &json!("idle")),
        "{t}"
    );
    assert_eq!(t["pid"], agent.pid(), "{t}");
    let id = t["id"].as_str().unwrap();
    let server: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    if let Ok(env) = std::fs::read(format!("/proc/{}/environ", server["pid"])) {
        let leaked = String::from_utf8_lossy(&env).contains("ONLY_THE_HOOK_HAS_THIS");
        assert!(!leaked, "the server has the hook's environment");
    }

    assert_eq!(prompt("Tidy up", "p1"), Value::Null);
    std::fs::remove_file(repo.join("README.md")).unwrap();
    let asks = json!({"tool_name": "Bash", "tool_input": {"command": "rm notes"}});
    agent.hook(&s, "event.sh", "PermissionRequest", asks);
    assert_eq!(s.get(id)["attention"]["msg"], "Bash: rm notes");
    let stop = json!({"prompt_id": "p1", "last_assistant_message": "Tidy."});
    agent.hook(&s, "event.sh", "Stop", stop);
    // Its answer came once the turn's end was in the ledger.
    let turn = &s.turns(&[id])[0];
    assert_eq!(turn["files"][0]["path"], "README.md", "{turn}");
    assert_eq!(turn["end_msg"], "Tidy.", "{turn}");

    // Its commands are answered without the agent, and take no turn.
    let answer = prompt("/odnu:turns", "p2");
    assert_eq!(answer["decision"], "block", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("1  \"Tidy up\": README.md, +0 -1"),
        "{reason}"
    );
    let answer = prompt("/odnu:undo", "p3");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("Undone: turn 1, \"Tidy up\"."),
        "{reason}"
    );
    assert!(repo.join("README.md").exists());
    let nothing = prompt("/odnu:undo", "p4");
    let reason = nothing["reason"].as_str().unwrap();
    assert!(reason.contains("nothing to undo"), "{reason}");
    // An app that runs Claude Code draws the answer as Markdown.
    let more = json!({"prompt": "/odnu:turns"});
    let answer = agent.hook_in("t3-code", &s, "event.sh", "UserPromptSubmit", more);
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains(":  \n  1  \"Tidy up\": `README.md`, +0 -1, undone  \n"),
        "{reason}"
    );
    assert_eq!(s.turns(&[id]).len(), 1);
    // It hears of the undo with its next prompt.
    let answer = prompt("Go on", "p5");
    let told = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        told.contains("undid your turn 1 (\"Tidy up\", which changed README.md)"),
        "{told}"
    );
    agent.hook(&s, "event.sh", "Interrupt", json!({"prompt_id": "p5"}));
    s.eventually("the interrupt", Duration::from_secs(5), || {
        let t = s.get(id);
        (t["summary"] != "idle").then(|| t.to_string())
    });

    // An agent it starts itself works in its turn, and is no agent of its own.
    let inner = s.cmd_of("sleep").arg("60").spawn().unwrap();
    let inner = Own {
        process: inner,
        cwd: repo.clone(),
        log: s.dir.join("inner.jsonl"),
        sessions: s.dir.clone(),
        socket: s.socket(),
    };
    let mut answer = Value::Null;
    let mut outer = Own::open(&s, &repo, "outer");
    outer.tells("start", json!({}));
    let started = outer.runs(&s, "sleep 60 & echo $!");
    let child: u32 = started.trim().parse().unwrap();
    for (pid, within) in [(child, true), (inner.pid(), false)] {
        answer = Rpc::connect(&s).call(
            "agent.event",
            json!({"app": "claude-code", "event": "start", "pid": pid, "cwd": repo}),
        );
        assert_eq!(answer["result"]["within"].is_string(), within, "{answer}");
    }
    assert!(answer["result"]["terminal"].is_string(), "{answer}");

    // Its window is closed.
    agent.hook(
        &s,
        "event.sh",
        "SessionEnd",
        json!({"reason": "prompt_input_exit"}),
    );
    let listed: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    assert!(listed.iter().all(|t| t["id"] != id), "{listed:?}");
}

#[test]
fn the_plugin_says_what_is_missing_and_never_holds_claude_code_up() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let run = |script: &str, dir: &Path, text: &str| -> String {
        let mut c = Command::new("/bin/sh");
        c.arg(plugin(script))
            .env("PATH", dir)
            .env("HOME", dir)
            .env("ODNU_RUNTIME_DIR", s.dir.join("nowhere"));
        fed(&mut c, text)
    };
    let start = json!({"hook_event_name": "SessionStart"}).to_string();
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "Hi"}).to_string();
    let empty = s.dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let elsewhere = [
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/home/linuxbrew/.linuxbrew/bin",
    ];
    if !elsewhere.iter().any(|d| Path::new(d).join("odnu").exists()) {
        let said = run("start.sh", &empty, &start);
        assert!(said.contains("Install it: https://odnu.dev"), "{said}");
        assert_eq!(run("event.sh", &empty, &prompt), "");
    }
    // An Odnu that has no such command refuses it with 2, which would block a prompt.
    let old = s.dir.join("old");
    std::fs::create_dir_all(&old).unwrap();
    script(
        &old.join("odnu"),
        "#!/bin/sh\necho 'unrecognized' >&2; exit 2\n",
    );
    let said = run("start.sh", &old, &start);
    assert!(said.contains("needs 0.28 or later"), "{said}");
    assert_eq!(run("event.sh", &old, &prompt), "");
    // What isn't an event is nothing to say anything about.
    let odnu = Path::new(BIN).parent().unwrap();
    assert_eq!(run("event.sh", odnu, "{not json"), "");
    assert!(!s.dir.join("nowhere").exists());
}

#[test]
fn a_reviewer_started_with_odnus_tools_reads_and_answers_with_them() {
    let s = Server::start("");
    let repo = s.repo("app");
    let hold = s.dir.join("reviews-may-end");
    let rev = reviewer_agent_run(
        &s,
        "rev",
        &s.worktree(&repo, "rev"),
        &[("FAKE_REVIEWER_HOLD", hold.to_str().unwrap())],
        &[],
        &[
            "--allowedTools",
            "mcp__odnu__show_turn",
            "mcp__odnu__note_turn",
            "Bash(cargo test *)",
        ],
    );
    let cwd = repo.to_str().unwrap();
    let alpha = first_field(&s.ok(&[
        "run", "--bg", "--name", "alpha", "--cwd", cwd, "--", "sh", FAKE,
    ]));
    s.eventually("alpha ready", Duration::from_secs(5), || {
        let t = s.get(&alpha);
        (t["summary"] != "idle").then(|| t.to_string())
    });
    // The first goes at once; the next two come in while it is read, and go together.
    for (n, task) in ["one", "two", "three"].into_iter().enumerate() {
        s.ok(&["send", &alpha, task, "--wait", "--timeout", "10"]);
        s.settled_turn(&alpha, n + 1);
    }
    std::fs::write(&hold, "").unwrap();
    s.eventually("three reviews", Duration::from_secs(20), || {
        let notes = notes_of(&s, &alpha);
        (notes.iter().filter(|n| !n.is_empty()).count() < 3).then(|| format!("{notes:?}"))
    });
    // Signed by its terminal, so each answers its task.
    let read = "read it: NOTES.fake.md looks right".to_string();
    let note = (format!("rev {rev}"), "ok".to_string(), read);
    for notes in notes_of(&s, &alpha) {
        assert_eq!(notes, std::slice::from_ref(&note));
    }
    let tasks: Vec<String> = s
        .turns(&[&rev])
        .iter()
        .map(|t| t["input"].as_str().unwrap_or("").to_string())
        .collect();
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    let which = format!("tool (terminal {alpha}, turn 2, then 3): what the agent was asked");
    assert!(tasks[1].contains(&which), "{}", tasks[1]);
    assert!(!tasks.concat().contains("`odnu "), "{tasks:?}");
}

#[test]
fn the_plugin_says_so_where_there_is_no_git_repository_and_notices_one_made_later() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let folder = s.dir.join("plain");
    std::fs::create_dir(&folder).unwrap();
    let file = folder.join("new.txt");
    let agent = Own::open(&s, &folder, "talk");
    let start = || agent.hook(&s, "start.sh", "SessionStart", json!({}));
    let no_git = "this folder isn't in one. `git init` makes it one";
    let said = start()["systemMessage"].as_str().unwrap().to_string();
    assert!(said.contains(no_git), "{said}");
    assert_eq!(start(), Value::Null, "said once");
    let turn = |ask: &str, n: usize, writes: &str| {
        let id = format!("p{n}");
        agent.asked(ask, &id);
        std::fs::write(&file, writes).unwrap();
        agent.done("Done.", &id);
        s.settled_turn(s.get("claude")["id"].as_str().unwrap(), n);
    };
    let command = |text: &str| -> String {
        let said = agent.hook(&s, "event.sh", "UserPromptSubmit", json!({"prompt": text}));
        said["reason"].as_str().unwrap().to_string()
    };
    // What wasn't recorded isn't said to have changed nothing.
    turn("write a file", 1, "1\n");
    let listed = command("/odnu:turns");
    let line = "1  \"write a file\": not recorded: not in a git repository";
    assert!(listed.contains(line) && listed.contains(no_git), "{listed}");
    for undo in ["/odnu:undo", "/odnu:undo 1"] {
        let said = command(undo);
        assert!(said.starts_with("Turn 1 wasn't recorded"), "{said}");
        assert!(said.contains(no_git), "{said}");
    }
    // The server that saw it without one sees that it has become one.
    let git = |args: &[&str]| {
        let done = Command::new("git").args(args).current_dir(&folder).status();
        assert!(done.unwrap().success(), "git {args:?}");
    };
    git(&["init", "-q"]);
    let said = command("/odnu:undo");
    assert!(said.contains("so later turns are recorded"), "{said}");
    let said = start()["systemMessage"].as_str().unwrap().to_string();
    assert!(said.starts_with("Odnu records your turns here"), "{said}");
    turn("change it", 2, "2\n");
    let said = command("/odnu:undo");
    assert!(said.starts_with("Undone: turn 2, \"change it\"."), "{said}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\n");
    // Nor is an earlier turn undone in place of one that couldn't be recorded.
    turn("once more", 3, "3\n");
    let index = folder.join(".git/index");
    std::fs::write(&index, "no index").unwrap();
    turn("and again", 4, "4\n");
    std::fs::remove_file(&index).unwrap();
    let said = command("/odnu:undo");
    let why = "Turn 4 wasn't recorded, so it can't be undone: snapshot failed";
    assert!(said.starts_with(why), "{said}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "4\n");
}

#[test]
fn an_agent_reads_undoes_and_notes_turns_through_the_model_context_protocol() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut agent = Own::open(&s, &repo, "talk");
    agent.asked("add a file", "p1");
    std::fs::write(repo.join("new.txt"), "one\ntwo\n").unwrap();
    agent.done("Added.", "p1");
    let id = s.get("claude")["id"].as_str().unwrap().to_string();
    s.settled_turn(&id, 1);
    agent.asked("take it back", "p2");
    let requests = s.dir.join("requests.jsonl");
    let mut ask = |name: &str, args: Value| -> (String, bool) {
        let lines = [
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                "params": {"protocolVersion": "2025-11-25"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": args}}),
        ];
        let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
        std::fs::write(&requests, lines.join("\n")).unwrap();
        let out = agent.runs(&s, &format!("odnu mcp < '{}'", requests.display()));
        let answers: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(answers.len(), 2, "{out}");
        let r = &answers[1]["result"];
        let text = r["content"][0]["text"].as_str().unwrap().to_string();
        (text, r["isError"] == true)
    };
    // Without a terminal, its own is meant.
    let (agents, _) = ask("agents", json!({}));
    let own = format!("{id} claude, you: working");
    assert!(agents.contains(&own), "{agents}");
    let (turns, _) = ask("turns", json!({}));
    assert!(turns.contains("1 file (+2 -0): new.txt"), "{turns}");
    assert!(turns.contains("asked: add a file"), "{turns}");
    let (shown, _) = ask("show_turn", json!({}));
    assert!(
        shown.contains("add a file") && shown.contains("+two"),
        "{shown}"
    );
    let (one, _) = ask("show_turn", json!({"turn": 1, "path": "new.txt"}));
    assert!(one.starts_with("diff --git"), "{one}");
    // It asks in the middle of a turn of its own, as an agent always does: that turn
    // doesn't hold it up. Another's does.
    let other = Own::open(&s, &repo, "other");
    other.asked("look around", "o1");
    let (refused, failed) = ask("undo_turn", json!({"turn": 1}));
    assert!(
        failed && refused.contains("is in a turn in the same folder"),
        "{refused}"
    );
    other.tells("exit", json!({}));
    let (undone, failed) = ask("undo_turn", json!({"turn": 1}));
    assert!(
        !failed && undone.contains("turn 1 is undone; deleted: new.txt"),
        "{undone}"
    );
    assert!(!repo.join("new.txt").exists());
    ask("redo_turn", json!({"turn": 1}));
    std::fs::write(repo.join("new.txt"), "mine now\n").unwrap();
    let (refused, failed) = ask("undo_turn", json!({"turn": 1}));
    assert!(
        failed && refused.contains("changed after it: new.txt"),
        "{refused}"
    );
    let note = json!({"terminal": id, "turn": 1, "verdict": "look", "text": "no test"});
    ask("note_turn", note);
    let turn = &s.turns(&[&id])[0];
    assert_eq!(turn["notes"][0]["text"], "no test", "{turn}");
    assert_eq!(turn["notes"][0]["by"], format!("claude {id}"), "{turn}");
    // On the command line it goes by `me`.
    let mine = agent.runs(&s, "odnu turns me --json");
    assert!(mine.contains("\"new.txt\""), "{mine}");
    let out = s.cli(&["turns", "me"]);
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(said.contains("Odnu has neither"), "{said}");
}

#[test]
fn an_agent_in_a_window_of_its_own_is_notified_here_only_when_asked_for() {
    let asks = |agent: &Own| {
        agent.asked("clean up", "p1");
        let what = json!({"kind": "permission", "text": "Bash: rm notes", "turn": "p1"});
        agent.tells("blocked", what)["terminal"].clone()
    };
    // Whoever sits at its window sees it there.
    let s = Server::start(NOTES);
    let agent = Own::open(&s, &s.repo("app"), "talk");
    asks(&agent);
    s.settled_lines("notes", 0);
    let s = Server::start(&format!("{NOTES}outside = true\n"));
    let agent = Own::open(&s, &s.repo("app"), "talk");
    let id = asks(&agent);
    assert_eq!(
        s.settled_lines("notes", 1),
        [format!(
            "blocked|permission|{}|claude in app needs your permission|Bash: rm notes",
            id.as_str().unwrap()
        )]
    );
}

#[test]
fn the_tui_shows_what_runs_and_drops_an_agent_whose_window_closed() {
    let s = Server::start("");
    let repo = s.repo("app");
    s.ok(&["--session", "inner", "server", "start"]);
    let turn = |agent: &mut Own, text: &str| {
        agent.socket = s.dir.join("inner.sock");
        agent.asked(text, text);
        agent.done("Done.", text);
    };
    // One that left its turns comes first in every list of all there is.
    let mut first = Own::open(&s, &repo, "first");
    turn(&mut first, "first task");
    drop(first);
    let listed = || -> Vec<Value> {
        let all = s.ok(&["--session", "inner", "ls", "--json"]);
        serde_json::from_str(&all).unwrap()
    };
    let until = |what: &str, n: usize| {
        s.eventually(what, Duration::from_secs(10), || {
            let all = listed();
            (all.len() != n).then(|| format!("{all:?}"))
        });
    };
    until("its leaving", 0);
    // With only its turns there, the TUI starts a shell, as it does with nothing at all.
    let pane = tui_on_inner(&s);
    until("a shell", 1);
    let screen = s.ok(&["read", &pane]);
    assert!(!screen.contains("> first task"), "{screen}");
    s.ok(&["rm", &pane, "--force"]);
    let shell = listed()[0]["id"].as_str().unwrap().to_string();
    s.ok(&["--session", "inner", "rm", &shell, "--force"]);
    let mut second = Own::open(&s, &repo, "second");
    turn(&mut second, "second task");
    let shown = |pane: &str, what: &str, not: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let screen = s.ok(&["read", pane]);
            (!screen.contains(what) || screen.contains(not)).then_some(screen)
        });
    };
    let pane = tui_on_inner(&s);
    shown(&pane, "> second task", "> first task");
    // Its own window closes while it shows here: what runs shows instead.
    s.ok(&[
        "--session",
        "inner",
        "run",
        "--bg",
        "--name",
        "shell",
        "--",
        "cat",
    ]);
    drop(second);
    shown(&pane, "shell t", "> second task");
}

#[test]
fn the_plugins_files_are_whole_and_its_skill_is_the_repositorys() {
    use std::os::unix::fs::PermissionsExt;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let json = |path: &str| -> Value { serde_json::from_str(&read(path)).unwrap() };
    assert_eq!(
        read("plugin/skills/odnu/SKILL.md"),
        read("skills/odnu/SKILL.md"),
        "copy skills/odnu/SKILL.md over the plugin's"
    );
    // Behind this version, nobody who has the plugin would get what changed in it.
    let number =
        |version: &str| -> Vec<u32> { version.split('.').map(|n| n.parse().unwrap()).collect() };
    let version = json("plugin/.claude-plugin/plugin.json")["version"].clone();
    let version = version.as_str().unwrap();
    assert!(
        number(version) >= number(env!("CARGO_PKG_VERSION")),
        "{version}"
    );
    // Each script it runs is there, and the MCP server's can be run by itself: on Windows,
    // where Claude Code can't run a shell script, its name finds the .cmd beside it.
    let hooks = json("plugin/hooks/hooks.json")["hooks"].to_string();
    let runs = format!("{hooks}{}", json("plugin/.mcp.json"));
    let mut scripts: Vec<&str> = runs
        .split("${CLAUDE_PLUGIN_ROOT}/")
        .skip(1)
        .map(|rest| rest.split(['"', '\\']).next().unwrap())
        .collect();
    scripts.sort_unstable();
    scripts.dedup();
    assert_eq!(
        scripts,
        ["scripts/event.sh", "scripts/mcp", "scripts/start.sh"]
    );
    for path in scripts {
        let mode = std::fs::metadata(root.join("plugin").join(path)).unwrap();
        assert_ne!(mode.permissions().mode() & 0o100, 0, "{path}");
    }
    assert!(root.join("plugin/scripts/mcp.cmd").exists());
}

#[test]
fn an_agent_in_one_of_odnus_terminals_is_told_of_an_undo_and_recorded_once() {
    let s = Server::start("");
    let repo = s.repo("app");
    let cwd = repo.to_str().unwrap();
    let id = first_field(&s.ok(&["run", "--bg", "--name", "shell", "--cwd", cwd, "--", "sh"]));
    let pid = s.get(&id)["pid"].as_u64().unwrap();
    let hook = |pid: u64, terminal: &str| {
        let event = json!({"app": "claude-code", "name": "claude", "event": "prompt",
            "pid": pid, "terminal": terminal, "cwd": repo, "text": "Hi", "turn": "p1"});
        Rpc::connect(&s).call("agent.event", event)["result"].clone()
    };
    let listed = || -> usize {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        all.len()
    };
    // One that runs there reports there: its hook adds nothing but the news.
    let answer = hook(pid, &id);
    assert_eq!(answer["terminal"], *id, "{answer}");
    assert_eq!(answer["undone"], json!([]), "{answer}");
    assert_eq!((listed(), s.turns(&[&id]).len()), (1, 0));
    // A prompt its hook answers opened a turn there, and is none.
    let says = |state: &str| {
        let osc = format!("printf '\\033]7501;state={state}:app=claude-code\\033\\134'");
        s.ok(&["send", &id, &osc]);
        s.eventually(state, Duration::from_secs(5), || {
            let t = s.get(&id);
            (t["summary"] != state).then(|| t.to_string())
        });
    };
    says("working");
    assert_eq!(s.turns(&[&id]).len(), 1);
    let answered = json!({"app": "claude-code", "event": "answered", "pid": pid, "terminal": id});
    Rpc::connect(&s).call("agent.event", answered);
    assert_eq!(s.turns(&[&id]).len(), 0);
    says("idle");
    assert_eq!(s.turns(&[&id]).len(), 0);
    // An editor opened from it hands the terminal's name on, and isn't in it. Nor is one
    // whose terminal is long gone.
    let mut kept = Vec::new();
    for (talk, terminal, n) in [("editor", id.as_str(), 2), ("stale", "t99", 3)] {
        let mut agent = Own::open(&s, &repo, talk);
        let answer = hook(agent.pid().into(), terminal);
        assert_eq!(answer["recorded"], true, "{talk}: {answer}");
        assert_eq!(listed(), n, "{talk}");
        let me = agent.runs(&s, &format!("ODNU_TERMINAL_ID={terminal} odnu get me"));
        let me: Value = serde_json::from_str(&me).unwrap();
        assert_eq!(me["id"], answer["terminal"], "{talk}: {me}");
        kept.push(agent);
    }
    // An agent that another runs in a terminal here works in that one's turn.
    let claude = s.dir.join("claude");
    std::os::unix::fs::symlink("/bin/sh", &claude).unwrap();
    let outer = s.ok(&[
        "run",
        "--bg",
        "--name",
        "outer",
        "--",
        claude.to_str().unwrap(),
    ]);
    let outer = first_field(&outer);
    let started = s.dir.join("started");
    let command = format!(
        "sleep 60 & echo $! > '{}.new' && mv '{0}.new' '{0}'",
        started.display()
    );
    s.ok(&["send", &outer, &command]);
    s.eventually("its own agent", Duration::from_secs(5), || {
        (!started.exists()).then(String::new)
    });
    let inner = std::fs::read_to_string(started).unwrap();
    let answer = hook(inner.trim().parse().unwrap(), &outer);
    assert_eq!(answer["within"], *outer, "{answer}");
}

fn codex_plugin(script: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("codex-plugin/scripts")
        .join(script)
}

/// Codex's background process, which runs the hooks of all its windows: a shell by its name
/// and with its arguments, which runs what it is given.
struct Codex {
    process: Own,
    home: PathBuf,
}

impl Codex {
    fn open(s: &Server, cwd: &Path) -> Codex {
        let home = s.dir.join("codex-home");
        for dir in [
            "bin",
            "sessions/2026/12/27",
            "thread-writer-locks",
            "app-server-daemon",
        ] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let program = home.join("bin/codex");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .args(["-s", "app-server"])
            .env_remove("CODEX_SESSION_ID")
            // As if a window in Odnu's first terminal had started it, which says nothing of
            // the others.
            .env("ODNU_TERMINAL_ID", "t1")
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let kept = home.join("app-server-daemon/daemon.pid");
        std::fs::write(kept, json!({"pid": process.id()}).to_string()).unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        Codex { process, home }
    }

    /// The id of a conversation, by a letter from a to f.
    fn id(talk: &str) -> String {
        format!("01a2b65c-56e0-7f60-864d-{talk:0>12}")
    }

    fn log(&self, talk: &str) -> PathBuf {
        let name = format!("rollout-2026-12-27T07-17-14-{}.jsonl", Codex::id(talk));
        self.home.join("sessions/2026/12/27").join(name)
    }

    /// Its log of a conversation goes on.
    fn logs(&self, talk: &str, event: Value) {
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log(talk))
            .unwrap();
        let line = json!({"timestamp": iso(now_ms()), "type": "event_msg", "payload": event});
        writeln!(log, "{line}").unwrap();
    }

    /// One of a conversation's events, through a script of the plugin's: what the script
    /// answers, or null.
    fn hook(&mut self, s: &Server, talk: &str, event: &str, more: Value) -> Value {
        let mut e = json!({
            "hook_event_name": event, "session_id": Codex::id(talk), "cwd": self.process.cwd,
            "transcript_path": self.log(talk), "model": "gpt-5.5", "permission_mode": "default",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let script = match event {
            "SessionStart" => "start.sh",
            _ => "event.sh",
        };
        let command = format!(
            "sh '{}' < '{}'",
            codex_plugin(script).display(),
            given.display()
        );
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }

    fn asked(&mut self, s: &Server, talk: &str, prompt: &str, turn: &str) -> Value {
        let more = json!({"prompt": prompt, "turn_id": turn});
        self.hook(s, talk, "UserPromptSubmit", more)
    }

    /// The line a turn that is over ends with.
    fn stops(&mut self, s: &Server, talk: &str, turn: &str) -> String {
        let more = json!({"turn_id": turn, "last_assistant_message": "Done."});
        let said = self.hook(s, talk, "Stop", more);
        said["systemMessage"].as_str().unwrap_or("").to_string()
    }
}

#[test]
fn codexs_windows_share_one_process_and_each_has_its_own_turns() {
    if !codex_plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    s.ok(&["server", "stop"]);
    let mut codex = Codex::open(&s, &repo);
    let listed = || -> Vec<Value> { serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap() };
    // Its first session starts the server, and says once that turns are recorded. Codex
    // asks for nothing yet, so there is nothing to list.
    let source = json!({"source": "startup"});
    let said = codex.hook(&s, "a", "SessionStart", source.clone());
    let said = said["systemMessage"].as_str().unwrap();
    assert!(said.contains("Send `odnu undo` to take back"), "{said}");
    assert_eq!(codex.hook(&s, "a", "SessionStart", source), json!({}));
    assert_eq!(listed().len(), 0);

    // Two windows in one folder: each has a terminal, and each turn ends with a line.
    assert_eq!(codex.asked(&s, "a", "Make it teal", "a1"), Value::Null);
    std::fs::write(repo.join("teal.css"), "teal\n").unwrap();
    assert_eq!(
        codex.stops(&s, "a", "a1"),
        "teal.css +1 · odnu undo 1 takes this back"
    );
    codex.asked(&s, "b", "Add a footer", "b1");
    std::fs::write(repo.join("footer.html"), "<p>\n").unwrap();
    std::fs::write(repo.join("footer.css"), "p\n").unwrap();
    assert_eq!(
        codex.stops(&s, "b", "b1"),
        "2 files +2 · odnu undo 1 takes this back"
    );
    let (a, b) = (s.get("codex"), s.get("codex-2"));
    assert_eq!(a["pid"], b["pid"], "{a} {b}");
    assert_eq!(b["conversation"], Codex::id("b"), "{b}");
    let (a, b) = (a["id"].as_str().unwrap(), b["id"].as_str().unwrap());
    let turn = &s.turns(&[a])[0];
    assert_eq!(turn["log"], codex.log("a").to_str().unwrap(), "{turn}");
    // What Codex runs is told its conversation. Neither its process nor the environment of
    // its first window says it.
    for (told, own) in [(Some("a"), Some(a)), (Some("b"), Some(b)), (None, None)] {
        let told = told.map(|t| format!("CODEX_SESSION_ID={}", Codex::id(t)));
        let me = format!("{} odnu get me", told.unwrap_or_default());
        let me = codex.process.runs(&s, &me);
        match own {
            Some(id) => assert!(me.contains(&format!("\"id\": \"{id}\"")), "{me}"),
            None => assert!(me.contains("Odnu has neither"), "{me}"),
        }
    }

    // So is an agent that one of its commands runs, which works in its turn.
    let gate = s.dir.join("gate");
    std::fs::write(&gate, "").unwrap();
    let waits = format!("while [ -e '{}' ]; do sleep 0.02; done; :", gate.display());
    let told = Codex::id("b");
    let runs = format!("CODEX_SESSION_ID={told} sh -c \"{waits}\" & echo $!");
    let inner: u32 = codex.process.runs(&s, &runs).trim().parse().unwrap();
    let start = json!({"app": "claude-code", "event": "start", "pid": inner, "cwd": repo});
    let answer = Rpc::connect(&s).call("agent.event", start);
    match cfg!(target_os = "macos") {
        // A Mac hides the environment of a program of its own, such as `sh`.
        true => assert!(answer["result"]["within"].is_string(), "{answer}"),
        false => assert_eq!(answer["result"]["within"], b, "{answer}"),
    }

    // Each takes back its own, and only it hears of that.
    let answer = codex.asked(&s, "a", "odnu undo", "a2");
    assert_eq!(answer["decision"], "block", "{answer}");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("Undone: turn 1, \"Make it teal\".\n  deleted: teal.css\nodnu redo 1"),
        "{reason}"
    );
    assert!(!repo.join("teal.css").exists() && repo.join("footer.html").exists());
    let answer = codex.asked(&s, "b", "odnu turns", "b2");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("  1  \"Add a footer\": 2 files, +2 -0\n") && !reason.contains("teal"),
        "{reason}"
    );
    assert_eq!(codex.asked(&s, "b", "Go on", "b3"), Value::Null);
    assert_eq!(codex.stops(&s, "b", "b3"), "", "it changed nothing");
    let answer = codex.asked(&s, "b", "odnu undo 2", "b3");
    assert_eq!(
        answer["reason"],
        "Turn 2 changed no files, so there is nothing to undo."
    );
    // One that is stopped midway ends with its line too.
    codex.asked(&s, "b", "Go on again", "b4");
    std::fs::write(repo.join("half.txt"), "1\n").unwrap();
    let said = codex.hook(&s, "b", "Interrupt", json!({"turn_id": "b4"}));
    assert_eq!(
        said["systemMessage"], "half.txt +1 · odnu undo 3 takes this back",
        "{said}"
    );
    assert_eq!(s.turns(&[b])[2]["end_state"], "idle");
    let answer = codex.asked(&s, "a", "Go on", "a3");
    let told = answer["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        told.contains("undid your turn 1 (\"Make it teal\""),
        "{told}"
    );
    assert_eq!(s.turns(&[a]).len(), 2);

    // It asks for a permission, and goes on once what it asked for runs.
    let sees = |what: &str, want: &str| {
        s.eventually(what, Duration::from_secs(10), || {
            let t = s.get(a);
            (t["summary"] != want).then(|| t.to_string())
        });
    };
    let command = format!("{waits} it was allowed");
    let asks = json!({"turn_id": "a3", "tool_name": "Bash", "tool_input": {"command": &command}});
    codex.hook(&s, "a", "PermissionRequest", asks);
    assert_eq!(s.get(a)["attention"]["msg"], format!("Bash: {command}"));
    codex.process.runs(&s, &format!("sh -c \"{command}\" & :"));
    sees("its going on", "working");
    // What was run ends with this.
    std::fs::remove_file(gate).unwrap();

    // No hook tells that an error ended a turn, or that its goal has it go on.
    std::thread::sleep(Duration::from_millis(5));
    let failed =
        json!({"type": "task_complete", "turn_id": "a3", "error": {"message": "No credits."}});
    codex.logs("a", failed);
    let turn = s.settled_turn(a, 2);
    assert_eq!(turn["end_state"], "error", "{turn}");
    assert_eq!(turn["end_msg"], "No credits.", "{turn}");
    let goal = json!({"type": "task_started", "turn_id": "a4",
        "turn_attribution": {"turn_trigger": "goal"}});
    codex.logs("a", goal);
    // No hook waits here for the files that the turn starts from.
    s.eventually("its goal", Duration::from_secs(10), || {
        let turns = s.turns(&[a]);
        (turns.get(2).is_none_or(|t| t["base"].is_null())).then(|| format!("{turns:?}"))
    });
    std::fs::write(repo.join("goal.txt"), "1\n").unwrap();
    assert_eq!(
        codex.stops(&s, "a", "a4"),
        "goal.txt +1 · odnu undo 3 takes this back"
    );
    assert_eq!(s.turns(&[a])[2]["input"], "it goes on with its goal");

    // A subagent works in the turn that started it, and a conversation that nothing is kept
    // of is none of yours.
    codex.asked(&s, "a", "Ask another", "a5");
    let sub = json!({"turn_id": "x1", "agent_id": "01", "prompt": "Look"});
    codex.hook(&s, "a", "UserPromptSubmit", sub.clone());
    codex.hook(&s, "a", "Stop", sub);
    // So does a message sent meanwhile. The log's latest turn is still the one before.
    codex.logs("a", json!({"type": "token_count"}));
    std::thread::sleep(Duration::from_millis(700));
    codex.asked(&s, "a", "And this", "a5");
    let t = s.get(a);
    assert_eq!(
        (&t["turn_open"], s.turns(&[a]).len()),
        (&json!(true), 4),
        "{t}"
    );
    let aside = json!({"turn_id": "c1", "transcript_path": null, "prompt": "Guess"});
    codex.hook(&s, "c", "UserPromptSubmit", aside);
    assert_eq!(listed().len(), 2);

    // A window closes, and its conversation is taken up in another, with a command first.
    codex.hook(&s, "b", "SessionEnd", json!({"reason": "other"}));
    assert_eq!(listed().len(), 1);
    let answer = codex.asked(&s, "b", "odnu undo", "b5");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("Nothing changed: an agent works"),
        "{reason}"
    );
    codex.stops(&s, "a", "a5");
    let answer = codex.asked(&s, "b", "odnu undo", "b6");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("Undone: turn 3, \"Go on again\""),
        "{reason}"
    );
    assert_eq!(s.get(b)["summary"], "idle");
    // An app that runs a Codex of its own shows what a hook says, and not why it held a
    // prompt back.
    std::fs::remove_file(codex.home.join("app-server-daemon/daemon.pid")).unwrap();
    let answer = codex.asked(&s, "b", "odnu undo", "b7");
    let said = answer["systemMessage"].as_str().unwrap();
    assert!(
        said.starts_with("Undone: turn 1, \"Add a footer\""),
        "{said}"
    );
    assert_eq!(answer["decision"], "block", "{answer}");
}

#[test]
fn a_turn_goes_on_when_codex_replaces_its_process_in_the_middle_of_it() {
    if !codex_plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut codex = Codex::open(&s, &repo);
    codex.asked(&s, "a", "Two files", "a1");
    let id = s.get("codex")["id"].as_str().unwrap().to_string();
    // Another window has done what it was asked, and is closed by the time the process is
    // replaced.
    codex.asked(&s, "b", "Look around", "b1");
    codex.stops(&s, "b", "b1");
    std::fs::write(repo.join("one.txt"), "1\n").unwrap();
    // The new process opens the conversation, and goes on with another turn of its own.
    drop(codex);
    let codex = Codex::open(&s, &repo);
    let lock = format!("thread-writer-locks/{}.lock", Codex::id("a"));
    std::fs::write(codex.home.join(lock), "").unwrap();
    codex.logs("a", json!({"type": "turn_aborted", "turn_id": "a1"}));
    codex.logs(
        "a",
        json!({"type": "task_started", "turn_id": "a2",
            "turn_attribution": {"turn_trigger": "daemon_recovery"}}),
    );
    let goes_on_in = |pid: u32| {
        s.eventually("the new process", Duration::from_secs(10), || {
            let t = s.get(&id);
            (t["pid"] != pid || t["turn_open"] != true).then(|| t.to_string())
        });
        // Not the one whose window is closed: nobody has that conversation open.
        assert_ne!(s.get("codex-2")["pid"], pid);
    };
    goes_on_in(codex.process.pid());
    // It is replaced again while no server is there to see it, and a server that starts now
    // waits for the new one too.
    s.ok(&["server", "stop"]);
    drop(codex);
    s.ok(&["server", "start"]);
    std::thread::sleep(Duration::from_millis(700));
    let t = s.get(&id);
    assert_eq!(
        (&t["summary"], &t["turn_open"]),
        (&json!("working"), &json!(true)),
        "{t}"
    );
    let mut codex = Codex::open(&s, &repo);
    goes_on_in(codex.process.pid());
    std::fs::write(repo.join("two.txt"), "2\n").unwrap();
    assert_eq!(
        codex.stops(&s, "a", "a2"),
        "2 files +2 · odnu undo 1 takes this back"
    );
    assert_eq!(s.turns(&[&id]).len(), 1);
    // The closed one isn't waited for for ever.
    s.eventually("its end", Duration::from_secs(40), || {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        (all.len() != 1).then(|| format!("{all:?}"))
    });
}

#[test]
fn a_codex_in_one_of_odnus_terminals_is_recorded_there_alone() {
    if !codex_plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut codex = Codex::open(&s, &repo);
    let program = codex.home.join("bin/codex").display().to_string();
    let cwd = repo.to_str().unwrap();
    let opened = |name: &str, more: &[&str]| -> String {
        let args = ["run", "--bg", "--name", name, "--cwd", cwd, "--", &program];
        first_field(&s.ok(&[&args[..], more].concat()))
    };
    let id = opened("here", &[]);
    let listed = || -> usize {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        all.len()
    };
    // Its window reports that it works, and that it is idle, once these files are there.
    let reports = |name: &str| -> [PathBuf; 2] {
        let gates = ["works", "idle"].map(|state| s.dir.join(format!("{name}-{state}")));
        let says = |gate: &Path, state: &str| {
            format!(
                "until [ -e '{}' ]; do sleep 0.02; done; printf '\\033]7501;state={state}:app=codex\\033\\134'",
                gate.display()
            )
        };
        let (works, idle) = (says(&gates[0], "working"), says(&gates[1], "idle"));
        s.ok(&["send", &id, &format!("({works}; {idle}) & :")]);
        gates
    };
    let shows = |gate: &Path, state: &str| {
        std::fs::write(gate, "").unwrap();
        s.eventually(state, Duration::from_secs(5), || {
            let t = s.get(&id);
            (t["summary"] != state).then(|| t.to_string())
        });
    };
    let [works, idle] = reports("first");
    s.ok(&["send", &id, "echo hello"]);
    shows(&works, "working");
    shows(&idle, "idle");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "echo hello", "{turn}");
    // The process that runs the hooks isn't in that terminal, but the prompt was typed there.
    assert_eq!(codex.asked(&s, "a", "echo hello", "a1"), Value::Null);
    assert_eq!((listed(), s.turns(&[&id]).len()), (1, 1));
    assert_eq!(s.get(&id)["conversation"], Codex::id("a"));
    assert_eq!(codex.stops(&s, "a", "a1"), "", "it shows here");
    // It was typed there once, so the same in another conversation is another window's.
    codex.asked(&s, "b", "echo hello", "b1");
    assert_eq!(listed(), 2);
    assert_eq!(s.get("codex")["conversation"], Codex::id("b"));
    // One a hook answers is no turn, though the window reports that Codex works on it, and
    // only after the hook was done.
    s.ok(&["undo", &id, "1", "--force"]);
    let [works, idle] = reports("second");
    let [works_again, idle_again] = reports("third");
    s.ok(&["send", &id, "odnu turns"]);
    let answer = codex.asked(&s, "a", "odnu turns", "a2");
    let reason = answer["reason"].as_str().unwrap();
    assert!(
        reason.contains("1  \"echo hello\": changed nothing"),
        "{reason}"
    );
    shows(&works, "working");
    shows(&idle, "idle");
    assert_eq!(s.turns(&[&id]).len(), 1);
    // The next is one. Its words weren't typed here, so its hook brings them.
    shows(&works_again, "working");
    codex.asked(&s, "a", "echo picked", "a3");
    shows(&idle_again, "idle");
    assert_eq!(s.settled_turn(&id, 2)["input"], "echo picked");
    // Its log says from now on that it is here, whatever Codex made of what was typed.
    s.ok(&["send", &id, "echo $short"]);
    codex.asked(&s, "a", "What it stands for", "a4");
    assert_eq!(listed(), 2);
    // Nor were they typed where Codex was started with its prompt.
    let started = opened("started", &["-c", "read x", "Fix it"]);
    codex.asked(&s, "c", "Fix it", "c1");
    assert_eq!(s.get(&started)["conversation"], Codex::id("c"));
    assert_eq!(listed(), 3);
    // The other window's conversation is taken up in this terminal, and is here alone.
    s.ok(&["send", &id, "echo again"]);
    codex.asked(&s, "b", "echo again", "b2");
    assert_eq!(s.get(&id)["conversation"], Codex::id("b"));
    assert_eq!(listed(), 2);
}

#[test]
fn codexs_plugin_is_whole_and_says_what_is_missing() {
    if !codex_plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let json = |path: &str| -> Value { serde_json::from_str(&read(path)).unwrap() };
    // Codex looks here before it takes the marketplace made for Claude Code.
    let listed = json(".agents/plugins/marketplace.json")["plugins"][0].clone();
    assert_eq!(listed["source"]["path"], "./codex-plugin", "{listed}");
    let plugin = json("codex-plugin/.codex-plugin/plugin.json");
    assert_eq!(plugin["name"], listed["name"], "{plugin}");
    let hooks = json("codex-plugin/hooks/hooks.json")["hooks"].clone();
    for (event, hook) in hooks.as_object().unwrap() {
        let command = hook[0]["hooks"][0]["command"].as_str().unwrap();
        let script = match event.as_str() {
            "SessionStart" => "start",
            _ => "event",
        };
        assert_eq!(
            command,
            format!("sh \"${{PLUGIN_ROOT}}/scripts/{script}.sh\""),
            "{event}"
        );
        // On Windows, cmd.exe runs it, with the plugin's folder in a variable.
        let windows = hook[0]["hooks"][0]["commandWindows"].as_str().unwrap();
        assert_eq!(
            windows,
            format!("\"%PLUGIN_ROOT%\\scripts\\{script}.cmd\""),
            "{event}"
        );
        assert!(codex_plugin(&format!("{script}.cmd")).exists());
    }
    // Each of Odnu's commands is in Codex's menu too, where Codex doesn't pick it by itself.
    for name in ["undo", "redo", "turns"] {
        let skill = read(&format!("codex-plugin/skills/{name}/SKILL.md"));
        assert!(
            skill.starts_with(&format!("---\nname: {name}\n")),
            "{skill}"
        );
        let shown = read(&format!("codex-plugin/skills/{name}/agents/openai.yaml"));
        assert!(
            shown.contains("allow_implicit_invocation: false"),
            "{shown}"
        );
    }

    let s = Server::start("");
    let run = |script: &str, dir: &Path, text: &str| -> String {
        let mut c = Command::new("/bin/sh");
        c.arg(codex_plugin(script))
            .env("PATH", dir)
            .env("HOME", dir)
            .env("ODNU_RUNTIME_DIR", s.dir.join("nowhere"));
        fed(&mut c, text)
    };
    let start = json!({"hook_event_name": "SessionStart", "turn_id": "t"}).to_string();
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "turn_id": "t"}).to_string();
    let empty = s.dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let elsewhere = [
        "/usr/local/bin",
        "/opt/homebrew/bin",
        "/home/linuxbrew/.linuxbrew/bin",
    ];
    if !elsewhere.iter().any(|d| Path::new(d).join("odnu").exists()) {
        let said = run("start.sh", &empty, &start);
        assert!(said.contains("Install it: https://odnu.dev"), "{said}");
        assert_eq!(run("event.sh", &empty, &prompt), "");
    }
    // One from before 0.30 says nothing to an agent it doesn't know; one from before 0.28
    // has no such command, and its 2 would block a prompt.
    let old = s.dir.join("old");
    std::fs::create_dir_all(&old).unwrap();
    for body in ["exit 0", "echo 'unrecognized' >&2; exit 2"] {
        script(&old.join("odnu"), &format!("#!/bin/sh\n{body}\n"));
        let said = run("start.sh", &old, &start);
        assert!(said.contains("needs 0.30 or later"), "{said}");
        assert_eq!(run("event.sh", &old, &prompt), "");
    }
    // What isn't an event is nothing to say anything about.
    let odnu = Path::new(BIN).parent().unwrap();
    assert_eq!(run("event.sh", odnu, "{not json"), "");
    // Claude Code's plugin does nothing where Codex runs it.
    let other = root.join("plugin/scripts/event.sh");
    let mut c = Command::new("/bin/sh");
    c.arg(other).env("PATH", odnu).env("HOME", odnu);
    c.env("ODNU_RUNTIME_DIR", s.dir.join("nowhere"));
    assert_eq!(fed(&mut c, &prompt), "");
    assert!(!s.dir.join("nowhere").exists());
}

fn copilot_plugin(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("copilot-plugin")
        .join(path)
}

/// Copilot CLI, as its plugin's hooks see it: a shell by its name, which runs each hook's
/// `bash` command the way Copilot does, with the plugin's folder in a variable, and a log of
/// its session where Copilot keeps one.
struct Copilot {
    process: Own,
    config: PathBuf,
    session: String,
    hooks: Value,
}

impl Copilot {
    fn open(s: &Server, cwd: &Path) -> Copilot {
        let home = s.dir.join("copilot-home");
        let config = home.join(".copilot");
        let session = "0dbb310f-13a5-4f77-b243-0a3a16d7c237".to_string();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(config.join("session-state").join(&session)).unwrap();
        let program = home.join("bin/copilot");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .arg("-s")
            .env("COPILOT_HOME", &config)
            .env("COPILOT_PLUGIN_ROOT", copilot_plugin(""))
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        let hooks = std::fs::read_to_string(copilot_plugin("hooks/hooks.json")).unwrap();
        let hooks = serde_json::from_str(&hooks).unwrap();
        Copilot {
            process,
            config,
            session,
            hooks,
        }
    }

    fn log(&self) -> PathBuf {
        let session = self.config.join("session-state").join(&self.session);
        session.join("events.jsonl")
    }

    /// Its log goes on, a line as Copilot CLI 1.0.129 writes one.
    fn logs(&self, kind: &str, data: Value, at: u64) {
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(self.log())
            .unwrap();
        let line = json!({"type": kind, "data": data, "id": "e", "timestamp": iso(at)});
        writeln!(log, "{line}").unwrap();
    }

    /// One of its events, by Claude Code's name, through the plugin's hook: what the hook
    /// answers, or null.
    fn hook(&mut self, s: &Server, event: &str, more: Value) -> Value {
        let at = now_ms();
        let mut e = json!({
            "hook_event_name": event, "session_id": self.session, "timestamp": iso(at),
            "cwd": self.process.cwd,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        // Copilot logs a hook as it starts it, and writes its log a moment later.
        if event == "Stop" {
            e["transcript_path"] = json!(self.log());
            self.logs("hook.start", json!({"hookType": "agentStop"}), at);
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let line = self.hooks["hooks"][event][0]["bash"].as_str().unwrap();
        let command = format!("{line} < '{}'", given.display());
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }
}

#[test]
fn copilots_turns_are_recorded_through_its_plugin_and_answered_in_its_window() {
    if !copilot_plugin("scripts/event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut copilot = Copilot::open(&s, &repo);
    assert_eq!(
        copilot.hook(&s, "SessionStart", json!({"source": "new"})),
        Value::Null
    );
    let first = json!({"prompt": "write a greeting"});
    assert_eq!(copilot.hook(&s, "UserPromptSubmit", first), Value::Null);
    let wrote = json!({
        "toolCallId": "c1", "toolName": "create",
        "arguments": {"path": repo.join("greeting.txt"), "file_text": "good morning\n"},
    });
    copilot.logs("tool.execution_start", wrote, now_ms());
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    copilot.logs(
        "tool.execution_complete",
        json!({"toolCallId": "c1", "success": true}),
        now_ms(),
    );
    // It asks before a command, and Odnu shows that it waits for you.
    let asks = json!({
        "notification_type": "permission_prompt", "title": "Permission needed",
        "message": "Run command: make",
    });
    copilot.hook(&s, "Notification", asks);
    s.eventually("it asks", Duration::from_secs(5), || {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        let t = all.iter().find(|t| t["name"] == "copilot");
        let asks = t.is_some_and(|t| {
            t["summary"] == "blocked" && t["attention"]["msg"] == "Run command: make"
        });
        (!asks).then(|| format!("{all:?}"))
    });
    let over = json!({"stop_reason": "end_turn", "stop_hook_active": false});
    assert_eq!(copilot.hook(&s, "Stop", over), Value::Null);
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    let id = all.iter().find(|t| t["name"] == "copilot").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["ran"][0]["tool"], "create", "{turn}");
    assert_eq!(turn["ran"][0]["what"], "greeting.txt", "{turn}");
    // Odnu answers its commands itself, and Copilot never gives them to its model.
    let undo = json!({"prompt": "/odnu:undo"});
    let undone = copilot.hook(&s, "UserPromptSubmit", undo);
    assert_eq!(undone["decision"], "block", "{undone}");
    let reason = undone["reason"].as_str().unwrap();
    assert!(
        reason.contains("Undone: turn 1, \"write a greeting\"."),
        "{undone}"
    );
    assert!(!repo.join("greeting.txt").exists());
    let next = copilot.hook(&s, "UserPromptSubmit", json!({"prompt": "go on"}));
    let told = next["additionalContext"].as_str().unwrap_or("");
    let undid = "The user undid your turn 1 (\"write a greeting\", which changed greeting.txt)";
    assert!(told.contains(undid), "{next}");
}

#[test]
fn copilots_plugin_is_whole_and_listed_where_copilot_looks_first() {
    if !copilot_plugin("scripts/event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let json = |path: &str| -> Value { serde_json::from_str(&read(path)).unwrap() };
    // Copilot CLI looks here before it takes the marketplace made for Claude Code.
    let listed = json(".github/plugin/marketplace.json")["plugins"][0].clone();
    assert_eq!(listed["source"], "./copilot-plugin", "{listed}");
    let plugin = json("copilot-plugin/plugin.json");
    assert_eq!(plugin["name"], listed["name"], "{plugin}");
    assert_eq!(plugin["version"], listed["version"], "{plugin}");
    let hooks = json("copilot-plugin/hooks/hooks.json");
    assert_eq!(hooks["version"], 1, "{hooks}");
    let events: Vec<&String> = hooks["hooks"].as_object().unwrap().keys().collect();
    let wanted = [
        "Notification",
        "SessionEnd",
        "SessionStart",
        "Stop",
        "UserPromptSubmit",
    ];
    assert_eq!(events, wanted);
    for (event, hook) in hooks["hooks"].as_object().unwrap() {
        let bash = hook[0]["bash"].as_str().unwrap();
        assert_eq!(
            bash, "sh \"$COPILOT_PLUGIN_ROOT/scripts/event.sh\"",
            "{event}"
        );
        // On Windows, PowerShell runs it: not an odnu in the folder it works in.
        assert_eq!(hook[0]["powershell"], "odnu hook copilot", "{event}");
    }
    // Each of Odnu's commands is a skill, which Copilot doesn't pick by itself. Its first
    // line is how the hook knows it.
    for name in ["undo", "redo", "turns"] {
        let skill = read(&format!("copilot-plugin/skills/{name}/SKILL.md"));
        assert!(
            skill.starts_with(&format!("---\nname: {name}\n")),
            "{skill}"
        );
        assert!(
            skill.contains("\ndisable-model-invocation: true\n"),
            "{skill}"
        );
        let named = format!("---\n\n`/odnu:{name} $ARGUMENTS`\n");
        assert!(skill.contains(&named), "{skill}");
    }
    // Without Odnu, it says nothing and holds nothing up.
    let s = Server::start("");
    let empty = s.dir.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let mut c = Command::new("/bin/sh");
    c.arg(copilot_plugin("scripts/event.sh"))
        .env("PATH", &empty)
        .env("HOME", &empty)
        .env("ODNU_RUNTIME_DIR", s.dir.join("nowhere"));
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "prompt": "/odnu:undo"});
    assert_eq!(fed(&mut c, &prompt.to_string()), "");
}

/// A folder as Grok Build names the one it keeps a project's sessions in: its path,
/// percent-encoded.
fn grok_folder(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let encoded = |b: u8| match b {
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
            (b as char).to_string()
        }
        b => format!("%{b:02X}"),
    };
    path.as_os_str()
        .as_bytes()
        .iter()
        .map(|b| encoded(*b))
        .collect()
}

/// Grok Build, as the plugin's hooks see it: a shell by its name, which runs each hook's
/// program with its arguments and no shell between, as Grok does, and a log of its session
/// where Grok keeps one.
struct Grok {
    process: Own,
    log: PathBuf,
    session: String,
    hooks: Value,
}

impl Grok {
    fn open(s: &Server, cwd: &Path) -> Grok {
        let home = s.dir.join("grok-home");
        let grok_home = home.join(".grok");
        let session = "01a2ce8f-423a-7f30-ad8f-841d0384659a".to_string();
        let folder = grok_home.join("sessions").join(grok_folder(cwd));
        std::fs::create_dir_all(folder.join(&session)).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let program = home.join("bin/grok");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .arg("-s")
            .env("GROK_HOME", &grok_home)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let hooks = std::fs::read_to_string(root.join("plugin/grok/hooks.json")).unwrap();
        Grok {
            process,
            log: folder.join(&session).join("updates.jsonl"),
            session,
            hooks: serde_json::from_str(&hooks).unwrap(),
        }
    }

    /// Its log goes on, an update as Grok Build 1.0.122 writes one.
    fn logs(&self, update: Value) {
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        let at = now_ms();
        let line = json!({
            "timestamp": at / 1000, "timestamp_us": at * 1000, "method": "session/update",
            "params": {"sessionId": self.session, "update": update},
        });
        writeln!(log, "{line}").unwrap();
    }

    /// A command it calls, and how that went.
    fn calls(&self, id: &str, command: &str, ended: Option<i64>) {
        self.logs(json!({
            "sessionUpdate": "tool_call", "toolCallId": id, "title": "run_terminal_command",
            "rawInput": {"command": command, "description": "Run it"},
            "_meta": {"x.ai/tool": {"name": "run_terminal_command", "kind": "execute"}},
        }));
        if let Some(code) = ended {
            self.logs(json!({
                "sessionUpdate": "tool_call_update", "toolCallId": id, "status": "completed",
                "rawOutput": {"type": "Bash", "exit_code": code},
            }));
        }
    }

    /// One of its events, with Grok's own fields beside Claude Code's, through `command`:
    /// what that answers, or null.
    fn runs(&mut self, s: &Server, event: &str, more: Value, command: &str) -> Value {
        let own: String = event
            .chars()
            .enumerate()
            .flat_map(|(i, c)| match (i, c.is_ascii_uppercase()) {
                (0, _) | (_, false) => vec![c.to_ascii_lowercase()],
                _ => vec!['_', c.to_ascii_lowercase()],
            })
            .collect();
        let mut e = json!({
            "hookEventName": own, "sessionId": self.session, "cwd": self.process.cwd,
            "workspaceRoot": self.process.cwd, "timestamp": iso(now_ms()),
            "permissionMode": "default", "hook_event_name": event,
            "session_id": self.session, "permission_mode": "default",
        });
        // It names its log in each event but these.
        if !matches!(event, "SessionStart" | "UserPromptSubmit") {
            e["transcriptPath"] = json!(self.log);
            e["transcript_path"] = json!(self.log);
        }
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let command = format!("{command} < '{}'", given.display());
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }

    /// One of its events through the plugin's hook.
    fn hook(&mut self, s: &Server, event: &str, more: Value) -> Value {
        let hook = self.hooks["hooks"][event][0]["hooks"][0].clone();
        let args: Vec<&str> = hook["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let command = format!("{} {}", hook["command"].as_str().unwrap(), args.join(" "));
        self.runs(s, event, more, &command)
    }
}

/// The terminal of the agent by this name.
fn terminal_named(s: &Server, name: &str) -> String {
    let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
    let t = all.iter().find(|t| t["name"] == name).unwrap();
    t["id"].as_str().unwrap().to_string()
}

#[test]
fn groks_turns_are_recorded_through_its_plugin_and_answered_in_its_window() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut grok = Grok::open(&s, &repo);
    let hello = grok.hook(&s, "SessionStart", json!({"source": "new"}));
    let hello = hello["systemMessage"].as_str().unwrap_or("");
    assert!(
        hello.contains("/odnu:undo takes back the latest"),
        "{hello}"
    );
    let first = json!({"prompt": "write a greeting", "promptId": "p1"});
    assert_eq!(grok.hook(&s, "UserPromptSubmit", first), Value::Null);
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    grok.calls("c1", "echo 'good morning' > greeting.txt", Some(0));
    assert_eq!(grok.hook(&s, "PostToolUse", json!({})), Value::Null);
    // It asks before a command, says only that it asks, and its log says what for.
    grok.calls("c2", "make", None);
    let asks = json!({
        "notificationType": "permission_prompt", "notification_type": "permission_prompt",
        "message": "Tool permission requested", "level": "info",
    });
    assert_eq!(grok.hook(&s, "Notification", asks), Value::Null);
    s.eventually("it asks", Duration::from_secs(5), || {
        let all: Vec<Value> = serde_json::from_str(&s.ok(&["ls", "--json"])).unwrap();
        let t = all.iter().find(|t| t["name"] == "grok");
        let asks = t.is_some_and(|t| {
            t["summary"] == "blocked" && t["attention"]["msg"] == "run_terminal_command: make"
        });
        (!asks).then(|| format!("{all:?}"))
    });
    grok.logs(json!({
        "sessionUpdate": "tool_call_update", "toolCallId": "c2", "status": "completed",
        "rawOutput": {"type": "Bash", "exit_code": 2},
    }));
    let over = json!({"reason": "end_turn", "promptId": "p1", "last_assistant_message": "Done."});
    assert_eq!(grok.hook(&s, "Stop", over), Value::Null);
    let id = terminal_named(&s, "grok");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    let ran: Vec<(&Value, &Value)> = turn["ran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (&r["what"], &r["ok"]))
        .collect();
    let wanted = [
        (&json!("echo 'good morning' > greeting.txt"), &json!(true)),
        (&json!("make"), &json!(false)),
    ];
    assert_eq!(ran, wanted, "{turn}");
    // Odnu answers its commands itself, by the names Grok lists them by.
    let turns = grok.hook(&s, "UserPromptSubmit", json!({"prompt": "/turns"}));
    assert_eq!(turns["decision"], "block", "{turns}");
    let undo = json!({"prompt": "/odnu:undo"});
    let undone = grok.hook(&s, "UserPromptSubmit", undo);
    assert_eq!(undone["decision"], "block", "{undone}");
    let reason = undone["reason"].as_str().unwrap();
    assert!(
        reason.contains("Undone: turn 1, \"write a greeting\"."),
        "{undone}"
    );
    assert!(reason.contains("Grok hears of it once it next uses a tool."));
    assert!(!repo.join("greeting.txt").exists());
    let held = json!({"reason": "hook_blocked"});
    assert_eq!(grok.hook(&s, "StopCancelled", held), Value::Null);
    // It takes in nothing a hook says with a prompt, so Odnu tells it with what a tool gave
    // back, once.
    let next = json!({"prompt": "go on", "promptId": "p2"});
    assert_eq!(grok.hook(&s, "UserPromptSubmit", next), Value::Null);
    grok.calls("c3", "ls", Some(0));
    let told = grok.hook(&s, "PostToolUse", json!({}));
    let said = told["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("");
    let undid = "The user undid your turn 1 (\"write a greeting\", which changed greeting.txt)";
    assert!(said.contains(undid), "{told}");
    assert_eq!(told["hookSpecificOutput"]["hookEventName"], "PostToolUse");
    assert_eq!(grok.hook(&s, "PostToolUse", json!({})), Value::Null);
    // A turn stopped with Ctrl-C ends as it was.
    let stopped = json!({"reason": "user_interrupt", "promptId": "p2"});
    assert_eq!(grok.hook(&s, "StopCancelled", stopped), Value::Null);
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["input"], "go on", "{turn}");
    assert_eq!(turn["end_state"], "idle", "{turn}");
}

/// Antigravity CLI, as its plugin's hooks see it: a shell by its name, which runs each hook's
/// command in `sh`, as Antigravity does on Linux and macOS, and the transcript of its
/// conversation where it keeps one, a step a line, in whole seconds.
struct Antigravity {
    process: Own,
    log: PathBuf,
    conversation: String,
    hooks: Value,
    steps: u64,
}

impl Antigravity {
    fn open(s: &Server, cwd: &Path) -> Antigravity {
        let home = s.dir.join("agy-home");
        let conversation = "518a0102-3c73-46aa-840d-634dd9db6dad".to_string();
        let brain = home
            .join(".gemini/antigravity-cli/brain")
            .join(&conversation);
        let log = brain.join(".system_generated/logs/transcript_full.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let program = home.join("bin/agy");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .arg("-s")
            .env("HOME", &home)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let hooks = std::fs::read_to_string(root.join("antigravity-plugin/hooks.json")).unwrap();
        Antigravity {
            process,
            log,
            conversation,
            hooks: serde_json::from_str(&hooks).unwrap(),
            steps: 0,
        }
    }

    /// Its transcript goes on, a step as Antigravity CLI 1.6.7 writes one.
    fn logs(&mut self, kind: &str, source: &str, more: Value) {
        let at = iso(now_ms());
        let mut step = json!({
            "step_index": self.steps, "source": source, "type": kind, "status": "DONE",
            "created_at": format!("{}Z", &at[..19]),
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            step[k.as_str()] = v.clone();
        }
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        writeln!(log, "{step}").unwrap();
        self.steps += 1;
    }

    /// A prompt typed, as its transcript has it, and its model's first call for it.
    fn asked(&mut self, s: &Server, prompt: &str) -> Value {
        let content = format!("<USER_REQUEST>\n{prompt}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\n");
        self.logs("USER_INPUT", "USER_EXPLICIT", json!({ "content": content }));
        let first =
            json!({"invocationNum": 0, "initialNumSteps": self.steps, "lastUserInput": prompt});
        self.hook(s, "PreInvocation", first)
    }

    /// A command its model calls, and how that went.
    fn calls(&mut self, command: &str, code: i64) {
        let call = json!([{"name": "run_command", "args": {"CommandLine": command, "WaitMsBeforeAsync": 5000}}]);
        self.logs("PLANNER_RESPONSE", "MODEL", json!({ "tool_calls": call }));
        let out = format!("Command exited with code {code}.");
        self.logs(
            "GENERIC",
            "MODEL",
            json!({"exit_code": code, "content": out}),
        );
    }

    /// One of its events through the plugin's hook, in `sh` as Antigravity runs it: what
    /// that answers, or null.
    fn hook(&mut self, s: &Server, event: &str, more: Value) -> Value {
        let mut e = json!({
            "hookEventName": event, "conversationId": self.conversation,
            "rootConversationId": self.conversation, "cwd": self.process.cwd,
            "workspacePaths": [self.process.cwd], "transcriptPath": self.log,
            "modelName": "gemini-4-neon-high",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let command = self.hooks["odnu"][event][0]["command"].as_str().unwrap();
        let command = format!("sh -c '{command}' < '{}'", given.display());
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }
}

#[test]
fn antigravitys_turns_are_recorded_through_its_plugin_and_answered_in_its_window() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join("antigravity-plugin/hooks.json").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut agy = Antigravity::open(&s, &repo);
    // It starts a session as its model is first called: no greeting goes with that.
    assert_eq!(agy.hook(&s, "SessionStart", json!({})), Value::Null);
    assert_eq!(agy.asked(&s, "write a greeting"), Value::Null);
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    agy.calls("echo 'good morning' > greeting.txt", 0);
    agy.calls("make", 2);
    let next = json!({"invocationNum": 1, "initialNumSteps": agy.steps});
    assert_eq!(agy.hook(&s, "PreInvocation", next), Value::Null);
    // A subagent's events are part of its turn.
    let sub = json!({"conversationId": "7c1f", "invocationNum": 0, "lastUserInput": "look"});
    assert_eq!(agy.hook(&s, "PreInvocation", sub), Value::Null);
    agy.logs(
        "PLANNER_RESPONSE",
        "MODEL",
        json!({"content": "It greets now."}),
    );
    let over = json!({"terminationReason": "NO_TOOL_CALL", "fullyIdle": true, "error": ""});
    assert_eq!(agy.hook(&s, "Stop", over), Value::Null);
    let id = terminal_named(&s, "antigravity");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["app"], "antigravity", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    let ran: Vec<(&Value, &Value)> = turn["ran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (&r["what"], &r["ok"]))
        .collect();
    let wanted = [
        (&json!("echo 'good morning' > greeting.txt"), &json!(true)),
        (&json!("make"), &json!(false)),
    ];
    assert_eq!(ran, wanted, "{turn}");
    // Odnu answers its commands in its model's place, as a line in its window.
    let undone = agy.asked(&s, "/odnu:undo");
    assert_eq!(undone["terminationBehavior"], "terminate", "{undone}");
    let said = undone["injectSteps"][0]["userMessage"]
        .as_str()
        .unwrap_or("");
    assert!(
        said.starts_with("Odnu: Undone: turn 1, \"write a greeting\"."),
        "{undone}"
    );
    assert!(said.contains("Antigravity hears of it with your next message."));
    assert!(!repo.join("greeting.txt").exists());
    let ended = json!({"terminationReason": "TERMINAL_CUSTOM_HOOK", "fullyIdle": true});
    assert_eq!(agy.hook(&s, "Stop", ended), Value::Null);
    // Its model hears of it with the next prompt's first call, once.
    let told = agy.asked(&s, "go on");
    let heard = told["injectSteps"][0]["systemMessage"]["systemMessage"]
        .as_str()
        .unwrap_or("");
    let undid = "The user undid your turn 1 (\"write a greeting\", which changed greeting.txt)";
    assert!(heard.contains(undid), "{told}");
    assert!(told.get("terminationBehavior").is_none(), "{told}");
    let next = json!({"invocationNum": 1, "initialNumSteps": agy.steps});
    assert_eq!(agy.hook(&s, "PreInvocation", next), Value::Null);
    std::fs::write(repo.join("farewell.txt"), "good night\n").unwrap();
    agy.calls("echo 'good night' > farewell.txt && sleep 60", 0);
    // Stopped with Esc, it tells no hook: the command after it ends it, and undoes it.
    let undone = agy.asked(&s, "/odnu:undo");
    let said = undone["injectSteps"][0]["userMessage"]
        .as_str()
        .unwrap_or("");
    assert!(
        said.starts_with("Odnu: Undone: turn 2, \"go on\"."),
        "{undone}"
    );
    assert!(!repo.join("farewell.txt").exists());
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["end_state"], "idle", "{turn}");
    // The commands were no turns of their own.
    assert_eq!(s.turns(&[id.as_str()]).len(), 2);
}

#[test]
fn grok_takes_claude_codes_plugin_and_is_itself_there() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    // An older Odnu's plugin, installed for Claude Code, has no manifest for Grok: Grok runs
    // the hooks it has for Claude Code, whose script runs `odnu hook claude-code`.
    let s = Server::start("");
    let repo = s.repo("app");
    let mut grok = Grok::open(&s, &repo);
    let script = format!("sh '{}'", plugin("event.sh").display());
    let first = json!({"prompt": "write a greeting", "promptId": "p1"});
    assert_eq!(
        grok.runs(&s, "UserPromptSubmit", first, &script),
        Value::Null
    );
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    grok.calls("c1", "echo 'good morning' > greeting.txt", Some(0));
    let over = json!({"reason": "end_turn", "promptId": "p1"});
    assert_eq!(grok.runs(&s, "Stop", over, &script), Value::Null);
    let id = terminal_named(&s, "grok");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["app"], "grok", "{turn}");
    assert_eq!(turn["ran"][0]["tool"], "run_terminal_command", "{turn}");
    let undo = json!({"prompt": "/odnu:undo"});
    let undone = grok.runs(&s, "UserPromptSubmit", undo, &script);
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(reason.contains("Grok hears of it"), "{undone}");
}

/// OpenCode, as Odnu's plugin in it sees it: a shell by its name, which runs
/// `odnu hook opencode` as the plugin does, with its own process named in the event, and what
/// the plugin keeps of the session's calls, a line each.
struct OpenCode {
    process: Own,
    log: PathBuf,
    messages: u32,
    calls: u32,
}

impl OpenCode {
    fn open(s: &Server, cwd: &Path) -> OpenCode {
        let home = s.dir.join("opencode-home");
        let log = home.join(".local/share/opencode/odnu/ses_e2e.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let program = home.join("bin/opencode");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .arg("-s")
            .env("HOME", &home)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        OpenCode {
            process,
            log,
            messages: 0,
            calls: 0,
        }
    }

    /// What the plugin keeps of the session goes on.
    fn keeps(&self, line: Value) {
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        writeln!(log, "{line}").unwrap();
    }

    /// A prompt typed: the plugin keeps it, and tells Odnu.
    fn asked(&mut self, s: &Server, prompt: &str) -> Value {
        self.keeps(json!({"opencode": "prompt", "at": now_ms(), "text": prompt}));
        self.messages += 1;
        let more =
            json!({"prompt": prompt, "own": false, "messageID": format!("msg_{}", self.messages)});
        self.tell(s, "UserPromptSubmit", more)
    }

    /// A command its model calls, and how that went.
    fn calls(&mut self, command: &str, exit: i64) {
        self.calls += 1;
        let id = format!("call_{}", self.calls);
        let input = json!({ "command": command });
        self.keeps(
            json!({"opencode": "call", "at": now_ms(), "id": id, "tool": "bash", "input": input}),
        );
        self.keeps(
            json!({"opencode": "result", "at": now_ms(), "id": id, "tool": "bash",
                          "status": "completed", "exit": exit, "output": ""}),
        );
    }

    /// One of its events through `odnu hook opencode`, as the plugin runs it, with no shell
    /// of its own: what that answers, or null.
    fn tell(&mut self, s: &Server, event: &str, more: Value) -> Value {
        let mut e = json!({
            "hookEventName": event, "pid": self.process.process.id(),
            "cwd": self.process.cwd, "sessionID": "ses_e2e", "transcriptPath": self.log,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let command = format!("odnu hook opencode < '{}'", given.display());
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }
}

#[test]
fn opencodes_turns_are_recorded_through_its_plugin_and_its_commands_answered() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join("opencode-plugin/package.json").exists() {
        return; // the crate comes without the plugin
    }
    let s = Server::start("");
    let repo = s.repo("app");
    let mut oc = OpenCode::open(&s, &repo);
    // Once on each computer, what Odnu does here. Its window is taken in with its first
    // prompt, which names the session.
    let hello = oc.tell(&s, "Hello", json!({}));
    let said = hello["hello"].as_str().unwrap_or("");
    assert!(said.starts_with("Odnu records your turns here"), "{hello}");
    assert_eq!(oc.tell(&s, "Hello", json!({})), Value::Null);
    assert_eq!(oc.asked(&s, "write a greeting"), Value::Null);
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    oc.calls("echo 'good morning' > greeting.txt", 0);
    oc.calls("make", 2);
    let over = json!({"text": "It greets now."});
    assert_eq!(oc.tell(&s, "Stop", over), Value::Null);
    let id = terminal_named(&s, "opencode");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["app"], "opencode", "{turn}");
    assert_eq!(turn["end_msg"], "It greets now.", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    let ran: Vec<(&Value, &Value)> = turn["ran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (&r["what"], &r["ok"]))
        .collect();
    let wanted = [
        (&json!("echo 'good morning' > greeting.txt"), &json!(true)),
        (&json!("make"), &json!(false)),
    ];
    assert_eq!(ran, wanted, "{turn}");
    // Picked in its menu, its commands come with no number: the list offers the turns.
    let listed = oc.tell(&s, "Command", json!({"asked": "turns"}));
    let offered = json!([{"turn": 1, "input": "\"write a greeting\"", "undone": false,
                          "changed": "greeting.txt, +1 -0"}]);
    assert_eq!(listed["turns"], offered, "{listed}");
    let undone = oc.tell(&s, "Command", json!({"asked": "undo 1"}));
    let said = undone["text"].as_str().unwrap_or("");
    assert!(
        said.starts_with("Undone: turn 1, \"write a greeting\"."),
        "{undone}"
    );
    assert!(
        said.contains("/odnu:redo brings it back. OpenCode hears of it with your next message.")
    );
    assert!(!repo.join("greeting.txt").exists());
    // Its model hears of it with the next prompt, once.
    let told = oc.asked(&s, "go on");
    let heard = told["news"].as_str().unwrap_or("");
    let undid = "The user undid your turn 1 (\"write a greeting\", which changed greeting.txt)";
    assert!(heard.contains(undid), "{told}");
    // A permission it asks for needs you, and the turn goes on once it is answered.
    let asked = json!({"permission": "bash", "patterns": ["rm -rf build"], "metadata": {"command": "rm -rf build"}});
    assert_eq!(oc.tell(&s, "PermissionRequest", asked), Value::Null);
    s.eventually("blocked", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["summary"] != "blocked" || t["attention"]["msg"] != "bash: rm -rf build")
            .then(|| t.to_string())
    });
    assert_eq!(
        oc.tell(&s, "Answered", json!({"reply": "once"})),
        Value::Null
    );
    s.eventually("working", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["summary"] != "working").then(|| t.to_string())
    });
    std::fs::write(repo.join("farewell.txt"), "good night\n").unwrap();
    // Stopped with Esc, it ends as interrupted.
    assert_eq!(oc.tell(&s, "Interrupted", json!({})), Value::Null);
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["end_state"], "idle", "{turn}");
    // A command typed with its number is sent on to the model: Odnu answers it first, and
    // tells the model so. It is no turn of its own.
    let typed = oc.tell(
        &s,
        "UserPromptSubmit",
        json!({"prompt": "/odnu:redo 1", "messageID": "msg_x"}),
    );
    let answered = typed["answered"].as_str().unwrap_or("");
    assert!(
        answered.starts_with("Brought back: turn 1, \"write a greeting\"."),
        "{typed}"
    );
    let news = typed["news"].as_str().unwrap_or("");
    assert!(
        news.starts_with("The user typed `/odnu:redo 1`, one of Odnu's commands"),
        "{typed}"
    );
    assert!(repo.join("greeting.txt").exists());
    assert_eq!(s.turns(&[id.as_str()]).len(), 2);
    let redone = oc.tell(&s, "Command", json!({"asked": "redo"}));
    assert_eq!(
        redone["text"],
        "No turn here is undone, so there is nothing to bring back."
    );
    // Its window closes, and the session goes on in another: in the same terminal here.
    assert_eq!(oc.tell(&s, "SessionEnd", json!({})), Value::Null);
    s.eventually("the window closed", Duration::from_secs(10), || {
        let listed = s.ok(&["ls"]);
        listed.contains("opencode").then_some(listed)
    });
    let mut again = OpenCode::open(&s, &repo);
    again.messages = 10;
    // Its model hears there of what the other window's command brought back.
    let told = again.asked(&s, "go on again");
    let heard = told["news"].as_str().unwrap_or("");
    assert!(
        heard.contains("The user brought back your turn 1"),
        "{told}"
    );
    assert_eq!(again.tell(&s, "Stop", json!({})), Value::Null);
    let turn = s.settled_turn(&id, 3);
    assert_eq!(turn["input"], "go on again", "{turn}");
}

/// Droid, as far as Odnu's plugin for it sees: a process that runs `odnu hook droid` for each
/// of its events, and the session log it keeps, in its own format.
struct Droid {
    process: Own,
    log: PathBuf,
    messages: u32,
    calls: u32,
}

impl Droid {
    fn open(s: &Server, cwd: &Path) -> Droid {
        let home = s.dir.join("droid-home");
        let log = home.join(".factory/sessions/-app/s-e2e.jsonl");
        std::fs::create_dir_all(log.parent().unwrap()).unwrap();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        let program = home.join("bin/droid");
        if !program.exists() {
            std::os::unix::fs::symlink("/bin/sh", &program).unwrap();
        }
        let process = s
            .cmd_of(program.to_str().unwrap())
            .arg("-s")
            .env("HOME", &home)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let process = Own {
            process,
            cwd: cwd.to_path_buf(),
            log: PathBuf::new(),
            sessions: PathBuf::new(),
            socket: s.socket(),
        };
        Droid {
            process,
            log,
            messages: 0,
            calls: 0,
        }
    }

    /// Its session log goes on: an entry of someone's.
    fn keeps(&self, role: &str, content: Value) {
        let mut log = std::fs::File::options()
            .create(true)
            .append(true)
            .open(&self.log)
            .unwrap();
        let at = iso(now_ms());
        let entry = json!({"type": "message", "id": format!("e{}", now_ms()), "timestamp": at,
                           "message": {"role": role, "content": content}});
        writeln!(log, "{entry}").unwrap();
    }

    /// A prompt typed: Droid keeps it, and tells its hooks.
    fn asked(&mut self, s: &Server, prompt: &str) -> Value {
        self.keeps("user", json!([{"type": "text", "text": prompt}]));
        self.messages += 1;
        let more = json!({"prompt": prompt, "message_id": format!("m{}", self.messages)});
        self.tell(s, "UserPromptSubmit", more)
    }

    /// A command its model calls. How it went is kept once it has, if it has.
    fn calls(&mut self, command: &str) -> String {
        self.calls += 1;
        let id = format!("call_{}", self.calls);
        let call = json!([{"type": "tool_use", "id": id, "name": "Execute",
                           "input": {"summary": "Run it", "command": command, "riskLevel": "low"}}]);
        self.keeps("assistant", call);
        id
    }

    fn ended(&self, id: &str, exit: i64) {
        let said = match exit {
            0 => "Command completed successfully\n\n[Process exited with code 0]".to_string(),
            n => format!(
                "Error: Command failed (exit code: {n})\nno\n\n[Process exited with code {n}]"
            ),
        };
        let result = json!([{"type": "tool_result", "tool_use_id": id, "is_error": exit != 0, "content": said}]);
        self.keeps("user", result);
    }

    /// One of its events through `odnu hook droid`, as Droid runs it, with no shell of its
    /// own: what that answers, or null.
    fn tell(&mut self, s: &Server, event: &str, more: Value) -> Value {
        let mut e = json!({
            "hook_event_name": event, "session_id": "s-e2e", "transcript_path": self.log,
            "cwd": self.process.cwd, "permission_mode": "auto-low",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let given = s.dir.join("event.json");
        std::fs::write(&given, e.to_string()).unwrap();
        let command = format!("odnu hook droid < '{}'", given.display());
        match self.process.runs(s, &command).trim() {
            "" => Value::Null,
            said => serde_json::from_str(said).unwrap_or_else(|e| panic!("{e}: {said}")),
        }
    }
}

#[test]
fn droids_turns_are_recorded_through_its_plugin_and_its_commands_answered() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut droid = Droid::open(&s, &repo);
    // Once on each computer, what Odnu does here, as Droid shows it.
    let hello = droid.tell(&s, "SessionStart", json!({"source": "startup"}));
    let said = hello["systemMessage"].as_str().unwrap_or("");
    assert!(said.starts_with("Odnu records your turns here"), "{hello}");
    assert!(said.contains("/odnu-undo takes back the latest"), "{hello}");
    assert_eq!(droid.asked(&s, "write a greeting"), Value::Null);
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    let wrote = droid.calls("echo 'good morning' > greeting.txt");
    droid.ended(&wrote, 0);
    let made = droid.calls("make");
    droid.ended(&made, 2);
    droid.keeps(
        "assistant",
        json!([{"type": "text", "text": "It greets now."}]),
    );
    assert_eq!(
        droid.tell(&s, "Stop", json!({"session_kind": "user"})),
        Value::Null
    );
    let id = terminal_named(&s, "droid");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["app"], "droid", "{turn}");
    assert_eq!(turn["end_msg"], "It greets now.", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    let ran: Vec<(&Value, &Value, &Value)> = turn["ran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (&r["what"], &r["ok"], &r["error"]))
        .collect();
    let wanted = [
        (
            &json!("echo 'good morning' > greeting.txt"),
            &json!(true),
            &Value::Null,
        ),
        (&json!("make"), &json!(false), &json!("exit code 2 · no")),
    ];
    assert_eq!(ran, wanted, "{turn}");
    // A permission it asks for needs you, with what it asks for from its log, and the turn
    // goes on once the call it asked for has run.
    assert_eq!(droid.asked(&s, "clean up"), Value::Null);
    let asks = droid.calls("rm -rf build");
    let notice =
        json!({"notification_type": "permission_prompt", "message": "Droid needs your permission"});
    assert_eq!(droid.tell(&s, "Notification", notice), Value::Null);
    s.eventually("blocked", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["summary"] != "blocked" || t["attention"]["msg"] != "Execute: rm -rf build")
            .then(|| t.to_string())
    });
    droid.ended(&asks, 0);
    let ran = json!({"tool_name": "Execute", "tool_input": {"command": "rm -rf build"}});
    assert_eq!(droid.tell(&s, "PostToolUse", ran), Value::Null);
    s.eventually("working", Duration::from_secs(10), || {
        let t = s.get(&id);
        (t["summary"] != "working").then(|| t.to_string())
    });
    std::fs::write(repo.join("farewell.txt"), "good night\n").unwrap();
    // Stopped with Esc, of which no hook hears: the next command ends it, and undoes it.
    let undone = droid.tell(
        &s,
        "UserPromptSubmit",
        json!({"prompt": "/odnu-undo", "message_id": "m-undo"}),
    );
    assert_eq!(undone["decision"], "block", "{undone}");
    let said = undone["reason"].as_str().unwrap_or("");
    assert!(
        said.starts_with("Undone: turn 2, \"clean up\"."),
        "{undone}"
    );
    assert!(
        said.contains("/odnu-redo 2 brings it back. Droid hears of it with your next message.")
    );
    assert!(!repo.join("farewell.txt").exists());
    let turn = s.settled_turn(&id, 2);
    assert_eq!(turn["end_state"], "idle", "{turn}");
    // Its model hears of it with the next prompt, in words added to it.
    let told = droid.asked(&s, "go on");
    let heard = &told["hookSpecificOutput"]["additionalContext"];
    let undid = "The user undid your turn 2 (\"clean up\", which changed farewell.txt)";
    assert!(heard.as_str().unwrap_or("").contains(undid), "{told}");
    assert_eq!(droid.tell(&s, "Stop", json!({})), Value::Null);
    s.settled_turn(&id, 3);
    // The command as the other agents have it, typed, goes to the hook as it is. Neither is
    // a turn of its own.
    let redone = droid.tell(
        &s,
        "UserPromptSubmit",
        json!({"prompt": "/odnu:redo 2", "message_id": "m-redo"}),
    );
    let said = redone["reason"].as_str().unwrap_or("");
    assert!(
        said.starts_with("Brought back: turn 2, \"clean up\"."),
        "{redone}"
    );
    assert!(repo.join("farewell.txt").exists());
    assert_eq!(s.turns(&[id.as_str()]).len(), 3);
    // A subagent's session is part of the turn that started it.
    let subagent = json!({"source": "startup", "calling_session_id": "s-e2e"});
    assert_eq!(droid.tell(&s, "SessionStart", subagent), Value::Null);
    // Its window closes, and the session goes on in another: in the same terminal here.
    let ended = json!({"reason": "prompt_input_exit"});
    assert_eq!(droid.tell(&s, "SessionEnd", ended), Value::Null);
    s.eventually("the window closed", Duration::from_secs(10), || {
        let listed = s.ok(&["ls"]);
        listed.contains("droid").then_some(listed)
    });
    let mut again = Droid::open(&s, &repo);
    again.messages = 10;
    let resumed = again.tell(&s, "SessionStart", json!({"source": "resume"}));
    assert_eq!(resumed, Value::Null, "greeted once only");
    // Its model hears there of what the other window's command brought back.
    let told = again.asked(&s, "go on again");
    let heard = &told["hookSpecificOutput"]["additionalContext"];
    let back = "The user brought back your turn 2";
    assert!(heard.as_str().unwrap_or("").contains(back), "{told}");
    assert_eq!(again.tell(&s, "Stop", json!({})), Value::Null);
    let turn = s.settled_turn(&id, 4);
    assert_eq!(turn["input"], "go on again", "{turn}");
}

#[test]
fn droid_running_the_plugin_made_for_claude_code_is_recorded_as_itself() {
    let s = Server::start("");
    let repo = s.repo("app");
    let mut droid = Droid::open(&s, &repo);
    // Droid takes plugins made for Claude Code too: this one's hooks run
    // `odnu hook claude-code`, with Droid's events.
    let e = json!({
        "hook_event_name": "UserPromptSubmit", "session_id": "s-e2e",
        "transcript_path": droid.log, "cwd": repo, "permission_mode": "off",
        "prompt": "write a greeting", "message_id": "m1",
    });
    let given = s.dir.join("event.json");
    std::fs::write(&given, e.to_string()).unwrap();
    let command = format!("odnu hook claude-code < '{}'", given.display());
    assert_eq!(droid.process.runs(&s, &command).trim(), "");
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    assert_eq!(droid.tell(&s, "Stop", json!({})), Value::Null);
    let id = terminal_named(&s, "droid");
    let turn = s.settled_turn(&id, 1);
    assert_eq!(turn["app"], "droid", "{turn}");
    assert_eq!(turn["input"], "write a greeting", "{turn}");
}

#[test]
fn droids_plugin_runs_odnu_alone_for_each_event_droid_has() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let Ok(text) = std::fs::read_to_string(root.join("droid-plugin/hooks/hooks.json")) else {
        return; // the crate comes without the plugin
    };
    let hooks: Value = serde_json::from_str(&text).unwrap();
    let hooks = hooks["hooks"].as_object().unwrap();
    // Droid refuses an event it doesn't have, and says so each time it starts.
    let has = [
        "PreToolUse",
        "PostToolUse",
        "Notification",
        "UserPromptSubmit",
        "Stop",
        "SubagentStop",
        "PreCompact",
        "SessionStart",
        "SessionEnd",
    ];
    for (event, runs) in hooks {
        assert!(has.contains(&event.as_str()), "{event}");
        assert_eq!(
            runs[0]["hooks"][0]["args"],
            json!(["hook", "droid"]),
            "{event}"
        );
        assert_eq!(runs[0]["hooks"][0]["command"], "odnu", "{event}");
    }
    // The marketplace Droid reads first lists this plugin; Claude Code reads the other.
    let market = std::fs::read_to_string(root.join(".factory-plugin/marketplace.json")).unwrap();
    let market: Value = serde_json::from_str(&market).unwrap();
    assert_eq!(market["plugins"][0]["source"], "./droid-plugin", "{market}");
    for skill in ["odnu-undo", "odnu-redo", "odnu-turns"] {
        let path = root.join(format!("droid-plugin/skills/{skill}/SKILL.md"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(&format!("name: {skill}\n")),
            "{}",
            path.display()
        );
    }
}

#[test]
fn the_opencode_plugins_version_is_odnus() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let Ok(text) = std::fs::read_to_string(root.join("opencode-plugin/package.json")) else {
        return; // the crate comes without the plugin
    };
    // It comes with each release of Odnu's, which the plugin's own version names.
    let package: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(package["version"], env!("CARGO_PKG_VERSION"), "{package}");
    assert_eq!(package["exports"]["./server"], "./server.js", "{package}");
    assert_eq!(package["exports"]["./tui"], "./tui.js", "{package}");
    for file in package["files"].as_array().unwrap() {
        assert!(
            root.join("opencode-plugin")
                .join(file.as_str().unwrap())
                .exists(),
            "{file}"
        );
    }
}

#[test]
fn groks_manifest_in_the_plugin_gives_it_hooks_of_its_own() {
    if !plugin("event.sh").exists() {
        return; // the crate comes without the plugin
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(root.join(path)).unwrap();
    let json = |path: &str| -> Value { serde_json::from_str(&read(path)).unwrap() };
    // Grok reads the marketplace made for Claude Code, and in the plugin its own manifest
    // before Claude Code's: one plugin for both, wherever it was installed.
    let listed = json(".claude-plugin/marketplace.json")["plugins"][0].clone();
    assert_eq!(listed["source"], "./plugin", "{listed}");
    let grok = json("plugin/.grok-plugin/plugin.json");
    let claude = json("plugin/.claude-plugin/plugin.json");
    assert_eq!(grok["name"], claude["name"], "{grok}");
    assert_eq!(grok["version"], claude["version"], "{grok}");
    assert_eq!(grok["hooks"], "./grok/hooks.json", "{grok}");
    let hooks = json("plugin/grok/hooks.json");
    let events: Vec<&String> = hooks["hooks"].as_object().unwrap().keys().collect();
    let wanted = [
        "Notification",
        "PostToolUse",
        "SessionEnd",
        "SessionStart",
        "Stop",
        "StopCancelled",
        "StopFailure",
        "UserPromptSubmit",
    ];
    assert_eq!(events, wanted);
    for (event, groups) in hooks["hooks"].as_object().unwrap() {
        let [group] = groups.as_array().unwrap().as_slice() else {
            panic!("{event}: {groups}");
        };
        // The program itself, with no shell, on Windows too: nothing in the folder it works in
        // or beside the file, where `hooks/odnu.js` is, takes its name.
        let hook = &group["hooks"][0];
        assert_eq!(hook["command"], "odnu", "{event}");
        assert_eq!(hook["args"], json!(["hook", "grok"]), "{event}");
        let matcher = (event == "Notification").then_some("permission_prompt");
        assert_eq!(group["matcher"].as_str(), matcher, "{event}");
    }
    assert!(!root.join("plugin/grok/odnu").exists());
}
