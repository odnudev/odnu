//! Termaxa, offered and never bundled. Termaxa watches what an agent runs, and its
//! Claude Code plugin puts its hook on every project. When the person says yes, the
//! Claude Code sessions Odnu starts get the same hooks, for that session alone: a
//! settings file of Odnu's own, passed with `--settings`, and nothing written into the
//! repository. Not where the plugin is on (its hooks would run beside these, and judge
//! every call twice), and not without a `termaxa` new enough for them: a hook that
//! can't run refuses every shell command and file write (`onFailure: block`).

use serde::Deserialize;
use serde_json::{Value, json};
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
/// watched any more: watching was turned off, or `termaxa` is gone from its PATH. A
/// terminal that restarts goes on as it started otherwise.
pub fn still_watched(
    argv: &[String],
    env: &[(String, String)],
    watch: bool,
    state: &Path,
) -> Vec<String> {
    let ours = settings_file(state).display().to_string();
    let at = argv
        .windows(2)
        .position(|w| w[0] == "--settings" && w[1] == ours);
    match at {
        Some(at) if !watch || which("termaxa", env).is_none() => {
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
    use std::io::Read;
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

/// Whether Termaxa's Claude Code plugin is on for a session started in `cwd`: an
/// `enabledPlugins` entry `termaxa@…` that is on in the settings that decide it, the
/// managed ones first, then the project's local and shared files, then the user's.
pub fn plugin_on(env: &[(String, String)], cwd: &Path) -> bool {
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
    // Claude Code keeps the local file at the repository's root.
    if let Some(root) = crate::worktree::checkout_of(cwd) {
        files.push(root.join(".claude/settings.local.json"));
    }
    files.push(cwd.join(".claude/settings.json"));
    if let Some(user) = user {
        files.push(user.join("settings.json"));
    }
    plugin_on_in(&files)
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

/// The plugin's hooks, as its `hooks/hooks.json` has them (plugin 0.1.3), with this
/// `termaxa`.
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
    let tools = |block: bool| {
        json!([
            {"matcher": "Bash|PowerShell", "hooks": hook(block)},
            {"matcher": "Write|Edit|MultiEdit|NotebookEdit", "hooks": hook(block)},
        ])
    };
    let settings = json!({"hooks": {
        "SessionStart": [{"hooks": hook(false)}],
        "PreToolUse": tools(true),
        "PostToolUse": tools(false),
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
    /// Why the session isn't watched.
    pub why: Option<String>,
}

impl Prepared {
    pub fn to_json(&self) -> Value {
        json!({
            "watching": self.argv.is_some() || self.plugin,
            "plugin": self.plugin,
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
    let Ok(placed) = placed else {
        return why(
            "it was given settings of its own (--settings), which Odnu's would replace".into(),
        );
    };
    let Some(termaxa) = which("termaxa", env) else {
        return why("termaxa isn't on its PATH".into());
    };
    let version = match version_of(&termaxa) {
        Ok(v) => v,
        Err(e) => return why(e),
    };
    if version < MIN {
        return why(format!(
            "termaxa {} is older than {}, the first whose hook can watch",
            show(version),
            show(MIN)
        ));
    }
    if let Err(e) = write_settings(state, &settings_json(&termaxa)) {
        return why(format!("{}: {e}", file.display()));
    }
    Prepared {
        argv: Some(placed),
        version: Some(show(version)),
        ..Default::default()
    }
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
            assert_eq!(
                matchers,
                ["Bash|PowerShell", "Write|Edit|MultiEdit|NotebookEdit"]
            );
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
    fn a_restart_drops_odnus_settings_once_watching_is_off_or_termaxa_gone() {
        let state = Path::new("/state");
        let ours = settings_file(state).display().to_string();
        let started = argv(&["claude", "--settings", &ours, "--resume"]);
        let dir = std::env::temp_dir().join(format!("odnu-which-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let env = vec![("PATH".to_string(), dir.display().to_string())];
        let without = argv(&["claude", "--resume"]);
        assert_eq!(
            still_watched(&started, &env, true, state),
            without,
            "no termaxa"
        );
        fs::write(dir.join("termaxa"), "#!/bin/sh\n").unwrap();
        assert_eq!(
            still_watched(&started, &env, true, state),
            without,
            "not runnable"
        );
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.join("termaxa"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(still_watched(&started, &env, true, state), started);
        assert_eq!(
            still_watched(&started, &env, false, state),
            without,
            "turned off"
        );
        let theirs = argv(&["claude", "--settings", "mine.json"]);
        assert_eq!(
            still_watched(&theirs, &env, false, state),
            theirs,
            "not Odnu's"
        );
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
}
