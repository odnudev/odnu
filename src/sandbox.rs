//! Agents in Docker Sandboxes (`odnu run --sandbox`): `sbx`, Docker's command, runs the
//! agent in a small virtual machine that shares the folder it works in. Odnu names the
//! sandbox, goes back to it on the next run, and shares a folder with it for what each
//! turn ran. Where Termaxa is to watch, it shares two more: one with `termaxa` and the
//! settings that run it, which nothing in the sandbox can write, and one for its record.

use crate::cli::sh_word;
use crate::{paths, termaxa};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Where Claude Code keeps its session logs in a Docker Sandbox: it runs there as the
/// user `agent`, whose home is `/home/agent` in Docker's templates.
const PROJECTS: &str = "/home/agent/.claude/projects";

/// Odnu's folder in every sandbox Termaxa watches in, read-only there: `termaxa` and the
/// settings below.
const TOOLS: &str = "/home/agent/.odnu";

/// The settings Claude Code gets in a sandbox Termaxa watches in: Termaxa's hooks.
pub const SETTINGS: &str = "/home/agent/.odnu/claude-settings.json";

/// Where Termaxa keeps its record and copies in a sandbox: its own default, which its
/// floor guards.
const TERMAXA_HOME: &str = "/home/agent/.termaxa";

/// An agent's command in a sandbox.
#[derive(Debug, PartialEq)]
pub struct Boxed {
    pub argv: Vec<String>,
    pub name: String,
    /// What becomes of Termaxa there, for `terminal.run`'s reply; none where it isn't
    /// asked for.
    pub termaxa: Option<Value>,
}

/// `argv` run in a Docker Sandbox by `sbx`, in the folder `sbx` starts in, and the
/// sandbox's name: `asked`, or one made from the agent and the folder `at`. For Claude
/// Code, the sandbox shares its `projects` folder with a folder of Odnu's, so what each
/// turn ran can be read here; its sign-in and settings stay inside. With `watch`, or
/// where the project's own settings run Termaxa's hook, `termaxa` goes in with it.
pub fn command(
    argv: &[String],
    asked: &str,
    at: &Path,
    env: &[(String, String)],
    state: &Path,
    watch: bool,
) -> Result<Boxed, String> {
    let Some((first, rest)) = argv.split_first() else {
        return Err("name the agent to run in it, such as: odnu run --sandbox -- claude".into());
    };
    // The agent as sbx knows it, which it installs in the sandbox: its name, not a path
    // or a launcher here.
    let Some((_, agent)) = crate::server::program_at(std::slice::from_ref(first)) else {
        return Err(format!(
            "{first} isn't an agent: name the one to run in the sandbox, such as claude or codex"
        ));
    };
    let agent = agent.to_string();
    if termaxa::which("sbx", env).is_none() {
        return Err(
            "sbx, Docker's command for sandboxes, isn't installed: https://docs.docker.com/sandboxes-cli/install/"
                .into(),
        );
    }
    let name = match asked {
        "" => name_for(&agent, at),
        n if valid_name(n) => n.to_string(),
        n => {
            return Err(format!(
                "{n:?} can't name a sandbox: 2 to 63 letters, digits, hyphens and dots, first and last a letter or digit"
            ));
        }
    };
    let mut out: Vec<String> = vec![
        "sbx".into(),
        "run".into(),
        "--name".into(),
        name.clone(),
        agent.clone(),
        ".".into(),
    ];
    let mut args = rest.to_vec();
    let mut said = None;
    if termaxa::is_claude(std::slice::from_ref(&agent)) {
        let logs = logs_dir(state, &name);
        let shown = logs.display().to_string();
        if shown.contains(':') {
            return Err(format!(
                "{shown} holds a ':', which sbx takes for the end of a path"
            ));
        }
        own_dir(&logs)?;
        out.push(format!("{shown}:{PROJECTS}"));
        let mut inside = with_termaxa(rest, at, env, state, watch);
        if inside.goes_in() && made_without(&name, env) {
            inside.why = Some(without(&name));
        }
        if let Some(settings) = &inside.settings {
            args = settings.clone();
        }
        if inside.goes_in() {
            let home = home_dir(state, &name);
            own_dir(&home)?;
            out.push(format!("{}:{TOOLS}:ro", tools_dir(state).display()));
            out.push(format!("{}:{TERMAXA_HOME}", home.display()));
        }
        said = inside.to_json();
    }
    if !args.is_empty() {
        out.push("--".into());
        out.extend(args);
    }
    Ok(Boxed {
        argv: out,
        name,
        termaxa: said,
    })
}

