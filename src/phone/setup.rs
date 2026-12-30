//! `odnu phone`, on the computer: the page turned on, your private network put in front
//! of it (Tailscale, once you say yes), and a code for the phone to scan.

use crate::client::Client;
use crate::notify::System;
use crate::proto::now_ms;
use crate::visible;
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

pub struct Options {
    pub port: Option<u16>,
    pub url: Option<String>,
    pub yes: bool,
    /// The terminal of Odnu's this runs in, if it does.
    pub parent: Option<String>,
}

/// The ports Tailscale is asked for, in order: the first that is free, or that carries
/// the page already.
const HTTPS_PORTS: [u16; 3] = [443, 8443, 10443];

/// Pair a phone: everything it takes, then a code, then wait for it.
pub async fn pair(client: &Client, o: Options) -> Result<i32> {
    let was = client.call("phone.status", json!({})).await?;
    let mut on = json!({"parent": o.parent});
    if let Some(port) = o.port {
        on["port"] = json!(port);
    }
    if let Some(url) = &o.url {
        on["url"] = json!(url);
    }
    let mut status = client.call("phone.on", on).await?;
    // An address given with --url, now or before, is another private network's.
    let given = |s: &Value| s["url"].as_str().is_some_and(|u| !u.contains(".ts.net"));
    if !given(&status) {
        let Some(url) = tailscale(&status, &was, o.yes).await? else {
            if was["on"] != json!(true) {
                client.call("phone.off", json!({})).await?;
            }
            return Ok(1);
        };
        let on = json!({"url": url, "parent": o.parent});
        status = client.call("phone.on", on).await?;
    }
    let url = status["url"].as_str().unwrap_or_default().to_string();
    if url.starts_with("https://") && !reach(&url, &status["port"]).await {
        outln!("Then run `odnu phone` again.");
        return Ok(1);
    }
    let since = now_ms();
    let asked = client
        .call("phone.pair", json!({"parent": o.parent}))
        .await?;
    let (word, until) = (
        asked["code"].as_str().unwrap_or_default().to_string(),
        asked["expires_ms"].as_u64().unwrap_or(0),
    );
    let link = format!("{url}/#pair={word}");
    outln!();
    if std::io::stdout().is_terminal()
        && let Some(code) = qr(&link)
    {
        // Black on white: a console of Windows' draws the colours once it is asked to.
        #[cfg(windows)]
        crate::sys::read_sequences_out();
        outln!("Scan this with the phone's camera. Tailscale has to be on there too.\n");
        outln!("{code}");
    }
    outln!("Or open {url} on the phone and type {}", spaced(&word));
    outln!("The code is good for 10 minutes and one phone. Waiting for it (Ctrl-C stops)...");
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        let now = client.call("phone.status", json!({})).await?;
        let phones = now["phones"].as_array().cloned().unwrap_or_default();
        let new = phones
            .iter()
            .find(|p| p["paired_ms"].as_u64().is_some_and(|at| at >= since));
        if let Some(p) = new {
            let name = p["name"].as_str().unwrap_or("The phone");
            outln!(
                "\n✓ {name} is paired. To keep the page there: Add to Home screen, in its\n\
                 browser's menu."
            );
            outln!(
                "It can do what you can do here. `odnu phone ls` lists your phones, and\n\
                 `odnu phone unpair \"{name}\"` takes this one off."
            );
            return Ok(0);
        }
        if now["pairing"].is_null() {
            let why = match now_ms() >= until {
                true => "Ten minutes went by",
                false => "Too many wrong codes were typed",
            };
            outln!("\n{why}, so that code is no good now. `odnu phone` gives a new one.");
            return Ok(1);
        }
    }
}

/// The code as people read it out: K7QM-2XVF.
fn spaced(code: &str) -> String {
    match code.is_char_boundary(4) && code.len() == 8 {
        true => format!("{}-{}", &code[..4], &code[4..]),
        false => code.into(),
    }
}

