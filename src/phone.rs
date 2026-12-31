//! Odnu on your phone: a page this server serves on this machine alone (`127.0.0.1`),
//! which a private network of yours carries to your phone (`odnu phone` sets Tailscale
//! up for it). The page is one more client of the server: it shows what the TUI shows,
//! and does what you'd do there. Who may use it:
//!
//! - **A phone is let in once, with a code shown on the computer:** eight characters,
//!   good for ten minutes, one phone and five tries. The phone then keeps a key of its
//!   own, and Odnu only that key's SHA-256. The key is in two halves, and every request
//!   needs both. One is in a cookie, which no script can read, but which a browser sends
//!   to whatever answers at the same name on another port: a program an agent serves
//!   there, say. The other is in the page's own storage, which no other port's page can
//!   read, and goes in a header ([`HALF`]).
//! - **A request has to be made by the page itself, at its own address,** and never come
//!   over the internet: Tailscale marks those that do (Funnel), and they are refused.
//! - **A phone that is unpaired is out at once,** what it has open included.
//!
//! A paired phone may call the methods in [`MAY`], through the same socket every client
//! uses. What it does is written down (`odnu phone log`), what it types only by length.
//! One that asked is told too when a terminal needs you and you aren't at the computer
//! ([`push`]).

mod http;
mod push;
mod screen;
pub mod setup;

use crate::client::{CLOSED, Client, RpcError};
use crate::notify::Note;
use crate::paths;
use crate::proto::{TerminalInfo, code, now_ms};
use crate::tui::board;
use crate::visible;
use http::{Reader, Refused, Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::{Notify, Semaphore, watch};
use tokio::time::Instant;

/// Where the page is on this machine, unless the config or `--port` says otherwise: the
/// number of the status protocol, OSC 7501.
pub const PORT: u16 = 7501;
/// How long a pairing code is good for.
const CODE_FOR_MS: u64 = 10 * 60 * 1000;
/// How many wrong codes end one.
const CODE_TRIES: u32 = 5;
/// Crockford's base32: no I, L, O or U, which read as 1, 0 and V.
const CODE_LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// A phone not seen for this long is forgotten: a drawer is where lost ones end up.
const FORGET_AFTER_MS: u64 = 90 * 24 * 3600 * 1000;
/// How long a browser keeps the key: as long as browsers allow (400 days). Each visit
/// starts it again.
const COOKIE_SECONDS: u64 = 400 * 24 * 3600;
/// The header with the page's half of a phone's key.
const HALF: &str = "odnu-key";
const NAME_MAX: usize = 40;
/// Connections at once, all phones together.
const CONNECTIONS: usize = 64;
/// How long a connection may wait for its next request.
const IDLE: Duration = Duration::from_secs(120);
/// A stream says it is still there this often, so a page knows when it isn't.
const BEAT: Duration = Duration::from_secs(15);
/// A screen is sent at most this often, and this long after its first change, so one
/// drawing of it goes as one. Under a finger that scrolls it, sooner.
const SCREEN_EVERY: Duration = Duration::from_millis(150);
const SCREEN_SETTLES: Duration = Duration::from_millis(30);
const SCROLLED_EVERY: Duration = Duration::from_millis(30);
const SCROLLED_SETTLES: Duration = Duration::from_millis(15);
/// How long after it was last scrolled a screen counts as scrolling.
const SCROLLED_FOR: Duration = Duration::from_millis(1000);
/// Lines of scrollback a page may ask for.
const LINES_MAX: usize = 1000;
/// Long enough to see to it at the computer, for whoever is there and doesn't type.
const GLANCE_MS: u64 = 15 * 1000;
/// When a phone couldn't be told, it is tried again after these.
const AGAIN_S: [u64; 2] = [10, 60];
/// The record of what phones did starts again past this size, the last one kept.
const LOG_MAX: u64 = 512 * 1024;

/// What a paired phone may call, and whether that changes something (and so is written
/// down): what its page asks for, and nothing else. It types into terminals, so this is
/// no wall around it; it is there so that a mistake in the page can't stop the server,
/// turn Termaxa off or pair another phone.
const MAY: &[(&str, bool)] = &[
    ("terminal.ack", false),
    ("terminal.resize", false),
    ("terminal.scroll", false),
    ("turns.list", false),
    ("turns.diff", false),
    ("phone.status", false),
    ("terminal.run", true),
    ("terminal.send", true),
    ("terminal.keys", true),
    ("terminal.kill", true),
    ("terminal.restart", true),
    ("terminal.rm", true),
    ("terminal.merge", true),
    ("turns.review", true),
    ("phone.unpair", true),
];

type Reply = Result<Value, (i64, String)>;

/// A phone that was let in.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Paired {
    id: String,
    name: String,
    /// The SHA-256 of its key, both halves together, in hex.
    key: String,
    paired_ms: u64,
    seen_ms: u64,
    /// Where to tell it that a terminal needs you, if it asked to be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    push: Option<push::Subscription>,
}

/// What is kept between servers (`STATE/SESSION.phone.json`).
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: bool,
    port: u16,
    /// Where phones reach the page: `https://box.tail1234.ts.net`.
    url: Option<String>,
    phones: Vec<Paired>,
    /// How many phones were ever let in, for the next one's id.
    count: u64,
    /// The key push services know this Odnu by ([`push::Signer`]), once there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    push_key: Option<String>,
}

struct Code {
    code: String,
    until_ms: u64,
    tries: u32,
}

struct Listening {
    port: u16,
    task: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Inner {
    saved: Saved,
    code: Option<Code>,
    listening: Option<Listening>,
    /// Why the page isn't there though it should be.
    error: Option<String>,
    /// Streams open now, by phone.
    open: Vec<String>,
    /// The terminals phones show now, the latest last.
    views: Vec<Arc<View>>,
    /// When `seen_ms` was last written down.
    seen_saved_ms: u64,
    /// How many times a terminal has needed you, and by its id, the last of those a phone
    /// is to hear of.
    notes: u64,
    waiting: HashMap<String, u64>,
}

/// A terminal a phone shows. The connection it is read through is the one its size is
/// lent to: the terminal has the phone's size for as long as it is shown there.
struct View {
    phone: String,
    id: String,
    client: Client,
    scrolled: Mutex<Option<Instant>>,
}

impl View {
    fn scrolls(&self) -> bool {
        let last = *self.scrolled.lock().unwrap_or_else(|e| e.into_inner());
        last.is_some_and(|at| at.elapsed() < SCROLLED_FOR)
    }
}

/// Said on the desktop when a phone is let in.
type Tell = Box<dyn Fn(&str) + Send + Sync>;

pub struct Phone {
    socket: PathBuf,
    /// The session, in the cookie's name: cookies don't tell ports apart.
    session: String,
    file: PathBuf,
    log: PathBuf,
    inner: Mutex<Inner>,
    /// Changes when a phone is unpaired or the page goes off: what is open looks again.
    changed: watch::Sender<u64>,
    tell: OnceLock<Tell>,
    /// Set once the server is up: what sends notifications, and how many milliseconds
    /// nobody has typed here for when it does.
    away: OnceLock<(tokio::runtime::Handle, u64)>,
    /// When someone last typed at the computer.
    typed_ms: AtomicU64,
}

/// What a request gets.
enum Answer {
    Whole(Response),
    /// With the cookie, good for another while.
    Events(Paired, String),
    Screen(Paired, Shown),
}

/// What a phone asks to be shown of a terminal: so many lines, and at its own size
/// (rows, columns) if it says one.
struct Shown {
    id: String,
    lines: usize,
    size: Option<(u16, u16)>,
}

impl Phone {
    /// The page of the server on `socket`, as the last one left it.
    pub fn load(socket: &Path, session: &str, state: &Path) -> Arc<Phone> {
        let file = state.join(format!("{session}.phone.json"));
        let saved = std::fs::read(&file).ok().and_then(|b| {
            serde_json::from_slice::<Saved>(&b)
                .inspect_err(|e| eprintln!("phone: {}: {e}; starting afresh", file.display()))
                .ok()
        });
        Arc::new(Phone {
            socket: socket.into(),
            session: session
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                .collect(),
            log: state.join(format!("{session}.phone.log")),
            file,
            inner: Mutex::new(Inner {
                saved: saved.unwrap_or_default(),
                ..Inner::default()
            }),
            changed: watch::channel(0).0,
            tell: OnceLock::new(),
            away: OnceLock::new(),
            typed_ms: AtomicU64::new(0),
        })
    }