/// Make `dir`, and what leads to it, for its owner alone.
fn own_dir(dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))
}

/// What becomes of Termaxa in a sandbox about to start.
#[derive(Debug, Default, PartialEq)]
struct Inside {
    /// Claude Code's arguments with Termaxa's hooks among them.
    settings: Option<Vec<String>>,
    /// The project's settings file whose hook runs `termaxa` there itself.
    hook: Option<PathBuf>,
    /// Its version, where it goes in.
    version: Option<String>,
    /// Why it isn't watched.
    why: Option<String>,
}

impl Inside {
    fn goes_in(&self) -> bool {
        self.version.is_some()
    }

    /// For the reply. Whether `termaxa` runs in the sandbox is known only once that is
    /// up, so `watching` is false or null; when it doesn't run, the turns there say so.
    fn to_json(&self) -> Option<Value> {
        (*self != Inside::default()).then(|| {
            json!({
                "watching": self.why.as_ref().map(|_| false),
                "plugin": false,
                "hook": self.hook.as_ref().map(|f| f.display().to_string()),
                "version": self.version,
                "why": self.why,
            })
        })
    }
}

/// Termaxa for a Claude Code started with `args` in a sandbox at `at`: `termaxa` and the
/// settings with its hooks are put in Odnu's folder for sandboxes, and the arguments get
/// the settings, unless the project's own run its hook already. It finds `termaxa` on
/// the PATH there, as it does here.
fn with_termaxa(
    args: &[String],
    at: &Path,
    env: &[(String, String)],
    state: &Path,
    watch: bool,
) -> Inside {
    let hook = termaxa::project_hook(at);
    if !watch && hook.is_none() {
        return Inside::default();
    }
    let not = |why: String| Inside {
        why: Some(why),
        ..Default::default()
    };
    let claude = [&["claude".to_string()], args].concat();
    let settings = match (&hook, termaxa::with_settings(&claude, Path::new(SETTINGS))) {
        // A command (`claude update`), not a session: nothing to watch, nothing to say.
        (_, Err(termaxa::Skip::Command)) => return Inside::default(),
        (Some(_), _) => None,
        (None, Ok(argv)) => Some(argv[1..].to_vec()),
        (None, Err(termaxa::Skip::OwnSettings)) => {
            return not(
                "it was given settings of its own (--settings), which Odnu's would replace".into(),
            );
        }
    };
    let (found, version) = match termaxa::new_enough(env) {
        Ok(found) => found,
        Err(why) => return not(why),
    };
    let tools = tools_dir(state);
    match put_tools(&tools, &found) {
        Ok(true) => {}
        Ok(false) => return not("a Mac's termaxa doesn't run in a sandbox, which is Linux".into()),
        Err(e) => return not(format!("{}: {e}", tools.display())),
    }
    Inside {
        settings,
        hook,
        version: Some(version),
        why: None,
    }
}

