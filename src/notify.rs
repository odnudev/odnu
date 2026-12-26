//! Notifications: when a terminal starts needing you, Odnu says so outside it, as a
//! desktop notification (notify-send on Linux, osascript on macOS, Windows' own from
//! WSL) and through a command of your own, say one that reaches your phone. `Rules`
//! decide when, for this machine's terminals and, followed from here, every other
//! machine's in the config; a thread of this module's runs the commands, each way's in
//! the order things happened, so a slow one holds up nothing but its own. The words go
//! to every command as arguments or in its environment, never inside a script, whatever
//! a program put in them.

use crate::far::{self, FarEvent};
use crate::machines::Machine;
use crate::proto::{Attention, Event, TerminalInfo, now_ms};
use crate::status::Kind;
use base64::Engine;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// `[notify]` in the config.
#[derive(Clone, Debug, Deserialize, Default)]
pub struct Config {
    /// Desktop notifications: on wherever the server finds a desktop, unless `false`.
    pub desktop: Option<bool>,
    /// Run for every notification too, with it in the environment.
    #[serde(default)]
    pub command: Vec<String>,
    /// What needs you enough for a notification. Every reason but `bell` when unset.
    pub reasons: Option<Vec<String>>,
    /// The terminals of the other machines in the config too, followed from here: on
    /// unless `false`.
    pub machines: Option<bool>,
    /// Agents in windows of their own too: off unless `true`, as each tells whoever sits
    /// at its window itself. A paired phone hears of them either way.
    pub outside: Option<bool>,
    /// A paired phone hears of it once nobody has typed at the computer for this many
    /// seconds ([`PHONE_AFTER_S`] when unset).
    pub phone_after: Option<u64>,
}

/// Someone who has typed here this lately is still here.
pub const PHONE_AFTER_S: u64 = 120;

/// Every reason something needs you (`attention.reason`).
pub const REASONS: &[&str] = &[
    "blocked", "error", "exited", "notice", "overlap", "done", "bell",
];
const DEFAULT_REASONS: &[&str] = &["blocked", "error", "exited", "notice", "overlap", "done"];

impl Config {
    /// Whether what a terminal needs is told at the computer.
    pub fn tells_here(&self, outside: bool) -> bool {
        !outside || self.outside == Some(true)
    }

    pub fn wants(&self, reason: &str) -> bool {
        match &self.reasons {
            Some(r) => r.iter().any(|x| x == reason),
            None => DEFAULT_REASONS.contains(&reason),
        }
    }
}

/// One notification: what a terminal needs you for, in words.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub reason: String,
    pub kind: Option<Kind>,
    /// The terminal's id (`t2`, or `box:t2` on another machine) and name.
    pub id: String,
    pub name: String,
    /// The machine it is on, if not this one.
    pub machine: Option<String>,
    /// What clicking it opens, where that works: `odnu:terminal/SESSION/ID`.
    pub link: Option<String>,
}

/// A body longer than this many characters is cut.
const BODY_MAX: usize = 240;

/// One line, with no control characters, at most `max` characters.
fn line(s: &str, max: usize) -> String {
    let s: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

impl Note {
    /// Who needs you and for what, in the title: the terminal, the project it works in
    /// and the machine it is on, when known ("claude in app has a question"); what the
    /// program said, in the body.
    pub fn new(
        id: String,
        name: &str,
        project: Option<&str>,
        machine: Option<&str>,
        a: &Attention,
    ) -> Note {
        let what = match (a.reason.as_str(), a.kind) {
            ("blocked", Some(Kind::Permission)) => "needs your permission",
            ("blocked", Some(Kind::Question)) => "has a question",
            ("blocked", Some(Kind::Auth)) => "needs you to sign in",
            ("blocked", None) => "is waiting for you",
            ("error", _) => "hit an error",
            // The message says how: "exited with status 1", "killed by Hangup".
            ("exited", _) => "stopped",
            ("done", _) => "is done",
            ("bell", _) => "rang the bell",
            // The message says who and which file: "claude-2 (t2) changed app.rs too".
            ("overlap", _) => "and another agent changed the same file",
            // A desktop notification of its own (OSC 777): its words are the message.
            _ => "needs you",
        };
        let mut who = line(name, 60);
        if let Some(p) = project {
            who = format!("{who} in {}", line(p, 60));
        }
        if let Some(m) = machine {
            who = format!("{who} on {m}");
        }
        Note {
            title: format!("{who} {what}"),
            body: line(a.msg.as_deref().unwrap_or(""), BODY_MAX),
            reason: a.reason.clone(),
            kind: a.kind,
            id,
            name: name.to_string(),
            machine: machine.map(String::from),
            link: None,
        }
    }
}

/// The link that opens terminal `id` of `session` in Odnu (`odnu ui LINK`), as clicking
/// a Windows notification does: none when either holds more than letters, digits and
/// `.`, `_`, `-` and `:`, which no command line or shell can take for something else.
pub fn link(session: &str, id: &str) -> Option<String> {
    let plain = |w: &str| {
        !w.is_empty()
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c))
    };
    (plain(session) && plain(id)).then(|| format!("odnu:terminal/{session}/{id}"))
}

/// The session and terminal a link names, as `link` writes it, also with slashes after
/// `odnu:` or at its end, as Windows may hand it over.
pub fn parse_link(text: &str) -> Option<(String, String)> {
    let rest = text.strip_prefix("odnu:")?;
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    match parts[..] {
        ["terminal", session, id] => link(session, id).map(|_| (session.into(), id.into())),
        _ => None,
    }
}

/// What a terminal needs you for: reason, kind and message.
type Need = (String, Option<Kind>, Option<String>);

fn need(a: &Attention) -> Need {
    (a.reason.clone(), a.kind, a.msg.clone())
}

/// No notification that a program ended or finished within this long of someone typing
/// into it: they're there.
const JUST_TYPED_MS: u64 = 3_000;
/// No notification for the same reason again so soon after the last: whoever answered
/// that one is there.
const AGAIN_MS: u64 = 10_000;

/// What deciding on a notification needs to know of a terminal, at one of its events.
pub struct Moment<'a> {
    /// Its id: `t3`, or `box:t3` on another machine.
    pub id: &'a str,
    pub name: &'a str,
    /// The project it works in, by name, when known.
    pub project: Option<&'a str>,
    /// The machine it is on, if not this one.
    pub machine: Option<&'a str>,
    /// What it needs you for now, if anything.
    pub attention: Option<Attention>,
    /// When someone last typed into it, by its server's clock.
    pub last_input_ms: u64,
    /// Its agent is the reviewer.
    pub reviewer: bool,
    /// Its program ran through `odnu wrap`, and the window that ran in was closed,
    /// nearly always by whoever it ran in front of.
    pub closed: bool,
}

/// Whether a terminal's exit signal says the `odnu wrap` it ran through was hung up on.
pub fn hung_up(signal: &str) -> bool {
    signal == "Hangup"
}

