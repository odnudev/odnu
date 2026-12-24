//! Termaxa, offered and never bundled. Termaxa watches what an agent runs, and its
//! Claude Code plugin puts its hook on every project. When the person says yes, the
//! Claude Code sessions Odnu starts get the same hooks, for that session alone: a
//! settings file of Odnu's own, passed with `--settings`, and nothing written into the
//! repository. Not where Termaxa is wired in already: where its plugin is on, its
//! hooks and these would both judge every call; where the settings run `termaxa hook`
//! before each call (`termaxa init --claude-code` puts it in the project's), Termaxa's
//! plugin hook stands down for that one, so these would only start for nothing. And not
//! without a `termaxa` new enough for them: a hook that can't run refuses every shell
//! command and file write (`onFailure: block`).

use crate::proto::{TERMAXA_CALLS_MAX, TermaxaCall, TermaxaInfo};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The oldest Termaxa whose hook watches a project that has no policy
/// (`termaxa hook --plugin`), as its plugin needs.
pub const MIN: (u64, u64, u64) = (0, 23, 0);

/// `[termaxa]` in the config.
#[derive(Clone, Debug, Deserialize, Default)]
pub struct Config {
    /// Watch the Claude Code sessions Odnu starts with Termaxa, or not. Set, it decides
    /// over the answer to Odnu's question, which isn't asked then.
    pub watch: Option<bool>,
}

/// Claude Code's commands, which start no session to watch.
const COMMANDS: &[&str] = &[
    "accept-program",
    "agents",
    "attach",
    "auth",
    "auto-mode",
    "doctor",
    "gateway",
    "import",
    "install",
    "kill",
    "logs",
    "mcp",
    "plugin",
    "plugins",
    "purge",
    "respawn",
    "rm",
    "setup-token",
    "stop",
    "ultrareview",
    "update",
    "upgrade",
];

/// Whether `argv` starts Claude Code: `claude`, or its npm package, past a launcher.
pub fn is_claude(argv: &[String]) -> bool {
    matches!(
        crate::server::program_at(argv),
        Some((_, "claude" | "claude-code"))
    )
}

/// Why a Claude Code command line doesn't get Odnu's settings.
#[derive(Debug, PartialEq)]
pub enum Skip {
    /// One of its commands (`claude update`): no session.
    Command,
    /// It was given settings of its own, which a second `--settings` would replace.
    OwnSettings,
}

/// `argv` with `--settings FILE` just after the program.
pub fn with_settings(argv: &[String], file: &Path) -> Result<Vec<String>, Skip> {
    let Some((at, "claude" | "claude-code")) = crate::server::program_at(argv) else {
        return Err(Skip::Command);
    };
    let rest = &argv[at + 1..];
    if rest.first().is_some_and(|a| COMMANDS.contains(&a.as_str())) {
        return Err(Skip::Command);
    }
    if rest
        .iter()
        .any(|a| a == "--settings" || a.starts_with("--settings="))
    {
        return Err(Skip::OwnSettings);
    }
    let mut out = argv[..=at].to_vec();
    out.push("--settings".into());
    out.push(file.display().to_string());
    out.extend_from_slice(rest);
    Ok(out)
}

/// `argv` without Odnu's settings, when they are in it and the session isn't to be
/// watched by them any more: watching was turned off, `termaxa` is gone from its PATH,
/// or Termaxa is wired in at `cwd` by then (its plugin, or a hook in the settings). In a
/// sandbox, with `termaxa` and settings of its own, only the first. A terminal that
/// restarts goes on as it started otherwise.
pub fn still_watched(
    argv: &[String],
    env: &[(String, String)],
    cwd: &Path,
    watch: bool,
    state: &Path,
) -> Vec<String> {
    let ours = settings_file(state).display().to_string();
    let boxed = crate::sandbox::SETTINGS;
    let at = argv
        .windows(2)
        .position(|w| w[0] == "--settings" && (w[1] == ours || w[1] == boxed));
    match at {
        Some(at)
            if !watch
                || argv[at + 1] == ours
                    && (which("termaxa", env).is_none()
                        || plugin_on(env, cwd)
                        || hook_in(env, cwd).is_some()) =>
        {
            let mut out = argv[..at].to_vec();
            out.extend_from_slice(&argv[at + 2..]);
            out
        }
        _ => argv.to_vec(),
    }
}

/// The first `name` on `env`'s PATH that is a file anyone may run.
pub fn which(name: &str, env: &[(String, String)]) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| v)?;
    std::env::split_paths(path)
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| d.join(name))
        .find(|p| {
            std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// A version in what `termaxa --version` says ("termaxa 0.26.2"), without a pre-release.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let word = text
        .split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()))?;
    let core = word.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let major = parts.next()??;
    let minor = parts.next()??;
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

pub fn show(v: (u64, u64, u64)) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

/// What `termaxa --version` says, within five seconds.
pub fn version_of(termaxa: &Path) -> Result<(u64, u64, u64), String> {
    let mut child = Command::new(termaxa)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{} doesn't run: {e}", termaxa.display()))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{} --version didn't answer", termaxa.display()));
            }
        }
    }
    let mut said = String::new();
    if let Some(mut out) = child.stdout.take() {
        let _ = out.read_to_string(&mut said);
    }
    parse_version(&said)
        .ok_or_else(|| format!("{} --version said {:?}", termaxa.display(), said.trim()))
}