/// Whether the sandbox `name` is there already, and was made without Odnu's folder for
/// Termaxa. When `sbx` doesn't say, no.
fn made_without(name: &str, env: &[(String, String)]) -> bool {
    let Some(sbx) = termaxa::which("sbx", env) else {
        return false;
    };
    let mut command = Command::new(sbx);
    command.args(["ls", "--json"]);
    let said = termaxa::output_within(command, env, Duration::from_secs(10)).unwrap_or_default();
    let boxes: Vec<Value> = serde_json::from_str(&said).unwrap_or_default();
    let shares = boxes
        .iter()
        .find(|b| b["name"] == name)
        .and_then(|b| b["mounts"].as_array());
    shares.is_some_and(|all| {
        let tools = format!(":{TOOLS}:ro");
        !all.iter()
            .any(|m| m.as_str().is_some_and(|m| m.ends_with(&tools)))
    })
}

/// Why Termaxa isn't in a sandbox that `made_without` is true of.
fn without(name: &str) -> String {
    format!(
        "its sandbox was made without it. `sbx rm {name}` removes that one, and the next \
         run makes one with it, where you sign in again"
    )
}

/// `termaxa` and Claude Code's settings in Odnu's folder for sandboxes, as they are now:
/// each replaced whole, as a hook in another sandbox may be running it. False for a
/// Mac's `termaxa`, which no sandbox can run.
fn put_tools(dir: &Path, termaxa: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    let program = std::fs::read(termaxa)?;
    // Mach-O, for one processor or for several.
    if program.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
        || program.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
    {
        return Ok(false);
    }
    std::fs::create_dir_all(dir)?;
    let settings = termaxa::settings_json(Path::new(TOOLS).join("termaxa").as_path());
    for (name, bytes, mode) in [
        ("termaxa", program, 0o755),
        ("claude-settings.json", settings.into_bytes(), 0o644),
    ] {
        let file = dir.join(name);
        if std::fs::read(&file).is_ok_and(|now| now == bytes) {
            continue;
        }
        let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        std::fs::write(&tmp, bytes)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
        std::fs::rename(&tmp, &file)?;
    }
    Ok(true)
}

/// What starts a terminal whose program is `command`'s: that command where there is no
/// such sandbox yet, which makes it, and `sbx run --name NAME` with the agent's
/// arguments where there is, on a second run or a restart. `sbx` refuses to be given an
/// existing sandbox's folders again, even the same ones. Asked as the program starts, in
/// its own terminal, since a sandbox can be removed at any time.
pub fn start(argv: &[String]) -> Option<Vec<String>> {
    let [sbx, run, flag, name, rest @ ..] = argv else {
        return None;
    };
    if (sbx.as_str(), run.as_str(), flag.as_str()) != ("sbx", "run", "--name") {
        return None;
    }
    let words = |w: &[String]| w.iter().map(|w| format!(" {}", sh_word(w))).collect();
    let end = rest.iter().position(|a| a == "--");
    let make: String = words(&rest[..end.unwrap_or(rest.len())]);
    let args = end.map_or(&[][..], |at| &rest[at + 1..]);
    // The agent's arguments, after the `--` that sbx needs before them.
    let after = |args: &[String]| -> String {
        match args.is_empty() {
            true => String::new(),
            false => format!(" --{}", words(args) as String),
        }
    };
    let raw = name;
    let name = sh_word(raw);
    let there = format!("sbx ls -q </dev/null 2>/dev/null | grep -Fxq -- {name}");
    let with = after(args);
    let script = match rest.iter().any(|w| w.ends_with(&format!(":{TOOLS}:ro"))) {
        false => format!(
            "if {there}; then exec sbx run --name {name}{with}; fi; \
             exec sbx run --name {name}{make}{with}"
        ),
        // Termaxa's hooks refuse every call when they can't run, so they go in only once
        // `termaxa` has run in the sandbox: not in one made before it was shared, nor
        // where it needs what isn't there. Why not is kept for the turns to say: what is
        // printed here goes when Claude Code takes the screen.
        true => {
            let own = args.strip_prefix(&["--settings".to_string(), SETTINGS.to_string()]);
            let bare = after(own.unwrap_or(args));
            let file = sh_word(&why_file(rest)?.display().to_string());
            let none = sh_word(&without(raw));
            let fails = sh_word(
                "the termaxa on your PATH doesn't run in the sandbox's Linux. The release for \
                 Linux does: https://github.com/termaxa/termaxa/releases",
            );
            let silent = sh_word("`sbx exec` couldn't ask the sandbox whether termaxa runs");
            format!(
                "{there} || sbx create --name {name}{make} || exit\n\
                 case \"$(sbx exec {name} sh -c '{ASK}' </dev/null)\" in\n\
                 *termaxa:runs*) rm -f {file}; exec sbx run --name {name}{with} ;;\n\
                 *termaxa:none*) why={none} ;;\n\
                 *termaxa:fails*) why={fails} ;;\n\
                 *) why={silent} ;;\n\
                 esac\n\
                 printf '%s\\n' \"$why\" >{file}\n\
                 printf \"Termaxa isn't watching: %s\\n\" \"$why\"\n\
                 exec sbx run --name {name}{bare}"
            )
        }
    };
    Some(vec!["/bin/sh".into(), "-c".into(), script])
}

