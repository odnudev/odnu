//! Odnu's server, started when you log in (`odnu server autostart`), so a restart of
//! the machine doesn't leave it down: by a systemd user unit on Linux, a LaunchAgent on
//! macOS, and on WSL by a Windows task at each Windows login, with WSL told to keep the
//! distro running when no window is open. Each runs `odnu server start`, which does
//! nothing when the server runs already, through your login shell: the server's own
//! environment is what terminals restored after a reboot get.

use crate::notify::{self, System};
use crate::paths;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Start this session's server when you log in, from now on: what was done, in words.
pub fn on(session: &str) -> Result<Vec<String>> {
    let run = at_login(&login_shell(), &crate::hold::exe(), session);
    match System::here() {
        System::Linux => systemd_on(session, &run),
        System::Mac => launchd_on(session, &run),
        System::Wsl => wsl_on(session, &run),
    }
}

/// Start it at login no more: what was undone, in words.
pub fn off(session: &str) -> Result<Vec<String>> {
    match System::here() {
        System::Linux => systemd_off(session),
        System::Mac => launchd_off(session),
        System::Wsl => wsl_off(session),
    }
}

/// Your shell (`$SHELL`) when it reads a login's files with `-l` and runs `-c` as sh
/// does, else sh.
fn login_shell() -> String {
    login_shell_of(&std::env::var("SHELL").unwrap_or_default())
}

fn login_shell_of(shell: &str) -> String {
    let name = Path::new(shell).file_name().and_then(|n| n.to_str());
    match shell.starts_with('/') && name.is_some_and(|n| POSIX_SHELLS.contains(&n)) {
        true => shell.to_string(),
        false => "/bin/sh".into(),
    }
}

const POSIX_SHELLS: [&str; 6] = ["sh", "bash", "zsh", "dash", "ksh", "mksh"];

/// One word as sh reads it, quoted when it has to be.
fn sh_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:,@%".contains(c));
    match plain {
        true => word.to_string(),
        false => format!("'{}'", word.replace('\'', r"'\''")),
    }
}

/// What runs at login: this Odnu starting the session's server, through `shell` as a
/// login shell.
fn at_login(shell: &str, exe: &Path, session: &str) -> Vec<String> {
    let mut start = vec![exe.display().to_string()];
    if session != paths::DEFAULT_SESSION {
        start.extend(["--session".into(), session.into()]);
    }
    start.extend(["server".into(), "start".into()]);
    let line: Vec<String> = start.iter().map(|w| sh_word(w)).collect();
    vec![
        shell.into(),
        "-l".into(),
        "-c".into(),
        format!("exec {}", line.join(" ")),
    ]
}

/// A name for what starts it, with the session's when it isn't the default.
fn named(base: &str, sep: &str, session: &str) -> String {
    match session == paths::DEFAULT_SESSION {
        true => base.to_string(),
        false => format!("{base}{sep}{session}"),
    }
}

/// `path` as the person knows it: under `~` when it is.
fn shown(path: &Path) -> String {
    match path.strip_prefix(paths::home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Run `program` with `args`: what it printed, or what it said went wrong.
fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("{program} {}: {said}", args.join(" "));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// Linux: a systemd user unit.

fn unit_path(session: &str) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| paths::home().join(".config"))
        .join("systemd")
        .join("user")
        .join(format!("{}.service", named("odnu", "-", session)))
}

/// One word of an `ExecStart=` line, quoted as systemd reads it when it has to be.
fn systemd_word(word: &str) -> String {
    let word = word.replace('%', "%%").replace('$', "$$");
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+=:,@%$".contains(c));
    match plain {
        true => word,
        false => format!("\"{}\"", word.replace('\\', r"\\").replace('"', "\\\"")),
    }
}

/// The unit: it runs `run` once at login. The server it starts, and the terminals'
/// programs, keep running when the unit stops, as they do after `odnu server stop`.
fn systemd_unit(run: &[String]) -> String {
    let exec: Vec<String> = run.iter().map(|w| systemd_word(w)).collect();
    format!(
        "# Written by odnu server autostart; odnu server autostart --off removes it.\n\
         [Unit]\n\
         Description=Odnu's server, for terminals and the agents in them\n\
         \n\
         [Service]\n\
         Type=oneshot\n\
         RemainAfterExit=yes\n\
         ExecStart={}\n\
         KillMode=process\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        exec.join(" ")
    )
}