    /// Serve the page again if the last server did. `tell` puts words on the desktop.
    /// From now on phones hear of what needs you, once nobody has typed here for `away`.
    pub fn start(self: &Arc<Self>, away: Duration, tell: impl Fn(&str) + Send + Sync + 'static) {
        let _ = self.tell.set(Box::new(tell));
        let away = (tokio::runtime::Handle::current(), away.as_millis() as u64);
        let _ = self.away.set(away);
        let (on, port) = {
            let inner = self.lock();
            (inner.saved.on, inner.saved.port)
        };
        if on && let Err(e) = self.listen(port) {
            eprintln!("phone: {e}");
            self.lock().error = Some(e);
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, inner: &Inner) {
        let written = serde_json::to_vec_pretty(&inner.saved)
            .map_err(std::io::Error::from)
            .and_then(|b| paths::write_private(&self.file, &b));
        if let Err(e) = written {
            eprintln!("phone: {}: {e}", self.file.display());
        }
    }

    fn look_again(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Listen on this machine only: no other machine can reach the page but through
    /// what you put in front of it.
    fn listen(self: &Arc<Self>, port: u16) -> Result<u16, String> {
        let taken = |e| {
            format!(
                "port {port} can't be used for the phone's page ({e}); `odnu phone --port` takes another"
            )
        };
        let socket = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(taken)?;
        socket.set_nonblocking(true).map_err(taken)?;
        let listener = tokio::net::TcpListener::from_std(socket).map_err(taken)?;
        let port = listener.local_addr().map_err(taken)?.port();
        let me = self.clone();
        let task = tokio::spawn(async move {
            let room = Arc::new(Semaphore::new(CONNECTIONS));
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                };
                // Full: this one is let go, and the page tries again.
                let Ok(place) = room.clone().try_acquire_owned() else {
                    continue;
                };
                let me = me.clone();
                tokio::spawn(async move {
                    let (r, w) = stream.into_split();
                    me.serve(Reader::new(r), w).await;
                    drop(place);
                });
            }
        });
        let mut inner = self.lock();
        inner.error = None;
        if let Some(was) = inner.listening.replace(Listening { port, task }) {
            was.task.abort();
        }
        Ok(port)
    }

    /// The `phone.*` methods.
    pub fn call(self: &Arc<Self>, method: &str, p: Value) -> Reply {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Params {
            port: Option<u16>,
            url: Option<String>,
            id: Option<String>,
            all: bool,
            limit: Option<usize>,
        }
        let p = if p.is_null() { json!({}) } else { p };
        let p: Params = serde_json::from_value(p).map_err(|e| (code::PARAMS, e.to_string()))?;
        match method {
            "phone.status" => Ok(self.status()),
            "phone.on" => {
                let url = p.url.as_deref().map(address).transpose()?;
                let on = {
                    let inner = self.lock();
                    let same = |l: &Listening| p.port.is_none_or(|port| port == l.port);
                    inner.listening.as_ref().is_some_and(same)
                };
                if !on {
                    let last = Some(self.lock().saved.port).filter(|port| *port != 0);
                    let port = p.port.or(last).unwrap_or(PORT);
                    self.listen(port).map_err(|e| (code::PARAMS, e))?;
                }
                let mut inner = self.lock();
                inner.saved.on = true;
                inner.saved.port = inner.listening.as_ref().map_or(PORT, |l| l.port);
                if let Some(url) = url {
                    inner.saved.url = Some(url);
                }
                self.save(&inner);
                drop(inner);
                Ok(self.status())
            }
            "phone.off" => {
                let mut inner = self.lock();
                if let Some(was) = inner.listening.take() {
                    was.task.abort();
                }
                inner.saved.on = false;
                // Its address goes too: the next `odnu phone` starts from what is there.
                inner.saved.url = None;
                inner.code = None;
                inner.error = None;
                self.save(&inner);
                drop(inner);
                self.look_again();
                Ok(self.status())
            }
            "phone.pair" => {
                let mut inner = self.lock();
                if inner.listening.is_none() {
                    return Err((code::NOT_RUNNING, "the phone's page is off".into()));
                }
                let code: String = random::<8>()
                    .map_err(|e| (code::SPAWN, format!("no random numbers here: {e}")))?
                    .iter()
                    .map(|b| CODE_LETTERS[usize::from(b & 31)] as char)
                    .collect();
                let until_ms = now_ms() + CODE_FOR_MS;
                inner.code = Some(Code {
                    code: code.clone(),
                    until_ms,
                    tries: CODE_TRIES,
                });
                Ok(json!({"code": code, "expires_ms": until_ms, "url": inner.saved.url}))
            }
            "phone.unpair" => {
                let mut inner = self.lock();
                let key = p.id.unwrap_or_default();
                let (gone, stay): (Vec<Paired>, Vec<Paired>) =
                    std::mem::take(&mut inner.saved.phones)
                        .into_iter()
                        .partition(|x| p.all || x.id == key || x.name == key);
                inner.saved.phones = stay;
                if gone.is_empty() && !p.all {
                    return Err((code::NOT_FOUND, format!("no paired phone {key:?}")));
                }
                self.save(&inner);
                drop(inner);
                self.look_again();
                let gone: Vec<Value> = gone
                    .iter()
                    .map(|x| json!({"id": x.id, "name": x.name}))
                    .collect();
                Ok(json!({ "unpaired": gone }))
            }
            "phone.log" => Ok(json!(self.logged(p.limit.unwrap_or(50)))),
            other => Err((code::NO_METHOD, format!("unknown method {other:?}"))),
        }
    }

    fn status(&self) -> Value {
        let now = now_ms();
        let inner = self.lock();
        let code = inner.code.as_ref().filter(|c| c.until_ms > now);
        json!({
            "on": inner.saved.on,
            "port": inner.listening.as_ref().map(|l| l.port),
            "url": inner.saved.url,
            "error": inner.error,
            "pairing": code.map(|c| json!({"expires_ms": c.until_ms})),
            "phones": inner.saved.phones.iter().filter(|p| !forgotten(p, now)).map(|p| json!({
                "id": p.id, "name": p.name, "paired_ms": p.paired_ms, "seen_ms": p.seen_ms,
                "open": inner.open.contains(&p.id), "notified": p.push.is_some(),
            })).collect::<Vec<_>>(),
        })
    }