/// A QR code as terminal text, two rows of it to a line, black on white whatever the
/// terminal's colours are.
fn qr(text: &str) -> Option<String> {
    const QUIET: i32 = 2;
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Low).ok()?;
    let mut out = String::new();
    let end = code.size() + QUIET;
    for y in (-QUIET..end).step_by(2) {
        out += "  \x1b[38;5;16;48;5;231m";
        for x in -QUIET..end {
            // Outside the code every module is light.
            out.push(match (code.get_module(x, y), code.get_module(x, y + 1)) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        out += "\x1b[0m\n";
    }
    Some(out)
}

/// What a program printed, and whether it ended well; none when it isn't there or takes
/// too long.
async fn said(program: &Path, args: &[&str], within: u64) -> Option<(bool, String)> {
    let run = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(Duration::from_secs(within), run)
        .await
        .ok()?
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    match out.status.success() {
        true => Some((true, text)),
        false => Some((false, String::from_utf8_lossy(&out.stderr).trim().into())),
    }
}

/// A program on the `PATH`, as a shell finds it: on Windows, with one of the endings
/// Windows runs (`PATHEXT`), such as `tailscale.exe` for `tailscale`.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| crate::sys::runnable(&dir.join(name)))
}

/// Tailscale's program on this machine, and what it says of itself. On WSL that is
/// Windows' own, unless one runs in here: it carries what listens in WSL too.
async fn found(system: System) -> Option<(PathBuf, Value)> {
    let mut all: Vec<Option<PathBuf>> = vec![on_path("tailscale")];
    match system {
        System::Wsl => all.extend([
            on_path("tailscale.exe"),
            Some("/mnt/c/Program Files/Tailscale/tailscale.exe".into()),
        ]),
        System::Mac => all.push(Some(
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale".into(),
        )),
        System::Linux => {}
    }
    // On Windows itself, where its installer puts it.
    if cfg!(windows) {
        let programs = std::env::var_os("ProgramFiles").map(PathBuf::from);
        all.push(programs.map(|p| p.join("Tailscale").join("tailscale.exe")));
    }
    let mut last = None;
    for program in all.into_iter().flatten().filter(|p| p.is_file()) {
        let Some((_, text)) = said(&program, &["status", "--json"], 15).await else {
            continue;
        };
        let Ok(status) = serde_json::from_str::<Value>(&text) else {
            last.get_or_insert((program, Value::Null));
            continue;
        };
        if status["BackendState"] == "Running" {
            return Some((program, status));
        }
        last = Some((program, status));
    }
    last
}

/// How a port of Tailscale's stands for the page.
#[derive(Debug, PartialEq)]
enum Port {
    /// It carries the page already.
    Ours,
    Free,
    /// It carries the page to the whole internet.
    Funnel,
    Taken,
}

/// `port` in what `tailscale serve status --json` printed, for the page on `target`.
fn stands(serve: &Value, name: &str, port: u16, target: u16) -> Port {
    let at = format!("{name}:{port}");
    if serve["AllowFunnel"][&at] == json!(true) {
        return Port::Funnel;
    }
    let ours = ["127.0.0.1", "localhost"].map(|host| json!(format!("http://{host}:{target}")));
    if ours.contains(&serve["Web"][&at]["Handlers"]["/"]["Proxy"]) {
        return Port::Ours;
    }
    let number = port.to_string();
    let uses = |c: &Value| !c["TCP"][&number].is_null() || !c["Web"][&at].is_null();
    let others = serve["Foreground"].as_object();
    match uses(serve) || others.is_some_and(|o| o.values().any(uses)) {
        true => Port::Taken,
        false => Port::Free,
    }
}