/// When notifications go: once each time a terminal starts needing you, or needs you
/// for something else. Not again for the same reason within `AGAIN_MS`, whatever came
/// between, and not for an end or a finish right after someone typed into it, the
/// reviewer agent finishing (its answers come as notes), or a closed `odnu wrap` window.
#[derive(Default)]
pub struct Rules {
    /// What each terminal needed you for at its last event.
    needs: HashMap<String, Option<Need>>,
    /// When each terminal was last notified of each reason and kind.
    sent: HashMap<(String, String, Option<&'static str>), u64>,
}

impl Rules {
    /// What terminal `id` needs you for now, taken as known: nothing is sent for it.
    pub fn know(&mut self, id: &str, attention: Option<&Attention>) {
        self.needs.insert(id.to_string(), attention.map(need));
    }

    /// The notification terminal `m` calls for now, if any.
    pub fn check(&mut self, cfg: &Config, m: Moment, now: u64) -> Option<Note> {
        let now_needs = m.attention.as_ref().map(need);
        let before = self
            .needs
            .insert(m.id.to_string(), now_needs.clone())
            .flatten();
        let a = m.attention?;
        if before == now_needs || !cfg.wants(&a.reason) {
            return None;
        }
        let ended = matches!(a.reason.as_str(), "done" | "exited");
        if (ended && now.saturating_sub(m.last_input_ms) < JUST_TYPED_MS)
            || (m.reviewer && a.reason == "done")
            || m.closed
        {
            return None;
        }
        let key = (m.id.to_string(), a.reason.clone(), a.kind.map(Kind::as_str));
        if self
            .sent
            .get(&key)
            .is_some_and(|at| now.saturating_sub(*at) < AGAIN_MS)
        {
            return None;
        }
        self.sent.insert(key, now);
        Some(Note::new(
            m.id.to_string(),
            m.name,
            m.project,
            m.machine,
            &a,
        ))
    }

    /// Terminal `id` is gone.
    pub fn forget(&mut self, id: &str) {
        self.needs.remove(id);
        self.sent.retain(|(t, _, _), _| t != id);
    }
}

/// What a terminal another machine's server told of needs you for, as far as
/// notifications go: nothing, brought back from a saved ledger.
fn far_attention(t: &TerminalInfo) -> Option<Attention> {
    (!t.restored).then(|| t.attention.clone()).flatten()
}

/// A terminal on machine `machine`, as its server told of it at an event.
fn far_moment<'a>(t: &'a TerminalInfo, machine: &'a str) -> Moment<'a> {
    Moment {
        id: &t.id,
        name: &t.name,
        project: t.project.as_ref().map(|p| p.name.as_str()),
        machine: Some(machine),
        attention: far_attention(t),
        last_input_ms: t.last_input_ms,
        reviewer: t.reviewer,
        closed: t.wrapped && t.life == "exited" && t.exit_signal.as_deref().is_some_and(hung_up),
    }
}

/// Notifications for the terminals of every machine in the config too, as they start
/// needing you: one connection to each machine's server, kept up while this server
/// runs, and tried again as the TUI does when one can't be reached. A machine that
/// turns out to be this one is left alone, its terminals notified here already.
pub fn follow_machines(machines: &[Machine], cfg: &Config, notifier: &Notifier, own: &str) {
    if let Err(e) = crate::machines::check(machines) {
        eprintln!("notify: no notifications from other machines: {e}");
        return;
    }
    for m in machines {
        let follow = far::Follow {
            client: "odnu-notify",
            subscribe: json!({}),
            own: Some(own.to_string()),
        };
        notifier.machine_is(&m.name, "not reached yet");
        tokio::spawn(follow_one(m.clone(), follow, cfg.clone(), notifier.clone()));
    }
}

async fn follow_one(m: Machine, follow: far::Follow, cfg: Config, notifier: Notifier) {
    let mut after = Duration::ZERO;
    let mut tries = 0;
    loop {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        far::reach(m.clone(), after, follow.clone(), tx);
        // What needs you there when it answers is taken as known, as at a restart here.
        let mut rules = Rules::default();
        let mut up = false;
        let mut why = "its connection closed".to_string();
        while let Some(ev) = rx.recv().await {
            match ev {
                FarEvent::Up { terms, .. } => {
                    up = true;
                    tries = 0;
                    for t in &terms {
                        rules.know(&t.id, far_attention(t).as_ref());
                    }
                    notifier.machine_is(&m.name, "up");
                }
                FarEvent::Note(n) if n.method == "event" => {
                    let Ok(ev) = serde_json::from_value::<Event>(n.params) else {
                        continue;
                    };
                    if ev.kind == "removed" {
                        rules.forget(&ev.terminal.id);
                    } else if let Some(note) =
                        rules.check(&cfg, far_moment(&ev.terminal, &m.name), now_ms())
                        && cfg.tells_here(ev.terminal.outside)
                    {
                        notifier.send(note);
                    }
                }
                // Events it couldn't send in time: its terminals as they are now.
                FarEvent::Note(n) if n.method == "events.resync" => {
                    let terms: Vec<TerminalInfo> =
                        serde_json::from_value(n.params["terminals"].clone()).unwrap_or_default();
                    for t in &terms {
                        rules.know(&t.id, far_attention(t).as_ref());
                    }
                }
                FarEvent::Note(_) => {}
                FarEvent::Down { why: w, .. } => {
                    why = w;
                    break;
                }
                FarEvent::Itself { .. } => {
                    eprintln!(
                        "notify: {} is this machine: its terminals are notified as this machine's",
                        m.name
                    );
                    notifier.machine_is(&m.name, "this machine");
                    return;
                }
            }
        }
        notifier.machine_is(&m.name, &format!("can't reach it: {why}"));
        // Said when it goes, and the first time it can't be reached.
        if up {
            eprintln!("notify: {} went away: {why}; trying again", m.name);
        } else if tries == 0 {
            eprintln!("notify: {} can't be reached: {why}; trying again", m.name);
        }
        after = far::again_after(tries);
        tries += 1;
    }
}

/// Where desktop notifications go.
#[derive(Clone, Debug, PartialEq)]
pub enum Desktop {
    /// notify-send, on Linux.
    NotifySend(PathBuf),
    /// osascript, on macOS.
    Osascript(PathBuf),
    /// Windows' PowerShell, from WSL: a Windows notification.
    Windows(PathBuf),
}

impl Desktop {
    pub fn name(&self) -> &'static str {
        match self {
            Desktop::NotifySend(_) => "notify-send",
            Desktop::Osascript(_) => "osascript",
            Desktop::Windows(_) => "windows",
        }
    }
}

/// The system the server runs on, as far as notifications go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum System {
    Mac,
    /// Linux under Windows (WSL).
    Wsl,
    Linux,
}

impl System {
    /// WSL only with its interop on, which runs Windows' programs.
    pub fn here() -> System {
        if cfg!(target_os = "macos") {
            return System::Mac;
        }
        let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        let interop = std::fs::read_dir("/proc/sys/fs/binfmt_misc").is_ok_and(|d| {
            d.flatten()
                .any(|e| e.file_name().to_string_lossy().starts_with("WSLInterop"))
        });
        if release.to_ascii_lowercase().contains("microsoft") && interop {
            System::Wsl
        } else {
            System::Linux
        }
    }
}