/// The Claude Code settings files for a session started in `cwd`, from the one that
/// decides first: the managed ones, then the project's local and shared files, then the
/// user's. Found without running git, so a restart can ask.
fn settings_files(env: &[(String, String)], cwd: &Path) -> Vec<PathBuf> {
    let var = |k: &str| {
        env.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.clone())
            .filter(|v| !v.is_empty())
    };
    let user = var("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".claude")));
    let mut files = vec![
        PathBuf::from("/etc/claude-code/managed-settings.json"),
        PathBuf::from("/Library/Application Support/ClaudeCode/managed-settings.json"),
        cwd.join(".claude/settings.local.json"),
    ];
    // Claude Code keeps the local file at the top of the checkout: the nearest folder
    // going up with a `.git`, a worktree's own.
    if let Some(top) = cwd
        .ancestors()
        .find(|d| d.join(".git").symlink_metadata().is_ok())
    {
        files.push(top.join(".claude/settings.local.json"));
    }
    files.push(cwd.join(".claude/settings.json"));
    if let Some(user) = user {
        files.push(user.join("settings.json"));
    }
    files
}

/// Whether Termaxa's Claude Code plugin is on for a session started in `cwd`: an
/// `enabledPlugins` entry `termaxa@…` that is on in the settings that decide it.
pub fn plugin_on(env: &[(String, String)], cwd: &Path) -> bool {
    plugin_on_in(&settings_files(env, cwd))
}

/// The settings file that runs Termaxa's hook before each call (`PreToolUse`) for a
/// session started in `cwd`, if one does: `termaxa init --claude-code` writes
/// `termaxa hook` into the project's. Claude Code runs the hooks of every file, so any
/// one of them is enough. Only there, as Termaxa's plugin hook reads it to stand down:
/// a hook after each call judges nothing, and adding none for it would leave the session
/// unjudged.
pub fn hook_in(env: &[(String, String)], cwd: &Path) -> Option<PathBuf> {
    hook_in_files(&settings_files(env, cwd))
}

/// The same, in the project's own settings alone: all that a sandbox sharing `cwd` has of
/// this machine's.
pub fn project_hook(cwd: &Path) -> Option<PathBuf> {
    let file = |name| cwd.join(".claude").join(name);
    hook_in_files(&[file("settings.local.json"), file("settings.json")])
}

fn hook_in_files(files: &[PathBuf]) -> Option<PathBuf> {
    let runs_termaxa = |settings: Value| {
        // Each group before a call, and each of its hooks.
        settings["hooks"]["PreToolUse"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|group| group["hooks"].as_array())
            .flatten()
            .any(runs_termaxa_hook)
    };
    files
        .iter()
        .find(|file| {
            std::fs::read_to_string(file)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
                .is_some_and(runs_termaxa)
        })
        .cloned()
}