/// Asked in the sandbox before Claude Code starts: whether `termaxa` is there and runs.
/// Then it is on the PATH there too, for a project whose own settings run `termaxa hook`.
const ASK: &str = "t=/home/agent/.odnu/termaxa; \
     if [ ! -e $t ]; then echo termaxa:none; \
     elif $t --version >/dev/null 2>&1; then \
     command -v termaxa >/dev/null || sudo -n ln -sf $t /usr/local/bin/termaxa >/dev/null 2>&1; \
     echo termaxa:runs; \
     else echo termaxa:fails; fi";

/// A sandbox's name for an agent in a folder: the agent's name, the folder's, and a
/// short hash of the folder's whole path, so each agent and folder has its own
/// sandbox, which `sbx run --name` goes back to on the next run.
fn name_for(program: &str, at: &Path) -> String {
    let folder = at
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut words = String::new();
    for c in format!("{program}-{folder}").chars() {
        let c = if c.is_ascii_alphanumeric() {
            c.to_ascii_lowercase()
        } else {
            '-'
        };
        if c != '-' || !(words.is_empty() || words.ends_with('-')) {
            words.push(c);
        }
    }
    let words: String = words.chars().take(48).collect();
    let words = match words.trim_end_matches('-') {
        "" => "agent",
        w => w,
    };
    // FNV-1a, the same for the same path whatever the build.
    let hash = at
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{words}-{:06x}", hash & 0xff_ffff)
}

/// A name `sbx` takes for a sandbox, and safe as a folder's name here: 2 to 63 letters,
/// digits, hyphens and dots, the first and last a letter or digit, no `..`.
pub fn valid_name(n: &str) -> bool {
    let b = n.as_bytes();
    (2..=63).contains(&b.len())
        && b.iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'.')
        && b[0].is_ascii_alphanumeric()
        && b[b.len() - 1].is_ascii_alphanumeric()
        && !n.contains("..")
}

/// The folder a sandbox's Claude Code writes its session logs to, as this machine sees it.
fn logs_dir(state: &Path, name: &str) -> PathBuf {
    state.join("sandboxes").join(name).join("projects")
}

/// The folder a sandbox's Termaxa keeps its record and copies in, as this machine sees it.
fn home_dir(state: &Path, name: &str) -> PathBuf {
    state.join("sandboxes").join(name).join("termaxa")
}

/// Odnu's folder for every sandbox, as this machine sees it.
fn tools_dir(state: &Path) -> PathBuf {
    state.join("sandbox-tools")
}

/// Where a terminal in a sandbox leaves why Termaxa can't watch there, given the words
/// that made the sandbox: beside the folder of Termaxa's record, which the agent has, and
/// not in it.
fn why_file(words: &[String]) -> Option<PathBuf> {
    let end = format!(":{TERMAXA_HOME}");
    let home = words.iter().find_map(|w| w.strip_suffix(&end))?;
    Some(Path::new(home).parent()?.join("unwatched"))
}