    /// The key push services know this Odnu by, made when it is first wanted.
    fn signer(&self) -> Result<push::Signer, String> {
        let mut inner = self.lock();
        let kept = match &inner.saved.push_key {
            Some(kept) => kept.clone(),
            None => {
                let made = push::Signer::make()?;
                inner.saved.push_key = Some(made.clone());
                self.save(&inner);
                made
            }
        };
        push::Signer::from(&kept)
    }

    /// Someone types at the computer: its own notifications are enough for now.
    pub fn someone_types(&self) {
        self.typed_ms.store(now_ms(), Ordering::Relaxed);
    }

    /// A terminal needs you. The phones that asked hear of it once nobody types at the
    /// computer any more, if it still does by then.
    pub fn needs_you(self: &Arc<Self>, note: &Note) {
        let Some((runtime, away)) = self.away.get() else {
            return;
        };
        let nth = {
            let mut inner = self.lock();
            inner.notes += 1;
            let nth = inner.notes;
            // What was waiting to be told of the same terminal is old news.
            inner.waiting.insert(note.id.clone(), nth);
            nth
        };
        let (me, note, away, at) = (self.clone(), note.clone(), *away, now_ms());
        runtime.spawn(async move {
            me.nobody_types(at, away).await;
            if me.lock().waiting.get(&note.id) != Some(&nth) {
                return;
            }
            me.lock().waiting.remove(&note.id);
            let Some(note) = me.still_needs_you(note, at).await else {
                return;
            };
            let words = json!({"title": note.title, "body": note.body, "id": note.id,
                               "at_ms": at});
            for who in me.told() {
                let (me, words, about) = (me.clone(), words.clone(), note.id.clone());
                tokio::spawn(async move { me.tell_it(&who, &words, &about).await });
            }
        });
    }

    /// Until nobody has typed here for `away` milliseconds, and whoever is here all the
    /// same had time to see to what happened at `at`.
    async fn nobody_types(&self, at: u64, away: u64) {
        loop {
            let typed = self.typed_ms.load(Ordering::Relaxed);
            let due = (at + away.min(GLANCE_MS)).max(typed.saturating_add(away));
            let left = due.saturating_sub(now_ms());
            if left == 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(left)).await;
        }
    }

    /// What the terminal that `note` was about at `at` needs you for now: the same, maybe
    /// in other words, or nothing. An agent that is done isn't news to someone who has
    /// typed here since.
    async fn still_needs_you(&self, note: Note, at: u64) -> Option<Note> {
        let client = Client::connect(&self.socket).await.ok()?;
        let t = client.call("terminal.get", json!({"id": note.id})).await;
        let t: TerminalInfo = serde_json::from_value(t.ok()?).ok()?;
        let done = note.reason == "done";
        if done && (t.summary == "working" || self.typed_ms.load(Ordering::Relaxed) > at) {
            return None;
        }
        let project = t.project.as_ref().map(|p| p.name.as_str());
        match &t.attention {
            Some(a) if a.reason == note.reason => {
                Some(Note::new(note.id, &t.name, project, None, a))
            }
            // A window that shows it takes it as seen at once, someone there or not.
            _ => done.then_some(note),
        }
    }

    /// Whether any phone is told when a terminal needs you.
    pub fn tells(&self) -> bool {
        !self.told().is_empty()
    }

    /// The phones that are told when a terminal needs you.
    fn told(&self) -> Vec<Paired> {
        let now = now_ms();
        let inner = self.lock();
        let told = |p: &&Paired| p.push.is_some() && !forgotten(p, now);
        match inner.saved.on {
            true => inner.saved.phones.iter().filter(told).cloned().collect(),
            false => Vec::new(),
        }
    }

    /// Tell a phone, again a little later if it can't be done now. One whose browser gave
    /// its address up isn't told any more.
    async fn tell_it(&self, who: &Paired, words: &Value, about: &str) {
        let Some(to) = &who.push else { return };
        let mut gone = false;
        for again in AGAIN_S.map(Some).into_iter().chain([None]) {
            let went = match self.signer() {
                Ok(signer) => push::send(&signer, to, words, about).await,
                Err(why) => push::Went::Wrong(why),
            };
            match went {
                push::Went::Out => return,
                push::Went::Gone if gone => {
                    self.told_at(|p| p.push.as_ref() == Some(to), None);
                    eprintln!("phone: {}'s browser takes no notifications now", who.name);
                    return;
                }
                // Or the service doesn't know it yet: see `notify`.
                push::Went::Gone => gone = true,
                push::Went::Wrong(why) => eprintln!("phone: telling {}: {why}", who.name),
            }
            let Some(seconds) = again else { return };
            tokio::time::sleep(Duration::from_secs(seconds)).await;
        }
    }

    /// Where the phones that `is` picks are told from now on.
    fn told_at(&self, is: impl Fn(&Paired) -> bool, to: Option<&push::Subscription>) {
        let mut inner = self.lock();
        for p in inner.saved.phones.iter_mut().filter(|p| is(p)) {
            p.push = to.cloned();
        }
        self.save(&inner);
    }

