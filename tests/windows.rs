//! Odnu on Windows, end to end: a real server on a named pipe, programs in terminals of its
//! own, each in a pseudo console that its holder keeps while servers come and go, `odnu ui`
//! in one of them, agents in windows of their own, recorded through their hooks as the
//! plugins run them, and the phone's page, set up through a stand-in Tailscale.
//! Each test gets its own folders and server. Needs `git`. `tests/e2e.rs` has the rest, on
//! Unix.
#![cfg(windows)]

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Odnu, by the path Windows itself gives it: `cmd` takes no other.
fn bin() -> String {
    let real = std::fs::canonicalize(env!("CARGO_BIN_EXE_odnu")).unwrap();
    let real = real.to_str().unwrap();
    real.strip_prefix(r"\\?\").unwrap_or(real).to_string()
}

/// A path of this repository's as Windows gives it.
fn repo_path(path: &str) -> String {
    let real = std::fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap();
    let real = real.to_str().unwrap();
    real.strip_prefix(r"\\?\").unwrap_or(real).to_string()
}

/// PATH with Odnu's folder first, as an install leaves it.
fn path_with_odnu() -> String {
    let bin = bin();
    let folder = Path::new(&bin)
        .parent()
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    format!("{folder};{}", std::env::var("PATH").unwrap_or_default())
}

/// An odnu in the folder a plugin's script runs in, which Windows would run before the one
/// on PATH, as `cmd` does for a bare name: scripts that leave a mark if they run, and an
/// odnu.exe that is another program, which answers nothing a test waits for.
fn decoy(dir: &Path) -> PathBuf {
    let mark = dir.join("decoy-ran.txt");
    let decoy = format!("@echo off\r\necho ran> \"{}\"\r\n", mark.display());
    std::fs::write(dir.join("odnu.cmd"), &decoy).unwrap();
    std::fs::write(dir.join("odnu.bat"), &decoy).unwrap();
    let system = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::fs::copy(
        Path::new(&system).join("System32").join("where.exe"),
        dir.join("odnu.exe"),
    )
    .unwrap();
    mark
}

/// How long a hook may take, when it starts the server too. Claude Code waits a minute.
const HOOK_WITHIN: Duration = Duration::from_secs(30);

struct Server {
    dir: PathBuf,
}

impl Server {
    /// A folder of its own, for a server that the first hook starts.
    fn new() -> Server {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let pid = std::process::id();
        let dir = std::env::temp_dir().join(format!("odnu-win-{pid}-{at}-{n}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Server { dir }
    }

    /// A program that finds this test's server, and this test's folders for the agents.
    fn cmd_of(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.env("ODNU_RUNTIME_DIR", self.dir.join("run"))
            .env("ODNU_STATE_DIR", self.dir.join("state"))
            .env("ODNU_CONFIG", self.dir.join("config.toml"))
            .env("CLAUDE_CONFIG_DIR", self.dir.join("claude"))
            .env("CODEX_HOME", self.dir.join("codex"))
            .env_remove("ODNU_SOCKET")
            .env_remove("ODNU_TERMINAL_ID")
            .env_remove("CLAUDE_PID")
            .current_dir(&self.dir);
        c
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.cmd_of(&bin()).args(args).output().unwrap()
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

    /// A git repository with one commit, inside this test's folder. Its files keep the
    /// line endings they were written with, whatever this computer's git is set up to do.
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
        git(&["config", "core.autocrlf", "false"]);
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

    fn get(&self, id: &str) -> Value {
        serde_json::from_str(&self.ok(&["get", id])).unwrap()
    }

    /// Wait until the screen of terminal `id` shows `text`: the screen, then.
    fn shows(&self, id: &str, text: &str) -> String {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let screen = self.ok(&["read", id]);
            if screen.contains(text) {
                return screen;
            }
            if Instant::now() > deadline {
                panic!(
                    "{id} didn't show {text:?}. It showed:\n{screen}\nIts facts: {}\nThe log:\n{}",
                    self.get(id),
                    std::fs::read_to_string(self.dir.join("run").join("default.log"))
                        .unwrap_or_default()
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Wait until terminal `id` holds `want` in its facts' `key`.
    fn until(&self, id: &str, key: &str, want: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let t = self.get(id);
            if t[key] == want {
                return t;
            }
            if Instant::now() > deadline {
                panic!(
                    "{id}'s {key} isn't {want:?}: {t}\nIts screen:\n{}",
                    self.ok(&["read", id])
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// A `cmd` in a terminal of Odnu's own, 30 rows by 100 columns, waiting at its prompt.
    fn cmd(&self) -> String {
        let id = first_field(&self.ok(&[
            "run",
            "--bg",
            "--size",
            "30x100",
            "--",
            "cmd",
            "/d",
            "/q",
            "/k",
            "prompt $G$G",
        ]));
        self.shows(&id, ">>");
        id
    }

    fn turns(&self) -> Vec<Value> {
        serde_json::from_str(&self.ok(&["turns", "--json"])).unwrap()
    }

    /// Wait until there are `n` turns, the latest closed and its snapshots recorded.
    fn settled_turn(&self, n: usize) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let turns = self.turns();
            match turns.get(n - 1) {
                Some(t) if t["state"] == "finished" && t["review"] != "open" => return t.clone(),
                _ if Instant::now() > deadline => panic!(
                    "turn {n} wasn't recorded. Its terminals:\n{}\nIts turns: {turns:?}\nIts log:\n{}",
                    self.ok(&["ls"]),
                    std::fs::read_to_string(self.dir.join("run").join("default.log"))
                        .unwrap_or_default()
                ),
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.cli(&["server", "stop", "--kill"]);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Whether process `pid` runs, as `tasklist` says.
fn running(pid: u64) -> bool {
    let listed = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
}

fn first_field(line: &str) -> String {
    line.split_whitespace().next().unwrap_or("").to_string()
}

/// The columns `mode con` says the console has.
fn columns_in(screen: &str) -> Option<u32> {
    screen
        .lines()
        .find_map(|l| l.trim().strip_prefix("Columns:"))
        .and_then(|n| n.trim().parse().ok())
}

/// What a command prints, given this to read, within `within`. It has to end well, and its
/// output has to end with it: a program it started that holds that output open keeps what
/// started it waiting, as Claude Code waits for a hook's output to end.
fn fed(mut command: Command, input: &str, within: Duration) -> String {
    let what = format!("{command:?}");
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // One that reads nothing may be gone already.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = rx
        .recv_timeout(within)
        .unwrap_or_else(|_| panic!("{what}: no end to its output within {within:?}"))
        .unwrap();
    assert!(out.status.success(), "{what}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn answer(said: &str) -> Value {
    match said.trim() {
        "" => Value::Null,
        json => serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}: {json}")),
    }
}

/// Claude Code in a window of its own: this test's process, whose hooks run Odnu.
struct Claude<'a> {
    s: &'a Server,
    cwd: PathBuf,
    log: PathBuf,
}

impl Claude<'_> {
    fn open<'a>(s: &'a Server, cwd: &Path) -> Claude<'a> {
        let logs = s.dir.join("claude").join("projects").join("app");
        std::fs::create_dir_all(&logs).unwrap();
        let log = logs.join("talk.jsonl");
        std::fs::write(&log, "").unwrap();
        Claude {
            s,
            cwd: cwd.to_path_buf(),
            log,
        }
    }

    /// One of its events, as a hook of the plugin's gives it to Odnu: the answer, or null.
    fn hook(&self, event: &str, more: Value) -> Value {
        let mut e = json!({
            "hook_event_name": event, "cwd": self.cwd, "transcript_path": self.log,
            "session_id": "talk",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let mut hook = self.s.cmd_of(&bin());
        hook.args(["hook", "claude-code"])
            .env("CLAUDE_PID", std::process::id().to_string());
        answer(&fed(hook, &e.to_string(), HOOK_WITHIN))
    }

    fn asked(&self, prompt: &str, turn: &str) -> Value {
        self.hook(
            "UserPromptSubmit",
            json!({"prompt": prompt, "prompt_id": turn}),
        )
    }

    fn done(&self, said: &str) -> Value {
        self.hook("Stop", json!({"last_assistant_message": said}))
    }
}

#[test]
fn claude_codes_turns_are_recorded_and_undone_through_its_hooks() {
    let s = Server::new();
    let repo = s.repo("app");
    let claude = Claude::open(&s, &repo);
    // The first event starts the server, and its answer comes at once: the server, which
    // runs on, doesn't hold the hook's output open.
    let hello = claude.hook("SessionStart", json!({"source": "startup"}));
    let says = hello["systemMessage"].as_str().unwrap_or("");
    assert!(says.contains("Odnu records your turns here"), "{hello}");
    claude.asked("write a greeting", "p1");
    std::fs::write(repo.join("greeting.txt"), "good morning\r\n").unwrap();
    claude.done("It greets now.");
    let turn = s.settled_turn(1);
    assert_eq!(turn["input"], "write a greeting", "{turn}");
    assert_eq!(turn["end_msg"], "It greets now.", "{turn}");
    assert_eq!(turn["files"][0]["path"], "greeting.txt", "{turn}");
    let id = turn["terminal"].as_str().unwrap().to_string();

    // Its own commands take it back, and bring it back.
    let undone = claude.asked("/odnu:undo", "p2");
    assert_eq!(undone["decision"], "block", "{undone}");
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(reason.contains("Undone: turn 1"), "{undone}");
    assert!(!repo.join("greeting.txt").exists());
    let redone = claude.asked("/odnu:redo", "p3");
    let reason = redone["reason"].as_str().unwrap_or("");
    assert!(reason.contains("Brought back: turn 1"), "{redone}");
    let read = |p: &Path| std::fs::read(p).unwrap();
    assert_eq!(read(&repo.join("greeting.txt")), b"good morning\r\n");

    // So does a command in PowerShell or a terminal.
    s.ok(&["undo", &id, "1"]);
    assert!(!repo.join("greeting.txt").exists());
    s.ok(&["redo", &id, "1"]);
    assert_eq!(read(&repo.join("greeting.txt")), b"good morning\r\n");
    let diff = s.ok(&["diff", &id, "1"]);
    assert!(diff.contains("+good morning"), "{diff}");
}

#[test]
fn an_agents_terminal_and_turns_outlive_a_restart_of_the_server() {
    let s = Server::new();
    let repo = s.repo("app");
    let claude = Claude::open(&s, &repo);
    claude.hook("SessionStart", json!({"source": "startup"}));
    claude.asked("write a greeting", "p1");
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    claude.done("It greets now.");
    let first = s.settled_turn(1);
    let said = s.ok(&["server", "stop"]);
    assert!(said.contains("keep running"), "{said}");
    // The next prompt starts a server again, which knows the agent and its turns.
    claude.asked("and in French", "p2");
    std::fs::write(repo.join("greeting.txt"), "bonjour\n").unwrap();
    claude.done("Bonjour.");
    let second = s.settled_turn(2);
    assert_eq!(second["terminal"], first["terminal"], "{second}");
    assert_eq!(second["turn"], 2, "{second}");
    let undone = claude.asked("/odnu:undo", "p3");
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(reason.contains("Undone: turn 2"), "{undone}");
    let now = std::fs::read_to_string(repo.join("greeting.txt")).unwrap();
    assert_eq!(now, "good morning\n");
}

#[test]
fn codexs_turns_are_recorded_through_hooks_that_cmd_runs() {
    let s = Server::new();
    let repo = s.repo("app");
    let day = s
        .dir
        .join("codex")
        .join("sessions")
        .join("2026")
        .join("12")
        .join("28");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a2b65c-56e0-7f60-864d-00000000000a";
    let log = day.join(format!("rollout-2026-12-28T01-00-00-{id}.jsonl"));
    std::fs::write(&log, "").unwrap();
    // On Windows, Codex runs the Windows command of each of the plugin's hooks with `cmd`,
    // as codex-rs/hooks/src/engine/command_runner.rs does: `%COMSPEC% /C "<command>"`, the
    // plugin's folder in PLUGIN_ROOT. Odnu goes past it to Codex, here this test's process.
    let plugin = repo_path("codex-plugin");
    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(&plugin).join("hooks").join("hooks.json")).unwrap(),
    )
    .unwrap();
    let mark = decoy(&s.dir);
    let hook = |event: &str, more: Value| {
        let mut e = json!({
            "hook_event_name": event, "session_id": id, "cwd": repo, "transcript_path": log,
            "model": "gpt-5.5", "permission_mode": "default",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let line = hooks["hooks"][event][0]["hooks"][0]["commandWindows"]
            .as_str()
            .unwrap();
        let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        let mut cmd = s.cmd_of(&comspec);
        cmd.arg("/C")
            .raw_arg(format!("\"{line}\""))
            .env("PLUGIN_ROOT", &plugin)
            .env("PATH", path_with_odnu());
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    let hello = hook("SessionStart", json!({"source": "startup"}));
    let says = hello["systemMessage"].as_str().unwrap_or("");
    assert!(says.contains("Send `odnu undo`"), "{hello}");
    hook(
        "UserPromptSubmit",
        json!({"prompt": "write a greeting", "turn_id": "t-1"}),
    );
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    let over = hook(
        "Stop",
        json!({"turn_id": "t-1", "last_assistant_message": "It greets now."}),
    );
    let says = over["systemMessage"].as_str().unwrap_or("");
    assert!(says.contains("greeting.txt +1"), "{over}");
    assert!(says.contains("odnu undo 1 takes this back"), "{over}");
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "codex", "{turn}");
    let undone = hook(
        "UserPromptSubmit",
        json!({"prompt": "odnu undo", "turn_id": "t-2"}),
    );
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(reason.contains("Undone: turn 1"), "{undone}");
    assert!(!repo.join("greeting.txt").exists());
    assert!(
        !mark.exists(),
        "the hooks ran the odnu in the folder they ran in"
    );
}

/// On Windows, Copilot CLI runs the `powershell` command of each of the plugin's hooks in
/// PowerShell, the event on its standard input. That has PowerShell find `odnu.exe` on PATH,
/// never in the folder it works in, and what it prints must reach Copilot as it was meant: a
/// prompt in other letters than English's comes and goes back whole.
#[test]
fn copilots_turns_are_recorded_through_hooks_that_powershell_runs() {
    let s = Server::new();
    let repo = s.repo("app");
    let plugin = repo_path("copilot-plugin");
    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(&plugin).join("hooks").join("hooks.json")).unwrap(),
    )
    .unwrap();
    let mark = decoy(&s.dir);
    let hook = |event: &str, more: Value| {
        let mut e = json!({
            "hook_event_name": event, "session_id": "0dbb310f-13a5-4f77-b243-0a3a16d7c237",
            "timestamp": "2026-12-31T23:03:19.689Z", "cwd": repo,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let line = hooks["hooks"][event][0]["powershell"].as_str().unwrap();
        let mut cmd = s.cmd_of("powershell.exe");
        cmd.args(["-NoProfile", "-NonInteractive", "-Command", line])
            .env("PATH", path_with_odnu());
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    hook("SessionStart", json!({"source": "new"}));
    let asked = "write a greeting: \u{e9}t\u{e9} \u{2615}";
    hook("UserPromptSubmit", json!({ "prompt": asked }));
    std::fs::write(repo.join("greeting.txt"), "good morning\n").unwrap();
    hook(
        "Stop",
        json!({"stop_reason": "end_turn", "stop_hook_active": false}),
    );
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "copilot", "{turn}");
    assert_eq!(turn["input"], asked, "{turn}");
    let undone = hook("UserPromptSubmit", json!({"prompt": "/odnu:undo"}));
    assert_eq!(undone["decision"], "block", "{undone}");
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains(&format!("Undone: turn 1, \"{asked}\".")),
        "{undone}"
    );
    assert!(!repo.join("greeting.txt").exists());
    assert!(
        !mark.exists(),
        "the hooks ran the odnu in the folder they ran in"
    );
}

/// Grok Build runs its plugin's hooks as programs, with no shell: here `odnu.exe` itself, with
/// Grok's log of the session in the folder Grok keeps it in.
#[test]
fn groks_turns_are_recorded_through_hooks_it_runs_as_programs() {
    let s = Server::new();
    let repo = s.repo("app");
    let grok_home = s.dir.join("grok");
    let session = "01a2ce8f-423a-7f30-ad8f-841d0384659a";
    let folder: String = repo
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect();
    let log = grok_home
        .join("sessions")
        .join(folder)
        .join(session)
        .join("updates.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let hook = |event: &str, own: &str, more: Value| {
        let mut e = json!({
            "hookEventName": own, "hook_event_name": event, "sessionId": session,
            "session_id": session, "cwd": repo, "workspaceRoot": repo,
            "timestamp": "2027-01-01T00:03:44.85+00:00", "permissionMode": "default",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let mut cmd = s.cmd_of(&bin());
        cmd.args(["hook", "grok"]).env("GROK_HOME", &grok_home);
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    hook("SessionStart", "session_start", json!({"source": "new"}));
    let asked = "write a greeting: \u{e9}t\u{e9} \u{2615}";
    hook(
        "UserPromptSubmit",
        "user_prompt_submit",
        json!({ "prompt": asked }),
    );
    let file = repo.join("greeting.txt");
    std::fs::write(&file, "good morning\n").unwrap();
    let update = |u: Value| {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let us = now.unwrap().as_micros() as u64;
        let line = json!({
            "timestamp": us / 1_000_000, "timestamp_us": us, "method": "session/update",
            "params": {"sessionId": session, "update": u},
        });
        format!("{line}\n")
    };
    let lines = [
        update(json!({
            "sessionUpdate": "tool_call", "toolCallId": "c1", "title": "write",
            "rawInput": {"file_path": file, "content": "good morning\n"},
            "_meta": {"x.ai/tool": {"name": "write", "kind": "write"}},
        })),
        update(json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c1", "status": "completed",
        })),
    ];
    std::fs::write(&log, lines.concat()).unwrap();
    let over = json!({"reason": "end_turn", "transcript_path": log});
    hook("Stop", "stop", over);
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "grok", "{turn}");
    assert_eq!(turn["input"], asked, "{turn}");
    assert_eq!(turn["ran"][0]["what"], "greeting.txt", "{turn}");
    let undone = hook(
        "UserPromptSubmit",
        "user_prompt_submit",
        json!({"prompt": "/odnu:undo"}),
    );
    assert_eq!(undone["decision"], "block", "{undone}");
    let reason = undone["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains(&format!("Undone: turn 1, \"{asked}\".")),
        "{undone}"
    );
    assert!(!file.exists());
}

/// The Claude Code plugin's MCP server: Claude Code can't run the shell script that
/// `.mcp.json` names, and finds `mcp.cmd` beside it by that name, as it does for any
/// command, and runs it with `cmd`. It finds Odnu on PATH, or where install.ps1 puts it.
#[test]
fn claude_codes_mcp_server_starts_from_its_cmd() {
    let s = Server::new();
    let mark = decoy(&s.dir);
    let script = repo_path("plugin/scripts/mcp.cmd");
    let tools = |path: &str, home: &Path| -> Vec<String> {
        let mut cmd = s.cmd_of("cmd");
        cmd.raw_arg(format!("/d /s /c \"\"{script}\"\""))
            .env("PATH", path)
            .env("USERPROFILE", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut ask = |request: Value| -> Value {
            writeln!(stdin, "{request}").unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line:?}"))
        };
        let hello = ask(
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"}}}),
        );
        assert!(
            hello["result"]["capabilities"]["tools"].is_object(),
            "{hello}"
        );
        let listed = ask(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
        drop(stdin);
        let _ = child.wait();
        listed["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{listed}"))
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    };
    let nobody = s.dir.join("nobody");
    std::fs::create_dir_all(&nobody).unwrap();
    assert!(tools(&path_with_odnu(), &nobody).contains(&"turns".to_string()));
    // Not on PATH, but where install.ps1 puts it.
    let home = s.dir.join("home");
    let bin_folder = home.join(".local").join("bin");
    std::fs::create_dir_all(&bin_folder).unwrap();
    std::fs::copy(bin(), bin_folder.join("odnu.exe")).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    assert!(tools(&path, &home).contains(&"turns".to_string()));
    assert!(
        !mark.exists(),
        "the MCP server's script ran the odnu in its folder"
    );
}

#[test]
fn one_server_listens_for_a_session_and_its_commands_reach_it() {
    let s = Server::new();
    s.ok(&["server", "start"]);
    let status: Value = serde_json::from_str(&s.ok(&["server", "status"])).unwrap();
    assert_eq!(status["version"], env!("CARGO_PKG_VERSION"), "{status}");
    // A second server for the same session leaves at once.
    let mut second = s.cmd_of(&bin());
    second.args(["server", "run"]);
    let out = second.output().unwrap();
    assert!(!out.status.success());
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("already listening"), "{said}");
    // Stopped means its process is gone, as an upgrade that replaces Odnu's file needs.
    let pid = status["pid"].as_u64().unwrap();
    s.ok(&["server", "stop"]);
    let listed = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout);
    assert!(!listed.contains(&format!("\"{pid}\"")), "{listed}");
}

#[test]
fn a_program_runs_in_a_terminal_of_odnus_own() {
    let s = Server::new();
    // As `odnu run` waits for it when nobody watches: what it showed, and how it ended.
    let out = s.cli(&[
        "run",
        "--",
        "cmd",
        "/d",
        "/c",
        "echo hello from cmd& exit 3",
    ]);
    let shown = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(shown.contains("hello from cmd"), "{shown}");
    // One that stays takes what is typed, in the environment Odnu gives it, at its size.
    let id = s.cmd();
    s.ok(&["send", &id, "echo typed in %ODNU_TERMINAL_ID%"]);
    s.shows(&id, &format!("typed in {id}"));
    s.ok(&["send", &id, "mode con"]);
    let screen = s.shows(&id, "Columns:");
    assert_eq!(columns_in(&screen), Some(100), "{screen}");
    // A program it starts reports how it is, through the console, in OSC 7501.
    s.ok(&[
        "send",
        &id,
        &format!("\"{}\" emit working --msg \"on Windows\"", bin()),
    ]);
    let t = s.until(&id, "summary", "working");
    assert_eq!(t["reported"], true, "{t}");
    // Killed, it ends, with what it started.
    s.ok(&["kill", &id]);
    s.until(&id, "life", "exited");
}

#[test]
fn a_program_in_a_terminal_of_odnus_own_outlives_a_restart_of_the_server() {
    let s = Server::new();
    let id = s.cmd();
    let pid = s.get(&id)["pid"].clone();
    s.ok(&["send", &id, "set ODNU_MARK=kept"]);
    s.ok(&["send", &id, "echo mark is %ODNU_MARK%"]);
    s.shows(&id, "mark is kept");
    s.ok(&["server", "stop"]);
    // The next command starts the next server, which takes the program over from its
    // holder: the same program, which still has what was set in it.
    let t = s.get(&id);
    assert_eq!(
        (t["life"].as_str(), &t["pid"]),
        (Some("running"), &pid),
        "{t}"
    );
    s.ok(&["send", &id, "echo still %ODNU_MARK%"]);
    s.shows(&id, "still kept");
    // At the size it had, which the next server gave it again.
    s.ok(&["send", &id, "cls"]);
    s.ok(&["send", &id, "mode con"]);
    let screen = s.shows(&id, "Columns:");
    assert_eq!(columns_in(&screen), Some(100), "{screen}");
    // One that ends while no server has it: the next server hears how.
    let ends = first_field(&s.ok(&[
        "run",
        "--bg",
        "--",
        "cmd",
        "/d",
        "/c",
        "ping -n 5 127.0.0.1 >nul& exit 7",
    ]));
    let pid = s.get(&ends)["pid"].as_u64().unwrap();
    s.ok(&["server", "stop"]);
    let deadline = Instant::now() + Duration::from_secs(30);
    while running(pid) {
        assert!(Instant::now() < deadline, "process {pid} still runs");
        std::thread::sleep(Duration::from_millis(200));
    }
    let t = s.until(&ends, "life", "exited");
    assert_eq!(t["exit_code"], 7, "{t}");
}

#[test]
fn odnu_ui_shows_a_terminal_types_into_it_and_opens_a_shell() {
    let s = Server::new();
    let id = s.cmd();
    s.ok(&["send", &id, "echo shown in the ui"]);
    s.shows(&id, "shown in the ui");
    // The TUI, in a terminal of Odnu's own: a console, as a person runs it in.
    let ui = first_field(&s.ok(&[
        "run",
        "--bg",
        "--size",
        "30x120",
        "--",
        &bin(),
        "attach",
        &id,
    ]));
    s.shows(&ui, "shown in the ui");
    // What is typed in it goes to the program on screen, keys as a terminal sends them.
    s.ok(&["send", &ui, "echo typed through odnu ui"]);
    s.shows(&id, "typed through odnu ui");
    s.ok(&["keys", &ui, "up", "enter"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    while s
        .ok(&["read", &id])
        .matches("typed through odnu ui")
        .count()
        < 4
    {
        assert!(Instant::now() < deadline, "{}", s.ok(&["read", &id]));
        std::thread::sleep(Duration::from_millis(100));
    }
    // Ctrl-b c opens a new shell: PowerShell, as Windows has no SHELL.
    let before = s.ok(&["ls"]).lines().count();
    s.ok(&["keys", &ui, "ctrl-b"]);
    s.ok(&["send", "--no-enter", &ui, "c"]);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let listed = s.ok(&["ls"]);
        if listed.lines().count() > before {
            assert!(
                listed.contains("pwsh") || listed.contains("powershell"),
                "{listed}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no new shell:\n{listed}\n{}",
            s.ok(&["read", &ui])
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    // Ctrl-b d leaves it, and the terminals run on.
    s.ok(&["keys", &ui, "ctrl-b"]);
    s.ok(&["send", "--no-enter", &ui, "d"]);
    s.until(&ui, "life", "exited");
    assert_eq!(s.get(&id)["life"], "running");
}

#[test]
fn what_isnt_on_windows_yet_says_so_and_wrap_runs_the_program_as_it_is() {
    let s = Server::new();
    let out = s.cli(&["wrap", "--", "cmd", "/C", "exit 3"]);
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("doesn't record"), "{said}");
    let out = s.cli(&["server", "autostart"]);
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("on Windows yet"), "{said}");
}

/// A stand-in Tailscale for a machine named box, run by `cmd`: what it was told goes into
/// `tailscale-told` beside its folder, and what it serves into `tailscale-serves`.
const TAILSCALE: &str = "@echo off\r
setlocal\r
set \"dir=%~dp0..\"\r
set \"said=%~1\"\r
if not \"%~2\"==\"\" set \"said=%said% %~2\"\r
if not \"%~3\"==\"\" set \"said=%said% %~3\"\r
if not \"%~4\"==\"\" set \"said=%said% %~4\"\r
>>\"%dir%\\tailscale-told\" echo %said%\r
if \"%said%\"==\"status --json\" goto status\r
if \"%said%\"==\"serve status --json\" goto served\r
if \"%~1 %~2 %~3\"==\"serve --bg --https=443\" goto serve\r
if \"%said%\"==\"serve --https=443 off\" goto off\r
>&2 echo stand-in tailscale: %said%\r
exit /b 1\r
:status\r
echo {\"BackendState\": \"Running\", \"Self\": {\"DNSName\": \"box.tail1234.ts.net.\", \"CapMap\": {\"https\": null}}}\r
exit /b 0\r
:served\r
if exist \"%dir%\\tailscale-serves\" (type \"%dir%\\tailscale-serves\") else echo {}\r
exit /b 0\r
:serve\r
>\"%dir%\\tailscale-serves\" echo {\"TCP\": {\"443\": {\"HTTPS\": true}}, \"Web\": {\"box.tail1234.ts.net:443\": {\"Handlers\": {\"/\": {\"Proxy\": \"%~4\"}}}}}\r
echo Available within your tailnet:\r
exit /b 0\r
:off\r
del \"%dir%\\tailscale-serves\"\r
exit /b 0\r
";

/// The page's address on the machine named box, as Tailscale carries it.
const AT: &str = "box.tail1234.ts.net";

/// One request to the phone's page as the page makes it there, with a phone's key if it
/// has one: the answer's status, its head and its body.
fn page(
    port: u16,
    key: Option<&(String, String)>,
    path: &str,
    body: &Value,
) -> (u16, String, Value) {
    use std::io::Read;
    let body = body.to_string();
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nHost: {AT}\r\nOrigin: https://{AT}\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some((cookie, half)) = key {
        head += &format!("Cookie: {cookie}\r\nOdnu-Key: {half}\r\n");
    }
    let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    c.write_all(format!("{head}\r\n{body}").as_bytes()).unwrap();
    let mut answer = Vec::new();
    let mut byte = [0u8; 1];
    while !answer.ends_with(b"\r\n\r\n") {
        c.read_exact(&mut byte).expect("a whole answer");
        answer.push(byte[0]);
    }
    let head = String::from_utf8(answer).unwrap();
    let length = head
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))
        .map_or(0, |n| n.parse().unwrap());
    let mut body = vec![0u8; length];
    c.read_exact(&mut body).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (
        status,
        head,
        serde_json::from_slice(&body).unwrap_or(Value::Null),
    )
}

#[test]
fn odnu_phone_sets_tailscale_up_and_a_phone_paired_there_types_into_a_terminal() {
    let s = Server::new();
    // Tailscale and curl stand in for the real ones, first on the PATH: Odnu finds a
    // program there as a shell does, with the endings Windows runs.
    let desktop = s.dir.join("desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    std::fs::write(desktop.join("tailscale.cmd"), TAILSCALE).unwrap();
    // Its arguments one to a line. The file is named first: `shift` moves `%0` too.
    let curl = "@echo off\r\nset \"told=%~dp0..\\curl-told\"\r\n:next\r\nif \"%~1\"==\"\" goto done\r\n>>\"%told%\" echo %~1\r\nshift\r\ngoto next\r\n:done\r\necho 200\r\n";
    std::fs::write(desktop.join("curl.cmd"), curl).unwrap();
    let path = format!("{};{}", desktop.display(), path_with_odnu());
    let lines_of = |file: &str| -> Vec<String> {
        let text = std::fs::read_to_string(s.dir.join(file)).unwrap_or_default();
        text.lines().map(|l| l.trim().to_string()).collect()
    };
    let errors = s.dir.join("phone-errors.txt");
    let mut child = s
        .cmd_of(&bin())
        .args(["phone", "--yes", "--port", "0"])
        .env("PATH", &path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&errors).unwrap())
        .spawn()
        .unwrap();
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut said = String::new();
    while !said.contains("Waiting for it") {
        let more = out.read_line(&mut said).unwrap();
        assert!(
            more > 0,
            "it ended: {said}{}",
            std::fs::read_to_string(&errors).unwrap_or_default()
        );
    }
    let status: Value = serde_json::from_str(&s.ok(&["phone", "ls", "--json"])).unwrap();
    let port = status["port"].as_u64().unwrap() as u16;
    assert_eq!(status["url"], format!("https://{AT}"), "{status}");
    let serve = format!("serve --bg --https=443 http://127.0.0.1:{port}");
    let asked = "serve status --json";
    assert_eq!(
        lines_of("tailscale-told"),
        ["status --json", asked, &serve, asked]
    );
    assert!(said.contains(&format!("tailscale {serve}")), "{said}");
    assert!(said.contains("✓ It answers."), "{said}");
    // Windows' curl, as Windows runs it: no file to write to, and no asking whether a
    // certificate was taken back where nothing can be asked.
    let curled = lines_of("curl-told");
    let after = |arg: &str| curled.iter().skip_while(|a| *a != arg).nth(1).cloned();
    assert_eq!(after("-o").as_deref(), Some("NUL"), "{curled:?}");
    let checks = "--ssl-revoke-best-effort".to_string();
    assert!(curled.contains(&checks), "{curled:?}");
    let url = format!("https://{AT}");
    assert_eq!(curled.last(), Some(&url), "{curled:?}");
    // The phone types the code it was shown.
    let words = format!("Or open https://{AT} on the phone and type ");
    let code = &said.split_once(&words).unwrap().1[..9];
    let (got, head, body) = page(port, None, "/pair", &json!({"code": code, "name": "Pixel"}));
    assert_eq!(got, 200, "{head}{body}");
    let cookie = head
        .lines()
        .find_map(|l| l.strip_prefix("Set-Cookie: "))
        .and_then(|c| c.split(';').next())
        .unwrap()
        .to_string();
    let key = (cookie, body["key"].as_str().unwrap().to_string());
    let mut rest = String::new();
    std::io::Read::read_to_string(&mut out, &mut rest).unwrap();
    assert!(child.wait().unwrap().success(), "{rest}");
    assert!(rest.contains("✓ Pixel is paired"), "{rest}");
    // It types into a program in a terminal of Odnu's own, and the log keeps only how much.
    let id = s.cmd();
    let typed = json!({"method": "terminal.send", "params": {
        "id": id, "text": "echo typed on the phone", "enter": true,
    }});
    let (got, head, body) = page(port, Some(&key), "/rpc", &typed);
    assert_eq!(got, 200, "{head}{body}");
    s.shows(&id, "typed on the phone");
    let log = s.ok(&["phone", "log"]);
    assert!(
        log.contains(&format!("typed 23 characters into {id}")),
        "{log}"
    );
    let kept = std::fs::read_to_string(s.dir.join("state").join("default.phone.log")).unwrap();
    assert!(!kept.contains("on the phone"), "{kept}");
    // Off: Tailscale carries the page no more.
    let off = s
        .cmd_of(&bin())
        .args(["phone", "off"])
        .env("PATH", &path)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&off.stdout);
    assert!(said.contains("Tailscale carries it no more"), "{said}");
    let told = lines_of("tailscale-told");
    assert_eq!(told.last().unwrap(), "serve --https=443 off", "{told:?}");
}

/// On Windows, Antigravity CLI runs its plugin's hooks in `cmd`, in the plugin's folder, with
/// the event on standard input. What comes back, a prompt in other letters than English's
/// included, must reach it as it was meant.
#[test]
fn antigravitys_turns_are_recorded_through_hooks_that_cmd_runs() {
    let s = Server::new();
    let repo = s.repo("app");
    let conversation = "518a0102-3c73-46aa-840d-634dd9db6dad";
    let log = s
        .dir
        .join("agy")
        .join("brain")
        .join(conversation)
        .join(".system_generated")
        .join("logs")
        .join("transcript_full.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let plugin = repo_path("antigravity-plugin");
    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(Path::new(&plugin).join("hooks.json")).unwrap(),
    )
    .unwrap();
    let steps = std::cell::Cell::new(0u64);
    let logs = |kind: &str, source: &str, more: Value| {
        let mut step = json!({
            "step_index": steps.get(), "source": source, "type": kind, "status": "DONE",
            "created_at": "2027-01-01T21:41:59Z",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            step[k.as_str()] = v.clone();
        }
        let mut text = std::fs::read_to_string(&log).unwrap_or_default();
        text.push_str(&format!("{step}\n"));
        std::fs::write(&log, text).unwrap();
        steps.set(steps.get() + 1);
    };
    let hook = |event: &str, more: Value| {
        let mut e = json!({
            "hookEventName": event, "conversationId": conversation,
            "rootConversationId": conversation, "cwd": repo, "workspacePaths": [repo],
            "transcriptPath": log, "modelName": "gemini-4-neon-high",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let line = hooks["odnu"][event][0]["command"].as_str().unwrap();
        let comspec = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".into());
        let mut cmd = s.cmd_of(&comspec);
        cmd.arg("/C")
            .raw_arg(format!("\"{line}\""))
            .current_dir(&plugin)
            .env("PATH", path_with_odnu());
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    let asks = |prompt: &str| {
        let content = format!("<USER_REQUEST>\n{prompt}\n</USER_REQUEST>");
        logs("USER_INPUT", "USER_EXPLICIT", json!({ "content": content }));
        let first =
            json!({"invocationNum": 0, "initialNumSteps": steps.get(), "lastUserInput": prompt});
        hook("PreInvocation", first)
    };
    hook("SessionStart", json!({}));
    let asked = "write a greeting: \u{e9}t\u{e9} \u{2615}";
    asks(asked);
    let file = repo.join("greeting.txt");
    std::fs::write(&file, "good morning\n").unwrap();
    let call = json!([{"name": "write_file", "args": {"Path": file, "Content": "good morning\n"}}]);
    logs("PLANNER_RESPONSE", "MODEL", json!({ "tool_calls": call }));
    logs("GENERIC", "MODEL", json!({"content": "Created file."}));
    let over = json!({"terminationReason": "NO_TOOL_CALL", "fullyIdle": true, "error": ""});
    hook("Stop", over);
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "antigravity", "{turn}");
    assert_eq!(turn["input"], asked, "{turn}");
    assert_eq!(turn["ran"][0]["what"], "greeting.txt", "{turn}");
    let undone = asks("/odnu:undo");
    assert_eq!(undone["terminationBehavior"], "terminate", "{undone}");
    let said = undone["injectSteps"][0]["userMessage"]
        .as_str()
        .unwrap_or("");
    assert!(
        said.contains(&format!("Undone: turn 1, \"{asked}\".")),
        "{undone}"
    );
    assert!(!file.exists());
}

/// A time as Droid's log has it, `2027-01-02T09:15:05.550Z`.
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
    let (h, m, sec) = (of_day / 3_600_000, of_day / 60_000 % 60, of_day / 1000 % 60);
    format!(
        "{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{sec:02}.{:03}Z",
        of_day % 1000
    )
}

/// On Windows, Droid runs `odnu.exe hook droid` itself, from its plugin's hooks, with no
/// shell: the event on standard input, with the session log Droid keeps named in it. A prompt
/// in other letters than English's must come back as it was typed.
#[test]
fn droids_turns_are_recorded_through_the_hook_its_plugin_runs() {
    let s = Server::new();
    let repo = s.repo("app");
    let log = s.dir.join("factory").join("sessions").join("s-win.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let keeps = |role: &str, content: Value| {
        let entry = json!({"type": "message", "timestamp": iso(now()),
                           "message": {"role": role, "content": content}});
        let mut text = std::fs::read_to_string(&log).unwrap_or_default();
        text.push_str(&format!("{entry}\n"));
        std::fs::write(&log, text).unwrap();
    };
    let hook = |event: &str, more: Value| {
        let mut e = json!({
            "hook_event_name": event, "session_id": "s-win", "transcript_path": log,
            "cwd": repo, "permission_mode": "auto-low",
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let mut cmd = s.cmd_of(&bin());
        cmd.args(["hook", "droid"]).current_dir(&repo);
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    hook("SessionStart", json!({"source": "startup"}));
    let asked = "write a greeting: \u{e9}t\u{e9} \u{2615}";
    keeps("user", json!([{"type": "text", "text": asked}]));
    let prompt = json!({"prompt": asked, "message_id": "m1"});
    assert_eq!(hook("UserPromptSubmit", prompt), Value::Null);
    let file = repo.join("greeting.txt");
    std::fs::write(&file, "good morning\n").unwrap();
    let input = json!({"file_path": file, "content": "good morning\n"});
    keeps(
        "assistant",
        json!([{"type": "tool_use", "id": "c1", "name": "Create", "input": input}]),
    );
    keeps(
        "user",
        json!([{"type": "tool_result", "tool_use_id": "c1", "is_error": false, "content": "{}"}]),
    );
    keeps("assistant", json!([{"type": "text", "text": "Done."}]));
    assert_eq!(hook("Stop", json!({})), Value::Null);
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "droid", "{turn}");
    assert_eq!(turn["input"], asked, "{turn}");
    assert_eq!(turn["ran"][0]["what"], "greeting.txt", "{turn}");
    let undone = hook(
        "UserPromptSubmit",
        json!({"prompt": "/odnu-undo", "message_id": "m2"}),
    );
    assert_eq!(undone["decision"], "block", "{undone}");
    let said = undone["reason"].as_str().unwrap_or("");
    assert!(
        said.starts_with(&format!("Undone: turn 1, \"{asked}\".")),
        "{undone}"
    );
    assert!(!file.exists());
}

/// On Windows, Odnu's plugin for OpenCode runs `odnu.exe hook opencode` itself, with no
/// shell, the event on standard input, OpenCode's own process named in it, and what the
/// plugin keeps of the session's calls in a file that it names. A prompt in other letters
/// than English's must come back as it was typed.
#[test]
fn opencodes_turns_are_recorded_through_the_hook_its_plugin_runs() {
    let s = Server::new();
    let repo = s.repo("app");
    let log = s.dir.join("opencode").join("odnu").join("ses_win.jsonl");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let now = || {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let keeps = |line: Value| {
        let mut text = std::fs::read_to_string(&log).unwrap_or_default();
        text.push_str(&format!("{line}\n"));
        std::fs::write(&log, text).unwrap();
    };
    let hook = |event: &str, more: Value| {
        let mut e = json!({
            "hookEventName": event, "pid": std::process::id(), "cwd": repo,
            "sessionID": "ses_win", "transcriptPath": log,
        });
        for (k, v) in more.as_object().into_iter().flatten() {
            e[k.as_str()] = v.clone();
        }
        let mut cmd = s.cmd_of(&bin());
        cmd.args(["hook", "opencode"]).current_dir(&repo);
        answer(&fed(cmd, &e.to_string(), HOOK_WITHIN))
    };
    hook("SessionStart", json!({}));
    let asked = "write a greeting: \u{e9}t\u{e9} \u{2615}";
    keeps(json!({"opencode": "prompt", "at": now(), "text": asked}));
    let prompt = json!({"prompt": asked, "own": false, "messageID": "msg_1"});
    assert_eq!(hook("UserPromptSubmit", prompt), Value::Null);
    let file = repo.join("greeting.txt");
    std::fs::write(&file, "good morning\n").unwrap();
    let input = json!({"filePath": file, "content": "good morning\n"});
    keeps(json!({"opencode": "call", "at": now(), "id": "c1", "tool": "write", "input": input}));
    let wrote = json!({"opencode": "result", "at": now(), "id": "c1", "tool": "write",
                       "status": "completed", "output": "Wrote file successfully."});
    keeps(wrote);
    assert_eq!(hook("Stop", json!({"text": "Done."})), Value::Null);
    let turn = s.settled_turn(1);
    assert_eq!(turn["name"], "opencode", "{turn}");
    assert_eq!(turn["input"], asked, "{turn}");
    assert_eq!(turn["ran"][0]["what"], "greeting.txt", "{turn}");
    let undone = hook("Command", json!({"asked": "undo"}));
    let said = undone["text"].as_str().unwrap_or("");
    assert!(
        said.starts_with(&format!("Undone: turn 1, \"{asked}\".")),
        "{undone}"
    );
    assert!(!file.exists());
}
