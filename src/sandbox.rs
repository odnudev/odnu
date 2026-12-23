//! Agents in Docker Sandboxes (`odnu run --sandbox`): `sbx`, Docker's command, runs the
//! agent in a small virtual machine that shares the folder it works in. Odnu names the
//! sandbox, goes back to it on the next run, and shares one more folder with it, for
//! what each turn ran.

use crate::cli::sh_word;
use crate::{paths, termaxa};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where Claude Code keeps its session logs in a Docker Sandbox: it runs there as the
/// user `agent`, whose home is `/home/agent` in Docker's templates.
const PROJECTS: &str = "/home/agent/.claude/projects";

/// `argv` run in a Docker Sandbox by `sbx`, in the folder `sbx` starts in, and the
/// sandbox's name: `asked`, or one made from the agent and the folder `at`. For Claude
/// Code, the sandbox shares its `projects` folder with a folder of Odnu's, so what each
/// turn ran can be read here; its sign-in and settings stay inside.
pub fn command(
    argv: &[String],
    asked: &str,
    at: &Path,
    env: &[(String, String)],
    state: &Path,
) -> Result<(Vec<String>, String), String> {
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
    if termaxa::is_claude(std::slice::from_ref(&agent)) {
        let logs = logs_dir(state, &name);
        let shown = logs.display().to_string();
        if shown.contains(':') {
            return Err(format!(
                "{shown} holds a ':', which sbx takes for the end of a path"
            ));
        }
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&logs)
                .map_err(|e| format!("{shown}: {e}"))?;
        }
        out.push(format!("{shown}:{PROJECTS}"));
    }
    if !rest.is_empty() {
        out.push("--".into());
        out.extend(rest.iter().cloned());
    }
    Ok((out, name))
}

/// What starts a terminal whose program is `command`'s: that command where there is no
/// such sandbox yet, which makes it, and `sbx run --name NAME` with the agent's
/// arguments where there is, on a second run or a restart. `sbx` refuses to be given an
/// existing sandbox's folders again, even the same ones. Asked as the program starts, in
/// its own terminal, since a sandbox can be removed at any time.
pub fn start(argv: &[String]) -> Option<Vec<String>> {
    let [sbx, run, flag, name, ..] = argv else {
        return None;
    };
    if (sbx.as_str(), run.as_str(), flag.as_str()) != ("sbx", "run", "--name") {
        return None;
    }
    let words = |w: &[String]| w.iter().map(|w| sh_word(w)).collect::<Vec<_>>().join(" ");
    let rest = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
    let back = [&argv[..4], &argv[rest..]].concat();
    Some(vec![
        "/bin/sh".into(),
        "-c".into(),
        format!(
            "if sbx ls -q </dev/null 2>/dev/null | grep -Fxq -- {}; then exec {}; fi; exec {}",
            sh_word(name),
            words(&back),
            words(argv)
        ),
    ])
}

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

/// That folder for a terminal started in a sandbox (its `sandbox` label).
pub fn logs(labels: &BTreeMap<String, String>) -> Option<PathBuf> {
    let name = labels.get("sandbox").filter(|n| valid_name(n))?;
    Some(logs_dir(&paths::state_dir(), name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder for one test, with an `sbx` that does nothing in `bin`.
    fn sandbox_test_dir(test: &str) -> (PathBuf, Vec<(String, String)>) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("odnu-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let sbx = dir.join("bin").join("sbx");
        std::fs::write(&sbx, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&sbx, std::fs::Permissions::from_mode(0o755)).unwrap();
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
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let (out, name) = command(
            &argv(&["/home/me/.local/bin/claude", "--resume"]),
            "",
            app,
            &env,
            &state,
        )
        .unwrap();
        assert_eq!(name, name_for("claude", app));
        let shared = state.join("sandboxes").join(&name).join("projects");
        assert_eq!(
            out,
            argv(&[
                "sbx",
                "run",
                "--name",
                &name,
                "claude",
                ".",
                &format!("{}:/home/agent/.claude/projects", shared.display()),
                "--",
                "--resume",
            ])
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
        let first = start(&out).unwrap();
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

        // Another agent, in a sandbox named for it: nothing shared.
        let (out, name) = command(&argv(&["codex"]), "box", app, &env, &state).unwrap();
        assert_eq!(
            (out, name.as_str()),
            (argv(&["sbx", "run", "--name", "box", "codex", "."]), "box")
        );
        assert!(!state.join("sandboxes").join("box").exists());

        let refused = |argv: &[String], asked: &str, env: &[(String, String)], state: &Path| {
            command(argv, asked, app, env, state).unwrap_err()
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
}
