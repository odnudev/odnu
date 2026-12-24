//! What clicking a Windows notification does, on WSL: Odnu's window for clicks opens on
//! its terminal, or shows it and comes to the front when it's open already.
//!
//! Windows hands the notification's link to `wslg.exe`, which runs a Linux program in no
//! window, and that runs `odnu __click LINK` here. It asks the server for the window
//! (`ui.show`), and has Windows Terminal open it or bring it forward, by its name.
//!
//! A web page can open an `odnu:` link too, and Windows Terminal ends a command at each
//! `;`, even one inside quotes. So nothing of a link reaches its command line but the
//! session's name, once `notify::parse_link` has let it through: what the window runs is
//! the same for every terminal, and the server tells it which to show. It has to be the
//! same anyway: from Windows Terminal 1.26, a named window that was closed opens again
//! with what it ran then, whatever it's given now.

use crate::autostart::{login_shell_of, powershell, sh_word, windows_word, wsl_args};
use crate::client::Client;
use crate::paths;
use anyhow::{Result, anyhow, bail};
use serde_json::json;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;

/// How long a window has to come after it was asked for. Past it, the next click opens
/// another.
const COMES_WITHIN: Duration = Duration::from_secs(20);

/// The windows for clicks, as a server knows them.
#[derive(Default)]
pub struct Windows {
    /// How to write to each that's open, the newest last.
    open: Vec<Sender<String>>,
    /// Clicked while there was none: the terminal the next one starts on, and when a
    /// window was asked for.
    asked: Option<(String, Instant)>,
}

/// Where a clicked terminal shows.
pub enum Window {
    /// In this one, once it's told.
    Open(Sender<String>),
    /// In one that another click has asked for.
    Opening,
    /// Nowhere until the caller opens one.
    None,
}

impl Windows {
    /// One opened, and is written to through `to`: the terminal it starts on, when one
    /// was clicked for it.
    pub fn opened(&mut self, to: Sender<String>, now: Instant) -> Option<String> {
        self.closed(&to);
        self.open.push(to);
        self.asked
            .take()
            .filter(|(_, since)| now - *since < COMES_WITHIN)
            .map(|(id, _)| id)
    }

    /// The connection written to through `to` ended.
    pub fn closed(&mut self, to: &Sender<String>) {
        self.open.retain(|o| !o.same_channel(to));
    }

    /// Where `id` shows, or with none, where one clicked would.
    pub fn show(&mut self, id: Option<&str>, now: Instant) -> Window {
        if let Some(to) = self.open.last() {
            return Window::Open(to.clone());
        }
        let since = self
            .asked
            .as_ref()
            .map(|(_, since)| *since)
            .filter(|since| now - *since < COMES_WITHIN);
        if let Some(id) = id {
            self.asked = Some((id.into(), since.unwrap_or(now)));
        }
        match since {
            Some(_) => Window::Opening,
            None => Window::None,
        }
    }
}

/// What Windows runs for an `odnu:` link (`%1`), after `wsl.exe` and after `wslg.exe`:
/// Odnu's UI on it in a window of its own, and `odnu __click`, in no window, for where
/// Windows Terminal is there to open one. Both in this distro as this user, through their
/// login shell, which gets the link as an argument and reads nothing in it.
pub fn handlers(distro: &str, user: &str, shell: &str, exe: &Path) -> (String, String) {
    let args = |how: &[&str], odnu: &str| {
        let run = through_login(shell, &format!("{} {odnu} $0", sh_word(&shown(exe))));
        format!("{} \"%1\"", wsl_args(distro, user, how, &run))
    };
    (
        args(&["--exec"], "ui"),
        args(&["--shell-type", "none", "--"], "__click"),
    )
}

/// `odnu` with its arguments, run by the login shell: a server it has to start gives
/// terminals what a login sets.
fn through_login(shell: &str, odnu: &str) -> [String; 4] {
    [
        login_shell_of(shell),
        "-l".into(),
        "-c".into(),
        format!("exec {odnu}"),
    ]
}

fn shown(path: &Path) -> String {
    path.display().to_string()
}

/// The window's name in Windows Terminal: one for each session.
fn window_name(session: &str) -> String {
    match session {
        paths::DEFAULT_SESSION => "odnu".into(),
        named => format!("odnu-{named}"),
    }
}