/// Have Tailscale carry the page to your own devices, unless it does: the page's address
/// there. None when it can't yet, once why is said. `was` is the page as it stood before,
/// on another port perhaps.
async fn tailscale(status: &Value, was: &Value, yes: bool) -> Result<Option<String>> {
    let system = System::here();
    let Some((program, about)) = found(system).await else {
        outln!(
            "Your phone reaches this computer over a private network of your own, and there is\n\
             none here yet. Install Tailscale on this computer and on the phone, sign in to the\n\
             same account on both, then run `odnu phone` again:\n\n  https://tailscale.com/download\n\n\
             With another private network in front of http://127.0.0.1:{}, give the address it\n\
             has there: odnu phone --url https://NAME",
            status["port"]
        );
        if system == System::Wsl {
            outln!("\nOn WSL, install it in Windows, not in here.");
        }
        return Ok(None);
    };
    let name = about["Self"]["DNSName"].as_str().unwrap_or("");
    let name = name.trim_end_matches('.').to_string();
    if about["BackendState"] != "Running" || name.is_empty() {
        outln!(
            "Tailscale is here but not connected. Sign in to it on this computer, with the same\n\
             account as on the phone, then run `odnu phone` again."
        );
        return Ok(None);
    }
    let port = |of: &Value| of["port"].as_u64().unwrap_or(0) as u16;
    let (target, last) = (port(status), port(was));
    let serve = served(&program).await;
    let ports = HTTPS_PORTS.map(|p| {
        let stands = |target| stands(&serve, &name, p, target);
        match stands(target) {
            // It still goes to where the page was: that is Odnu's to change.
            Port::Taken if last != 0 && stands(last) == Port::Ours => (p, Port::Free),
            now => (p, now),
        }
    });
    let address = |port: u16| match port {
        443 => format!("https://{name}"),
        _ => format!("https://{name}:{port}"),
    };
    if let Some((port, _)) = ports.iter().find(|(_, s)| *s == Port::Ours) {
        return Ok(Some(address(*port)));
    }
    let Some((port, _)) = ports.iter().find(|(_, s)| *s == Port::Free) else {
        bail!(
            "Tailscale serves something else on ports 443, 8443 and 10443 here. Free one \
             (tailscale serve status), or put the page on a port yourself and give its address: \
             odnu phone --url https://{name}:PORT"
        );
    };
    let https = format!("--https={port}");
    let to = format!("http://127.0.0.1:{target}");
    let args = ["serve", "--bg", https.as_str(), to.as_str()];
    outln!(
        "Tailscale can carry Odnu's page to your own devices, and to nobody else:\n\n  \
         tailscale {}\n",
        args.join(" ")
    );
    if !yes && !agreed("Set that up now?")? {
        outln!("Nothing changed there. Run it yourself, then `odnu phone` again.");
        return Ok(None);
    }
    if !has_https(&about) {
        outln!(
            "\nYour Tailscale network has no HTTPS yet, so a link comes next. Open it and turn\n\
             HTTPS on. It offers Funnel too: leave that off, it is for the whole internet."
        );
    }
    // At the terminal: it may ask for something, such as a page to open once.
    let ran = Command::new(&program).args(args).status().await;
    if !ran.is_ok_and(|s| s.success()) {
        outln!(
            "\nTailscale didn't do that. What it says above is what it needs; then run\n\
             `odnu phone` again."
        );
        return Ok(None);
    }
    // Or it only said what it needs first, such as a page to open, and changed nothing.
    if stands(&served(&program).await, &name, *port, target) != Port::Ours {
        outln!(
            "\nTailscale doesn't carry it yet. What it says above is what it needs; then run\n\
             `odnu phone` again."
        );
        return Ok(None);
    }
    Ok(Some(address(*port)))
}

/// Whether this network has HTTPS turned on. Without it `tailscale serve` gives a link to
/// the page that does, and waits or leaves.
fn has_https(about: &Value) -> bool {
    let me = &about["Self"];
    let named = me["Capabilities"].as_array().into_iter().flatten();
    me["CapMap"].get("https").is_some() || named.into_iter().any(|c| c == "https")
}

/// What Tailscale serves on this machine, as it says it.
async fn served(program: &Path) -> Value {
    let said = said(program, &["serve", "status", "--json"], 15).await;
    said.and_then(|(_, text)| serde_json::from_str(&text).ok())
        .unwrap_or(Value::Null)
}

fn agreed(question: &str) -> Result<bool> {
    if !std::io::stdin().is_terminal() {
        outln!("Nobody is here to say yes: --yes does it without asking.");
        return Ok(false);
    }
    loop {
        out!("{question} [Y/n] ");
        std::io::stdout().flush()?;
        let mut answer = String::new();
        if std::io::stdin().read_line(&mut answer)? == 0 {
            outln!();
            return Ok(false);
        }
        match answer.trim().to_ascii_lowercase().as_str() {
            "" | "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => outln!("Type y or n."),
        }
    }
}