/// Whether a hook runs Termaxa's hook, read as Termaxa reads it: a word whose file name
/// is `termaxa`, then `hook`, in its `command` and the `args` of the exec form. A path,
/// quoted or not, and a launcher in front (`env X=1 termaxa hook`) count. So does the
/// plugin's form (`--plugin`), which Termaxa's plugin hook doesn't stand down for: two
/// of those would both judge.
fn runs_termaxa_hook(hook: &Value) -> bool {
    let mut words: Vec<&str> = hook["command"]
        .as_str()
        .unwrap_or_default()
        .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
        .filter(|w| !w.is_empty())
        .collect();
    words.extend(
        hook["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    );
    words.windows(2).any(|pair| {
        let name = pair[0].rsplit(['/', '\\']).next().unwrap_or_default();
        (name.eq_ignore_ascii_case("termaxa") || name.eq_ignore_ascii_case("termaxa.exe"))
            && pair[1] == "hook"
    })
}

/// The same, over settings files from the one that decides first.
fn plugin_on_in(files: &[PathBuf]) -> bool {
    let mut decided = std::collections::BTreeMap::<String, bool>::new();
    for file in files {
        let Some(plugins) = std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
            .and_then(|v| v.get("enabledPlugins").and_then(Value::as_object).cloned())
        else {
            continue;
        };
        for (name, on) in plugins {
            if name.starts_with("termaxa@") {
                decided
                    .entry(name)
                    .or_insert(!matches!(on, Value::Bool(false) | Value::Null));
            }
        }
    }
    decided.values().any(|on| *on)
}

/// The plugin's hooks, as its `hooks/hooks.json` has them (plugin 0.1.4), with this
/// `termaxa`. A Termaxa from before its plugin sent it the calls of MCP tools lets them
/// by without a word.
pub fn settings_json(termaxa: &Path) -> String {
    let command = format!(
        "{} hook --plugin",
        crate::cli::sh_word(&termaxa.display().to_string())
    );
    let hook = |block: bool| {
        let mut h = json!({"type": "command", "command": command});
        if block {
            h["onFailure"] = json!("block");
        }
        json!([h])
    };
    let shell = "Bash|PowerShell";
    let writes = "Write|Edit|MultiEdit|NotebookEdit";
    let on = |matchers: &[&str], block: bool| -> Vec<Value> {
        matchers
            .iter()
            .map(|m| json!({"matcher": m, "hooks": hook(block)}))
            .collect()
    };
    let settings = json!({"hooks": {
        "SessionStart": [{"hooks": hook(false)}],
        "PreToolUse": on(&[shell, writes, "mcp__.*"], true),
        "PostToolUse": on(&[shell, writes], false),
    }});
    serde_json::to_string_pretty(&settings).unwrap_or_default() + "\n"
}

/// Where Odnu keeps the settings it passes Claude Code.
pub fn settings_file(state: &Path) -> PathBuf {
    state.join("termaxa").join("claude-settings.json")
}

fn write_settings(state: &Path, text: &str) -> std::io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let file = settings_file(state);
    let dir = file.parent().unwrap_or(state);
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".claude-settings.{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &file)
}

/// What becomes of a Claude Code session Odnu starts while watching is on.
#[derive(Debug, Default, PartialEq)]
pub struct Prepared {
    /// Its command with Odnu's settings in it, when the hooks go in.
    pub argv: Option<Vec<String>>,
    pub version: Option<String>,
    /// The plugin is on: its own hooks watch the session, and Odnu adds none.
    pub plugin: bool,
    /// The settings file whose hook runs Termaxa there: it watches, and Odnu adds none.
    pub hook: Option<PathBuf>,
    /// Why the session isn't watched.
    pub why: Option<String>,
}

impl Prepared {
    pub fn to_json(&self) -> Value {
        json!({
            "watching": self.argv.is_some() || self.plugin || self.hook.is_some(),
            "plugin": self.plugin,
            "hook": self.hook.as_ref().map(|f| f.display().to_string()),
            "version": self.version,
            "why": self.why,
        })
    }
}

/// Odnu's settings for a Claude Code session to be watched, and its command with them;
/// or what is in the way. `env` is the program's, `cwd` where it starts.
pub fn prepare(argv: &[String], env: &[(String, String)], cwd: &Path, state: &Path) -> Prepared {
    let why = |why: String| Prepared {
        why: Some(why),
        ..Default::default()
    };
    let file = settings_file(state);
    let placed = with_settings(argv, &file);
    // A command, not a session: nothing to watch, and nothing to say.
    if let Err(Skip::Command) = placed {
        return Prepared::default();
    }
    if plugin_on(env, cwd) {
        return Prepared {
            plugin: true,
            ..Default::default()
        };
    }
    if let Some(file) = hook_in(env, cwd) {
        return Prepared {
            hook: Some(file),
            ..Default::default()
        };
    }
    let Ok(placed) = placed else {
        return why(
            "it was given settings of its own (--settings), which Odnu's would replace".into(),
        );
    };
    let (termaxa, version) = match new_enough(env) {
        Ok(found) => found,
        Err(e) => return why(e),
    };
    if let Err(e) = write_settings(state, &settings_json(&termaxa)) {
        return why(format!("{}: {e}", file.display()));
    }
    Prepared {
        argv: Some(placed),
        version: Some(version),
        ..Default::default()
    }
}

/// The `termaxa` on `env`'s PATH and its version, when its hook can watch; else why not.
pub fn new_enough(env: &[(String, String)]) -> Result<(PathBuf, String), String> {
    let termaxa = which("termaxa", env).ok_or("termaxa isn't on its PATH")?;
    let version = version_of(&termaxa)?;
    if version < MIN {
        return Err(format!(
            "termaxa {} is older than {}, the first whose hook can watch",
            show(version),
            show(MIN)
        ));
    }
    Ok((termaxa, show(version)))
}

/// Termaxa as found on `env`'s PATH: where, and its version or what went wrong.
pub fn found(env: &[(String, String)]) -> Value {
    match which("termaxa", env) {
        None => Value::Null,
        Some(path) => {
            let version = version_of(&path);
            json!({
                "path": path.display().to_string(),
                "version": version.as_ref().ok().map(|v| show(*v)),
                "error": version.err(),
            })
        }
    }
}

/// The most of Termaxa's record read for a turn: its latest lines for the project.
const RECORD_LINES: &str = "2000";

/// The most read of what a program prints, such as `termaxa log`.
const RECORD_MAX_BYTES: u64 = 16 << 20;

/// Termaxa's latest record lines for the project at `cwd` (`termaxa log --json`), run
/// with `env`: what it judged there lately, every session's. None when it can't say
/// within `limit`.
pub fn record_lines(
    termaxa: &Path,
    env: &[(String, String)],
    cwd: &Path,
    limit: Duration,
) -> Option<String> {
    let mut command = Command::new(termaxa);
    command
        .args(["log", "--json", "-n", RECORD_LINES])
        .current_dir(cwd);
    output_within(command, env, limit)
}

/// What `command` prints, run with `env` alone: None when it fails, or doesn't end
/// within `limit`.
pub fn output_within(
    mut command: Command,
    env: &[(String, String)],
    limit: Duration,
) -> Option<String> {
    let mut child = command
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Read as it is written: a long answer would fill the pipe before the program exits.
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.take(RECORD_MAX_BYTES).read_to_end(&mut bytes);
        let _ = tx.send(bytes);
    });
    let deadline = Instant::now() + limit;
    let bytes = rx.recv_timeout(limit).ok();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return bytes
                    .filter(|_| status.success())
                    .and_then(|b| String::from_utf8(b).ok());
            }
            Ok(None) if Instant::now() < deadline && bytes.is_some() => {
                std::thread::sleep(Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The record a sandbox's Termaxa keeps in `home`, its lines as `termaxa log --json`
/// prints them. Read from its files: the agent in the sandbox can write this folder, and
/// a `termaxa` run here in it could follow a link the agent made there, and write where
/// it leads on this machine. For the same reason no link is followed.
pub fn record_in(home: &Path) -> String {
    use std::io::{Seek, SeekFrom};
    let real = |p: &Path, dir: bool| {
        std::fs::symlink_metadata(p).is_ok_and(|m| if dir { m.is_dir() } else { m.is_file() })
    };
    let projects = home.join("projects");
    let mut text = String::new();
    if !real(&projects, true) {
        return text;
    }
    for project in std::fs::read_dir(projects).into_iter().flatten().flatten() {
        let logs = project.path().join("logs");
        let file = logs.join("audit.jsonl");
        if !(real(&project.path(), true) && real(&logs, true) && real(&file, false)) {
            continue;
        }
        let Ok(mut f) = std::fs::File::open(file) else {
            continue;
        };
        // The latest lines: the first may be cut, and is skipped as it doesn't parse.
        let len = f.metadata().map_or(0, |m| m.len());
        let mut bytes = Vec::new();
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(RECORD_MAX_BYTES)));
        let _ = f.take(RECORD_MAX_BYTES).read_to_end(&mut bytes);
        text.push_str(&String::from_utf8_lossy(&bytes));
        text.push('\n');
    }
    text
}