/// What Windows Terminal is given to open the window: a new tab in the distro's own
/// profile, where it has one, running `wsl.exe`, whose folder it knows itself. A `;` here
/// would end the command, so each is written `\;`.
fn opens(session: &str, distro: &str, user: &str, shell: &str, exe: &Path) -> Vec<String> {
    let named = match session {
        paths::DEFAULT_SESSION => String::new(),
        named => format!(" --session={named}"),
    };
    let ui = format!("{}{named} ui --clicks", sh_word(&shown(exe)));
    let window = window_name(session);
    ["-w", &window, "new-tab", "--title", "Odnu", "-p", distro]
        .into_iter()
        .chain([r"%SystemRoot%\System32\wsl.exe"])
        .chain(["-d", distro, "-u", user, "--cd", "~", "--exec"])
        .map(String::from)
        .chain(through_login(shell, &ui))
        .map(|word| word.replace(';', "\\;"))
        .collect()
}

/// Runs Windows Terminal with `args`: `wt.exe` itself, or through PowerShell where this
/// distro can't start it, which takes half a second longer.
fn terminal(args: &[impl AsRef<str>]) -> Result<()> {
    let args: Vec<&str> = args.iter().map(AsRef::as_ref).collect();
    let straight = Command::new("wt.exe")
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if straight.is_ok_and(|s| s.success()) {
        return Ok(());
    }
    let line: Vec<String> = args.iter().map(|a| windows_word(a)).collect();
    let start = "$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Start-Process -FilePath 'wt.exe' -ArgumentList $env:ODNU_WT";
    powershell(start, &[("ODNU_WT", &line.join(" "))]).map(drop)
}

/// The notification of terminal `id` was clicked: show it in the window for clicks, and
/// bring that to the front. With no window to say what went wrong in, the server's log
/// has it.
pub async fn run(session: &str, id: &str) -> Result<()> {
    let done = show(session, id).await;
    if let Err(e) = &done {
        let log = std::fs::OpenOptions::new()
            .append(true)
            .open(paths::log_path(session));
        if let Ok(mut log) = log {
            let _ = writeln!(log, "odnu: {id}'s notification was clicked, and: {e:#}");
        }
    }
    done
}