fn systemd_on(session: &str, run_at_login: &[String]) -> Result<Vec<String>> {
    let path = unit_path(session);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let new = !path.exists();
    std::fs::write(&path, systemd_unit(run_at_login))
        .with_context(|| format!("writing {}", path.display()))?;
    let taken = run("systemctl", &["--user", "daemon-reload"])
        .and_then(|_| run("systemctl", &["--user", "enable", &name]));
    if let Err(e) = taken {
        if new {
            let _ = std::fs::remove_file(&path);
        }
        bail!(
            "{e:#}\nsystemd didn't take {}: with no systemd for your user here, run \
             `odnu server start` from your login instead (in ~/.profile, say)",
            shown(&path)
        );
    }
    Ok(vec![
        format!(
            "Odnu's server starts when you log in: {}, enabled.",
            shown(&path)
        ),
        "With `loginctl enable-linger`, it starts when the machine does, before you log in.".into(),
        "`odnu server autostart --off` undoes it.".into(),
    ])
}

fn systemd_off(session: &str) -> Result<Vec<String>> {
    let path = unit_path(session);
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    if !path.exists() {
        return Ok(vec![format!(
            "Nothing to undo: there's no {}.",
            shown(&path)
        )]);
    }
    // Disabled while its file is there, so its link goes too. With no systemd to ask,
    // the file goes all the same.
    let _ = run("systemctl", &["--user", "disable", &name]);
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    let _ = run("systemctl", &["--user", "daemon-reload"]);
    Ok(vec![format!(
        "Odnu's server doesn't start when you log in any more: {} is gone.",
        shown(&path)
    )])
}

// macOS: a LaunchAgent.