/// Open the page once at its address, from this computer: the first visit is what makes
/// Tailscale get its certificate. False when what answers there can't get to Odnu, as no
/// phone will then either. When this computer can't open it at all, that is only said: a
/// phone still may, such as when this one doesn't take its names from Tailscale.
async fn reach(url: &str, port: &Value) -> bool {
    let wsl = System::here() == System::Wsl;
    // On WSL the address is Windows' own, so Windows opens it, with its own curl.
    let windows = wsl || cfg!(windows);
    let curl = match wsl {
        true => Some(PathBuf::from("/mnt/c/Windows/System32/curl.exe")),
        false => None,
    };
    let nowhere = if windows { "NUL" } else { "/dev/null" };
    let curl = curl.filter(|p| p.is_file()).or_else(|| on_path("curl"));
    let Some(curl) = curl else {
        return true;
    };
    outln!("Opening {url} once, which can take a minute the first time...");
    // A web proxy knows nothing of a private network's names.
    let host = url.trim_start_matches("https://");
    let host = host.split(':').next().unwrap_or(host);
    let mut args = vec!["-sS", "-o", nowhere, "-w", "%{http_code}"];
    args.extend(["--max-time", "90", "--noproxy", host]);
    if windows {
        // Windows asks whether a certificate was taken back, and fails when it can't ask.
        args.push("--ssl-revoke-best-effort");
    }
    args.push(url);
    let mut tries = 0;
    let got = loop {
        let got = said(&curl, &args, 95).await;
        tries += 1;
        // Windows takes a moment to see that something listens in WSL.
        match &got {
            Some((true, code)) if code.trim() == "502" && tries < 8 => {
                tokio::time::sleep(Duration::from_millis(700)).await;
            }
            _ => break got,
        }
    };
    let forwarding = "On WSL, Windows has to reach what listens in here. It does, unless\n\
                      localhostForwarding is off in .wslconfig, or Windows keeps that port\n\
                      for itself: `odnu phone --port 8751` takes another.";
    match got {
        Some((true, code)) => match code.trim() {
            "200" => outln!("✓ It answers."),
            "502" | "503" | "504" => {
                outln!("What answers there can't get to Odnu, at http://127.0.0.1:{port}.");
                if wsl {
                    outln!("{forwarding}");
                }
                return false;
            }
            "421" => {
                outln!(
                    "What answers there changes the request's Host header on its way to Odnu.\n\
                     It has to pass it on as it came."
                );
                return false;
            }
            code => {
                outln!("It answered {code}, not with Odnu's page. Is that address this computer's?")
            }
        },
        Some((false, why)) => {
            outln!("This computer can't open it yet: {why}");
            if wsl {
                outln!("{forwarding}");
            }
        }
        None => outln!("This computer couldn't open it in 90 seconds."),
    }
    true
}

/// Turn the page off, and have Tailscale carry it no more.
pub async fn off(client: &Client) -> Result<i32> {
    let before = client.call("phone.status", json!({})).await?;
    client.call("phone.off", json!({})).await?;
    outln!("The phone's page is off. Paired phones stay paired for when it's on again.");
    // What Odnu set up there, and only that.
    let target = before["port"].as_u64().unwrap_or(0) as u16;
    let ours = before["url"]
        .as_str()
        .is_some_and(|u| u.contains(".ts.net"));
    if !ours || target == 0 {
        return Ok(0);
    }
    let Some((program, about)) = found(System::here()).await else {
        return Ok(0);
    };
    let name = about["Self"]["DNSName"].as_str().unwrap_or("");
    let name = name.trim_end_matches('.');
    let serve = served(&program).await;
    for port in HTTPS_PORTS {
        if stands(&serve, name, port, target) == Port::Ours {
            let https = format!("--https={port}");
            match said(&program, &["serve", &https, "off"], 30).await {
                Some((true, _)) => outln!("Tailscale carries it no more."),
                _ => outln!("Tailscale still carries it: tailscale serve {https} off"),
            }
        }
    }
    Ok(0)
}