/// What Termaxa did in the sandbox of a terminal whose program is `argv`.
#[derive(Clone, Debug, PartialEq)]
pub struct Watch {
    /// Where its record is here.
    pub home: PathBuf,
    /// Where the terminal left why it can't watch, if it can't.
    why: PathBuf,
}

impl Watch {
    /// Why it can't, as the terminal found when it last started.
    pub fn why(&self) -> Option<String> {
        let why = std::fs::read_to_string(&self.why).ok()?;
        Some(why.trim_end().to_string()).filter(|w| !w.is_empty())
    }
}

/// Termaxa's watch over a terminal whose program is `command`'s: None where Termaxa
/// wasn't given to its sandbox.
pub fn watch(argv: &[String]) -> Option<Watch> {
    let why = why_file(argv)?;
    Some(Watch {
        home: why.with_file_name("termaxa"),
        why,
    })
}

/// The sandbox a terminal was started in, by its `sandbox` label.
pub fn of(labels: &BTreeMap<String, String>) -> Option<&str> {
    labels
        .get("sandbox")
        .map(String::as_str)
        .filter(|n| valid_name(n))
}

/// Where the session logs of a terminal's sandbox are here.
pub fn logs(labels: &BTreeMap<String, String>) -> Option<PathBuf> {
    Some(logs_dir(&paths::state_dir(), of(labels)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn script(dir: &Path, name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let file = dir.join("bin").join(name);
        std::fs::write(&file, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A folder for one test, with an `sbx` that does nothing in `bin`.
    fn sandbox_test_dir(test: &str) -> (PathBuf, Vec<(String, String)>) {
        let dir = std::env::temp_dir().join(format!("odnu-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        script(&dir, "sbx", "");
        let env = vec![("PATH".to_string(), dir.join("bin").display().to_string())];
        (dir, env)
    }

    #[test]
    fn a_sandbox_is_named_for_its_agent_and_folder_the_same_each_time() {
        let app = Path::new("/home/me/code/app");
        let name = name_for("claude", app);
        assert_eq!(&name[..11], "claude-app-", "{name}");
        assert!(name[11..].len() == 6 && name[11..].bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(name_for("claude", app), name, "the same each run");
        assert_ne!(name_for("claude", Path::new("/home/me/old/app")), name);
        assert!(name_for("codex", app).starts_with("codex-app-"));
        let odd = name_for("claude", Path::new("/home/me/My Project_ü!"));
        assert!(
            odd.starts_with("claude-my-project-") && odd.len() == 24,
            "{odd}"
        );
        assert!(name_for("claude", Path::new("/")).starts_with("claude-"));
        let long = name_for("claude", &Path::new("/x").join("a".repeat(200)));
        for n in [&name, &odd, &long] {
            assert!(valid_name(n), "{n}");
        }
        assert!(long.len() <= 63, "{long}");
    }

    #[test]
    fn only_a_name_sbx_takes_and_safe_as_a_folder_names_a_sandbox() {
        for yes in ["ab", "claude-app-1a2b3c", "my.box", &"a".repeat(63)] {
            assert!(valid_name(yes), "{yes}");
        }
        for no in [
            "",
            "a",
            "-ab",
            "ab-",
            ".ab",
            "a..b",
            "a/b",
            "a b",
            "a:b",
            "../x",
            &"a".repeat(64),
        ] {
            assert!(!valid_name(no), "{no:?}");
        }
    }

    #[test]
    fn claude_code_in_a_sandbox_shares_its_session_logs_with_a_folder_of_odnus() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, env) = sandbox_test_dir("sandboxed");
        let state = dir.join("state");
        let app = Path::new("/home/me/code/app");

        let given = argv(&["/home/me/.local/bin/claude", "--resume"]);
        let out = command(&given, "", app, &env, &state, false).unwrap();
        let name = name_for("claude", app);
        let shared = state.join("sandboxes").join(&name).join("projects");
        let share = format!("{}:/home/agent/.claude/projects", shared.display());
        let expected = [
            "sbx", "run", "--name", &name, "claude", ".", &share, "--", "--resume",
        ];
        assert_eq!(
            out,
            Boxed {
                argv: argv(&expected),
                name: name.clone(),
                termaxa: None,
            }
        );
        let mode = std::fs::metadata(&shared).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700, "only its owner reads the logs");
        let mut labels = BTreeMap::new();
        labels.insert("sandbox".to_string(), name.clone());
        assert!(
            logs(&labels)
                .unwrap()
                .ends_with(format!("sandboxes/{name}/projects"))
        );
        labels.insert("sandbox".to_string(), "../../x".into());
        assert_eq!(logs(&labels), None);

        // It starts by making the sandbox, or by going back to it with no folders, which
        // sbx refuses for one that exists. The agent's arguments go either way.
        let first = start(&out.argv).unwrap();
        assert_eq!(first[..2], ["/bin/sh", "-c"]);
        assert!(
            first[2].contains(&format!(
                "grep -Fxq -- {name}; then exec sbx run --name {name} -- --resume; fi; exec sbx run --name {name} claude . "
            )),
            "{}",
            first[2]
        );
        assert_eq!(start(&argv(&["sbx", "ls"])), None);
        assert_eq!(start(&argv(&["claude"])), None);

        // Another agent, in a sandbox named for it: nothing shared, Termaxa or not.
        let out = command(&argv(&["codex"]), "box", app, &env, &state, true).unwrap();
        assert_eq!(
            out,
            Boxed {
                argv: argv(&["sbx", "run", "--name", "box", "codex", "."]),
                name: "box".into(),
                termaxa: None,
            }
        );
        assert!(!state.join("sandboxes").join("box").exists());

        let refused = |argv: &[String], asked: &str, env: &[(String, String)], state: &Path| {
            command(argv, asked, app, env, state, false).unwrap_err()
        };
        assert!(refused(&[], "", &env, &state).contains("name the agent"));
        assert!(refused(&argv(&["npx", "-y", "x"]), "", &env, &state).contains("isn't an agent"));
        assert!(refused(&argv(&["claude"]), "../x", &env, &state).contains("can't name a sandbox"));
        let none = vec![(
            "PATH".to_string(),
            dir.join("nowhere").display().to_string(),
        )];
        assert!(refused(&argv(&["claude"]), "", &none, &state).contains("isn't installed"));
        assert!(refused(&argv(&["claude"]), "", &env, &dir.join("a:b")).contains("holds a ':'"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn termaxa_goes_into_a_sandbox_where_it_is_to_watch() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, env) = sandbox_test_dir("sandbox-termaxa");
        let (state, app) = (dir.join("state"), dir.join("app"));
        std::fs::create_dir_all(app.join(".claude")).unwrap();
        let run = |args: &[&str], watch: bool| {
            let given = [&["claude"], args].concat();
            command(&argv(&given), "box", &app, &env, &state, watch).unwrap()
        };
        // After the folder for the logs: Termaxa's shares, and Claude Code's arguments.
        let rest = |b: &Boxed| b.argv[7..].to_vec();
        let said = |b: &Boxed| b.termaxa.clone().unwrap_or_default();

        // Not here, or too old: Claude Code starts without it, and the reply says why.
        let out = run(&[], true);
        assert_eq!(rest(&out), argv(&[]));
        assert_eq!(said(&out)["why"], "termaxa isn't on its PATH");
        assert_eq!(said(&out)["watching"], false);
        script(&dir, "termaxa", "echo termaxa 0.22.9");
        let out = run(&[], true);
        assert!(said(&out)["why"].as_str().unwrap().contains("older than"));
        assert_eq!(rest(&out), argv(&[]));

        // Its folder read-only, one for its record, and its hooks before the arguments.
        script(&dir, "termaxa", "echo termaxa 0.30.0");
        let tools = state.join("sandbox-tools");
        let home = state.join("sandboxes").join("box").join("termaxa");
        let shares = [
            format!("{}:/home/agent/.odnu:ro", tools.display()),
            format!("{}:/home/agent/.termaxa", home.display()),
        ];
        let out = run(&["--resume"], true);
        let settings = argv(&["--", "--settings", SETTINGS, "--resume"]);
        assert_eq!(rest(&out), [&shares[..], &settings].concat());
        assert_eq!(said(&out)["watching"], Value::Null, "its terminal says");
        assert_eq!(said(&out)["version"], "0.30.0");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&home), 0o700);
        assert_eq!(mode(&tools.join("termaxa")), 0o755);
        let text = std::fs::read_to_string(tools.join("claude-settings.json")).unwrap();
        assert!(text.contains("\"/home/agent/.odnu/termaxa hook --plugin\""));
        // A newer one here is the one there from the next start.
        script(&dir, "termaxa", "echo termaxa 0.31.0");
        run(&[], true);
        let copy = std::fs::read_to_string(tools.join("termaxa")).unwrap();
        assert!(copy.contains("0.31.0"));

        // A Mac's isn't put where no sandbox can run it.
        let theirs = tools.join("claude-settings.json");
        assert!(put_tools(&tools, &theirs).unwrap(), "any other file is");
        let mac = dir.join("mac");
        std::fs::write(&mac, [0xcf, 0xfa, 0xed, 0xfe, 7, 0, 0, 1]).unwrap();
        assert!(!put_tools(&tools, &mac).unwrap());
        run(&[], true);

        // A sandbox made without it, as sbx tells: said at once. One made with it, or
        // another one, isn't.
        let listed = |name: &str, mount: &str| {
            let boxes = json!([{"name": "x"}, {"name": name, "mounts": ["/a:/a", mount]}]);
            script(
                &dir,
                "sbx",
                &format!("[ \"$2\" = --json ] && echo '{boxes}'"),
            );
        };
        listed("box", "/p:/home/agent/.claude/projects");
        let out = run(&[], true);
        assert_eq!(said(&out)["watching"], false);
        let why = said(&out)["why"].as_str().unwrap().to_string();
        assert!(
            why.contains("made without it. `sbx rm box` removes"),
            "{why}"
        );
        assert_eq!(rest(&out)[..2], shares, "for the next one");
        listed("box", "/t:/home/agent/.odnu:ro");
        assert_eq!(said(&run(&[], true))["why"], Value::Null);
        listed("other", "/p:/home/agent/.claude/projects");
        assert_eq!(said(&run(&[], true))["why"], Value::Null);

        // Not for a command that starts no session, nor over settings of its own.
        assert_eq!(
            run(&["update"], true).termaxa,
            None,
            "nothing to say of a command"
        );
        let out = run(&["--settings", "mine.json"], true);
        assert_eq!(rest(&out), argv(&["--", "--settings", "mine.json"]));
        assert!(said(&out)["why"].as_str().unwrap().contains("of its own"));

        // Nothing while it isn't to watch, unless the project's own settings run it: it
        // is there for them, and Odnu adds no hooks.
        assert_eq!(rest(&run(&[], false)), argv(&[]));
        let own = app.join(".claude").join("settings.json");
        let hook = json!({"hooks": [{"type": "command", "command": "termaxa hook"}]});
        std::fs::write(&own, json!({"hooks": {"PreToolUse": [hook]}}).to_string()).unwrap();
        for watch in [true, false] {
            let out = run(&["--resume"], watch);
            let args = argv(&["--", "--resume"]);
            assert_eq!(rest(&out), [&shares[..], &args].concat());
            assert_eq!(said(&out)["hook"], own.display().to_string());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn claude_code_gets_termaxas_hooks_only_once_termaxa_ran_in_the_sandbox() {
        let (dir, _) = sandbox_test_dir("sandbox-start");
        // What this sbx was asked for, but for the names of the sandboxes it has.
        script(
            &dir,
            "sbx",
            r#"d=$(dirname "$0")
case "$1" in
ls) cat "$d/boxes" 2>/dev/null ;;
create) [ "$3" != broken ] || { echo no; exit 7; }; echo "$3" >>"$d/boxes"; echo "$*" ;;
exec) cat "$d/says" ;;
run) echo "$*" ;;
esac"#,
        );
        let path = format!(
            "{}:{}",
            dir.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let kept = dir.join("state").join("box");
        std::fs::create_dir_all(&kept).unwrap();
        let home = format!("{}/termaxa:/home/agent/.termaxa", kept.display());
        let argv_of = |name: &str, args: &[&str]| {
            let head = [
                "sbx",
                "run",
                "--name",
                name,
                "claude",
                ".",
                "/t:/home/agent/.odnu:ro",
                &home,
            ];
            argv(&[&head[..], args].concat())
        };
        let run = |name: &str, args: &[&str], says: &str| {
            std::fs::write(dir.join("bin").join("says"), says).unwrap();
            let words = start(&argv_of(name, args)).unwrap();
            let out = std::process::Command::new(&words[0])
                .args(&words[1..])
                .env("PATH", &path)
                .output()
                .unwrap();
            let said = String::from_utf8(out.stdout).unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stderr), "");
            let lines: Vec<String> = said.lines().map(String::from).collect();
            (lines, out.status.code())
        };
        let ours = ["--", "--settings", SETTINGS, "it's fine"];
        let watched = format!("run --name box -- --settings {SETTINGS} it's fine");
        let bare = "run --name box -- it's fine".to_string();
        let watch = watch(&argv_of("box", &ours)).unwrap();
        assert_eq!(watch.home, kept.join("termaxa"));
        // Made first, then asked: it runs there, so the hooks go in.
        let made = format!("create --name box claude . /t:/home/agent/.odnu:ro {home}");
        assert_eq!(
            run("box", &ours, "termaxa:runs"),
            (vec![made, watched.clone()], Some(0))
        );
        assert_eq!(watch.why(), None);
        // Not there, or it can't run there, or no answer: no hooks, and why is kept, as
        // what is printed goes when Claude Code takes the screen.
        for (says, why) in [
            ("termaxa:none", "made without it. `sbx rm box` removes"),
            ("termaxa:fails", "doesn't run in the sandbox's Linux"),
            ("", "couldn't ask"),
        ] {
            let (said, _) = run("box", &ours, says);
            assert_eq!(said[1..], *std::slice::from_ref(&bare));
            let kept = watch.why().unwrap();
            assert!(kept.contains(why), "{kept}");
            assert_eq!(said[0], format!("Termaxa isn't watching: {kept}"));
        }
        // Gone back to: asked again, and made no more. It runs by now.
        assert_eq!(run("box", &ours, "termaxa:runs").0, [watched]);
        assert_eq!(watch.why(), None);
        let alone = &ours[..3];
        assert_eq!(run("box", alone, "termaxa:none").0[1], "run --name box");
        // The project's own hook runs it: no hooks of Odnu's, whatever the answer.
        let own = ["--", "it's fine"];
        for says in ["termaxa:runs", "termaxa:fails"] {
            let (said, _) = run("box", &own, says);
            assert_eq!(said.last(), Some(&bare));
        }
        assert!(watch.why().is_some());
        // Where Termaxa wasn't given to the sandbox, there is nothing to say.
        let plain = ["sbx", "run", "--name", "box", "claude", ".", "/p:/q"];
        assert_eq!(super::watch(&argv(&plain)), None);
        // A sandbox that couldn't be made is where it ends.
        assert_eq!(
            run("broken", &ours, "termaxa:runs"),
            (argv(&["no"]), Some(7))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