/// Where WSL keeps the sockets its programs reach Windows through, one per session.
pub(crate) const WSL_SOCKETS: &str = "/run/WSL";

/// The socket to reach Windows through, when the one `WSL_INTEROP` names is gone: it
/// belongs to the session the server was started from, which ends with the terminal
/// window it ran in, as tmux's does. Then the newest there is. None to keep it.
pub(crate) fn interop(env: &[(String, String)], sockets: &Path) -> Option<String> {
    if var(env, "WSL_INTEROP").is_some_and(|p| Path::new(p).exists()) {
        return None;
    }
    std::fs::read_dir(sockets)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with("_interop"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max()
        .map(|(_, p)| p.display().to_string())
}

/// Windows' own PowerShell where WSL puts the C: drive, for when Windows' folders
/// aren't on PATH. Windows PowerShell, not PowerShell 7: it has Windows' notifications.
pub(crate) const WINDOWS_POWERSHELL: &str =
    "/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe";

fn var<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// Where a desktop notification can go from a server with this environment, if
/// anywhere. On Linux, only with a display (`DISPLAY` or `WAYLAND_DISPLAY`) to show it
/// on: a server started over SSH has none.
pub fn find_desktop(
    env: &[(String, String)],
    system: System,
    runnable: impl Fn(&Path) -> bool,
) -> Option<Desktop> {
    let find = |program: &str| {
        var(env, "PATH")
            .unwrap_or("/usr/local/bin:/usr/bin:/bin")
            .split(':')
            .filter(|d| !d.is_empty())
            .map(|d| Path::new(d).join(program))
            .find(|p| runnable(p))
    };
    let linux = || {
        if var(env, "WAYLAND_DISPLAY").is_some() || var(env, "DISPLAY").is_some() {
            find("notify-send").map(Desktop::NotifySend)
        } else {
            None
        }
    };
    match system {
        System::Mac => find("osascript").map(Desktop::Osascript),
        System::Wsl => find("powershell.exe")
            .or_else(|| Some(PathBuf::from(WINDOWS_POWERSHELL)).filter(|p| runnable(p)))
            .map(Desktop::Windows)
            .or_else(linux),
        System::Linux => linux(),
    }
}

pub(crate) fn runnable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// What Windows runs for an `odnu:` link (`click::handlers`), in this distro, as this
/// user. None off WSL or with no user known.
fn link_handlers(env: &[(String, String)]) -> Option<(String, String)> {
    let distro = var(env, "WSL_DISTRO_NAME")?;
    let user = var(env, "USER").or_else(|| var(env, "LOGNAME"))?;
    let shell = var(env, "SHELL").unwrap_or("");
    let exe = crate::hold::exe();
    Some(crate::click::handlers(distro, user, shell, &exe))
}

/// What shows a Windows notification. The words come from the environment; with a
/// link (`ODNU_LINK`), clicking it opens that, through a command it registers for
/// `odnu:` for this Windows user, unless that's there already: what `ODNU_CLICK` gives
/// `wslg.exe`, where that and Windows Terminal are there, else what `ODNU_OPEN` gives
/// `wsl.exe`. A link that can't be registered is left off, and the notification shows.
const TOAST: &str = r#"$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[void][Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime]
[void][Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime]
$x = [Windows.UI.Notifications.ToastNotificationManager]::GetTemplateContent([Windows.UI.Notifications.ToastTemplateType]::ToastText02)
$t = $x.GetElementsByTagName('text')
[void]$t.Item(0).AppendChild($x.CreateTextNode("$env:ODNU_TITLE"))
[void]$t.Item(1).AppendChild($x.CreateTextNode("$env:ODNU_BODY"))
if ($env:ODNU_LINK -and $env:ODNU_OPEN) {
    try {
        $open = '"' + (Join-Path $env:SystemRoot 'System32\wsl.exe') + '" ' + $env:ODNU_OPEN
        $wslg = "$env:ProgramFiles\WSL\wslg.exe"
        if ((Test-Path -LiteralPath $wslg) -and (Get-Command 'wt.exe' -ErrorAction SilentlyContinue)) {
            $open = '"' + $wslg + '" ' + $env:ODNU_CLICK
        }
        $k = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey('Software\Classes\odnu')
        $c = $k.CreateSubKey('shell\open\command')
        if ($c.GetValue('') -ne $open) {
            $k.SetValue('', 'URL:Odnu')
            $k.SetValue('URL Protocol', '')
            $c.SetValue('', $open)
        }
        $c.Close()
        $k.Close()
        $x.DocumentElement.SetAttribute('activationType', 'protocol')
        $x.DocumentElement.SetAttribute('launch', $env:ODNU_LINK)
    } catch {}
}
$n = [Windows.UI.Notifications.ToastNotification]::new($x)
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe').Show($n)
"#;

/// Text as itself in a notification's body, which desktops read as markup: `&&` and
/// `2>&1` in a command stay as they are, and `<b>` isn't bold.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// A script as PowerShell's `-EncodedCommand` takes it: UTF-16LE, in base64.
pub(crate) fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// A way a notification goes.
#[derive(Clone, Debug)]
enum Way {
    Desktop(Desktop),
    Command(Vec<String>),
}

impl Way {
    fn name(&self) -> &'static str {
        match self {
            Way::Desktop(d) => d.name(),
            Way::Command(_) => "command",
        }
    }
}

/// Odnu's own variables, which a notification's command doesn't get: nothing it runs
/// reports on a terminal it isn't in.
const HIDDEN: &[&str] = &[
    "ODNU",
    "ODNU_SOCKET",
    "ODNU_TERMINAL_ID",
    "ODNU_SERVER_SOCKET",
];