/// The page's address and the phones that may use it.
pub async fn ls(client: &Client, as_json: bool) -> Result<i32> {
    let status = client.call("phone.status", json!({})).await?;
    if as_json {
        outln!("{}", serde_json::to_string_pretty(&status)?);
        return Ok(0);
    }
    match (status["error"].as_str(), status["port"].as_u64()) {
        (Some(why), _) => outln!("The page isn't there: {why}"),
        (_, None) => outln!("The page is off. `odnu phone` turns it on and pairs a phone."),
        (_, Some(port)) => outln!(
            "The page is on, at {}",
            match status["url"].as_str() {
                Some(url) => url.to_string(),
                None => format!("http://127.0.0.1:{port}, which only this computer reaches"),
            }
        ),
    }
    let now = now_ms();
    for p in status["phones"].as_array().into_iter().flatten() {
        let ago = |field: &str| crate::cli::ago(p[field].as_u64().unwrap_or(0), now);
        outln!(
            "{:<4} {:<28} paired {}, {}{}",
            p["id"].as_str().unwrap_or(""),
            p["name"].as_str().unwrap_or(""),
            ago("paired_ms"),
            match p["open"] == json!(true) {
                true => "open now".to_string(),
                false => format!("seen {}", ago("seen_ms")),
            },
            match p["notified"] == json!(true) {
                true => ", gets notifications",
                false => "",
            }
        );
    }
    Ok(0)
}

pub async fn unpair(client: &Client, phone: Option<String>, all: bool) -> Result<i32> {
    let gone = client
        .call("phone.unpair", json!({"id": phone, "all": all}))
        .await?;
    let gone = gone["unpaired"].as_array().cloned().unwrap_or_default();
    for p in &gone {
        outln!(
            "{} is unpaired, from now.",
            p["name"].as_str().unwrap_or("The phone")
        );
    }
    if gone.is_empty() {
        outln!("No phone was paired.");
    }
    Ok(0)
}

pub async fn log(client: &Client, limit: usize, as_json: bool) -> Result<i32> {
    let entries = client.call("phone.log", json!({"limit": limit})).await?;
    let now = now_ms();
    for e in entries.as_array().into_iter().flatten() {
        if as_json {
            outln!("{e}");
            continue;
        }
        outln!(
            "{:>9}  {}  {}",
            crate::cli::ago(e["at_ms"].as_u64().unwrap_or(0), now),
            e["name"].as_str().unwrap_or(""),
            did(e)
        );
    }
    Ok(0)
}