    /// Whether this phone is told when a terminal needs you, and where: the phone says so
    /// for itself, and nothing else can. A test that doesn't go out changes nothing.
    async fn notify(&self, who: &Paired, req: &Request) -> Result<Response, Refused> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Asked {
            subscription: Option<push::Subscription>,
            off: bool,
            test: bool,
        }
        let Ok(asked) = serde_json::from_slice::<Asked>(&req.body) else {
            return Err(Refused(400, "that isn't a browser's subscription"));
        };
        let refused = |status, why| Ok(Response::json(status, &json!({ "refused": why })));
        if let Some(Err(why)) = asked.subscription.as_ref().map(push::Subscription::check) {
            return refused(400, why);
        }
        let signer = match self.signer() {
            Ok(signer) => signer,
            Err(why) => return refused(500, why),
        };
        let to = match asked.off {
            true => None,
            false => asked.subscription.or_else(|| who.push.clone()),
        };
        if asked.test
            && let Some(to) = &to
        {
            let words = json!({"title": "Notifications are on", "test": true,
                               "body": "When an agent needs you and you aren't at the computer, \
                                        you hear of it here."});
            let mut went = push::Went::Gone;
            // Google's service takes up to ten seconds to know an address it has given out.
            for seconds in [0, 1, 2, 4, 8] {
                tokio::time::sleep(Duration::from_secs(seconds)).await;
                went = push::send(&signer, to, &words, "test").await;
                if went != push::Went::Gone {
                    break;
                }
            }
            match went {
                push::Went::Out => {}
                push::Went::Gone => {
                    return refused(502, "this browser takes no notifications now".into());
                }
                push::Went::Wrong(why) => return refused(502, why),
            }
        }
        if to != who.push {
            self.told_at(|p| p.id == who.id, to.as_ref());
            self.record(who, "notify", &json!({"on": to.is_some()}), None);
        }
        let away_s = self.away.get().map_or(0, |(_, away)| away / 1000);
        let now = json!({"key": signer.public(), "on": to.is_some(), "away_s": away_s});
        Ok(Response::json(200, &now))
    }

    async fn serve(self: Arc<Self>, mut reader: Reader<OwnedReadHalf>, mut w: OwnedWriteHalf) {
        loop {
            let request = match tokio::time::timeout(IDLE, reader.next()).await {
                Err(_) | Ok(Ok(None)) => return,
                Ok(Ok(Some(request))) => request,
                Ok(Err(why)) => {
                    let _ = http::send(&mut w, &Response::refused(&why), false).await;
                    return;
                }
            };
            match self.answer(&request).await {
                Ok(Answer::Whole(r)) => {
                    if http::send(&mut w, &r, true).await.is_err() {
                        return;
                    }
                }
                Ok(Answer::Events(who, cookie)) => {
                    return self.events(who, &cookie, reader, w).await;
                }
                Ok(Answer::Screen(who, shown)) => {
                    return self.screen(who, shown, reader, w).await;
                }
                Err(why) => {
                    if http::send(&mut w, &Response::refused(&why), true)
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    }

    async fn answer(self: &Arc<Self>, req: &Request) -> Result<Answer, Refused> {
        if !self.lock().saved.on {
            // A connection from before it was turned off.
            return Err(Refused(403, "the phone's page is off"));
        }
        let host = req.header("host").unwrap_or("");
        let here = self.addresses();
        let at = here.iter().find(|at| {
            let (_, name) = at.split_once("://").unwrap_or_default();
            name.eq_ignore_ascii_case(host)
        });
        let Some(at) = at else {
            // Another name for this machine: a page elsewhere may have pointed its own
            // name here to reach Odnu as itself.
            return Err(Refused(
                421,
                "that isn't Odnu's address: run `odnu phone` on the computer",
            ));
        };
        if req.header("tailscale-funnel-request").is_some() {
            return Err(Refused(
                403,
                "Odnu isn't shown over the internet: turn Tailscale's Funnel off for it",
            ));
        }
        if req.method == "GET"
            && let Some(file) = page::file(&req.path)
        {
            return Ok(Answer::Whole(file.answer(req.header("if-none-match"))));
        }
        if !from_the_page(req, at) {
            return Err(Refused(403, "only Odnu's own page may ask for that"));
        }
        let posted = req.method == "POST";
        if posted && req.path == "/pair" {
            return self.pair(req, at).map(Answer::Whole);
        }
        let Some(who) = self.held(req, at).and_then(|key| self.known(&key)) else {
            return Err(Refused(401, "this phone isn't paired"));
        };
        match (posted, req.path.as_str()) {
            (true, "/rpc") => self.rpc(&who, req).await.map(Answer::Whole),
            (true, "/notify") => self.notify(&who, req).await.map(Answer::Whole),
            (false, "/events") => {
                let half = self.half_of(req, at).unwrap_or("");
                Ok(Answer::Events(who, self.cookie(half, at)))
            }
            (false, "/screen") => {
                let cells = |name| req.param(name).and_then(|n| n.parse::<u16>().ok());
                let lines = req.param("lines").and_then(|n| n.parse().ok());
                let shown = Shown {
                    id: req.param("id").unwrap_or("").to_string(),
                    lines: lines.unwrap_or(0).min(LINES_MAX),
                    size: cells("rows").zip(cells("cols")),
                };
                Ok(Answer::Screen(who, shown))
            }
            _ => Err(Refused(404, "there is nothing there")),
        }
    }

    /// Where the page is, as a browser says it: at this machine's own names for itself,
    /// and at the address phones use.
    fn addresses(&self) -> Vec<String> {
        let inner = self.lock();
        let port = inner.listening.as_ref().map_or(0, |l| l.port);
        let here = ["localhost", "127.0.0.1"].map(|name| format!("http://{name}:{port}"));
        here.into_iter().chain(inner.saved.url.clone()).collect()
    }

    /// The cookie's name at `at`, one for each port. A browser keeps a name's cookies for
    /// all its ports together, so two pages on one name, such as Odnu in WSL on Tailscale's
    /// 443 and Odnu on Windows itself on 8443, would each overwrite the other's half of a
    /// key, and each unpair the other's phone.
    fn cookie_name(&self, at: &str) -> String {
        format!("odnu-{}-{}", self.session, port_of(at))
    }

    /// The half in the cookie `req` came with. A phone paired before each port had a name
    /// of its own (0.33.0 and before) holds it under the old one, until the page sends it
    /// again under the new.
    fn half_of<'a>(&self, req: &'a Request, at: &str) -> Option<&'a str> {
        let before = format!("odnu-{}", self.session);
        req.cookie(&self.cookie_name(at))
            .or_else(|| req.cookie(&before))
    }

    /// The cookie with its half of a phone's key, for the page at `at`.
    fn cookie(&self, half: &str, at: &str) -> String {
        // A browser takes a `Secure` cookie over https only; on this machine itself the
        // page is plain http.
        let secure = if at.starts_with("https:") {
            "; Secure"
        } else {
            ""
        };
        format!(
            "{}={half}; Path=/; HttpOnly; SameSite=Strict; Max-Age={COOKIE_SECONDS}{secure}",
            self.cookie_name(at),
        )
    }

    /// What Odnu would keep of the key that came with `req`, if both its halves did.
    fn held(&self, req: &Request, at: &str) -> Option<String> {
        let cookie = self.half_of(req, at)?;
        Some(fingerprint(cookie, req.header(HALF)?))
    }

    /// The paired phone Odnu keeps `key` of, seen now.
    fn known(&self, key: &str) -> Option<Paired> {
        let now = now_ms();
        let mut inner = self.lock();
        let who = inner
            .saved
            .phones
            .iter_mut()
            .find(|p| p.key == key && !forgotten(p, now))?;
        who.seen_ms = now;
        let who = who.clone();
        // Written down now and then: it only has to tell months apart.
        if now.saturating_sub(inner.seen_saved_ms) > 60_000 {
            inner.seen_saved_ms = now;
            self.save(&inner);
        }
        Some(who)
    }

    /// Whether `who` may stay: the page is on, and its key opens it still.
    fn still_paired(&self, who: &Paired) -> bool {
        let inner = self.lock();
        inner.saved.on && inner.saved.phones.iter().any(|p| p.key == who.key)
    }

    /// Let a phone in, for the code shown on the computer.
    fn pair(&self, req: &Request, at: &str) -> Result<Response, Refused> {
        #[derive(Deserialize)]
        struct Asked {
            code: String,
            #[serde(default)]
            name: String,
        }
        const NONE: Refused = Refused(
            403,
            "there is no code to match now: run `odnu phone` on the computer for one",
        );
        let Ok(asked) = serde_json::from_slice::<Asked>(&req.body) else {
            return Err(Refused(400, "that isn't a code"));
        };
        let now = now_ms();
        let half = || {
            let bytes = random::<32>().map_err(|_| Refused(500, "no random numbers here"));
            bytes.map(|b| hex(&b))
        };
        let (cookie, page) = (half()?, half()?);
        let key = fingerprint(&cookie, &page);
        let had = self.held(req, at);
        let mut inner = self.lock();
        let Some(code) = inner.code.as_mut().filter(|c| c.until_ms > now) else {
            inner.code = None;
            return Err(NONE);
        };
        if plain_code(&asked.code) != code.code {
            code.tries -= 1;
            if code.tries == 0 {
                inner.code = None;
                return Err(Refused(
                    403,
                    "that was one wrong code too many: run `odnu phone` again for a new one",
                ));
            }
            return Err(Refused(403, "that isn't the code on the computer"));
        }
        inner.code = None;
        inner.saved.phones.retain(|p| !forgotten(p, now));
        // A phone that is in already gets a new key, and stays the one it was.
        let mut phones = inner.saved.phones.iter_mut();
        let who = match phones.find(|p| Some(&p.key) == had.as_ref()) {
            Some(p) => {
                (p.key, p.paired_ms, p.seen_ms) = (key, now, now);
                p.clone()
            }
            None => {
                inner.saved.count += 1;
                let who = Paired {
                    id: format!("p{}", inner.saved.count),
                    name: name_for(&asked.name, &inner.saved.phones),
                    key,
                    paired_ms: now,
                    seen_ms: now,
                    push: None,
                };
                inner.saved.phones.push(who.clone());
                who
            }
        };
        self.save(&inner);
        drop(inner);
        self.look_again();
        self.record(&who, "paired", &json!({}), None);
        if let Some(tell) = self.tell.get() {
            tell(&who.name);
        }
        let answer = json!({"id": who.id, "name": who.name, "key": page});
        Ok(Response::json(200, &answer).with("Set-Cookie", self.cookie(&cookie, at)))
    }

    /// One call of the protocol's, as the page makes it.
    async fn rpc(self: &Arc<Self>, who: &Paired, req: &Request) -> Result<Response, Refused> {
        #[derive(Deserialize)]
        struct Call {
            method: String,
            #[serde(default)]
            params: Value,
        }
        let Ok(Call { method, mut params }) = serde_json::from_slice(&req.body) else {
            return Err(Refused(400, "that isn't a call"));
        };
        let Some((_, does)) = MAY.iter().find(|(m, _)| *m == method) else {
            return Err(Refused(403, "a phone can't do that"));
        };
        if let Some(p) = params.as_object_mut() {
            // A program it starts gets the environment any would.
            p.remove("env");
        }
        let reply = match method.as_str() {
            m if m.starts_with("phone.") => self.call(m, params.clone()),
            m @ ("terminal.resize" | "terminal.scroll") => {
                self.on_view(who, m, params.clone()).await
            }
            m => match Client::connect(&self.socket).await {
                Ok(client) => ask(&client, m, params.clone()).await,
                Err(e) => Err((CLOSED, e.to_string())),
            },
        };
        if *does {
            let failed = reply.as_ref().err().map(|(_, m)| m.as_str());
            self.record(who, &method, &params, failed);
        }
        let answer = match reply {
            Ok(mut v) => {
                if method == "turns.list" && params["turn"].is_null() {
                    v.as_array_mut().into_iter().flatten().for_each(lighter);
                }
                json!({ "result": v })
            }
            Err((code, message)) => json!({"error": {"code": code, "message": message}}),
        };
        Ok(Response::json(200, &answer))
    }

    /// A size for a terminal the phone shows, or its wheel turned, asked for over the
    /// connection it is shown through: the size is lent to that one. A phone that is put
    /// away asks for no size, and the terminal's own is back.
    async fn on_view(&self, who: &Paired, method: &str, mut params: Value) -> Reply {
        let id = params["id"].as_str().unwrap_or("").to_string();
        let its = |v: &&Arc<View>| v.phone == who.id && v.id == id;
        let view = self.lock().views.iter().rev().find(its).cloned();
        let Some(view) = view else {
            return Err((code::NOT_FOUND, "this phone doesn't show that now".into()));
        };
        if method == "terminal.resize" {
            params["lend_to"] = json!(who.name);
        } else {
            *view.scrolled.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        }
        ask(&view.client, method, params).await
    }

    /// Every terminal now, then each change, as `events.subscribe` gives them, with what
    /// the board says of each.
    async fn events(
        self: Arc<Self>,
        who: Paired,
        cookie: &str,
        mut reader: Reader<OwnedReadHalf>,
        mut w: OwnedWriteHalf,
    ) {
        let Ok(client) = Client::connect(&self.socket).await else {
            return;
        };
        let mut notes = client.take_notes();
        let Ok(first) = client.call("events.subscribe", json!({})).await else {
            return;
        };
        let hello = json!({"method": "phone.hello", "params": {
            "id": who.id, "name": who.name, "notified": who.push.is_some(),
            "machine": machine(), "version": env!("CARGO_PKG_VERSION"), "now_ms": now_ms(),
        }});
        let opened = http::open_stream(&mut w, &[("Set-Cookie", cookie)]).await;
        if opened.is_err() || http::say(&mut w, &hello).await.is_err() {
            return;
        }
        let _open = self.opened(&who, None);
        let mut changed = self.changed.subscribe();
        let mut beat = tokio::time::interval(BEAT);
        let mut next = Some(("events.resync".to_string(), first));
        loop {
            if let Some((method, mut params)) = next.take() {
                match method.as_str() {
                    "event" => with_board(&mut params["terminal"]),
                    "events.resync" => params["terminals"]
                        .as_array_mut()
                        .into_iter()
                        .flatten()
                        .for_each(with_board),
                    _ => {}
                }
                let event = json!({"method": method, "params": params});
                if http::say(&mut w, &event).await.is_err() {
                    return;
                }
            }
            tokio::select! {
                note = notes.recv() => match note {
                    Some(n) => next = Some((n.method, n.params)),
                    None => return,
                },
                _ = changed.changed() => if !self.still_paired(&who) { return },
                _ = beat.tick() => {
                    next = Some(("phone.beat".into(), json!({"now_ms": now_ms()})));
                }
                _ = reader.closed() => return,
            }
        }
    }

    /// One terminal's lines, then what changes in them as it draws.
    async fn screen(
        self: Arc<Self>,
        who: Paired,
        Shown { id, lines, size }: Shown,
        mut reader: Reader<OwnedReadHalf>,
        mut w: OwnedWriteHalf,
    ) {
        if http::open_stream(&mut w, &[]).await.is_err() {
            return;
        }
        let gone = |why: String| json!({"method": "phone.gone", "params": {"message": why}});
        let client = match Client::connect(&self.socket).await {
            Ok(client) => client,
            Err(e) => return drop(http::say(&mut w, &gone(e.to_string())).await),
        };
        // What the program prints only says that its screen changed. It is taken as fast
        // as it comes, whatever the phone's connection does, and none of it is kept.
        let mut notes = client.take_notes();
        let (drew, ended) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        {
            let (drew, ended) = (drew.clone(), ended.clone());
            tokio::spawn(async move {
                while let Some(note) = notes.recv().await {
                    if note.method.starts_with("terminal.") {
                        drew.notify_one();
                    }
                }
                ended.notify_one();
            });
        }
        let mut asked = json!({"id": id});
        if let Some((rows, cols)) = size {
            asked["rows"] = json!(rows);
            asked["cols"] = json!(cols);
            asked["lend_to"] = json!(who.name);
        }
        if let Err(e) = client.call("terminal.attach", asked).await {
            return drop(http::say(&mut w, &gone(e.to_string())).await);
        }
        let view = Arc::new(View {
            phone: who.id.clone(),
            id: id.clone(),
            client,
            scrolled: Mutex::new(None),
        });
        let _open = self.opened(&who, Some(view.clone()));
        let mut changed = self.changed.subscribe();
        let mut beat = tokio::time::interval(BEAT);
        let (mut shown, mut looks): (Vec<String>, Value) = (Vec::new(), Value::Null);
        let mut due = Some(Instant::now());
        loop {
            tokio::select! {
                _ = async { tokio::time::sleep_until(due.unwrap()).await }, if due.is_some() => {
                    due = None;
                    let asked = json!({"id": id, "lines": lines.max(1)});
                    let mut now = match view.client.call("terminal.history", asked).await {
                        Ok(now) => now,
                        Err(e) => return drop(http::say(&mut w, &gone(e.to_string())).await),
                    };
                    let new: Vec<String> =
                        serde_json::from_value(now["lines"].take()).unwrap_or_default();
                    now.as_object_mut().map(|o| o.remove("lines"));
                    let d = screen::delta(&shown, &new);
                    if d.is_empty(shown.len()) && looks == now {
                        continue;
                    }
                    let mut event = json!({"method": "phone.screen", "params": now});
                    event["params"]["drop"] = json!(d.drop);
                    event["params"]["total"] = json!(d.total);
                    event["params"]["set"] = json!(d.set);
                    if http::say(&mut w, &event).await.is_err() {
                        return;
                    }
                    (shown, looks) = (new, now);
                    // The next one not at once: what is drawn meanwhile goes with it.
                    let every = if view.scrolls() { SCROLLED_EVERY } else { SCREEN_EVERY };
                    tokio::time::sleep(every).await;
                }
                _ = drew.notified(), if due.is_none() => {
                    let settles = if view.scrolls() { SCROLLED_SETTLES } else { SCREEN_SETTLES };
                    due = Some(Instant::now() + settles);
                }
                _ = ended.notified() => return,
                _ = changed.changed() => if !self.still_paired(&who) { return },
                _ = beat.tick() => {
                    let event = json!({"method": "phone.beat", "params": {"now_ms": now_ms()}});
                    if http::say(&mut w, &event).await.is_err() {
                        return;
                    }
                }
                _ = reader.closed() => return,
            }
        }
    }

    /// Counts a stream among `who`'s, and what it shows, until the answer is dropped.
    fn opened(self: &Arc<Self>, who: &Paired, view: Option<Arc<View>>) -> impl Drop + use<> {
        struct Open(Arc<Phone>, String, Option<Arc<View>>);
        impl Drop for Open {
            fn drop(&mut self) {
                let mut inner = self.0.lock();
                if let Some(at) = inner.open.iter().position(|id| *id == self.1) {
                    inner.open.swap_remove(at);
                }
                if let Some(view) = &self.2 {
                    inner.views.retain(|v| !Arc::ptr_eq(v, view));
                }
            }
        }
        let mut inner = self.lock();
        inner.open.push(who.id.clone());
        inner.views.extend(view.clone());
        Open(self.clone(), who.id.clone(), view)
    }

    /// Write down what a phone did, and never what it typed.
    fn record(&self, who: &Paired, method: &str, params: &Value, failed: Option<&str>) {
        let mut entry =
            json!({"at_ms": now_ms(), "phone": who.id, "name": who.name, "did": method});
        for (k, v) in params.as_object().into_iter().flatten() {
            match (k.as_str(), v.as_str()) {
                ("text" | "message" | "data", Some(words)) => {
                    entry[format!("{k}_chars")] = json!(words.chars().count());
                }
                _ => entry[k] = v.clone(),
            }
        }
        if let Some(why) = failed {
            entry["failed"] = json!(why);
        }
        let _one = self.lock();
        if std::fs::metadata(&self.log).is_ok_and(|m| m.len() > LOG_MAX) {
            let _ = std::fs::rename(&self.log, self.log.with_extension("log.old"));
        }
        let written = self
            .log
            .parent()
            .map_or(Ok(()), paths::ensure_private_dir)
            .and_then(|()| {
                crate::sys::private(std::fs::OpenOptions::new().append(true).create(true))
                    .open(&self.log)
            })
            .and_then(|mut f| writeln!(f, "{entry}"));
        if let Err(e) = written {
            eprintln!("phone: {}: {e}", self.log.display());
        }
    }

    /// The last `limit` things phones did, oldest first.
    fn logged(&self, limit: usize) -> Vec<Value> {
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let all = read(&self.log.with_extension("log.old")) + &read(&self.log);
        let entries: Vec<Value> = all
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        entries[entries.len().saturating_sub(limit)..].to_vec()
    }
}