/// The command that sends `n` this way, in environment `env` with the notification
/// added: `ODNU_TITLE`, `ODNU_BODY`, `ODNU_REASON`, `ODNU_KIND` (for `blocked`, when
/// the program said), `ODNU_ID`, `ODNU_NAME` and `ODNU_LINK` (what `odnu ui` opens it
/// with, when there is one).
fn command(way: &Way, n: &Note, env: &[(String, String)]) -> Command {
    let mut c = match way {
        Way::Desktop(Desktop::NotifySend(p)) => {
            let mut c = Command::new(p);
            c.args(["--app-name=Odnu", "--", &n.title, &escaped(&n.body)]);
            c
        }
        Way::Desktop(Desktop::Osascript(p)) => {
            let mut c = Command::new(p);
            c.args([
                "-e",
                "on run argv",
                "-e",
                "display notification (item 2 of argv) with title (item 1 of argv)",
                "-e",
                "end run",
                &n.title,
                &n.body,
            ]);
            c
        }
        Way::Desktop(Desktop::Windows(p)) => {
            let mut c = Command::new(p);
            c.args([
                "-NoProfile",
                "-NonInteractive",
                "-EncodedCommand",
                &encoded(TOAST),
            ]);
            c
        }
        Way::Command(argv) => {
            let mut c = Command::new(&argv[0]);
            c.args(&argv[1..]);
            c
        }
    };
    c.env_clear()
        .envs(
            env.iter()
                .filter(|(k, _)| !HIDDEN.contains(&k.as_str()))
                .map(|(k, v)| (k, v)),
        )
        .env("ODNU_TITLE", &n.title)
        .env("ODNU_BODY", &n.body)
        .env("ODNU_REASON", &n.reason)
        .env("ODNU_ID", &n.id)
        .env("ODNU_NAME", &n.name);
    if let Some(link) = &n.link {
        c.env("ODNU_LINK", link);
    }
    if let Some(k) = n.kind {
        c.env("ODNU_KIND", k.as_str());
    }
    if let Some(m) = &n.machine {
        c.env("ODNU_MACHINE", m);
    }
    let home = var(env, "HOME").map(PathBuf::from);
    if let Way::Desktop(Desktop::Windows(_)) = way {
        // The words cross to Windows in the environment, which takes WSLENV naming
        // them, with no flag: `/u` would keep them on this side, as it is for Windows
        // starting a Linux program only, and Windows showed an empty notification.
        let mut more = "ODNU_TITLE:ODNU_BODY".to_string();
        // Clicking it opens its terminal, through its link, which Windows hands to what
        // the script registers for `odnu:` as it shows it.
        if n.link.is_some()
            && let Some((open, click)) = link_handlers(env)
        {
            c.env("ODNU_OPEN", open).env("ODNU_CLICK", click);
            more.push_str(":ODNU_LINK:ODNU_OPEN:ODNU_CLICK");
        }
        c.env(
            "WSLENV",
            match var(env, "WSLENV") {
                Some(w) => format!("{w}:{more}"),
                None => more.to_string(),
            },
        );
        if let Some(socket) = interop(env, Path::new(WSL_SOCKETS)) {
            c.env("WSL_INTEROP", socket);
        }
        // A Windows folder to start in, rather than this Linux one seen from Windows.
        if Path::new("/mnt/c").is_dir() {
            c.current_dir("/mnt/c");
        }
    } else if let Some(home) = home.filter(|h| h.is_dir()) {
        c.current_dir(home);
    }
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        // What goes wrong is in the server's log.
        .stderr(Stdio::inherit())
        .process_group(0);
    c
}

/// A command still running after this long is ended, with all it started.
const TIMEOUT: Duration = Duration::from_secs(30);
/// At most this many notifications wait for one way: past it, the oldest is dropped.
const WAITING_MAX: usize = 50;

/// Sends notifications, on a thread of its own.
#[derive(Clone)]
pub struct Notifier {
    tx: mpsc::Sender<Note>,
    /// Where each goes, for `server.status`: `notify-send`, `osascript`, `windows`,
    /// `command`.
    pub ways: Vec<String>,
    /// Each other machine followed for its terminals, for `server.status`: `up`,
    /// `this machine`, or why it can't be reached.
    pub machines: Arc<Mutex<BTreeMap<String, String>>>,
    /// The session `odnu --session` reaches this server by, for links to its
    /// terminals; none when no session name reaches it.
    session: Option<String>,
}

impl Notifier {
    /// The notifier the config asks for in this environment; none if nothing would be
    /// sent anywhere. Its notifications link to their terminals in `session`.
    pub fn start(
        cfg: &Config,
        env: Vec<(String, String)>,
        session: Option<String>,
    ) -> Option<Notifier> {
        let mut n = Notifier::start_on(cfg, env, System::here())?;
        n.session = session;
        Some(n)
    }

    fn start_on(cfg: &Config, env: Vec<(String, String)>, system: System) -> Option<Notifier> {
        for r in cfg.reasons.iter().flatten() {
            if !REASONS.contains(&r.as_str()) {
                eprintln!(
                    "notify: no reason called {r:?}; the reasons are {}",
                    REASONS.join(", ")
                );
            }
        }
        let mut ways = Vec::new();
        if cfg.desktop != Some(false) {
            match find_desktop(&env, system, runnable) {
                Some(d) => ways.push(Way::Desktop(d)),
                None if cfg.desktop == Some(true) => eprintln!(
                    "notify: no desktop to show notifications on (on Linux: DISPLAY or WAYLAND_DISPLAY, and notify-send)"
                ),
                None => {}
            }
        }
        if !cfg.command.is_empty() {
            ways.push(Way::Command(cfg.command.clone()));
        }
        if ways.is_empty() {
            return None;
        }
        let names = ways.iter().map(|w| w.name().to_string()).collect();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("notify".into())
            .spawn(move || send_all(rx, ways, env))
            .ok()?;
        Some(Notifier {
            tx,
            ways: names,
            machines: Arc::default(),
            session: None,
        })
    }

    pub fn send(&self, mut n: Note) {
        if let Some(session) = &self.session {
            n.link = link(session, &n.id);
        }
        let _ = self.tx.send(n);
    }

    /// A phone was let in (`odnu phone`): worth seeing here when it wasn't you.
    pub fn phone_paired(&self, name: &str) {
        let _ = self.tx.send(Note {
            title: format!("{name} can use Odnu now"),
            body: "Not you? Put it out: odnu phone unpair --all".into(),
            reason: "phone".into(),
            kind: None,
            id: String::new(),
            name: name.into(),
            machine: None,
            link: None,
        });
    }

    fn machine_is(&self, name: &str, state: &str) {
        if let Ok(mut m) = self.machines.lock() {
            m.insert(name.to_string(), state.to_string());
        }
    }
}

/// One way's notifications: sent one at a time, in the order they came.
struct Lane {
    name: &'static str,
    waiting: VecDeque<Command>,
    running: Option<(Child, Instant)>,
}

impl Lane {
    /// Whether the command it runs has ended, or was ended for running past `TIMEOUT`.
    fn ended(&mut self) -> bool {
        let Some((child, started)) = &mut self.running else {
            return false;
        };
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    eprintln!("notify: {} failed ({status})", self.name);
                }
                true
            }
            Ok(None) if started.elapsed() > TIMEOUT => {
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.wait();
                eprintln!(
                    "notify: {} still ran after {}s, ended",
                    self.name,
                    TIMEOUT.as_secs()
                );
                true
            }
            Ok(None) => false,
            Err(e) => {
                eprintln!("notify: {}: {e}", self.name);
                true
            }
        }
    }
}