/// A line of Termaxa's record: the fields a turn shows.
#[derive(Deserialize, Default)]
#[serde(default)]
struct RecordLine {
    ts_ms: u64,
    /// `hook` for a verdict on an agent's call, `post` for its receipt once it ran.
    source: String,
    command: String,
    decision: String,
    reason: String,
    session: Option<String>,
    call_id: Option<String>,
    mode: Option<String>,
    enforced: Option<bool>,
    floor: Option<bool>,
    backup: Option<String>,
    preview: Option<String>,
}

/// What Termaxa did with one Claude Code session's calls after `from_ms` and up to
/// `to_ms`, from its record lines: none when it judged none of them.
pub fn turn_from_record(
    text: &str,
    session: &str,
    from_ms: u64,
    to_ms: u64,
) -> Option<TermaxaInfo> {
    let mut lines: Vec<RecordLine> = text
        .lines()
        .filter_map(|l| serde_json::from_str::<RecordLine>(l).ok())
        .filter(|l| l.session.as_deref() == Some(session) && l.ts_ms > from_ms && l.ts_ms <= to_ms)
        .collect();
    lines.sort_by_key(|l| l.ts_ms);
    // What ran, by its receipt: by the agent's call id, or, for a write (which has
    // none), by what it wrote, after the verdict.
    let receipts: HashSet<&str> = lines
        .iter()
        .filter(|l| l.source == "post")
        .filter_map(|l| l.call_id.as_deref())
        .collect();
    let ran = |v: &RecordLine| match v.call_id.as_deref() {
        Some(id) => receipts.contains(id),
        None => lines
            .iter()
            .any(|l| l.source == "post" && l.command == v.command && l.ts_ms >= v.ts_ms),
    };
    let mut info = TermaxaInfo::default();
    // An MCP tool's call is only noted (`seen`): nothing judged it.
    let judged = |l: &&RecordLine| l.source == "hook" && l.decision != "seen";
    for v in lines.iter().filter(judged) {
        info.judged += 1;
        if let Some(mode) = &v.mode {
            info.mode = crate::term::shown(mode.as_bytes(), 20);
        }
        let shown = matches!(v.decision.as_str(), "deny" | "ask")
            || (v.decision == "allow" && v.backup.is_some());
        if !shown {
            continue;
        }
        if info.calls.len() >= TERMAXA_CALLS_MAX {
            info.more += 1;
            continue;
        }
        // A record from before Termaxa said: enforced, as everything was then.
        let enforced = v.enforced.unwrap_or(true);
        let text = |s: &str, max: usize| crate::term::shown(s.as_bytes(), max);
        info.calls.push(TermaxaCall {
            at_ms: v.ts_ms,
            command: text(&v.command, 1000),
            decision: v.decision.clone(),
            enforced,
            floor: v.floor.unwrap_or(false),
            reason: Some(text(&v.reason, 300)).filter(|r| !r.is_empty()),
            copied: v.preview.as_deref().map(|p| text(p, 300)),
            backup: v.backup.as_deref().map(|b| text(b, 100)),
            ran: (enforced && v.decision == "ask").then(|| ran(v)),
        });
    }
    (info.judged > 0).then_some(info)
}

/// Where the answer to Odnu's question is kept.
pub fn answer_file(state: &Path) -> PathBuf {
    state.join("termaxa.json")
}

pub fn load_answer(state: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(answer_file(state)).ok()?;
    serde_json::from_str::<Value>(&text).ok()?["watch"].as_bool()
}