async fn ask(client: &Client, method: &str, params: Value) -> Reply {
    // A merge or an undo runs git on the repository.
    let within = match method {
        "terminal.run" | "terminal.rm" | "terminal.merge" => 120,
        m if m.starts_with("turns.") => 120,
        _ => 15,
    };
    let asked = client.call(method, params);
    match tokio::time::timeout(Duration::from_secs(within), asked).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(match e.downcast_ref::<RpcError>() {
            Some(e) => (e.code, e.message.clone()),
            None => (CLOSED, e.to_string()),
        }),
        Err(_) => Err((CLOSED, "Odnu took too long to answer".into())),
    }
}

fn forgotten(p: &Paired, now: u64) -> bool {
    now.saturating_sub(p.seen_ms) > FORGET_AFTER_MS
}

/// The port of one of the page's addresses, as a browser takes it.
fn port_of(at: &str) -> u16 {
    let (scheme, host) = at.split_once("://").unwrap_or(("https", at));
    match host.rsplit_once(':') {
        Some((_, port)) if !port.contains(']') => port.parse().unwrap_or(0),
        _ if scheme == "http" => 80,
        _ => 443,
    }
}

/// Whether the page itself made this request. A browser names the page that makes one:
/// every POST says where it comes from, and the rest say when it is another site.
fn from_the_page(req: &Request, at: &str) -> bool {
    let site = req.header("sec-fetch-site");
    if site.is_some_and(|s| s != "same-origin") {
        return false;
    }
    match req.header("origin") {
        Some(origin) => origin.eq_ignore_ascii_case(at),
        None => req.method == "GET",
    }
}