fn agent_path(session: &str) -> PathBuf {
    paths::home()
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{}.plist", named("dev.odnu.server", ".", session)))
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The agent: it runs `run` at login, in your home folder. The server it starts keeps
/// running after `run` exits, so launchd leaves alone what it started.
fn launch_agent(label: &str, home: &Path, run: &[String]) -> String {
    let args: String = run
        .iter()
        .map(|a| format!("    <string>{}</string>\n", xml(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <!-- Written by odnu server autostart; odnu server autostart --off removes it. -->\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20 <key>Label</key>\n\
         \x20 <string>{}</string>\n\
         \x20 <key>ProgramArguments</key>\n\
         \x20 <array>\n\
         {args}\
         \x20 </array>\n\
         \x20 <key>WorkingDirectory</key>\n\
         \x20 <string>{}</string>\n\
         \x20 <key>RunAtLoad</key>\n\
         \x20 <true/>\n\
         \x20 <key>AbandonProcessGroup</key>\n\
         \x20 <true/>\n\
         </dict>\n\
         </plist>\n",
        xml(label),
        xml(&home.display().to_string()),
    )
}

fn launchd_on(session: &str, run_at_login: &[String]) -> Result<Vec<String>> {
    let path = agent_path(session);
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let label = named("dev.odnu.server", ".", session);
    std::fs::write(&path, launch_agent(&label, &paths::home(), run_at_login))
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(vec![
        format!("Odnu's server starts when you log in: {}.", shown(&path)),
        "`odnu server autostart --off` undoes it.".into(),
    ])
}

fn launchd_off(session: &str) -> Result<Vec<String>> {
    let path = agent_path(session);
    if !path.exists() {
        return Ok(vec![format!(
            "Nothing to undo: there's no {}.",
            shown(&path)
        )]);
    }
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    Ok(vec![format!(
        "Odnu's server doesn't start when you log in any more: {} is gone.",
        shown(&path)
    )])
}

// WSL: a Windows task at each Windows login, and WSL told to keep the distro running.

/// One argument on a Windows command line, quoted as Windows programs read it when it
/// has to be.
fn windows_word(word: &str) -> String {
    if !word.is_empty() && !word.contains([' ', '\t', '"']) {
        return word.to_string();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in word.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(2 * slashes + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(2 * slashes));
    out.push('"');
    out
}

/// What the task gives `wsl.exe`: this distro, this user, in their home folder,
/// running `run` itself.
fn wsl_args(distro: &str, user: &str, run: &[String]) -> String {
    let mut words: Vec<String> = ["-d", distro, "-u", user, "--cd", "~", "--exec"]
        .into_iter()
        .map(windows_word)
        .collect();
    words.extend(run.iter().map(|w| windows_word(w)));
    words.join(" ")
}

/// What Windows runs, after `wsl.exe`, for an `odnu:` link (`%1`): Odnu's TUI on what
/// the link names, in this distro as this user, through their login shell, in a window
/// of its own. The link holds nothing a shell reads as more than words (`notify::link`).
pub(crate) fn link_handler(distro: &str, user: &str, shell: &str, exe: &Path) -> String {
    let run = [
        login_shell_of(shell),
        "-l".into(),
        "-c".into(),
        format!("exec {} ui $0", sh_word(&exe.display().to_string())),
    ];
    format!("{} \"%1\"", wsl_args(distro, user, &run))
}

/// Registers the task, for this Windows user's logins, and prints where their profile
/// folder is. Its name, arguments and description come in the environment.
const TASK_ON: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$me = [Security.Principal.WindowsIdentity]::GetCurrent().Name
$wsl = Join-Path $env:SystemRoot 'System32\wsl.exe'
$a = New-ScheduledTaskAction -Execute $wsl -Argument $env:ODNU_TASK_ARGS
$t = New-ScheduledTaskTrigger -AtLogOn -User $me
$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Minutes 5)
$null = Register-ScheduledTask -TaskName $env:ODNU_TASK -Description $env:ODNU_TASK_ABOUT -Action $a -Trigger $t -Settings $s -Force
[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([Environment]::GetFolderPath('UserProfile')))
"#;

/// Unregisters the task if it is there, saying whether it was, and prints where the
/// profile folder is.
const TASK_OFF: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if (Get-ScheduledTask -TaskName $env:ODNU_TASK -ErrorAction SilentlyContinue) {
    Unregister-ScheduledTask -TaskName $env:ODNU_TASK -Confirm:$false
    'removed'
} else {
    'none'
}
[Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes([Environment]::GetFolderPath('UserProfile')))
"#;

/// Runs `script` in Windows PowerShell, with `vars` in its environment: what it printed.
fn powershell(script: &str, vars: &[(&str, &str)]) -> Result<String> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let exe = std::env::split_paths(&path)
        .map(|d| d.join("powershell.exe"))
        .chain([PathBuf::from(notify::WINDOWS_POWERSHELL)])
        .find(|p| notify::runnable(p))
        .ok_or_else(|| anyhow!("Windows PowerShell isn't here to set up a Windows task"))?;
    let env: Vec<(String, String)> = std::env::vars().collect();
    let mut c = Command::new(exe);
    c.args([
        "-NoProfile",
        "-NonInteractive",
        "-EncodedCommand",
        &notify::encoded(script),
    ])
    .envs(vars.iter().copied())
    .stdin(Stdio::null());
    // The variables cross to Windows named in WSLENV, with no flag.
    let names: Vec<&str> = vars.iter().map(|(k, _)| *k).collect();
    c.env(
        "WSLENV",
        match std::env::var("WSLENV").ok().filter(|w| !w.is_empty()) {
            Some(w) => format!("{w}:{}", names.join(":")),
            None => names.join(":"),
        },
    );
    // Run from a terminal whose window has closed, this one reaches Windows through
    // another.
    if let Some(socket) = notify::interop(&env, Path::new(notify::WSL_SOCKETS)) {
        c.env("WSL_INTEROP", socket);
    }
    // A Windows folder to start in, rather than this Linux one seen from Windows.
    if Path::new("/mnt/c").is_dir() {
        c.current_dir("/mnt/c");
    }
    let out = c.output().context("running Windows PowerShell")?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!("Windows PowerShell: {said}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The distro this runs in, and its user.
fn wsl_here() -> Result<(String, String)> {
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let distro = var("WSL_DISTRO_NAME")
        .ok_or_else(|| anyhow!("WSL_DISTRO_NAME isn't set: which distro is this?"))?;
    let user = var("USER")
        .or_else(|| var("LOGNAME"))
        .ok_or_else(|| anyhow!("USER isn't set"))?;
    Ok((distro, user))
}

/// The task's name: the distro's, so each distro can have one.
fn task_name(session: &str, distro: &str) -> String {
    format!("{} ({distro})", named("Odnu", " ", session))
}

/// The Windows profile folder, as the scripts print it last: in base64, which no
/// console's code page mangles.
fn profile_folder(printed: &str) -> Option<String> {
    printed
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .and_then(|l| base64::engine::general_purpose::STANDARD.decode(l).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|p| !p.is_empty())
}

/// The profile folder, as Windows and as this side has it.
fn profile(printed: &str) -> Result<(String, PathBuf)> {
    let windows = profile_folder(printed)
        .ok_or_else(|| anyhow!("Windows PowerShell didn't say where your profile folder is"))?;
    let here = run("wslpath", &["-u", &windows])?;
    Ok((windows, PathBuf::from(here.trim())))
}

/// The line ahead of what Odnu set in `.wslconfig`.
const MARK: &str = "# Set by odnu server autostart, so Odnu runs with no window open";

/// The value `line` sets `key` to, if it does: `key=value` or `key = value`.
fn sets<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.split_once('=')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

/// A `.wslconfig` in lines, with how it was written, to write it back the same way: its
/// line ends, a byte order mark, and a line end at the very end or none.
struct Lines {
    lines: Vec<String>,
    nl: &'static str,
    bom: bool,
    ends: bool,
}

impl Lines {
    fn of(text: &str) -> Lines {
        let bom = text.starts_with('\u{feff}');
        let text = text.trim_start_matches('\u{feff}');
        Lines {
            lines: text.lines().map(str::to_string).collect(),
            nl: if text.contains("\r\n") { "\r\n" } else { "\n" },
            bom,
            ends: text.is_empty() || text.ends_with('\n'),
        }
    }

    fn text(&self) -> String {
        let bom = if self.bom { "\u{feff}" } else { "" };
        let end = if self.ends { self.nl } else { "" };
        format!("{bom}{}{end}", self.lines.join(self.nl))
    }
}

/// `.wslconfig` with `instanceIdleTimeout=-1` under `[general]`, so WSL never shuts the
/// distro down for being idle, as it does 15 seconds after its last window closes,
/// whatever still runs in it. None when it says so already. A line that set another
/// value is kept in the line ahead, for `--off` to put back.
fn keep_running(text: Option<&str>) -> Option<String> {
    let Some(text) = text else {
        return Some(format!("[general]\n{MARK}.\ninstanceIdleTimeout=-1\n"));
    };
    let mut file = Lines::of(text);
    let lines = &mut file.lines;
    let header = |l: &str| l.trim_start().starts_with('[');
    let general = lines
        .iter()
        .position(|l| l.trim().eq_ignore_ascii_case("[general]"));
    match general {
        Some(g) => {
            let end = (g + 1..lines.len())
                .find(|&i| header(&lines[i]))
                .unwrap_or(lines.len());
            let set = (g + 1..end).find_map(|i| Some((i, sets(&lines[i], "instanceIdleTimeout")?)));
            match set {
                Some((_, "-1")) => return None,
                Some((i, _)) => {
                    let mark = format!("{MARK} (it was: {}).", lines[i]);
                    lines[i] = "instanceIdleTimeout=-1".into();
                    lines.insert(i, mark);
                }
                None => {
                    lines.insert(g + 1, "instanceIdleTimeout=-1".into());
                    lines.insert(g + 1, format!("{MARK}."));
                }
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.extend([
                "[general]".into(),
                format!("{MARK}."),
                "instanceIdleTimeout=-1".into(),
            ]);
        }
    }
    Some(file.text())
}

/// `.wslconfig` without what `keep_running` set, and with the line it replaced back:
/// with no `[general]` left empty, and empty if nothing else is in it. None when Odnu
/// set nothing in it.
fn let_go(text: &str) -> Option<String> {
    let mut file = Lines::of(text);
    let lines = &mut file.lines;
    let at = lines.iter().position(|l| l.starts_with(MARK))?;
    let was = lines[at]
        .split_once(" (it was: ")
        .and_then(|(_, rest)| rest.strip_suffix(")."))
        .map(str::to_string);
    let ours = lines
        .get(at + 1)
        .is_some_and(|l| sets(l, "instanceIdleTimeout") == Some("-1"));
    lines.remove(at);
    if ours {
        match was {
            Some(line) => lines[at] = line,
            None => {
                lines.remove(at);
            }
        }
    }
    let header = |l: &str| l.trim_start().starts_with('[');
    if let Some(g) = (0..at).rev().find(|&g| header(&lines[g]))
        && lines[g].trim().eq_ignore_ascii_case("[general]")
    {
        let end = (g + 1..lines.len())
            .find(|&i| header(&lines[i]))
            .unwrap_or(lines.len());
        if lines[g + 1..end].iter().all(|l| l.trim().is_empty()) {
            lines.drain(g..end);
        }
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    Some(match lines.is_empty() {
        true => String::new(),
        false => file.text(),
    })
}

fn wsl_on(session: &str, run_at_login: &[String]) -> Result<Vec<String>> {
    let (distro, user) = wsl_here()?;
    let task = task_name(session, &distro);
    let args = wsl_args(&distro, &user, run_at_login);
    let about = format!(
        "Starts Odnu's server in {distro} when you log in. Set up by odnu server \
         autostart, and removed by odnu server autostart --off."
    );
    let printed = powershell(
        TASK_ON,
        &[
            ("ODNU_TASK", &task),
            ("ODNU_TASK_ARGS", &args),
            ("ODNU_TASK_ABOUT", &about),
        ],
    )?;
    let mut said = vec![format!(
        "Odnu's server starts in {distro} when you log in to Windows: the task \"{task}\" \
         starts it."
    )];
    let (windows, here) = profile(&printed)?;
    let path = here.join(".wslconfig");
    let config = format!("{windows}\\.wslconfig");
    let before = match std::fs::read(&path) {
        Ok(bytes) => Some(String::from_utf8(bytes).map_err(|_| {
            anyhow!(
                "the task is set, but {config} isn't text Odnu can read (UTF-8): add \
                 instanceIdleTimeout=-1 under [general] in it yourself, so WSL keeps \
                 running with no window open"
            )
        })?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("reading {config}")),
    };
    match keep_running(before.as_deref()) {
        None => said.push(format!(
            "WSL keeps running with no window open: {config} says so already."
        )),
        Some(after) => {
            std::fs::write(&path, after).with_context(|| format!("writing {config}"))?;
            said.push(format!(
                "WSL no longer stops, Odnu with it, soon after its last window closes: \
                 {config} says so{}.",
                if before.is_none() {
                    " (a new file)"
                } else {
                    ""
                }
            ));
            said.push(
                "That takes effect once WSL starts again: when Windows restarts, or after \
                 `wsl --shutdown`, which ends everything running in WSL, Odnu's terminals \
                 too."
                    .into(),
            );
        }
    }
    said.push("`odnu server autostart --off` undoes it.".into());
    Ok(said)
}

fn wsl_off(session: &str) -> Result<Vec<String>> {
    let (distro, _) = wsl_here()?;
    let task = task_name(session, &distro);
    let printed = powershell(TASK_OFF, &[("ODNU_TASK", &task)])?;
    let mut said = vec![match printed.lines().any(|l| l.trim() == "removed") {
        true => format!(
            "Odnu's server doesn't start when you log in to Windows any more: the task \
             \"{task}\" is gone."
        ),
        false => format!("There's no task \"{task}\" to remove."),
    }];
    let (windows, here) = profile(&printed)?;
    let path = here.join(".wslconfig");
    let config = format!("{windows}\\.wslconfig");
    if let Ok(text) = std::fs::read_to_string(&path)
        && let Some(after) = let_go(&text)
    {
        match after.is_empty() {
            true => {
                std::fs::remove_file(&path).with_context(|| format!("removing {config}"))?;
                said.push(format!(
                    "{config} held only that, and is gone: once WSL starts again, it stops \
                     15 seconds after its last window closes, as before."
                ));
            }
            false => {
                std::fs::write(&path, after).with_context(|| format!("writing {config}"))?;
                said.push(format!(
                    "{config} is back as it was, for when WSL starts again."
                ));
            }
        }
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_starts_through_a_login_shell_for_its_session() {
        let exe = Path::new("/home/me/.cargo/bin/odnu");
        assert_eq!(
            at_login("/bin/bash", exe, "default"),
            [
                "/bin/bash",
                "-l",
                "-c",
                "exec /home/me/.cargo/bin/odnu server start"
            ]
        );
        assert_eq!(
            at_login("/bin/zsh", exe, "work")[3],
            "exec /home/me/.cargo/bin/odnu --session work server start"
        );
        assert_eq!(
            at_login("/bin/sh", Path::new("/opt/my tools/it's/odnu"), "default")[3],
            r"exec '/opt/my tools/it'\''s/odnu' server start"
        );
        assert_eq!(task_name("default", "Ubuntu-24.04"), "Odnu (Ubuntu-24.04)");
        assert_eq!(
            task_name("work", "Ubuntu-24.04"),
            "Odnu work (Ubuntu-24.04)"
        );
        assert_eq!(named("odnu", "-", "work"), "odnu-work");
    }

    #[test]
    fn systemd_starts_it_once_at_login_and_leaves_it_running_when_the_unit_stops() {
        let run = at_login("/bin/bash", Path::new("/home/me/bin/odnu"), "default");
        let unit = systemd_unit(&run);
        assert!(
            unit.contains("\nExecStart=/bin/bash -l -c \"exec /home/me/bin/odnu server start\"\n"),
            "{unit}"
        );
        assert!(unit.contains("\nType=oneshot\nRemainAfterExit=yes\n"));
        assert!(unit.contains("\nKillMode=process\n"));
        assert!(unit.contains("\nWantedBy=default.target\n"));
        // What systemd would read otherwise: a variable, a specifier, a quote.
        assert_eq!(systemd_word("$HOME"), "$$HOME");
        assert_eq!(systemd_word("50%"), "50%%");
        assert_eq!(systemd_word("say \"hi\""), r#""say \"hi\"""#);
    }

    #[test]
    fn a_launch_agent_starts_it_at_login_and_leaves_alone_what_it_started() {
        let run = at_login("/bin/zsh", Path::new("/Users/me/bin/odnu"), "default");
        let plist = launch_agent("dev.odnu.server", Path::new("/Users/me"), &run);
        assert!(plist.contains("<string>dev.odnu.server</string>"));
        assert!(plist.contains(
            "    <string>/bin/zsh</string>\n    <string>-l</string>\n    <string>-c</string>\n    <string>exec /Users/me/bin/odnu server start</string>\n"
        ));
        assert!(plist.contains("<key>WorkingDirectory</key>\n  <string>/Users/me</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(plist.contains("<key>AbandonProcessGroup</key>\n  <true/>"));
        assert!(launch_agent("a&b", Path::new("/"), &[]).contains("<string>a&amp;b</string>"));
    }

    #[test]
    fn the_windows_task_runs_odnu_in_this_distro_as_this_user() {
        let run = at_login(
            "/bin/bash",
            Path::new("/home/me/.cargo/bin/odnu"),
            "default",
        );
        assert_eq!(
            wsl_args("Ubuntu-24.04", "me", &run),
            r#"-d Ubuntu-24.04 -u me --cd ~ --exec /bin/bash -l -c "exec /home/me/.cargo/bin/odnu server start""#
        );
        // Quoted as Windows programs read their arguments.
        assert_eq!(windows_word("My Distro"), r#""My Distro""#);
        assert_eq!(windows_word(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(windows_word(r"a\b c\"), r#""a\b c\\""#);
        assert_eq!(windows_word(""), r#""""#);
        // This Windows user's task, at their logins, and where their profile folder is.
        assert!(TASK_ON.contains("-AtLogOn -User $me"));
        assert!(TASK_ON.contains("-AllowStartIfOnBatteries -DontStopIfGoingOnBatteries"));
        for script in [TASK_ON, TASK_OFF] {
            assert!(
                script
                    .trim_end()
                    .ends_with("GetFolderPath('UserProfile')))")
            );
        }
        // The folder's name whole, whatever the console's code page.
        let folder = base64::engine::general_purpose::STANDARD.encode("C:\\Users\\Jörg");
        assert_eq!(
            profile_folder(&format!("removed\r\n{folder}\r\n\r\n")).as_deref(),
            Some("C:\\Users\\Jörg")
        );
        assert_eq!(profile_folder("removed\r\n"), None);
    }

    #[test]
    fn an_odnu_link_opens_the_tui_in_this_distro_through_a_login_shell() {
        assert_eq!(
            link_handler(
                "Ubuntu-24.04",
                "me",
                "/bin/bash",
                Path::new("/home/me/.cargo/bin/odnu")
            ),
            r#"-d Ubuntu-24.04 -u me --cd ~ --exec /bin/bash -l -c "exec /home/me/.cargo/bin/odnu ui $0" "%1""#
        );
        // fish reads no login as sh does: sh, then.
        assert!(
            link_handler("U", "me", "/usr/bin/fish", Path::new("/o"))
                .contains("--exec /bin/sh -l -c")
        );
    }

    #[test]
    fn wsl_is_told_to_keep_running_and_put_back_as_it_was() {
        // No file: a new one.
        let new = keep_running(None).unwrap();
        assert_eq!(new, format!("[general]\n{MARK}.\ninstanceIdleTimeout=-1\n"));
        assert_eq!(let_go(&new).unwrap(), "");
        // Settings of its own, with Windows' line ends: [general] after them.
        let mine = "[wsl2]\r\nmemory=8GB\r\n";
        let kept = keep_running(Some(mine)).unwrap();
        assert_eq!(
            kept,
            format!(
                "[wsl2]\r\nmemory=8GB\r\n\r\n[general]\r\n{MARK}.\r\ninstanceIdleTimeout=-1\r\n"
            )
        );
        assert_eq!(let_go(&kept).unwrap(), mine);
        // A [general] of its own, after a byte order mark: the line goes in at its top.
        let general = "\u{feff}[General]\nother=1\n[wsl2]\nswap=0\n";
        let kept = keep_running(Some(general)).unwrap();
        assert_eq!(
            kept,
            format!(
                "\u{feff}[General]\n{MARK}.\ninstanceIdleTimeout=-1\nother=1\n[wsl2]\nswap=0\n"
            )
        );
        assert_eq!(let_go(&kept).unwrap(), general);
        // No line end at the very end: none after either.
        let unended = "[wsl2]\nswap=0";
        let kept = keep_running(Some(unended)).unwrap();
        assert_eq!(
            kept,
            format!("[wsl2]\nswap=0\n\n[general]\n{MARK}.\ninstanceIdleTimeout=-1")
        );
        assert_eq!(let_go(&kept).unwrap(), unended);
        // A timeout of its own: replaced, and put back after.
        let timed = "[general]\ninstanceIdleTimeout = 60000\n";
        let kept = keep_running(Some(timed)).unwrap();
        assert_eq!(
            kept,
            format!(
                "[general]\n{MARK} (it was: instanceIdleTimeout = 60000).\ninstanceIdleTimeout=-1\n"
            )
        );
        assert_eq!(let_go(&kept).unwrap(), timed);
        // Changed since: only Odnu's line ahead of it goes.
        let changed = kept.replace("=-1", "=30000");
        assert_eq!(
            let_go(&changed).unwrap(),
            "[general]\ninstanceIdleTimeout=30000\n"
        );
        // Already -1, whoever set it: nothing to do, and nothing of Odnu's to undo.
        assert_eq!(
            keep_running(Some("[general]\ninstanceIdleTimeout=-1\n")),
            None
        );
        assert_eq!(let_go("[general]\ninstanceIdleTimeout=-1\n"), None);
        // One in another section isn't the one that counts.
        let other = "[wsl2]\ninstanceIdleTimeout=5\n";
        let kept = keep_running(Some(other)).unwrap();
        assert_eq!(
            kept,
            format!(
                "[wsl2]\ninstanceIdleTimeout=5\n\n[general]\n{MARK}.\ninstanceIdleTimeout=-1\n"
            )
        );
        assert_eq!(let_go(&kept).unwrap(), other);
        // A [general] left with nothing in it goes.
        let between = format!(
            "[wsl2]\nswap=0\n\n[general]\n{MARK}.\ninstanceIdleTimeout=-1\n\n[experimental]\nx=1\n"
        );
        assert_eq!(
            let_go(&between).unwrap(),
            "[wsl2]\nswap=0\n\n[experimental]\nx=1\n"
        );
    }

    #[test]
    fn the_login_shell_is_yours_when_it_reads_a_login_as_sh_does() {
        assert_eq!(login_shell_of("/bin/bash"), "/bin/bash");
        assert_eq!(login_shell_of("/usr/bin/zsh"), "/usr/bin/zsh");
        assert_eq!(login_shell_of("/usr/bin/fish"), "/bin/sh");
        assert_eq!(login_shell_of("bash"), "/bin/sh");
        assert_eq!(login_shell_of(""), "/bin/sh");
        assert_eq!(sh_word("odnu"), "odnu");
        assert_eq!(sh_word(""), "''");
    }
}