pub fn save_answer(state: &Path, watch: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(state)?;
    let text = json!({"watch": watch, "at_ms": crate::proto::now_ms()}).to_string() + "\n";
    let tmp = state.join(format!(".termaxa.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, answer_file(state))
}

/// The command that installs Termaxa here, or brings an old one up to date: Homebrew's
/// tap where `brew` is, else cargo. Never a script piped into a shell.
pub fn installer(env: &[(String, String)], have: Option<&Path>) -> Option<Vec<String>> {
    let from_brew = have
        .and_then(|p| std::fs::canonicalize(p).ok())
        .is_some_and(|p| p.to_string_lossy().contains("/Cellar/"));
    let brew = which("brew", env).is_some();
    let cargo = which("cargo", env).is_some();
    let words: &[&str] = match (have.is_some(), from_brew, brew, cargo) {
        (true, true, true, _) => &["brew", "upgrade", "termaxa/tap/termaxa"],
        (false, _, true, _) => &["brew", "install", "termaxa/tap/termaxa"],
        (_, _, _, true) => &["cargo", "install", "termaxa", "--locked"],
        _ => return None,
    };
    Some(words.iter().map(|w| w.to_string()).collect())
}

/// What Odnu says when it offers Termaxa, before the question itself. `version` is the
/// one installed, if any; `install`, what Yes runs first.
pub fn offer_text(version: Option<&str>, new_enough: bool, install: Option<&[String]>) -> String {
    let opening = match (version, new_enough) {
        (Some(v), true) => format!(
            "Termaxa {v} is installed, and can watch the Claude Code sessions Odnu starts.\n"
        ),
        _ => "Termaxa can watch the Claude Code sessions Odnu starts.\n".to_string(),
    };
    let yes = match (new_enough, install) {
        (true, _) => "Yes watches from this session on.".to_string(),
        (false, Some(cmd)) => {
            let old = version
                .map(|v| {
                    format!(
                        "\nThe one here is {v}, and watching needs {} or later.",
                        show(MIN)
                    )
                })
                .unwrap_or_default();
            format!("Yes runs `{}` first.{old}", cmd.join(" "))
        }
        (false, None) => {
            let once = match version {
                Some(v) => format!(
                    "Yes watches once Termaxa is {} or later (the one here is {v}),",
                    show(MIN)
                ),
                None => "Yes watches once Termaxa is installed,".to_string(),
            };
            format!(
                "{once}\nwith Homebrew (`brew install termaxa/tap/termaxa`), cargo\n\
                 (`cargo install termaxa`) or from github.com/termaxa/termaxa/releases."
            )
        }
    };
    format!(
        "{opening}\
         Watching, it records each shell command and file write, and copies files aside\n\
         before a command destroys them. It refuses only its floor: hard stops such as\n\
         `rm -rf /`, a delete too big to copy aside, and changes to its own files or to\n\
         an agent's hooks. It never asks, approves nothing, and writes nothing into your\n\
         repositories.\n\
         {yes}\n\
         Not now: Odnu doesn't ask again, and `odnu termaxa on` watches later.\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_version_is_read_from_what_termaxa_says() {
        assert_eq!(parse_version("termaxa 0.26.2\n"), Some((0, 26, 2)));
        assert_eq!(parse_version("termaxa 0.27.0-rc.1"), Some((0, 27, 0)));
        assert_eq!(parse_version("termaxa 1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("termaxa"), None);
        assert!(parse_version("termaxa 0.22.9").unwrap() < MIN);
        assert!(parse_version("termaxa 0.23.0").unwrap() >= MIN);
    }

    #[test]
    fn claude_code_gets_the_settings_just_after_its_name() {
        let file = Path::new("/s/claude-settings.json");
        assert_eq!(
            with_settings(&argv(&["claude", "--resume"]), file),
            Ok(argv(&[
                "claude",
                "--settings",
                "/s/claude-settings.json",
                "--resume"
            ]))
        );
        assert_eq!(
            with_settings(
                &argv(&["npx", "-y", "@anthropic-ai/claude-code@latest", "fix it"]),
                file
            ),
            Ok(argv(&[
                "npx",
                "-y",
                "@anthropic-ai/claude-code@latest",
                "--settings",
                "/s/claude-settings.json",
                "fix it"
            ]))
        );
        assert_eq!(
            with_settings(&argv(&["claude", "--settings", "mine.json"]), file),
            Err(Skip::OwnSettings)
        );
        assert_eq!(
            with_settings(&argv(&["claude", "--settings={}"]), file),
            Err(Skip::OwnSettings)
        );
        assert_eq!(
            with_settings(&argv(&["claude", "update"]), file),
            Err(Skip::Command)
        );
        assert_eq!(with_settings(&argv(&["codex"]), file), Err(Skip::Command));
        assert!(is_claude(&argv(&["/home/me/.local/bin/claude"])));
        assert!(!is_claude(&argv(&["codex"])) && !is_claude(&argv(&[])));
    }

    #[test]
    fn the_settings_hold_the_plugins_hooks_with_this_termaxa() {
        let text = settings_json(Path::new("/opt/my tools/termaxa"));
        let v: Value = serde_json::from_str(&text).unwrap();
        let command = "'/opt/my tools/termaxa' hook --plugin";
        assert_eq!(
            v["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            command
        );
        for (event, block) in [("PreToolUse", true), ("PostToolUse", false)] {
            let groups = v["hooks"][event].as_array().unwrap();
            let matchers: Vec<&str> = groups
                .iter()
                .map(|g| g["matcher"].as_str().unwrap())
                .collect();
            // An MCP tool's call is only noted, before it is made.
            let all = [
                "Bash|PowerShell",
                "Write|Edit|MultiEdit|NotebookEdit",
                "mcp__.*",
            ];
            assert_eq!(matchers, all[..if block { 3 } else { 2 }]);
            for g in groups {
                assert_eq!(g["hooks"][0]["command"], command);
                assert_eq!(g["hooks"][0].get("onFailure").is_some(), block, "{event}");
            }
        }
        assert_eq!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["onFailure"],
            "block"
        );
    }

    #[test]
    fn the_plugin_is_on_where_the_settings_that_decide_say_so() {
        let dir = std::env::temp_dir().join(format!("odnu-plugin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = |name: &str, plugins: Value| {
            let f = dir.join(name);
            fs::write(&f, json!({"enabledPlugins": plugins}).to_string()).unwrap();
            f
        };
        let user = file("user.json", json!({"termaxa@termaxa": true}));
        let off = file("local-off.json", json!({"termaxa@termaxa": false}));
        let other = file("project.json", json!({"formatter@tools": true}));
        let missing = dir.join("missing.json");
        assert!(plugin_on_in(&[
            missing.clone(),
            other.clone(),
            user.clone()
        ]));
        assert!(
            !plugin_on_in(&[off.clone(), user.clone()]),
            "a higher file turns it off"
        );
        assert!(!plugin_on_in(&[other, missing]));
        let synced = file("synced.json", json!({"termaxa@synced": true}));
        assert!(plugin_on_in(&[off, synced]), "another marketplace's copy");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_restart_drops_odnus_settings_once_watching_is_off_termaxa_gone_or_wired_in() {
        let state = Path::new("/state");
        let ours = settings_file(state).display().to_string();
        let started = argv(&["claude", "--settings", &ours, "--resume"]);
        let dir = std::env::temp_dir().join(format!("odnu-which-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let project = dir.join("project");
        fs::create_dir_all(&project).unwrap();
        let env = vec![("PATH".to_string(), dir.display().to_string())];
        let without = argv(&["claude", "--resume"]);
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            without,
            "no termaxa"
        );
        fs::write(dir.join("termaxa"), "#!/bin/sh\n").unwrap();
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            without,
            "not runnable"
        );
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.join("termaxa"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            started
        );
        assert_eq!(
            still_watched(&started, &env, &project, false, state),
            without,
            "turned off"
        );
        let theirs = argv(&["claude", "--settings", "mine.json"]);
        assert_eq!(
            still_watched(&theirs, &env, &project, false, state),
            theirs,
            "not Odnu's"
        );
        // In a sandbox, with a termaxa of its own: only once it is turned off.
        let run = ["sbx", "run", "--name", "box", "claude", ".", "--"];
        let there = ["--settings", crate::sandbox::SETTINGS];
        let boxed = argv(&[&run[..], &there, &["--resume"]].concat());
        let nowhere = Path::new("/nowhere");
        assert_eq!(still_watched(&boxed, &[], nowhere, true, state), boxed);
        assert_eq!(
            still_watched(&boxed, &[], nowhere, false, state),
            argv(&[&run[..], &["--resume"]].concat())
        );
        // Termaxa's plugin turned on there by then: its hooks and Odnu's would both judge.
        fs::create_dir_all(project.join(".claude")).unwrap();
        let local = project.join(".claude/settings.local.json");
        fs::write(&local, r#"{"enabledPlugins": {"termaxa@termaxa": true}}"#).unwrap();
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            without,
            "the plugin"
        );
        fs::remove_file(&local).unwrap();
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            started
        );
        // The project runs Termaxa's hook itself by then, as `termaxa init` has it.
        fs::write(
            project.join(".claude/settings.json"),
            json!({"hooks": {"PreToolUse": [{"matcher": "Bash",
                "hooks": [{"type": "command", "command": "termaxa hook"}]}]}})
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            still_watched(&started, &env, &project, true, state),
            without,
            "wired in"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hook_that_runs_termaxa_before_each_call_is_found_in_the_settings() {
        let runs = |hook: Value| runs_termaxa_hook(&hook);
        for command in [
            "termaxa hook",
            "/home/me/.cargo/bin/termaxa hook",
            "'/opt/my tools/termaxa' hook --plugin",
            r#""C:\Program Files\Termaxa\termaxa.exe" hook"#,
            "env TERMAXA_X=1 termaxa hook",
        ] {
            assert!(
                runs(json!({"type": "command", "command": command})),
                "{command}"
            );
        }
        assert!(
            runs(json!({"command": "termaxa", "args": ["hook"]})),
            "exec form"
        );
        for command in [
            "",
            "termaxa",
            "termaxa log --json",
            "termaxa-hookd hook",
            "npm run lint",
        ] {
            assert!(!runs(json!({"command": command})), "{command}");
        }
        let dir = std::env::temp_dir().join(format!("odnu-hooks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let hooks = |event: &str, command: &str| {
            json!({"hooks": {event: [{"matcher": "Bash",
                "hooks": [{"type": "command", "command": command}]}]}})
        };
        let file = |name: &str, settings: Value| {
            let f = dir.join(name);
            fs::write(&f, settings.to_string()).unwrap();
            f
        };
        let lint = file("lint.json", hooks("PreToolUse", "npm run lint"));
        let plugin = file(
            "plugin.json",
            json!({"enabledPlugins": {"termaxa@termaxa": true}}),
        );
        let after = file("after.json", hooks("PostToolUse", "termaxa hook"));
        let broken = dir.join("broken.json");
        fs::write(&broken, "{ not json").unwrap();
        let missing = dir.join("missing.json");
        assert_eq!(
            hook_in_files(&[missing.clone(), lint.clone(), plugin, after, broken]),
            None,
            "after a call it judges nothing, and the plugin is another question"
        );
        let init = file("init.json", hooks("PreToolUse", "termaxa hook"));
        let odnus = dir.join("odnus.json");
        fs::write(&odnus, settings_json(Path::new("/opt/termaxa"))).unwrap();
        assert_eq!(
            hook_in_files(&[lint, init.clone(), odnus.clone()]),
            Some(init),
            "the first file that has one"
        );
        assert_eq!(hook_in_files(&[missing, odnus.clone()]), Some(odnus));
        // Where a session finds them: the checkout's top for the local file, the user's.
        let top = dir.join("repo");
        fs::create_dir_all(top.join(".git")).unwrap();
        fs::create_dir_all(top.join("app")).unwrap();
        fs::create_dir_all(top.join(".claude")).unwrap();
        let local = top.join(".claude/settings.local.json");
        fs::write(&local, hooks("PreToolUse", "termaxa hook").to_string()).unwrap();
        assert_eq!(hook_in(&[], &top.join("app")), Some(local.clone()));
        fs::remove_file(&local).unwrap();
        assert_eq!(hook_in(&[], &top.join("app")), None);
        let home = dir.join("home");
        fs::create_dir_all(home.join(".claude")).unwrap();
        let user = home.join(".claude/settings.json");
        fs::write(&user, hooks("PreToolUse", "termaxa hook").to_string()).unwrap();
        let env = [("HOME".to_string(), home.display().to_string())];
        assert_eq!(hook_in(&env, &top.join("app")), Some(user));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn yes_installs_with_homebrew_else_cargo() {
        let dir = std::env::temp_dir().join(format!("odnu-installer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (brew, cargo) = (dir.join("brew-bin"), dir.join("cargo-bin"));
        for (d, name) in [(&brew, "brew"), (&cargo, "cargo")] {
            fs::create_dir_all(d).unwrap();
            fs::write(d.join(name), "#!/bin/sh\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(d.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = |dirs: &[&PathBuf]| {
            vec![(
                "PATH".to_string(),
                std::env::join_paths(dirs.iter())
                    .unwrap()
                    .into_string()
                    .unwrap(),
            )]
        };
        let words = |cmd: Option<Vec<String>>| cmd.map(|c| c.join(" "));
        assert_eq!(
            words(installer(&path(&[&brew, &cargo]), None)).as_deref(),
            Some("brew install termaxa/tap/termaxa")
        );
        assert_eq!(
            words(installer(&path(&[&cargo]), None)).as_deref(),
            Some("cargo install termaxa --locked")
        );
        assert_eq!(installer(&path(&[]), None), None);
        // An old one from cargo, with Homebrew there too: cargo brings it up to date.
        let old = cargo.join("termaxa");
        fs::write(&old, "").unwrap();
        assert_eq!(
            words(installer(&path(&[&brew, &cargo]), Some(&old))).as_deref(),
            Some("cargo install termaxa --locked")
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_offer_says_what_watching_does_and_what_yes_runs() {
        let install = argv(&["brew", "install", "termaxa/tap/termaxa"]);
        let text = offer_text(None, false, Some(&install));
        assert!(text.starts_with("Termaxa can watch the Claude Code sessions Odnu starts.\n"));
        assert!(text.contains(
            "It never asks, approves nothing, and writes nothing into your\nrepositories.\n"
        ));
        assert!(text.contains("Yes runs `brew install termaxa/tap/termaxa` first.\n"));
        assert!(
            text.ends_with(
                "Not now: Odnu doesn't ask again, and `odnu termaxa on` watches later.\n"
            )
        );
        let old = offer_text(Some("0.21.0"), false, Some(&install));
        assert!(
            old.contains("first.\nThe one here is 0.21.0, and watching needs 0.23.0 or later.\n")
        );
        let have = offer_text(Some("0.26.2"), true, None);
        assert!(have.starts_with("Termaxa 0.26.2 is installed, and can watch"));
        assert!(have.contains("Yes watches from this session on.\n"));
        let by_hand = offer_text(None, false, None);
        assert!(by_hand.contains("Yes watches once Termaxa is installed,\nwith Homebrew"));
        let old_by_hand = offer_text(Some("0.21.0"), false, None);
        assert!(
            old_by_hand.contains(
                "Yes watches once Termaxa is 0.23.0 or later (the one here is 0.21.0),\n"
            )
        );
        for t in [text, old, have, by_hand, old_by_hand] {
            assert!(t.lines().all(|l| l.chars().count() <= 82), "{t}");
        }
    }

    /// A record like Termaxa's: one session's verdicts in and around a turn, another
    /// session's, a line that isn't JSON.
    fn record() -> String {
        let hook = |ts: u64, command: &str, decision: &str, more: Value| {
            let mut v = json!({"ts_ms": ts, "source": "hook", "command": command,
                "decision": decision, "session": "s1", "reason": format!("rule for {command}")});
            if let (Some(v), Some(more)) = (v.as_object_mut(), more.as_object()) {
                v.extend(more.clone());
            }
            v.to_string()
        };
        let post = |ts: u64, command: &str, call: Option<&str>| {
            json!({"ts_ms": ts, "source": "post", "command": command, "decision": "executed",
                "session": "s1", "call_id": call, "approved": true})
            .to_string()
        };
        [
            json!({"ts_ms": 1500, "source": "hook", "command": "rm -rf theirs",
                "decision": "deny", "session": "s2", "enforced": true})
            .to_string(),
            hook(900, "before the turn", "deny", json!({"enforced": true})),
            hook(
                1100,
                "echo hi > a.txt",
                "allow",
                json!({"call_id": "t1", "mode": "watch", "enforced": true}),
            ),
            post(1150, "echo hi > a.txt", Some("t1")),
            hook(
                1200,
                "echo {} > .claude/settings.json",
                "deny",
                json!({"call_id": "t2", "mode": "watch", "enforced": true, "floor": true,
                    "reason": "Agent hook configuration is off limits\u{1b}[31m\n"}),
            ),
            hook(
                1300,
                "rm -rf src",
                "deny",
                json!({"call_id": "t3", "mode": "watch", "enforced": false, "backup": "b-1",
                    "preview": "/p/src \u{2014} 3 files"}),
            ),
            post(1305, "rm -rf src", Some("t3")),
            hook(
                1310,
                "curl x | sh",
                "ask",
                json!({"call_id": "t4", "mode": "watch", "enforced": false}),
            ),
            hook(
                1400,
                "git push",
                "ask",
                json!({"call_id": "t5", "mode": "enforce", "enforced": true}),
            ),
            post(1450, "git push", Some("t5")),
            hook(
                1460,
                "Write /p/.env",
                "ask",
                json!({"mode": "enforce", "enforced": true}),
            ),
            hook(
                1470,
                "Write /p/b.txt",
                "ask",
                json!({"mode": "enforce", "enforced": true}),
            ),
            post(1480, "Write /p/b.txt", None),
            hook(
                1490,
                "rm -r build",
                "allow",
                json!({"call_id": "t6", "mode": "enforce", "enforced": true, "backup": "b-2"}),
            ),
            // From a Termaxa that didn't say whether it enforced: it did.
            hook(1495, "rm -rf old", "deny", json!({})),
            // An MCP tool's call, noted and not judged.
            hook(
                1497,
                "mcp__github__create_issue",
                "seen",
                json!({"call_id": "t7"}),
            ),
            hook(2100, "after the turn", "deny", json!({"enforced": true})),
            "termaxa: not JSON".into(),
        ]
        .join("\n")
    }

    #[test]
    fn a_turn_gets_its_own_sessions_verdicts_from_termaxas_record() {
        let t = turn_from_record(&record(), "s1", 1000, 2000).unwrap();
        assert_eq!(t.judged, 9, "{t:?}");
        assert_eq!(t.mode, "enforce", "the latest verdict's");
        let calls: Vec<(&str, &str)> = t
            .calls
            .iter()
            .map(|c| (c.command.as_str(), c.verdict()))
            .collect();
        assert_eq!(
            calls,
            [
                ("echo {} > .claude/settings.json", "refused by its floor"),
                ("rm -rf src", "would refuse"),
                ("curl x | sh", "would ask"),
                ("git push", "asked, and it ran"),
                ("Write /p/.env", "asked, and it didn't run"),
                ("Write /p/b.txt", "asked, and it ran"),
                ("rm -r build", "allowed"),
                ("rm -rf old", "refused"),
            ]
        );
        // Shown on one line, with nothing in it that could act on a terminal.
        assert_eq!(
            t.calls[0].reason.as_deref(),
            Some("Agent hook configuration is off limits[31m")
        );
        assert_eq!(
            t.calls[1].copied.as_deref(),
            Some("/p/src \u{2014} 3 files")
        );
        assert_eq!(t.calls[1].backup.as_deref(), Some("b-1"));
        assert_eq!(t.calls[1].ran, None, "only an ask put to the person says");
        assert_eq!(turn_from_record(&record(), "s3", 1000, 2000), None);
        assert_eq!(
            turn_from_record(&record(), "s1", 2000, 3000)
                .unwrap()
                .judged,
            1
        );
    }

    #[test]
    fn a_turn_keeps_fifty_verdicts_and_counts_the_rest() {
        let text: Vec<String> = (0..60)
            .map(|i| {
                json!({"ts_ms": 1000 + i, "source": "hook", "command": format!("rm -rf d{i}"),
                    "decision": "deny", "session": "s1", "enforced": false, "mode": "watch"})
                .to_string()
            })
            .collect();
        let t = turn_from_record(&text.join("\n"), "s1", 0, 5000).unwrap();
        assert_eq!((t.judged, t.calls.len(), t.more), (60, 50, 10));
    }

    #[test]
    fn a_sandboxs_record_is_read_from_its_files_and_through_no_link() {
        let home = std::env::temp_dir().join(format!("odnu-boxed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        assert_eq!(record_in(&home), "", "nothing yet");
        let line = |ts: u64, command: &str| {
            json!({"ts_ms": ts, "source": "hook", "command": command, "decision": "deny",
                "session": "s1", "mode": "watch", "enforced": false})
            .to_string()
        };
        let keep = |project: &str, text: String| {
            let logs = home.join("projects").join(project).join("logs");
            fs::create_dir_all(&logs).unwrap();
            fs::write(logs.join("audit.jsonl"), text).unwrap();
        };
        // The folder's, and a project's inside it with a policy of its own.
        keep(
            "app-1",
            [line(10, "rm -rf a"), line(30, "rm -rf c")].join("\n"),
        );
        keep("web-2", line(20, "rm -rf b") + "\n");
        // What the agent there could make to lead out of it.
        let outside = home.join("outside");
        fs::create_dir_all(outside.join("logs")).unwrap();
        fs::write(outside.join("logs/audit.jsonl"), line(15, "outside")).unwrap();
        let link = std::os::unix::fs::symlink::<PathBuf, PathBuf>;
        link(outside.clone(), home.join("projects/linked")).unwrap();
        fs::create_dir_all(home.join("projects/folder")).unwrap();
        link(outside.join("logs"), home.join("projects/folder/logs")).unwrap();
        fs::create_dir_all(home.join("projects/file/logs")).unwrap();
        link(
            outside.join("logs/audit.jsonl"),
            home.join("projects/file/logs/audit.jsonl"),
        )
        .unwrap();
        let t = turn_from_record(&record_in(&home), "s1", 0, 100).unwrap();
        let commands: Vec<&str> = t.calls.iter().map(|c| c.command.as_str()).collect();
        assert_eq!(commands, ["rm -rf a", "rm -rf b", "rm -rf c"], "in order");
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn termaxas_record_is_read_in_the_project_with_the_programs_environment() {
        // By its real name: macOS's temporary folder is reached through a link, and the
        // stand-in's `pwd` says where it really is.
        let dir = fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("odnu-record-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("project")).unwrap();
        let bin = dir.join("termaxa");
        let make = |body: &str| {
            fs::write(&bin, format!("#!/bin/sh\n{body}\n")).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let env = vec![("WHERE".to_string(), "here".to_string())];
        let limit = Duration::from_secs(5);
        make(r#"echo "$* in $(pwd) $WHERE""#);
        assert_eq!(
            record_lines(&bin, &env, &dir.join("project"), limit).as_deref(),
            Some(
                format!(
                    "log --json -n 2000 in {} here\n",
                    dir.join("project").display()
                )
                .as_str()
            )
        );
        // More than a pipe holds, read as it comes, not once termaxa is done.
        make("seq 1 200000");
        let started = Instant::now();
        let long = record_lines(&bin, &env, &dir, limit).unwrap();
        assert_eq!(long.lines().count(), 200000);
        assert!(started.elapsed() < Duration::from_secs(3));
        // Termaxa failing, or too slow, says nothing.
        make("echo 'no project here' >&2; exit 1");
        assert_eq!(record_lines(&bin, &env, &dir, limit), None);
        make("sleep 5");
        let started = Instant::now();
        assert_eq!(
            record_lines(&bin, &env, &dir, Duration::from_millis(300)),
            None
        );
        assert!(started.elapsed() < Duration::from_secs(3));
        let _ = fs::remove_dir_all(&dir);
    }
}