/// Every notification, every way, as they come. Each way sends them one at a time, in
/// the order they came, so they show in the order things happened; the ways run side by
/// side, so a slow one holds up no other. Each command gets `TIMEOUT`.
fn send_all(rx: mpsc::Receiver<Note>, ways: Vec<Way>, env: Vec<(String, String)>) {
    let mut lanes: Vec<Lane> = ways
        .iter()
        .map(|w| Lane {
            name: w.name(),
            waiting: VecDeque::new(),
            running: None,
        })
        .collect();
    loop {
        let busy = lanes
            .iter()
            .any(|l| l.running.is_some() || !l.waiting.is_empty());
        let wait = match busy {
            true => Duration::from_millis(20),
            false => Duration::from_secs(3600),
        };
        let mut next = match rx.recv_timeout(wait) {
            Ok(n) => Some(n),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        while let Some(n) = next {
            for (way, lane) in ways.iter().zip(&mut lanes) {
                if lane.waiting.len() >= WAITING_MAX {
                    lane.waiting.pop_front();
                    eprintln!(
                        "notify: {} is behind; the oldest waiting is dropped",
                        lane.name
                    );
                }
                lane.waiting.push_back(command(way, &n, &env));
            }
            next = rx.try_recv().ok();
        }
        for lane in &mut lanes {
            if lane.ended() {
                lane.running = None;
            }
            while lane.running.is_none()
                && let Some(mut c) = lane.waiting.pop_front()
            {
                match c.spawn() {
                    Ok(child) => lane.running = Some((child, Instant::now())),
                    Err(e) => eprintln!("notify: {}: {e}", lane.name),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn attention(reason: &str, kind: Option<Kind>, msg: Option<&str>) -> Attention {
        Attention {
            reason: reason.into(),
            kind,
            msg: msg.map(Into::into),
            from: "osc".into(),
        }
    }

    #[test]
    fn a_note_says_who_needs_you_and_for_what() {
        let n = |reason, kind, msg| {
            Note::new(
                "t2".into(),
                "claude",
                None,
                None,
                &attention(reason, kind, msg),
            )
        };
        let q = n("blocked", Some(Kind::Question), Some("Deploy anyway?"));
        assert_eq!(
            (q.title.as_str(), q.body.as_str()),
            ("claude has a question", "Deploy anyway?")
        );
        assert_eq!(
            n("blocked", Some(Kind::Permission), None).title,
            "claude needs your permission"
        );
        assert_eq!(
            n("blocked", Some(Kind::Auth), None).title,
            "claude needs you to sign in"
        );
        assert_eq!(n("blocked", None, None).title, "claude is waiting for you");
        assert_eq!(
            n("error", None, Some("tests failed")).title,
            "claude hit an error"
        );
        let exited = n("exited", None, Some("exited with status 1"));
        assert_eq!(
            (exited.title.as_str(), exited.body.as_str()),
            ("claude stopped", "exited with status 1")
        );
        assert_eq!(n("done", None, None).title, "claude is done");
        assert_eq!(n("done", None, None).body, "");
        let overlap = n(
            "overlap",
            None,
            Some("claude-2 (t3) changed src/app.rs too"),
        );
        assert_eq!(
            (overlap.title.as_str(), overlap.body.as_str()),
            (
                "claude and another agent changed the same file",
                "claude-2 (t3) changed src/app.rs too"
            )
        );
        let notice = n(
            "notice",
            None,
            Some("Termaxa: refused: Force pushes are blocked"),
        );
        assert_eq!(
            (notice.title.as_str(), notice.body.as_str()),
            (
                "claude needs you",
                "Termaxa: refused: Force pushes are blocked"
            )
        );
        assert_eq!(n("bell", None, None).title, "claude rang the bell");
        // Where: the project it works in, and the machine it is on.
        let a = attention("blocked", Some(Kind::Question), None);
        let place = |project, machine| Note::new("t2".into(), "claude", project, machine, &a);
        assert_eq!(
            place(Some("app"), None).title,
            "claude in app has a question"
        );
        assert_eq!(
            place(Some("app"), Some("box")).title,
            "claude in app on box has a question"
        );
        assert_eq!(
            place(None, Some("box")).title,
            "claude on box has a question"
        );
        assert_eq!(
            (q.id.as_str(), q.name.as_str(), q.reason.as_str()),
            ("t2", "claude", "blocked")
        );
    }

    #[test]
    fn a_long_or_many_lined_message_becomes_one_short_line() {
        let long = "word ".repeat(100);
        let n = Note::new(
            "t1".into(),
            "a",
            None,
            None,
            &attention("done", None, Some(&long)),
        );
        assert_eq!(n.body.chars().count(), BODY_MAX);
        assert!(n.body.ends_with("word…"), "{}", n.body);
        let n = Note::new(
            "t1".into(),
            "a",
            None,
            None,
            &attention("error", None, Some("one\ntwo\x1b[31m")),
        );
        assert_eq!(n.body, "one two [31m");
    }

    #[test]
    fn every_reason_but_the_bell_unless_the_config_says() {
        let all = Config::default();
        for r in ["blocked", "error", "exited", "notice", "done"] {
            assert!(all.wants(r), "{r}");
        }
        assert!(!all.wants("bell"));
        let some: Config = toml::from_str("reasons = [\"blocked\", \"bell\"]").unwrap();
        assert!(some.wants("blocked") && some.wants("bell"));
        assert!(!some.wants("done") && !some.wants("notice"));
        let cfg: crate::supervise::Config =
            toml::from_str("[notify]\ndesktop = false\ncommand = [\"sh\", \"-c\", \"true\"]\n")
                .unwrap();
        assert_eq!(cfg.notify.desktop, Some(false));
        assert_eq!(cfg.notify.command, ["sh", "-c", "true"]);
        assert!(cfg.notify.reasons.is_none());
    }

    #[test]
    fn the_desktop_is_found_by_system_and_on_linux_only_with_a_display() {
        let has = |names: &'static [&'static str]| {
            move |p: &Path| names.iter().any(|n| p == Path::new(n))
        };
        let path = ("PATH", "/opt/bin:/usr/bin");
        // Linux: notify-send, and a display to show it on.
        let tools = has(&["/usr/bin/notify-send", "/usr/bin/osascript"]);
        assert_eq!(find_desktop(&env(&[path]), System::Linux, tools), None);
        for display in [("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")] {
            assert_eq!(
                find_desktop(&env(&[path, display]), System::Linux, tools),
                Some(Desktop::NotifySend("/usr/bin/notify-send".into()))
            );
        }
        assert_eq!(
            find_desktop(&env(&[path, ("DISPLAY", "")]), System::Linux, tools),
            None
        );
        assert_eq!(
            find_desktop(&env(&[path, ("DISPLAY", ":0")]), System::Linux, has(&[])),
            None
        );
        // The first on PATH.
        assert_eq!(
            find_desktop(
                &env(&[path, ("DISPLAY", ":0")]),
                System::Linux,
                has(&["/opt/bin/notify-send", "/usr/bin/notify-send"])
            ),
            Some(Desktop::NotifySend("/opt/bin/notify-send".into()))
        );
        // macOS: osascript, display or not.
        assert_eq!(
            find_desktop(&env(&[path]), System::Mac, tools),
            Some(Desktop::Osascript("/usr/bin/osascript".into()))
        );
        // WSL: Windows' PowerShell, from PATH or where WSL puts the C: drive; else as Linux.
        assert_eq!(
            find_desktop(
                &env(&[(
                    "PATH",
                    "/usr/bin:/mnt/c/WINDOWS/System32/WindowsPowerShell/v1.0"
                )]),
                System::Wsl,
                has(&["/mnt/c/WINDOWS/System32/WindowsPowerShell/v1.0/powershell.exe"])
            ),
            Some(Desktop::Windows(
                "/mnt/c/WINDOWS/System32/WindowsPowerShell/v1.0/powershell.exe".into()
            ))
        );
        assert_eq!(
            find_desktop(&env(&[path]), System::Wsl, has(&[WINDOWS_POWERSHELL])),
            Some(Desktop::Windows(WINDOWS_POWERSHELL.into()))
        );
        assert_eq!(
            find_desktop(&env(&[path, ("DISPLAY", ":0")]), System::Wsl, tools),
            Some(Desktop::NotifySend("/usr/bin/notify-send".into()))
        );
        assert_eq!(find_desktop(&env(&[path]), System::Wsl, tools), None);
    }

    fn args(c: &Command) -> Vec<String> {
        c.get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    fn envs(c: &Command) -> Vec<(String, Option<String>)> {
        c.get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    fn env_of(c: &Command, key: &str) -> Option<String> {
        envs(c)
            .into_iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v)
    }

    #[test]
    fn the_words_go_as_arguments_or_in_the_environment_never_as_script() {
        let a = attention(
            "blocked",
            Some(Kind::Question),
            Some("\"; do shell script \"rm -rf ~\" -- && <b>"),
        );
        let n = Note::new("t3".into(), "-x'$(id)", None, None, &a);
        let base = env(&[
            ("HOME", "/"),
            ("PATH", "/usr/bin"),
            ("ODNU_TERMINAL_ID", "t1"),
            ("ODNU_SOCKET", "/run/odnu.sock"),
            ("WSLENV", "WT_SESSION"),
        ]);
        let send = command(
            &Way::Desktop(Desktop::NotifySend("/usr/bin/notify-send".into())),
            &n,
            &base,
        );
        assert_eq!(send.get_program(), "/usr/bin/notify-send");
        // Desktops on Linux read the body as markup.
        let body = "\"; do shell script \"rm -rf ~\" -- &amp;&amp; &lt;b&gt;";
        assert_eq!(args(&send), ["--app-name=Odnu", "--", &n.title, body]);
        let osa = command(
            &Way::Desktop(Desktop::Osascript("/usr/bin/osascript".into())),
            &n,
            &base,
        );
        let osa_args = args(&osa);
        assert_eq!(
            &osa_args[osa_args.len() - 2..],
            [n.title.as_str(), n.body.as_str()]
        );
        assert!(
            osa_args[..osa_args.len() - 2]
                .iter()
                .all(|a| !a.contains("rm -rf"))
        );
        let win = command(
            &Way::Desktop(Desktop::Windows(WINDOWS_POWERSHELL.into())),
            &n,
            &base,
        );
        let win_args = args(&win);
        assert_eq!(
            win_args[..3],
            ["-NoProfile", "-NonInteractive", "-EncodedCommand"]
        );
        // The script is always the same: the words reach it through WSLENV.
        assert_eq!(win_args[3], encoded(TOAST));
        assert_eq!(
            env_of(&win, "WSLENV").as_deref(),
            Some("WT_SESSION:ODNU_TITLE:ODNU_BODY")
        );
        // As WSL reads WSLENV when Linux starts a Windows program: a name with no flag,
        // or with `w`, crosses; one with only `u` doesn't.
        let crosses = |wslenv: &str, var: &str| {
            wslenv.split(':').any(|e| {
                let (name, flags) = e.split_once('/').unwrap_or((e, ""));
                name == var && (flags.contains('w') || !flags.contains('u'))
            })
        };
        let wslenv = env_of(&win, "WSLENV").unwrap();
        assert!(crosses(&wslenv, "ODNU_TITLE") && crosses(&wslenv, "ODNU_BODY"));
        assert!(!crosses("ODNU_TITLE/u", "ODNU_TITLE") && crosses("ODNU_TITLE/wp", "ODNU_TITLE"));
        let own = command(
            &Way::Command(vec!["sh".into(), "-c".into(), "echo".into()]),
            &n,
            &base,
        );
        assert_eq!(args(&own), ["-c", "echo"]);
        for c in [&send, &osa, &win, &own] {
            assert_eq!(env_of(c, "ODNU_TITLE").as_deref(), Some(n.title.as_str()));
            assert_eq!(env_of(c, "ODNU_BODY").as_deref(), Some(n.body.as_str()));
            assert_eq!(env_of(c, "ODNU_REASON").as_deref(), Some("blocked"));
            assert_eq!(env_of(c, "ODNU_KIND").as_deref(), Some("question"));
            assert_eq!(env_of(c, "ODNU_ID").as_deref(), Some("t3"));
            assert_eq!(env_of(c, "ODNU_NAME").as_deref(), Some("-x'$(id)"));
            assert_eq!(env_of(c, "PATH").as_deref(), Some("/usr/bin"));
            // Nothing it runs reports on a terminal it isn't in.
            assert_eq!(env_of(c, "ODNU_TERMINAL_ID"), None);
            assert_eq!(env_of(c, "ODNU_SOCKET"), None);
        }
        assert_eq!(env_of(&send, "WSLENV").as_deref(), Some("WT_SESSION"));
    }

    #[test]
    fn a_link_names_its_terminal_and_session_and_nothing_a_shell_reads_as_more() {
        assert_eq!(
            link("default", "t3").as_deref(),
            Some("odnu:terminal/default/t3")
        );
        assert_eq!(
            link("work", "box:t2").as_deref(),
            Some("odnu:terminal/work/box:t2")
        );
        for (session, id) in [
            ("default", "t3 x"),
            ("de$fault", "t3"),
            ("", "t3"),
            ("a/b", "t1"),
        ] {
            assert_eq!(link(session, id), None, "{session:?} {id:?}");
        }
        let back = |l: &str| parse_link(l).map(|(s, i)| format!("{s} {i}"));
        assert_eq!(
            back("odnu:terminal/default/t3").as_deref(),
            Some("default t3")
        );
        // As Windows may hand it over.
        assert_eq!(
            back("odnu://terminal/work/box:t2/").as_deref(),
            Some("work box:t2")
        );
        for not in [
            "odnu:terminal/default",
            "odnu:t3",
            "http://x/terminal/a/t1",
            "t3",
        ] {
            assert_eq!(back(not), None, "{not}");
        }
        assert_eq!(back("odnu:terminal/default/$(id)"), None);
    }

    #[test]
    fn a_windows_notification_opens_its_terminal_when_clicked() {
        let a = attention("blocked", Some(Kind::Question), Some("Which one?"));
        let mut n = Note::new("t3".into(), "claude", None, None, &a);
        n.link = link("default", "t3");
        let wsl = env(&[
            ("PATH", "/usr/bin"),
            ("WSLENV", "WT_SESSION"),
            ("WSL_DISTRO_NAME", "Ubuntu-24.04"),
            ("USER", "me"),
            ("SHELL", "/bin/bash"),
        ]);
        let win = command(
            &Way::Desktop(Desktop::Windows(WINDOWS_POWERSHELL.into())),
            &n,
            &wsl,
        );
        assert_eq!(
            env_of(&win, "ODNU_LINK").as_deref(),
            Some("odnu:terminal/default/t3")
        );
        let open = env_of(&win, "ODNU_OPEN").unwrap();
        assert!(
            open.starts_with("-d Ubuntu-24.04 -u me --cd ~ --exec /bin/bash -l -c \"exec ")
                && open.ends_with(" ui $0\" \"%1\""),
            "{open}"
        );
        assert_eq!(
            env_of(&win, "WSLENV").as_deref(),
            Some("WT_SESSION:ODNU_TITLE:ODNU_BODY:ODNU_LINK:ODNU_OPEN:ODNU_CLICK")
        );
        // The script registers what opens `odnu:` for this Windows user, then makes the
        // notification open the link; nothing when the link can't be opened.
        let at = |what: &str| TOAST.find(what).unwrap_or_else(|| panic!("{what}"));
        assert!(
            at("if ($env:ODNU_LINK -and $env:ODNU_OPEN)")
                < at("CreateSubKey('Software\\Classes\\odnu')")
        );
        assert!(at("$c.SetValue('', $open)") < at("SetAttribute('activationType', 'protocol')"));
        assert!(at("SetAttribute('launch', $env:ODNU_LINK)") < at("::new($x)"));
        assert!(TOAST.contains(
            "'\"' + (Join-Path $env:SystemRoot 'System32\\wsl.exe') + '\" ' + $env:ODNU_OPEN"
        ));
        // In Odnu's window for clicks, where there's a way to open one.
        let click = env_of(&win, "ODNU_CLICK").unwrap();
        assert!(
            click.starts_with("-d Ubuntu-24.04 -u me --cd ~ --shell-type none -- /bin/bash -l -c")
                && click.ends_with(" __click $0\" \"%1\""),
            "{click}"
        );
        assert!(
            at("if ((Test-Path -LiteralPath $wslg) -and (Get-Command 'wt.exe'")
                < at("'\"' + $wslg + '\" ' + $env:ODNU_CLICK")
        );
        assert!(at("$env:ODNU_CLICK") < at("$c.SetValue('', $open)"));
        // Off WSL, or with no link, the notification is as it was; a command of your own
        // gets the link to open it with.
        let plain = env(&[("PATH", "/usr/bin"), ("WSLENV", "WT_SESSION")]);
        let off = command(
            &Way::Desktop(Desktop::Windows(WINDOWS_POWERSHELL.into())),
            &n,
            &plain,
        );
        assert_eq!(env_of(&off, "ODNU_OPEN"), None);
        assert_eq!(
            env_of(&off, "WSLENV").as_deref(),
            Some("WT_SESSION:ODNU_TITLE:ODNU_BODY")
        );
        let own = command(&Way::Command(vec!["true".into()]), &n, &plain);
        assert_eq!(
            env_of(&own, "ODNU_LINK").as_deref(),
            Some("odnu:terminal/default/t3")
        );
        assert_eq!(env_of(&own, "ODNU_OPEN"), None);
        n.link = None;
        let unlinked = command(
            &Way::Desktop(Desktop::Windows(WINDOWS_POWERSHELL.into())),
            &n,
            &wsl,
        );
        assert_eq!(env_of(&unlinked, "ODNU_OPEN"), None);
        assert_eq!(env_of(&unlinked, "ODNU_LINK"), None);
    }

    #[test]
    fn windows_is_reached_through_a_session_still_there() {
        let dir = std::env::temp_dir().join(format!("odnu-interop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("12_interop");
        let new = dir.join("345_interop");
        std::fs::write(&old, "").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&new, "").unwrap();
        std::fs::write(dir.join("other"), "").unwrap();
        let named = |p: &Path| env(&[("WSL_INTEROP", p.to_str().unwrap())]);
        // The session it was started from is still there: that one.
        assert_eq!(interop(&named(&old), &dir), None);
        // Gone, or never said: the newest.
        let newest = Some(new.display().to_string());
        assert_eq!(interop(&named(&dir.join("9_interop")), &dir), newest);
        assert_eq!(interop(&env(&[]), &dir), newest);
        assert_eq!(interop(&env(&[]), &dir.join("none")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_windows_script_decodes_to_itself() {
        let b = base64::engine::general_purpose::STANDARD
            .decode(encoded(TOAST))
            .unwrap();
        let units: Vec<u16> = b
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), TOAST);
        assert!(TOAST.contains("$env:ODNU_TITLE") && TOAST.contains("$env:ODNU_BODY"));
    }

    #[test]
    fn nothing_to_send_with_no_desktop_and_no_command() {
        let none = env(&[("PATH", "/nonexistent")]);
        assert!(Notifier::start_on(&Config::default(), none.clone(), System::Linux).is_none());
        let off: Config = toml::from_str("desktop = false").unwrap();
        assert!(Notifier::start_on(&off, none.clone(), System::Mac).is_none());
        let cmd: Config = toml::from_str("desktop = false\ncommand = [\"true\"]").unwrap();
        let n = Notifier::start_on(&cmd, none, System::Linux).unwrap();
        assert_eq!(n.ways, ["command"]);
    }

    #[test]
    fn a_command_runs_with_the_notification_in_its_environment() {
        let dir = std::env::temp_dir().join(format!("odnu-notify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("notes");
        let cfg = Config {
            desktop: Some(false),
            command: vec![
                "sh".into(),
                "-c".into(),
                "printf '%s|%s|%s|%s|%s\\n' \"$ODNU_REASON\" \"$ODNU_ID\" \"$ODNU_MACHINE\" \"$ODNU_TITLE\" \"$ODNU_BODY\" >> \"$0\"".into(),
                out.to_string_lossy().into_owned(),
            ],
            reasons: None,
            machines: None,
            outside: None,
            phone_after: None,
        };
        let env: Vec<(String, String)> = std::env::vars().collect();
        let n = Notifier::start_on(&cfg, env, System::Linux).unwrap();
        n.send(Note::new(
            "t4".into(),
            "job",
            None,
            None,
            &attention("error", None, Some("it broke")),
        ));
        n.send(Note::new(
            "box:t5".into(),
            "job-2",
            None,
            Some("box"),
            &attention("done", None, None),
        ));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut text = String::new();
        while Instant::now() < deadline {
            text = std::fs::read_to_string(&out).unwrap_or_default();
            if text.lines().count() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // In the order they came.
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "error|t4||job hit an error|it broke",
                "done|box:t5|box|job-2 on box is done|"
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_way_sends_in_the_order_things_happened_however_long_one_takes() {
        let dir = std::env::temp_dir().join(format!("odnu-notify-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("notes");
        let _ = std::fs::remove_file(&out);
        let cfg = Config {
            desktop: Some(false),
            // The first is slow to send; the rest are quick.
            command: vec![
                "sh".into(),
                "-c".into(),
                "[ \"$ODNU_ID\" = t1 ] && sleep 0.5; printf '%s\\n' \"$ODNU_ID\" >> \"$0\"".into(),
                out.to_string_lossy().into_owned(),
            ],
            reasons: None,
            machines: None,
            outside: None,
            phone_after: None,
        };
        let env: Vec<(String, String)> = std::env::vars().collect();
        let n = Notifier::start_on(&cfg, env, System::Linux).unwrap();
        for id in ["t1", "t2", "t3", "t4"] {
            n.send(Note::new(
                id.into(),
                "job",
                None,
                None,
                &attention("done", None, None),
            ));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut text = String::new();
        while Instant::now() < deadline {
            text = std::fs::read_to_string(&out).unwrap_or_default();
            if text.lines().count() >= 4 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(text.lines().collect::<Vec<_>>(), ["t1", "t2", "t3", "t4"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn moment<'a>(id: &'a str, attention: Option<Attention>) -> Moment<'a> {
        Moment {
            id,
            name: "claude",
            project: None,
            machine: None,
            attention,
            last_input_ms: 0,
            reviewer: false,
            closed: false,
        }
    }

    #[test]
    fn a_notification_goes_once_each_time_a_terminal_starts_needing_you() {
        let cfg = Config::default();
        let mut rules = Rules::default();
        let question = || attention("blocked", Some(Kind::Question), Some("Deploy?"));
        let sent = |r: &mut Rules, a: Option<Attention>, now: u64| {
            r.check(&cfg, moment("t1", a), now).map(|n| n.title)
        };
        assert_eq!(sent(&mut rules, None, 1_000), None);
        assert_eq!(
            sent(&mut rules, Some(question()), 2_000).as_deref(),
            Some("claude has a question")
        );
        // Still needing you for it, nothing new.
        assert_eq!(sent(&mut rules, Some(question()), 3_000), None);
        // Answered, then the same again at once, or after something else: whoever
        // answered is there.
        assert_eq!(sent(&mut rules, None, 4_000), None);
        assert_eq!(sent(&mut rules, Some(question()), 5_000), None);
        let done = || attention("done", None, None);
        assert!(sent(&mut rules, Some(done()), 6_000).is_some());
        assert_eq!(sent(&mut rules, Some(question()), 7_000), None);
        // The same again, later: it is sent.
        assert_eq!(sent(&mut rules, None, 20_000), None);
        assert!(sent(&mut rules, Some(question()), 20_000).is_some());
        // Another kind of the same reason is something else.
        let permission = attention("blocked", Some(Kind::Permission), None);
        assert!(sent(&mut rules, Some(permission), 21_000).is_some());
        // Only the reasons the config names.
        let only: Config = toml::from_str("reasons = [\"blocked\"]").unwrap();
        let mut rules = Rules::default();
        assert_eq!(rules.check(&only, moment("t1", Some(done())), 1_000), None);
        assert_eq!(
            rules.check(
                &Config::default(),
                moment("t2", Some(attention("bell", None, None))),
                1_000
            ),
            None
        );
    }

    #[test]
    fn no_notification_for_what_whoever_is_there_sees() {
        let cfg = Config::default();
        let mut rules = Rules::default();
        // Finished or ended within 3 seconds of typing into it.
        for (id, reason) in [("t1", "done"), ("t2", "exited")] {
            let mut m = moment(id, Some(attention(reason, None, None)));
            m.last_input_ms = 10_000;
            assert_eq!(rules.check(&cfg, m, 12_000), None, "{reason}");
        }
        let mut m = moment("t3", Some(attention("done", None, None)));
        m.last_input_ms = 10_000;
        assert!(rules.check(&cfg, m, 13_500).is_some());
        // A question right after typing still goes: the answer may be a while coming.
        let mut m = moment("t4", Some(attention("blocked", Some(Kind::Question), None)));
        m.last_input_ms = 10_000;
        assert!(rules.check(&cfg, m, 10_500).is_some());
        // The reviewer finishing, but not the reviewer asking.
        let mut m = moment("t5", Some(attention("done", None, None)));
        m.reviewer = true;
        assert_eq!(rules.check(&cfg, m, 1_000), None);
        let mut m = moment(
            "t6",
            Some(attention("blocked", Some(Kind::Permission), None)),
        );
        m.reviewer = true;
        assert!(rules.check(&cfg, m, 1_000).is_some());
        // A closed `odnu wrap` window.
        let mut m = moment(
            "t7",
            Some(attention("exited", None, Some("killed by Hangup"))),
        );
        m.closed = true;
        assert_eq!(rules.check(&cfg, m, 1_000), None);
    }

    #[test]
    fn what_needed_you_already_is_known_and_a_gone_terminal_forgotten() {
        let cfg = Config::default();
        let mut rules = Rules::default();
        let notice = attention("notice", None, Some("Termaxa: refused: rm -rf /"));
        rules.know("t1", Some(&notice));
        assert_eq!(
            rules.check(&cfg, moment("t1", Some(notice.clone())), 1_000),
            None
        );
        let error = attention("error", None, Some("it broke"));
        assert!(
            rules
                .check(&cfg, moment("t1", Some(error.clone())), 2_000)
                .is_some()
        );
        // Gone, and a terminal of the same id later is new.
        rules.forget("t1");
        assert!(
            rules
                .check(&cfg, moment("t1", Some(error)), 3_000)
                .is_some()
        );
    }

    #[test]
    fn a_terminal_on_another_machine_says_which_and_as_its_server_told_of_it() {
        let mut t: TerminalInfo = serde_json::from_value(serde_json::json!({
            "id": "box:t3",
            "name": "claude",
            "life": "running",
            "summary": "blocked",
            "attention": {"reason": "blocked", "kind": "question", "msg": "Deploy?", "from": "osc"},
            "last_input_ms": 5,
            "project": {"name": "app", "root": "/home/me/code/app"},
        }))
        .unwrap();
        let mut rules = Rules::default();
        let note = rules
            .check(&Config::default(), far_moment(&t, "box"), 1_000)
            .unwrap();
        assert_eq!(note.title, "claude in app on box has a question");
        assert_eq!(
            (note.id.as_str(), note.machine.as_deref()),
            ("box:t3", Some("box"))
        );
        let m = far_moment(&t, "box");
        assert_eq!(m.last_input_ms, 5);
        assert!(!m.closed);
        // Brought back from a saved ledger: nothing needs you there.
        t.restored = true;
        assert!(far_moment(&t, "box").attention.is_none());
        // Its window closed: the wrapper hung up.
        t.restored = false;
        t.wrapped = true;
        t.life = "exited".into();
        t.exit_signal = Some("Hangup".into());
        assert!(far_moment(&t, "box").closed);
        let base = env(&[("PATH", "/usr/bin")]);
        let c = command(&Way::Command(vec!["true".into()]), &note, &base);
        assert_eq!(env_of(&c, "ODNU_MACHINE").as_deref(), Some("box"));
        let here = Note::new(
            "t1".into(),
            "claude",
            None,
            None,
            &attention("done", None, None),
        );
        let c = command(&Way::Command(vec!["true".into()]), &here, &base);
        assert_eq!(env_of(&c, "ODNU_MACHINE"), None);
    }
}