/// One line of the record, in words.
fn did(e: &Value) -> String {
    let text = |field: &str| e[field].as_str().unwrap_or("").to_string();
    let (id, turn) = (text("id"), e["turn"].as_u64().unwrap_or(0));
    let what = match e["did"].as_str().unwrap_or("") {
        "paired" => "was paired".into(),
        "terminal.send" => match e["text_chars"].as_u64().unwrap_or(0) {
            1 => format!("typed 1 character into {id}"),
            n => format!("typed {n} characters into {id}"),
        },
        "terminal.keys" => {
            let keys = e["keys"].as_array().into_iter().flatten();
            let keys: Vec<&str> = keys.filter_map(|k| k.as_str()).collect();
            format!("pressed {} in {id}", keys.join(", "))
        }
        "terminal.run" => {
            let argv = e["argv"].as_array().into_iter().flatten();
            let argv: Vec<&str> = argv.filter_map(|a| a.as_str()).collect();
            let program = match argv[..] {
                [] => "a shell".into(),
                _ => argv.join(" "),
            };
            format!("started {program} in {}", text("cwd"))
        }
        "terminal.kill" => format!("ended {id}"),
        "terminal.restart" => format!("started {id} again"),
        "terminal.rm" => format!("removed {id}"),
        "terminal.merge" => format!("merged {id}'s branch"),
        "turns.review" => {
            let action = match e["action"].as_str() {
                Some("keep") => "kept",
                Some("undo") => "undid",
                Some("redo") => "redid",
                _ => "looked at",
            };
            format!("{action} turn {turn} of {id}")
        }
        "phone.unpair" => format!("unpaired {id}"),
        "notify" => match e["on"].as_bool() {
            Some(true) => "asked to be told when an agent needs you".into(),
            _ => "asked to be told no more".into(),
        },
        other => format!("{other} {id}").trim_end().to_string(),
    };
    let whole = match e["failed"].as_str() {
        Some(why) => format!("{what} (it didn't: {why})"),
        None => what,
    };
    // A phone wrote part of it: no code of its making may hide a line here, or add one.
    let plain = visible::printed(whole.as_bytes());
    let plain: Vec<&str> = plain.split_whitespace().collect();
    plain.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAME: &str = "box.tail1234.ts.net";

    fn serving(port: u16, to: &str) -> Value {
        json!({
            "TCP": {port.to_string(): {"HTTPS": true}},
            "Web": {format!("{NAME}:{port}"): {"Handlers": {"/": {"Proxy": to}}}},
        })
    }

    #[test]
    fn a_port_of_tailscales_is_ours_free_taken_or_open_to_the_internet() {
        let ours = serving(443, "http://127.0.0.1:7501");
        assert_eq!(stands(&ours, NAME, 443, 7501), Port::Ours);
        assert_eq!(stands(&ours, NAME, 8443, 7501), Port::Free);
        assert_eq!(stands(&ours, NAME, 443, 7502), Port::Taken, "another page");
        assert_eq!(stands(&Value::Null, NAME, 443, 7501), Port::Free);
        assert_eq!(stands(&json!({}), NAME, 443, 7501), Port::Free);
        let mut open = serving(443, "http://127.0.0.1:7501");
        open["AllowFunnel"] = json!({format!("{NAME}:443"): true});
        assert_eq!(stands(&open, NAME, 443, 7501), Port::Funnel);
        let tcp = json!({"TCP": {"443": {"TCPForward": "127.0.0.1:22"}}});
        assert_eq!(stands(&tcp, NAME, 443, 7501), Port::Taken);
        // `tailscale serve` without --bg, running in another window.
        let window = json!({"Foreground": {"abc": serving(443, "http://127.0.0.1:3000")}});
        assert_eq!(stands(&window, NAME, 443, 7501), Port::Taken);
    }

    #[test]
    fn what_a_phone_did_is_told_in_words_and_can_not_hide_itself() {
        for (entry, words) in [
            (json!({"did": "paired"}), "was paired"),
            (
                json!({"did": "terminal.send", "id": "t2", "text_chars": 1}),
                "typed 1 character into t2",
            ),
            (
                json!({"did": "terminal.send", "id": "t2", "text_chars": 22}),
                "typed 22 characters into t2",
            ),
            (
                json!({"did": "terminal.keys", "id": "t2", "keys": ["up", "enter"]}),
                "pressed up, enter in t2",
            ),
            (
                json!({"did": "terminal.run", "argv": [], "cwd": "~/app"}),
                "started a shell in ~/app",
            ),
            (
                json!({"did": "terminal.run", "argv": ["claude"], "cwd": "/x", "failed": "no"}),
                "started claude in /x (it didn't: no)",
            ),
            (
                json!({"did": "turns.review", "id": "t2", "turn": 3, "action": "undo"}),
                "undid turn 3 of t2",
            ),
            (
                json!({"did": "terminal.run", "argv": [], "cwd": "/x\u{1b}[1A\u{1b}[2K\r"}),
                "started a shell in /x",
            ),
        ] {
            assert_eq!(did(&entry), words, "{entry}");
        }
        for (method, does) in super::super::MAY {
            let said = did(&json!({"did": method, "id": "t2"}));
            assert!(
                !does || !said.contains(method),
                "{method} has no words: {said}"
            );
        }
    }

    #[test]
    fn a_code_reads_in_two_halves() {
        assert_eq!(spaced("K7QM2XVF"), "K7QM-2XVF");
        assert_eq!(spaced("K7"), "K7");
    }

    #[test]
    fn a_qr_code_is_drawn_black_on_white_two_rows_a_line() {
        let text = qr("https://desktop-abc1234.tail1234.ts.net/#pair=K7QM2XVF").unwrap();
        let lines: Vec<&str> = text.lines().collect();
        // 33 modules and 2 of quiet on each side, over 2.
        assert_eq!(lines.len(), 19);
        for line in &lines {
            let line = line.strip_prefix("  \x1b[38;5;16;48;5;231m").unwrap();
            let line = line.strip_suffix("\x1b[0m").unwrap();
            assert_eq!(line.chars().count(), 37, "{line:?}");
        }
        // The top left corner of the finder pattern, inside the quiet zone.
        assert!(lines[1].contains("  █▀▀▀▀▀█ "), "{}", lines[1]);
    }
}