/// An address phones can use: `https://HOST[:PORT]` and nothing after it, or plain http
/// on this machine itself.
fn address(url: &str) -> Result<String, (i64, String)> {
    let url = url.trim().trim_end_matches('/');
    let wrong = |why: &str| Err((code::PARAMS, format!("{url:?} {why}")));
    let Some((scheme, host)) = url.split_once("://") else {
        return wrong("isn't an address: it starts with https://");
    };
    let (name, port) = match host.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let named = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    if !named || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return wrong("isn't an address: a name, a port if it needs one, and nothing else");
    }
    match scheme {
        "https" => Ok(format!("https://{}", host.trim_end_matches(":443"))),
        "http" if matches!(name, "localhost" | "127.0.0.1") => Ok(url.into()),
        _ => wrong("must start with https://: a phone gives its key to whoever reads it"),
    }
}

/// A code as it was made, however it was typed: in any case, with or without its dash,
/// an O for a 0 and an I or an L for a 1.
fn plain_code(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// A name for a phone: what it calls itself, made safe to show, and no other's.
fn name_for(asked: &str, others: &[Paired]) -> String {
    let clean = visible::printed(asked.as_bytes());
    let clean: String = clean
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .take(NAME_MAX)
        .collect();
    let base = match clean.trim() {
        "" => "phone",
        name => name,
    };
    let taken = |name: &str| others.iter().any(|p| p.name == name);
    let mut name = base.to_string();
    let mut n = 2;
    while taken(&name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

/// What a card needs of a terminal, in the board's own words.
fn with_board(t: &mut Value) {
    let Ok(info) = serde_json::from_value::<TerminalInfo>(t.clone()) else {
        return;
    };
    let (words, since_ms) = board::words(&info);
    t["board"] = json!({
        "group": board::group(&info).key(),
        "words": words,
        "since_ms": since_ms,
        "agent": board::is_agent(&info),
    });
}

/// A turn in a list, without what only its own page shows: every call it made.
fn lighter(turn: &mut Value) {
    let Some(t) = turn.as_object_mut() else {
        return;
    };
    let ran = t.remove("ran").and_then(|r| r.as_array().map(Vec::len));
    let more = t.remove("ran_more").and_then(|n| n.as_u64()).unwrap_or(0);
    t.insert("ran_count".into(), json!(ran.unwrap_or(0) as u64 + more));
    for heavy in ["log", "notices"] {
        t.remove(heavy);
    }
}

/// This machine's name, without the network's part of it.
fn machine() -> String {
    let name = crate::sys::hostname().unwrap_or_default();
    match name.split('.').next().unwrap_or("") {
        "" => "this computer".into(),
        short => short.into(),
    }
}

/// `N` bytes from the operating system's random numbers, on every system: Windows has
/// no `/dev/urandom`.
fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    use ring::rand::SecureRandom;
    let mut bytes = [0u8; N];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| std::io::Error::other("the operating system gave none"))?;
    Ok(bytes)
}

fn sha256(bytes: &[u8]) -> Vec<u8> {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What Odnu keeps of a phone's key.
fn fingerprint(cookie: &str, page: &str) -> String {
    hex(&sha256(format!("{cookie}.{page}").as_bytes()))
}

/// The page's own files, in the program.
mod page {
    use super::http::Response;
    use std::borrow::Cow;
    use std::sync::OnceLock;

    pub struct File {
        path: &'static str,
        kind: &'static str,
        body: &'static [u8],
        served: OnceLock<(Cow<'static, [u8]>, String)>,
    }

    macro_rules! files {
        ($($path:literal $kind:literal $name:literal),* $(,)?) => {
            [$(File {
                path: $path,
                kind: $kind,
                body: include_bytes!(concat!("phone/page/", $name)),
                served: OnceLock::new(),
            }),*]
        };
    }

    static FILES: [File; 13] = files![
        "/" "text/html; charset=utf-8" "index.html",
        "/app.css" "text/css; charset=utf-8" "app.css",
        "/app.mjs" "text/javascript; charset=utf-8" "app.mjs",
        "/lines.mjs" "text/javascript; charset=utf-8" "lines.mjs",
        "/sw.js" "text/javascript; charset=utf-8" "sw.js",
        "/manifest.webmanifest" "application/manifest+json" "manifest.webmanifest",
        "/icon-192.png" "image/png" "icon-192.png",
        "/badge.png" "image/png" "badge.png",
        "/icon-512.png" "image/png" "icon-512.png",
        "/icon-mask.png" "image/png" "icon-mask.png",
        "/apple-touch-icon.png" "image/png" "apple-touch-icon.png",
        "/sans.woff2" "font/woff2" "sans.woff2",
        "/symbols.woff2" "font/woff2" "symbols.woff2",
    ];

    pub fn file(path: &str) -> Option<&'static File> {
        FILES.iter().find(|f| f.path == path)
    }

    impl File {
        /// The file, or that the browser has this one already.
        pub fn answer(&self, has: Option<&str>) -> Response {
            let (body, tag) = self.served.get_or_init(|| {
                let body = match self.path {
                    // The page names the Odnu it came with: one a phone kept can tell
                    // that it is from before an update.
                    "/" => String::from_utf8_lossy(self.body)
                        .replace("ODNU_VERSION", env!("CARGO_PKG_VERSION"))
                        .into_bytes()
                        .into(),
                    _ => Cow::Borrowed(self.body),
                };
                let sum = super::hex(&super::sha256(&body)[..8]);
                (body, format!("\"{sum}\""))
            });
            // A proxy may mark a tag weak (`W/`); the file is the same.
            let r = match has.is_some_and(|h| h.contains(tag.as_str())) {
                true => Response::new(304, self.kind, ""),
                false => Response::new(200, self.kind, &body[..]),
            };
            r.with("ETag", tag.clone())
                .with("Cache-Control", "no-cache".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(id: &str, name: &str) -> Paired {
        Paired {
            id: id.into(),
            name: name.into(),
            key: fingerprint(id, name),
            paired_ms: 1,
            seen_ms: now_ms(),
            push: None,
        }
    }

    #[test]
    fn each_of_the_pages_addresses_has_its_port() {
        assert_eq!(port_of("https://box.tail1234.ts.net"), 443);
        assert_eq!(port_of("https://box.tail1234.ts.net:8443"), 8443);
        assert_eq!(port_of("http://localhost:7501"), 7501);
        assert_eq!(port_of("http://127.0.0.1:7502"), 7502);
        assert_eq!(port_of("http://box"), 80);
        assert_eq!(port_of("http://[::1]:7501"), 7501);
        assert_eq!(port_of("https://[::1]"), 443);
    }

    #[test]
    fn a_code_is_read_however_it_was_typed() {
        for typed in ["K7QM2XVF", "k7qm-2xvf", " K7QM 2XVF ", "k7qm–2xvf"] {
            assert_eq!(plain_code(typed), "K7QM2XVF", "{typed:?}");
        }
        assert_eq!(plain_code("oO0-iIlL1"), "00011111");
        // Every letter a code is made of reads as itself.
        let all = std::str::from_utf8(CODE_LETTERS).unwrap();
        assert_eq!(plain_code(all), all);
        assert_eq!(plain_code(&all.to_lowercase()), all);
    }

    #[test]
    fn a_phones_name_is_safe_to_show_and_its_own() {
        let others = [phone("p1", "Redmi"), phone("p2", "Redmi 2")];
        assert_eq!(name_for("Redmi", &others), "Redmi 3");
        assert_eq!(name_for("  My\nphone\t ", &others), "My phone");
        assert_eq!(name_for("", &others), "phone");
        assert_eq!(name_for("\x1b[31mred\x1b[0m\x07", &others), "red");
        assert!(!name_for("a\u{202e}b", &others).contains('\u{202e}'));
        assert_eq!(
            name_for(&"n".repeat(500), &others).chars().count(),
            NAME_MAX
        );
    }

    #[test]
    fn an_address_for_phones_is_https_and_nothing_but_a_host() {
        let ok = |url: &str| address(url).unwrap();
        assert_eq!(ok("https://box.tail1.ts.net"), "https://box.tail1.ts.net");
        assert_eq!(
            ok(" https://box.tail1.ts.net/ "),
            "https://box.tail1.ts.net"
        );
        assert_eq!(ok("https://box.ts.net:443"), "https://box.ts.net");
        assert_eq!(ok("https://box.ts.net:8443"), "https://box.ts.net:8443");
        assert_eq!(ok("http://localhost:7501"), "http://localhost:7501");
        for url in [
            "box.ts.net",
            "http://box.ts.net",
            "http://localhost.evil.com",
            "https://user@box.ts.net",
            "https://box.ts.net/odnu",
            "https://box.ts.net?x",
            "https://box.ts.net:port",
            "https://",
            "javascript://box",
            "https://bo x",
        ] {
            assert!(address(url).is_err(), "{url}");
        }
    }

    #[test]
    fn only_the_page_itself_may_ask() {
        let ask = |head: &str| {
            let bytes = format!("{head}\r\n\r\n").into_bytes();
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            let req = rt.block_on(async { Reader::new(&bytes[..]).next().await });
            from_the_page(&req.unwrap().unwrap(), "https://box.ts.net")
        };
        let post = "POST /rpc HTTP/1.1\r\nHost: box.ts.net";
        let get = "GET /events HTTP/1.1\r\nHost: box.ts.net";
        assert!(ask(&format!("{post}\r\nOrigin: https://box.ts.net")));
        assert!(ask(&format!(
            "{post}\r\nOrigin: https://BOX.ts.net\r\nSec-Fetch-Site: same-origin"
        )));
        assert!(!ask(post), "a page's POST always says where it comes from");
        for from in [
            "http://box.ts.net",
            "https://evil.com",
            "https://box.ts.net.evil.com",
            "https://evilbox.ts.net",
            "https://box.ts.net:8443",
            "null",
            "",
        ] {
            assert!(!ask(&format!("{post}\r\nOrigin: {from}")), "{from:?}");
            assert!(!ask(&format!("{get}\r\nOrigin: {from}")), "{from:?}");
        }
        assert!(ask(get), "a browser leaves it out of a GET of its own");
        assert!(ask(&format!("{get}\r\nSec-Fetch-Site: same-origin")));
        for site in ["cross-site", "same-site", "none"] {
            assert!(!ask(&format!("{get}\r\nSec-Fetch-Site: {site}")), "{site}");
        }
    }

    #[test]
    fn a_phone_in_a_drawer_is_forgotten() {
        let mut p = phone("p1", "Old");
        let now = now_ms();
        assert!(!forgotten(&p, now));
        p.seen_ms = now - FORGET_AFTER_MS - 1;
        assert!(forgotten(&p, now));
        p.seen_ms = now + 5_000;
        assert!(!forgotten(&p, now), "a clock set back forgets no one");
    }

    /// A code after its ten minutes, and a phone after its ninety days, open nothing.
    #[test]
    fn what_has_run_out_lets_nobody_in() {
        let dir = std::env::temp_dir().join(format!("odnu-phone-{}", std::process::id()));
        let phone_of = Phone::load(Path::new("none"), "x", &dir);
        let at = "http://localhost:7501";
        let ask = |head: &str, body: &str| {
            let text = format!(
                "POST /pair HTTP/1.1\r\n{head}Content-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let rt = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            let req = rt.block_on(async { Reader::new(text.as_bytes()).next().await });
            req.unwrap().unwrap()
        };
        let give = |until_ms: u64| {
            phone_of.lock().code = Some(Code {
                code: "K7QM2XVF".into(),
                until_ms,
                tries: CODE_TRIES,
            });
        };
        let body = r#"{"code": "k7qm-2xvf", "name": "Mine"}"#;
        give(now_ms() - 1);
        let late = phone_of.pair(&ask("", body), at).unwrap_err();
        assert!(late.1.contains("no code to match now"), "{late:?}");
        assert_eq!(phone_of.status()["phones"], json!([]));
        give(now_ms() + 60_000);
        phone_of.pair(&ask("", body), at).unwrap();
        let key = phone_of.lock().saved.phones[0].key.clone();
        assert_eq!(phone_of.known(&key).unwrap().name, "Mine");
        // Ninety days in a drawer: out, off the list, and its place kept by nobody.
        phone_of.lock().saved.phones[0].seen_ms = now_ms() - FORGET_AFTER_MS - 1;
        assert!(phone_of.known(&key).is_none());
        assert_eq!(phone_of.status()["phones"], json!([]));
        give(now_ms() + 60_000);
        phone_of.pair(&ask("", body), at).unwrap();
        let inner = phone_of.lock();
        assert_eq!(inner.saved.phones.len(), 1);
        assert_eq!(
            (
                &inner.saved.phones[0].id[..],
                &inner.saved.phones[0].name[..]
            ),
            ("p2", "Mine")
        );
        drop(inner);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_turn_in_a_list_leaves_its_calls_out_and_counts_them() {
        let mut t = json!({"turn": 2, "ran": [{"tool": "Bash"}, {"tool": "Edit"}], "ran_more": 3,
                           "log": "/x", "notices": [], "notes": [{"by": "you"}]});
        lighter(&mut t);
        assert_eq!(
            t,
            json!({"turn": 2, "ran_count": 5, "notes": [{"by": "you"}]})
        );
        let mut none = json!({"turn": 1});
        lighter(&mut none);
        assert_eq!(none, json!({"turn": 1, "ran_count": 0}));
    }

    #[test]
    fn the_page_asks_only_for_what_a_phone_may_do_and_nothing_goes_unused() {
        let page = include_str!("phone/page/app.mjs");
        let calls = regex_lite::Regex::new(r#"call\("([a-z_.]+)""#).unwrap();
        let mut asked: Vec<&str> = calls
            .captures_iter(page)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        asked.sort_unstable();
        asked.dedup();
        let mut may: Vec<&str> = MAY.iter().map(|(m, _)| *m).collect();
        may.sort_unstable();
        assert_eq!(asked, may);
        let known: Vec<&str> = crate::proto::METHODS.iter().map(|(m, _)| *m).collect();
        assert!(may.iter().all(|m| known.contains(m)), "{may:?}");
    }

    #[test]
    fn what_a_terminal_says_is_never_put_on_the_page_as_html() {
        for (name, page) in [
            ("app.mjs", include_str!("phone/page/app.mjs")),
            ("lines.mjs", include_str!("phone/page/lines.mjs")),
        ] {
            for way in [
                "innerHTML",
                "outerHTML",
                "insertAdjacentHTML",
                "document.write",
                "DOMParser",
                "createContextualFragment",
                "eval(",
                "new Function",
                "setAttribute(\"style\"",
            ] {
                assert!(!page.contains(way), "{way} in {name}");
            }
        }
        // Nothing the policy would refuse, which a browser only says in its console.
        let html = include_str!("phone/page/index.html");
        assert!(!html.contains("style="), "{html}");
        assert!(!html.contains("<style"), "{html}");
        assert!(!html.contains("<script>"), "{html}");
        assert!(
            !html.contains("http://") && !html.contains("https://"),
            "{html}"
        );
    }

    #[test]
    fn every_file_the_page_names_is_served() {
        let shell = include_str!("phone/page/sw.js");
        let html = include_str!("phone/page/index.html");
        let manifest = include_str!("phone/page/manifest.webmanifest");
        let css = include_str!("phone/page/app.css");
        let named = regex_lite::Regex::new(r#"["(](/[a-z0-9.-]*)[")]"#).unwrap();
        for text in [shell, html, manifest, css] {
            for c in named.captures_iter(text) {
                let path = c.get(1).unwrap().as_str();
                assert!(page::file(path).is_some(), "{path}");
            }
        }
        let first = page::file("/app.mjs").unwrap().answer(None);
        assert_eq!(first.status, 200);
        assert!(page::file("/etc/passwd").is_none());
        assert!(html.contains(r#"<meta name="odnu" content="ODNU_VERSION">"#));
    }
}