async fn show(session: &str, id: &str) -> Result<()> {
    let client = Client::open(session, None).await?;
    let ask = async |params| -> Result<String> {
        let v = client.call("ui.show", params).await?;
        Ok(v["window"].as_str().unwrap_or("none").to_string())
    };
    let name = window_name(session);
    match ask(json!({"id": id})).await?.as_str() {
        // Its tab is the window's first.
        "open" => return terminal(&["-w", &name, "focus-tab", "-t", "0"]),
        // It starts on this terminal, and the click that asked for it does the rest.
        "opening" => return Ok(()),
        _ => {}
    }
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let distro = var("WSL_DISTRO_NAME").ok_or_else(|| anyhow!("WSL_DISTRO_NAME isn't set"))?;
    let user = var("USER")
        .or_else(|| var("LOGNAME"))
        .ok_or_else(|| anyhow!("USER isn't set"))?;
    let shell = var("SHELL").unwrap_or_default();
    terminal(&opens(session, &distro, &user, &shell, &crate::hold::exe()))?;
    let until = Instant::now() + COMES_WITHIN;
    while ask(json!({})).await? != "open" {
        if Instant::now() > until {
            bail!("Windows Terminal opened no window for it");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Windows may have kept a new window behind the one in use, as it does with one that
    // a program in the background opens. This brings it forward and changes nothing in it.
    terminal(&["-w", &name, "focus-pane", "-t", "0"])
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc::channel;

    fn found(w: Window) -> &'static str {
        match w {
            Window::Open(_) => "open",
            Window::Opening => "opening",
            Window::None => "none",
        }
    }

    #[test]
    fn one_click_opens_the_window_and_it_starts_on_the_last_one_clicked() {
        let mut w = Windows::default();
        let t = Instant::now();
        let s = |n| t + Duration::from_secs(n);
        // Asking what's there asks for nothing.
        assert_eq!(found(w.show(None, t)), "none");
        assert_eq!(found(w.show(Some("t1"), t)), "none");
        assert_eq!(found(w.show(Some("t2"), s(1))), "opening");
        assert_eq!(found(w.show(None, s(2))), "opening");
        let (a, _a) = channel(1);
        assert_eq!(w.opened(a.clone(), s(3)).as_deref(), Some("t2"));
        // It's told of the next.
        match w.show(Some("t3"), s(4)) {
            Window::Open(to) => assert!(to.same_channel(&a)),
            other => panic!("{}", found(other)),
        }
        // Closed, and the next click opens one again: nothing is left to start it on.
        w.closed(&a);
        assert_eq!(found(w.show(None, s(5))), "none");
        let (b, _b) = channel(1);
        assert_eq!(w.opened(b, s(6)), None);
    }

    #[test]
    fn a_window_that_never_came_is_asked_for_again() {
        let mut w = Windows::default();
        let t = Instant::now();
        assert_eq!(found(w.show(Some("t1"), t)), "none");
        let late = t + COMES_WITHIN;
        assert_eq!(found(w.show(Some("t2"), late)), "none");
        assert_eq!(found(w.show(Some("t3"), late)), "opening");
        // One opened much later, by hand say, starts as usual.
        let (a, _a) = channel(1);
        assert_eq!(w.opened(a, late + COMES_WITHIN), None);
    }

    #[test]
    fn the_newest_window_shows_what_is_clicked() {
        let mut w = Windows::default();
        let t = Instant::now();
        let ((a, _a), (b, _b)) = (channel(1), channel(1));
        w.opened(a.clone(), t);
        w.opened(b.clone(), t);
        let shows = |w: &mut Windows, to: &Sender<String>| match w.show(Some("t1"), t) {
            Window::Open(o) => o.same_channel(to),
            _ => false,
        };
        assert!(shows(&mut w, &b));
        w.closed(&b);
        assert!(shows(&mut w, &a));
        // Saying so twice is one window.
        w.opened(a.clone(), t);
        w.closed(&a);
        assert_eq!(found(w.show(None, t)), "none");
    }

    #[test]
    fn a_link_opens_in_this_distro_through_a_login_shell() {
        let exe = Path::new("/home/me/.cargo/bin/odnu");
        let (wsl, wslg) = handlers("Ubuntu-24.04", "me", "/bin/bash", exe);
        assert_eq!(
            wsl,
            r#"-d Ubuntu-24.04 -u me --cd ~ --exec /bin/bash -l -c "exec /home/me/.cargo/bin/odnu ui $0" "%1""#
        );
        // `wslg.exe` runs what it's given in a shell unless told not to, and that shell
        // would read the link.
        assert_eq!(
            wslg,
            r#"-d Ubuntu-24.04 -u me --cd ~ --shell-type none -- /bin/bash -l -c "exec /home/me/.cargo/bin/odnu __click $0" "%1""#
        );
        // fish reads no login as sh does: sh, then.
        let (wsl, _) = handlers("U", "me", "/usr/bin/fish", Path::new("/o"));
        assert!(wsl.contains("--exec /bin/sh -l -c"));
    }

    #[test]
    fn the_window_runs_the_same_whatever_was_clicked() {
        let exe = Path::new("/home/me/.cargo/bin/odnu");
        let line = |session, distro, exe| opens(session, distro, "me", "/bin/bash", exe);
        assert_eq!(
            line("default", "Ubuntu-24.04", exe).join("|"),
            r"-w|odnu|new-tab|--title|Odnu|-p|Ubuntu-24.04|%SystemRoot%\System32\wsl.exe|-d|Ubuntu-24.04|-u|me|--cd|~|--exec|/bin/bash|-l|-c|exec /home/me/.cargo/bin/odnu ui --clicks"
        );
        let work = line("work", "Ubuntu-24.04", exe);
        assert_eq!(work[1], "odnu-work");
        assert_eq!(
            work.last().unwrap(),
            "exec /home/me/.cargo/bin/odnu --session=work ui --clicks"
        );
        let odd = line("default", "U", Path::new("/a;b/odnu"));
        assert_eq!(odd.last().unwrap(), r"exec '/a\;b/odnu' ui --clicks");
    }
}
