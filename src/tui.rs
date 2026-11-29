//! The TUI — one client of the public API like any other. A sidebar shows every
//! terminal with its reported status (or inferred activity, marked as such) and
//! what needs you; the selected terminal is drawn from its own screen model.
//! Keys: Ctrl-b then c new · n/p next/prev · 1-9 pick · a attention · x kill ·
//! r restart · s sidebar · v review · d detach · Ctrl-b sends Ctrl-b.
//!
//! Review mode (Ctrl-b v, or `corral review`) lists every finished agent turn
//! that changed files, across all terminals, with its diff: y keeps it, u undoes
//! it (U even over edits made since; a backup snapshot is kept), o opens its
//! terminal, q goes back.

use crate::client::{Client, Note};
use crate::proto::{Event, TerminalInfo, TurnInfo};
use anyhow::{Result, anyhow};
use base64::Engine;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::{Frame, Terminal};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU16;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;

pub struct Options {
    /// Start in the review queue.
    pub review: bool,
    pub focus: Option<String>,
    pub sidebar: bool,
    /// `corral run`: leave when the program exits, with its exit code.
    pub exit_with_program: bool,
    /// The server is on this machine (not --via): new shells get our env and cwd.
    pub local: bool,
}

const PREFIX: u8 = 0x02; // Ctrl-b
const SIDEBAR_W: u16 = 30;
const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn nz(v: u64) -> NonZeroU16 {
    NonZeroU16::new((v as u16).max(1)).unwrap()
}

struct View {
    id: String,
    parser: vt100::Parser,
}

enum Flow {
    Continue,
    Quit(i32),
}

/// The review queue: unreviewed turns and the diff of the selected one.
struct ReviewView {
    items: Vec<TurnInfo>,
    sel: usize,
    /// Which (terminal, turn) `lines` shows.
    shown: Option<(String, u32)>,
    lines: Vec<String>,
    scroll: usize,
}

struct Ui {
    review: Option<ReviewView>,
    client: Client,
    terms: Vec<TerminalInfo>,
    selected: Option<String>,
    view: Option<View>,
    sidebar: bool,
    exit_with_program: bool,
    local: bool,
    flash: Option<(String, Instant, Duration)>,
    /// The last desktop notification shown per terminal (its `at_ms`), so each shows once.
    notices_shown: HashMap<String, u64>,
    spin: usize,
    width: u16,
    height: u16,
}

struct Layout {
    sidebar: Option<Rect>,
    header: Option<Rect>,
    pane: Rect,
    footer: Rect,
}

/// Restores the real terminal however we leave (including panics).
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = crossterm::execute!(
            std::io::stdout(),
            crossterm::terminal::LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// The strings in a JSON array; nothing for anything else.
fn strings(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn sort_key(id: &str) -> u64 {
    id.trim_start_matches('t').parse().unwrap_or(u64::MAX)
}

fn label_of(t: &TerminalInfo) -> (&'static str, Color) {
    match t.summary.as_str() {
        "blocked" => ("◆", Color::Yellow),
        "error" => ("✗", Color::Red),
        "done" => ("✓", Color::Green),
        "working" => ("●", Color::Cyan),
        "idle" => ("○", Color::Gray),
        "active" => ("~", Color::Blue),
        "restarting" => ("↻", Color::Magenta),
        "exited" if t.attention.is_some() => ("■", Color::Red),
        "exited" => ("■", Color::DarkGray),
        _ => ("·", Color::DarkGray),
    }
}

fn detail(t: &TerminalInfo) -> String {
    if let Some(a) = &t.attention {
        return match &a.msg {
            Some(m) => format!("{}: {m}", a.reason),
            None => a.reason.clone(),
        };
    }
    if let Some(m) = t.top_record().and_then(|r| r.msg.clone()) {
        return m;
    }
    let prog = t
        .argv
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
        .unwrap_or_default();
    if !t.reported && t.life == "running" {
        format!("{} (inferred) · {prog}", t.summary)
    } else {
        format!("{} · {prog}", t.summary)
    }
}

fn conv(c: vt100::Color) -> Color {
    match c {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

fn draw_screen(buf: &mut Buffer, area: Rect, screen: &vt100::Screen) {
    let (rows, cols) = screen.size();
    for row in 0..area.height.min(rows.get()) {
        for col in 0..area.width.min(cols.get()) {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }
            let mut style = Style::default()
                .fg(conv(cell.fgcolor()))
                .bg(conv(cell.bgcolor()));
            if cell.bold() {
                style = style.add_modifier(Modifier::BOLD);
            }
            if cell.dim() {
                style = style.add_modifier(Modifier::DIM);
            }
            if cell.italic() {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if cell.underline() {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            if cell.inverse() {
                style = style.add_modifier(Modifier::REVERSED);
            }
            let (x, y) = (area.x + col, area.y + row);
            let room = (area.x + area.width - x) as usize;
            let symbol = if cell.has_contents() {
                cell.contents()
            } else {
                " "
            };
            if cell.is_wide() && room < 2 {
                buf.set_stringn(x, y, " ", 1, style);
            } else {
                buf.set_stringn(x, y, symbol, room, style);
            }
        }
    }
}

fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    for y in area.y..area.y + area.height {
        buf.set_stringn(
            area.x,
            y,
            " ".repeat(area.width as usize),
            area.width as usize,
            style,
        );
    }
}

impl Ui {
    fn layout(&self) -> Layout {
        let (w, h) = (self.width, self.height.max(3));
        let footer = Rect {
            x: 0,
            y: h - 1,
            width: w,
            height: 1,
        };
        if self.sidebar && w >= 60 {
            let main_x = SIDEBAR_W + 1;
            let main_w = w - main_x;
            Layout {
                sidebar: Some(Rect {
                    x: 0,
                    y: 0,
                    width: SIDEBAR_W,
                    height: h - 1,
                }),
                header: Some(Rect {
                    x: main_x,
                    y: 0,
                    width: main_w,
                    height: 1,
                }),
                pane: Rect {
                    x: main_x,
                    y: 1,
                    width: main_w,
                    height: h - 2,
                },
                footer,
            }
        } else {
            Layout {
                sidebar: None,
                header: None,
                pane: Rect {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h - 1,
                },
                footer,
            }
        }
    }

    fn pane_size(&self) -> (u16, u16) {
        let p = self.layout().pane;
        (p.height.max(2), p.width.max(2))
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), Instant::now(), Duration::from_secs(4)));
    }

    /// A program's desktop notification (OSC 777, e.g. Termaxa refusing a command):
    /// the terminal shows nothing of it, so the footer says it, once, for longer.
    fn flash_notice(&mut self, t: &TerminalInfo) {
        let Some(n) = &t.notice else { return };
        if self.notices_shown.get(&t.id) == Some(&n.at_ms) {
            return;
        }
        self.notices_shown.insert(t.id.clone(), n.at_ms);
        let msg = format!("⚠ {} {} · {}", t.name, t.id, n.text());
        self.flash = Some((msg, Instant::now(), Duration::from_secs(12)));
    }

    fn current(&self) -> Option<&TerminalInfo> {
        let id = self.selected.as_ref()?;
        self.terms.iter().find(|t| &t.id == id)
    }

    fn upsert(&mut self, t: TerminalInfo) {
        match self.terms.iter_mut().find(|x| x.id == t.id) {
            Some(slot) => *slot = t,
            None => {
                self.terms.push(t);
                self.terms.sort_by_key(|t| sort_key(&t.id));
            }
        }
    }

    async fn select(&mut self, id: String) -> Result<()> {
        // Picking the terminal you're already on attaches nothing new, but it still
        // counts as looking at it: Ctrl-b a clears a refusal on the terminal you're on.
        if self.view.as_ref().is_none_or(|v| v.id != id) {
            self.attach(&id).await?;
        }
        self.selected = Some(id.clone());
        if let Some(t) = self.terms.iter().find(|t| t.id == id).cloned()
            && t.attention.as_ref().is_some_and(|a| a.reason == "notice")
        {
            self.notices_shown.remove(&t.id);
            self.flash_notice(&t);
        }
        if let Ok(v) = self.client.call("terminal.ack", json!({"id": id})).await
            && let Ok(t) = serde_json::from_value::<TerminalInfo>(v)
        {
            self.upsert(t);
        }
        Ok(())
    }

    async fn attach(&mut self, id: &str) -> Result<()> {
        if let Some(v) = &self.view {
            let _ = self
                .client
                .call("terminal.detach", json!({"id": v.id}))
                .await;
        }
        let (rows, cols) = self.pane_size();
        let r = self
            .client
            .call(
                "terminal.attach",
                json!({"id": id, "rows": rows, "cols": cols}),
            )
            .await?;
        let mut parser = vt100::Parser::new(
            nz(r["rows"].as_u64().unwrap_or(24)),
            nz(r["cols"].as_u64().unwrap_or(80)),
            0,
        );
        parser.process(
            &b64()
                .decode(r["snapshot"].as_str().unwrap_or(""))
                .unwrap_or_default(),
        );
        self.view = Some(View {
            id: id.to_string(),
            parser,
        });
        Ok(())
    }

    async fn new_shell(&mut self) -> Result<()> {
        let (rows, cols) = self.pane_size();
        // New shells start where the current one is. Only a local server gets our env;
        // over --via the server is another machine and uses its own login env.
        let params = if self.local {
            let cwd = self
                .current()
                .map(|t| t.cwd.clone())
                .filter(|c| std::path::Path::new(c).is_dir())
                .or_else(|| {
                    std::env::current_dir()
                        .ok()
                        .map(|d| d.display().to_string())
                });
            json!({"cwd": cwd, "env": std::env::vars().collect::<BTreeMap<_, _>>(), "rows": rows, "cols": cols,
                   "parent": std::env::var("CORRAL_TERMINAL_ID").ok()})
        } else {
            json!({"cwd": self.current().map(|t| t.cwd.clone()), "rows": rows, "cols": cols})
        };
        let v = self.client.call("terminal.run", params).await?;
        let t: TerminalInfo = serde_json::from_value(v)?;
        let id = t.id.clone();
        self.upsert(t);
        self.select(id).await
    }

    async fn cycle(&mut self, delta: isize) -> Result<()> {
        if self.terms.is_empty() {
            return Ok(());
        }
        let n = self.terms.len() as isize;
        let at = self
            .selected
            .as_ref()
            .and_then(|s| self.terms.iter().position(|t| &t.id == s))
            .unwrap_or(0) as isize;
        let next = self.terms[((at + delta).rem_euclid(n)) as usize].id.clone();
        self.select(next).await
    }

    async fn next_attention(&mut self) -> Result<()> {
        let at = self
            .selected
            .as_ref()
            .and_then(|s| self.terms.iter().position(|t| &t.id == s))
            .unwrap_or(0);
        let n = self.terms.len();
        let next = (1..=n)
            .map(|i| &self.terms[(at + i) % n])
            .find(|t| t.attention.is_some())
            .map(|t| t.id.clone());
        match next {
            Some(id) => self.select(id).await,
            None => {
                self.flash("nothing needs you");
                Ok(())
            }
        }
    }

    async fn kill_or_remove(&mut self) -> Result<()> {
        let Some(t) = self.current().cloned() else {
            return Ok(());
        };
        if t.life == "running" || t.life == "restarting" {
            self.client
                .call("terminal.kill", json!({"id": t.id}))
                .await?;
            self.flash(format!("ending {} ({})", t.name, t.id));
        } else {
            self.client.call("terminal.rm", json!({"id": t.id})).await?;
            self.terms.retain(|x| x.id != t.id);
            self.view = None;
            self.selected = None;
            if let Some(first) = self.terms.first().map(|x| x.id.clone()) {
                self.select(first).await?;
            }
        }
        Ok(())
    }

    async fn send_input(&mut self, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let data = b64().encode(&*bytes);
        bytes.clear();
        let Some(t) = self.current() else { return };
        if t.life != "running" {
            self.flash("not running: Ctrl-b r restarts, Ctrl-b x removes");
            return;
        }
        let id = t.id.clone();
        let notice = t.attention.as_ref().is_some_and(|a| a.reason == "notice");
        if let Err(e) = self
            .client
            .call("terminal.send", json!({"id": id, "data": data}))
            .await
        {
            self.flash(format!("{e}"));
        }
        // A notice on the terminal you're on waits until you look: typing into it is looking.
        if notice {
            let _ = self.client.call("terminal.ack", json!({"id": id})).await;
        }
    }

    async fn resize_view(&mut self) {
        let (rows, cols) = self.pane_size();
        if let Some(v) = &self.view {
            let id = v.id.clone();
            let _ = self
                .client
                .call(
                    "terminal.resize",
                    json!({"id": id, "rows": rows, "cols": cols}),
                )
                .await;
        }
    }

    async fn on_keys(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<Flow> {
        if self.review.is_some() {
            return self.on_review_keys(bytes, prefix).await;
        }
        let mut pass = Vec::new();
        for (idx, &b) in bytes.iter().enumerate() {
            if !*prefix {
                if b == PREFIX {
                    *prefix = true;
                } else {
                    pass.push(b);
                }
                continue;
            }
            *prefix = false;
            self.send_input(&mut pass).await;
            let result = match b {
                b'd' => return Ok(Flow::Quit(0)),
                b'c' => self.new_shell().await,
                b'n' | b'j' => self.cycle(1).await,
                b'p' | b'k' => self.cycle(-1).await,
                b'a' => self.next_attention().await,
                b'v' => {
                    self.open_review().await?;
                    // Whatever followed in this read belongs to the review keys.
                    return self.on_review_keys(&bytes[idx + 1..], prefix).await;
                }
                b'x' => self.kill_or_remove().await,
                b'r' => match self.current().map(|t| t.id.clone()) {
                    Some(id) => self
                        .client
                        .call("terminal.restart", json!({"id": id}))
                        .await
                        .map(|_| ()),
                    None => Ok(()),
                },
                b's' => {
                    self.sidebar = !self.sidebar;
                    self.resize_view().await;
                    Ok(())
                }
                b'1'..=b'9' => match self.terms.get((b - b'1') as usize).map(|t| t.id.clone()) {
                    Some(id) => self.select(id).await,
                    None => Ok(()),
                },
                PREFIX => {
                    pass.push(PREFIX);
                    Ok(())
                }
                _ => {
                    self.flash("Ctrl-b then: c new · n/p switch · a attention · x kill · r restart · s sidebar · d detach");
                    Ok(())
                }
            };
            if let Err(e) = result {
                self.flash(format!("{e:#}"));
            }
        }
        self.send_input(&mut pass).await;
        Ok(Flow::Continue)
    }

    async fn on_note(&mut self, note: Note) -> Result<Flow> {
        let p = &note.params;
        let is_view = |v: &Option<View>| {
            v.as_ref()
                .is_some_and(|v| p["id"].as_str() == Some(v.id.as_str()))
        };
        match note.method.as_str() {
            "terminal.output" if is_view(&self.view) => {
                let data = b64()
                    .decode(p["data"].as_str().unwrap_or(""))
                    .unwrap_or_default();
                if let Some(v) = &mut self.view {
                    v.parser.process(&data);
                }
            }
            "terminal.snapshot" if is_view(&self.view) => {
                let mut parser = vt100::Parser::new(
                    nz(p["rows"].as_u64().unwrap_or(24)),
                    nz(p["cols"].as_u64().unwrap_or(80)),
                    0,
                );
                parser.process(
                    &b64()
                        .decode(p["snapshot"].as_str().unwrap_or(""))
                        .unwrap_or_default(),
                );
                if let Some(v) = &mut self.view {
                    v.parser = parser;
                }
            }
            "event" => {
                let ev: Event = serde_json::from_value(p.clone())?;
                let id = ev.terminal.id.clone();
                let mine = self.selected.as_deref() == Some(id.as_str());
                if ev.kind == "removed" {
                    self.terms.retain(|t| t.id != id);
                    if mine {
                        self.view = None;
                        self.selected = None;
                        if self.exit_with_program {
                            return Ok(Flow::Quit(0));
                        }
                        if let Some(first) = self.terms.first().map(|t| t.id.clone()) {
                            self.select(first).await?;
                        }
                    }
                    return Ok(Flow::Continue);
                }
                let exited = ev.terminal.life == "exited";
                let code = ev
                    .terminal
                    .exit_code
                    .unwrap_or(if ev.terminal.exit_signal.is_some() {
                        128
                    } else {
                        0
                    });
                let turns_changed = ev.changes.iter().any(|c| c == "turns");
                let looked_at = ev
                    .terminal
                    .attention
                    .as_ref()
                    .is_some_and(|a| a.reason == "bell" || a.reason == "done");
                if ev.changes.iter().any(|c| c == "notice") {
                    self.flash_notice(&ev.terminal);
                }
                self.upsert(ev.terminal);
                if mine && exited && self.exit_with_program {
                    return Ok(Flow::Quit(code));
                }
                if mine && looked_at {
                    // You're looking at it; that's what ack means.
                    let _ = self.client.call("terminal.ack", json!({"id": id})).await;
                }
                if turns_changed && self.review.is_some() {
                    self.refresh_review().await?;
                }
            }
            "events.resync" => {
                self.terms = serde_json::from_value(p["terminals"].clone()).unwrap_or_default();
                self.terms.sort_by_key(|t| sort_key(&t.id));
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }

    async fn open_review(&mut self) -> Result<()> {
        self.review = Some(ReviewView {
            items: Vec::new(),
            sel: 0,
            shown: None,
            lines: Vec::new(),
            scroll: 0,
        });
        self.refresh_review().await
    }

    async fn refresh_review(&mut self) -> Result<()> {
        let v = self
            .client
            .call("turns.list", json!({"unreviewed": true}))
            .await?;
        let items: Vec<TurnInfo> = serde_json::from_value(v)?;
        let Some(r) = self.review.as_mut() else {
            return Ok(());
        };
        let keep = r.items.get(r.sel).map(|t| (t.terminal.clone(), t.turn));
        r.items = items;
        r.sel = keep
            .and_then(|k| {
                r.items
                    .iter()
                    .position(|t| (t.terminal.clone(), t.turn) == k)
            })
            .unwrap_or_else(|| r.sel.min(r.items.len().saturating_sub(1)));
        self.load_diff().await
    }

    async fn load_diff(&mut self) -> Result<()> {
        let Some(r) = self.review.as_ref() else {
            return Ok(());
        };
        let Some(t) = r.items.get(r.sel).cloned() else {
            if let Some(r) = self.review.as_mut() {
                r.lines.clear();
                r.shown = None;
            }
            return Ok(());
        };
        let key = (t.terminal.clone(), t.turn);
        if r.shown.as_ref() == Some(&key) {
            return Ok(());
        }
        let diff = self
            .client
            .call("turns.diff", json!({"id": t.terminal, "turn": t.turn}))
            .await;
        let mut lines = Vec::new();
        match t.input.lines().find(|l| !l.trim().is_empty()) {
            Some(first) => lines.push(format!("› {first}")),
            None if t.inferred => lines.push(
                "› (nothing typed: Up, then Enter, sent a prompt from history or picked from a menu)"
                    .into(),
            ),
            None => lines.push("› (no prompt: the agent started this turn on its own)".into()),
        }
        for n in &t.notices {
            lines.push(format!("⚠ {}", n.text()));
        }
        if let Some(m) = &t.end_msg {
            lines.push(format!("{} · {m}", t.end_state.clone().unwrap_or_default()));
        }
        // What the agent ran. Reads and searches are only counted, unless they failed.
        if !t.ran.is_empty() {
            let more = match t.ran_more {
                0 => String::new(),
                n => format!(" · {n} more"),
            };
            lines.push(format!("ran {}{more}", crate::proto::ran_summary(&t.ran)));
            let looked = |r: &&crate::proto::RanInfo| {
                matches!(r.tool.as_str(), "Read" | "NotebookRead" | "Grep" | "Glob")
                    && r.ok != Some(false)
            };
            for r in t.ran.iter().filter(|r| !looked(r)) {
                lines.push(format!("  {}", r.line()));
                if let Some(e) = &r.error {
                    lines.push(format!("    → {e}"));
                }
            }
        }
        for line in t.shared_lines() {
            lines.push(format!("⚠ {line}"));
        }
        if t.gap {
            lines.push("· files changed before this turn started are not counted".into());
        }
        if t.inferred {
            lines.push(
                "~ inferred: this program reports no status, so the turn ran from your Enter until its output stopped"
                    .into(),
            );
        }
        lines.push(String::new());
        match diff {
            Ok(v) => lines.extend(
                v["diff"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .map(|l| l.replace('\t', "    ")),
            ),
            Err(e) => lines.push(format!("(no diff: {e})")),
        }
        if let Some(r) = self.review.as_mut() {
            r.lines = lines;
            r.shown = Some(key);
            r.scroll = 0;
        }
        Ok(())
    }

    async fn move_review(&mut self, delta: isize) -> Result<()> {
        if let Some(r) = self.review.as_mut() {
            if r.items.is_empty() {
                return Ok(());
            }
            r.sel = (r.sel as isize + delta).clamp(0, r.items.len() as isize - 1) as usize;
        }
        self.load_diff().await
    }

    fn scroll_review(&mut self, delta: isize) {
        if let Some(r) = self.review.as_mut() {
            let max = r.lines.len().saturating_sub(1) as isize;
            r.scroll = (r.scroll as isize + delta).clamp(0, max.max(0)) as usize;
        }
    }

    async fn review_action(&mut self, action: &str, force: bool) -> Result<()> {
        let Some(t) = self
            .review
            .as_ref()
            .and_then(|r| r.items.get(r.sel).cloned())
        else {
            return Ok(());
        };
        let res = self
            .client
            .call(
                "turns.review",
                json!({"id": t.terminal, "turn": t.turn, "action": action, "force": force}),
            )
            .await;
        match res {
            Ok(v) if v["applied"].as_bool() == Some(true) => {
                let backup: String = v["backup"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(10)
                    .collect();
                let left = strings(&v["left"]);
                self.flash(match action {
                    "keep" => format!("kept {} turn {}", t.name, t.turn),
                    _ if !left.is_empty() => format!(
                        "undid {} turn {} · left another agent's {} · backup {backup}",
                        t.name,
                        t.turn,
                        left.join(", ")
                    ),
                    _ => format!("undid {} turn {} · backup {backup}", t.name, t.turn),
                });
                if let Some(r) = self.review.as_mut() {
                    r.items
                        .retain(|x| !(x.terminal == t.terminal && x.turn == t.turn));
                    r.sel = r.sel.min(r.items.len().saturating_sub(1));
                    r.shown = None;
                }
                self.load_diff().await?;
            }
            Ok(v) if !strings(&v["shared"]).is_empty() => {
                self.flash(format!(
                    "another agent wrote these too: {} · U undoes anyway (what it wrote goes to a backup)",
                    strings(&v["shared"]).join(", ")
                ));
            }
            Ok(v) => {
                self.flash(format!(
                    "edited since the turn: {} · U undoes anyway (your edits go to a backup)",
                    strings(&v["conflicts"]).join(", ")
                ));
            }
            Err(e) => self.flash(format!("{e}")),
        }
        Ok(())
    }

    async fn on_review_keys(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<Flow> {
        let page = self.height.saturating_sub(4).max(1) as isize;
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if *prefix {
                *prefix = false;
                i += 1;
                match b {
                    b'd' => return Ok(Flow::Quit(0)),
                    b'v' => self.review = None,
                    _ => {}
                }
                continue;
            }
            // Arrows and page keys arrive as escape sequences; a lone ESC goes back.
            let key: Vec<u8> = if b == 0x1b && bytes.get(i + 1) == Some(&b'[') {
                let end = (i + 2..bytes.len())
                    .find(|&j| (0x40..=0x7e).contains(&bytes[j]))
                    .unwrap_or(bytes.len() - 1);
                let seq = bytes[i..=end].to_vec();
                i = end + 1;
                seq
            } else {
                i += 1;
                vec![b]
            };
            match key.as_slice() {
                [PREFIX] => *prefix = true,
                b"q" | b"\x1b" => {
                    self.review = None;
                    return Ok(Flow::Continue);
                }
                b"j" | b"\x1b[B" => self.move_review(1).await?,
                b"k" | b"\x1b[A" => self.move_review(-1).await?,
                b"J" | b" " | b"\x1b[6~" => self.scroll_review(page),
                b"K" | b"b" | b"\x1b[5~" => self.scroll_review(-page),
                b"y" => self.review_action("keep", false).await?,
                b"u" => self.review_action("undo", false).await?,
                b"U" => self.review_action("undo", true).await?,
                b"r" => self.refresh_review().await?,
                b"o" | b"\r" => {
                    let target = self.review.as_ref().and_then(|r| r.items.get(r.sel)).map(|t| t.terminal.clone());
                    if let Some(id) = target {
                        if let Ok(v) = self.client.call("terminal.get", json!({"id": id})).await
                            && serde_json::from_value::<TerminalInfo>(v).is_ok_and(|t| t.restored)
                        {
                            self.flash("that turn is from an earlier run, restored from the ledger: there is no terminal to open");
                            return Ok(Flow::Continue);
                        }
                        self.review = None;
                        self.select(id).await?;
                        return Ok(Flow::Continue);
                    }
                }
                _ => self.flash("review: y keep · u undo · U undo anyway · j/k move · J/K scroll · o open · q back"),
            }
        }
        Ok(Flow::Continue)
    }

    fn draw_review(&self, buf: &mut Buffer, area: Rect) {
        let Some(r) = &self.review else { return };
        let (w, h) = (area.width, area.height.max(3));
        let dim = Style::default().fg(Color::DarkGray);
        let head = Style::default().bg(Color::Indexed(235));
        fill(
            buf,
            Rect {
                x: 0,
                y: 0,
                width: w,
                height: 1,
            },
            head,
        );
        let n = r.items.len();
        let title = format!(
            " Review · {n} turn{} waiting",
            if n == 1 { "" } else { "s" }
        );
        buf.set_stringn(0, 0, &title, w as usize, head.add_modifier(Modifier::BOLD));
        if r.items.is_empty() {
            let msg = "Nothing to review. Finished agent turns that change files show up here. q goes back.";
            buf.set_stringn(2, 2, msg, w.saturating_sub(2) as usize, dim);
            return;
        }
        let list_w = (w / 3).clamp(24, 46).min(w.saturating_sub(20));
        let body_h = h.saturating_sub(2);
        let visible = (body_h / 2).max(1) as usize;
        let first = r.sel.saturating_sub(visible - 1);
        for (row, (i, t)) in r
            .items
            .iter()
            .enumerate()
            .skip(first)
            .take(visible)
            .enumerate()
        {
            let y = 1 + row as u16 * 2;
            let selected = i == r.sel;
            let base = if selected {
                Style::default().bg(Color::Indexed(236))
            } else {
                Style::default()
            };
            fill(
                buf,
                Rect {
                    x: 0,
                    y,
                    width: list_w,
                    height: 2,
                },
                base,
            );
            buf.set_stringn(
                0,
                y,
                if selected { "▌" } else { " " },
                1,
                base.fg(Color::Cyan),
            );
            let plus = format!("+{}", t.added);
            let minus = format!(" −{}", t.removed);
            let stats_w = plus.chars().count() + minus.chars().count();
            let sx = list_w.saturating_sub(stats_w as u16 + 1);
            let label = format!(
                "{} · turn {}{}",
                t.name,
                t.turn,
                if t.inferred { "~" } else { "" }
            );
            let label_style = if selected {
                base.add_modifier(Modifier::BOLD)
            } else {
                base
            };
            buf.set_stringn(2, y, &label, (sx as usize).saturating_sub(3), label_style);
            buf.set_stringn(sx, y, &plus, plus.len(), base.fg(Color::Green));
            buf.set_stringn(
                sx + plus.len() as u16,
                y,
                &minus,
                minus.chars().count(),
                base.fg(Color::Red),
            );
            let what = if t.notices.is_empty() {
                t.summary()
            } else {
                format!("⚠{} {}", t.notices.len(), t.summary())
            };
            let files = format!(
                "{} file{}",
                t.files.len(),
                if t.files.len() == 1 { "" } else { "s" }
            );
            let warn = if t.overlaps.is_empty() { "" } else { "⚠ " };
            buf.set_stringn(
                2,
                y + 1,
                format!("{warn}{files} · {what}"),
                (list_w as usize).saturating_sub(3),
                base.fg(Color::DarkGray),
            );
        }
        for y in 1..h - 1 {
            buf.set_stringn(list_w, y, "│", 1, dim);
        }
        let dx = list_w + 2;
        let dw = w.saturating_sub(dx) as usize;
        for (row, line) in r
            .lines
            .iter()
            .skip(r.scroll)
            .take(body_h as usize)
            .enumerate()
        {
            let style = if line.starts_with("diff --git") {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else if line.starts_with("+++")
                || line.starts_with("---")
                || line.starts_with("index ")
            {
                dim
            } else if line.starts_with("@@") {
                Style::default().fg(Color::Cyan)
            } else if line.starts_with('+') {
                Style::default().fg(Color::Green)
            } else if line.starts_with('-') {
                Style::default().fg(Color::Red)
            } else if line.starts_with('›') {
                Style::default().add_modifier(Modifier::BOLD)
            } else if line.starts_with('⚠') {
                Style::default().fg(Color::Yellow)
            } else {
                Style::default()
            };
            buf.set_stringn(dx, 1 + row as u16, line, dw, style);
        }
    }

    fn draw(&self, f: &mut Frame) {
        let l = self.layout();
        if self.review.is_some() {
            let area = f.area();
            let buf = f.buffer_mut();
            self.draw_review(buf, area);
            self.draw_footer(buf, l.footer);
            return;
        }
        let mut cursor = None;
        {
            let buf = f.buffer_mut();
            if let Some(sb) = l.sidebar {
                self.draw_sidebar(buf, sb);
                for y in 0..sb.height {
                    buf.set_stringn(sb.width, y, "│", 1, Style::default().fg(Color::DarkGray));
                }
            }
            if let Some(h) = l.header {
                self.draw_header(buf, h);
            }
            match &self.view {
                Some(v) => {
                    let screen = v.parser.screen();
                    draw_screen(buf, l.pane, screen);
                    let (r, c) = screen.cursor_position();
                    if !screen.hide_cursor() && r < l.pane.height && c < l.pane.width {
                        cursor = Some((l.pane.x + c, l.pane.y + r));
                    }
                }
                None => {
                    let msg = "No terminal selected. Ctrl-b c starts a shell.";
                    buf.set_stringn(
                        l.pane.x + 2,
                        l.pane.y + 1,
                        msg,
                        l.pane.width.saturating_sub(2) as usize,
                        Style::default().fg(Color::DarkGray),
                    );
                }
            }
            self.draw_footer(buf, l.footer);
        }
        if let Some(pos) = cursor {
            f.set_cursor_position(pos);
        }
    }

    fn draw_sidebar(&self, buf: &mut Buffer, area: Rect) {
        let w = area.width as usize;
        for (i, t) in self.terms.iter().enumerate() {
            let y = area.y + (i as u16) * 2;
            if y + 1 >= area.y + area.height {
                break;
            }
            let selected = self.selected.as_deref() == Some(t.id.as_str());
            let base = if selected {
                Style::default().bg(Color::Indexed(236))
            } else {
                Style::default()
            };
            fill(
                buf,
                Rect {
                    x: area.x,
                    y,
                    width: area.width,
                    height: 2,
                },
                base,
            );
            let (mut icon, color) = label_of(t);
            if t.summary == "working" {
                icon = SPINNER[self.spin % SPINNER.len()];
            }
            buf.set_stringn(
                area.x,
                y,
                if selected { "▌" } else { " " },
                1,
                base.fg(Color::Cyan),
            );
            buf.set_stringn(area.x + 1, y, icon, 1, base.fg(color));
            let name_style = if selected {
                base.add_modifier(Modifier::BOLD)
            } else {
                base
            };
            let idx = if i < 9 {
                format!("{}", i + 1)
            } else {
                String::new()
            };
            let mark = if t.attention.is_some() { "!" } else { "" };
            let right = format!("{mark} {idx}");
            let badge = if t.turns_unreviewed > 0 {
                format!("◉{} ", t.turns_unreviewed)
            } else {
                String::new()
            };
            let right_w = right.chars().count() + badge.chars().count();
            let name_room = w.saturating_sub(3 + right_w + 1);
            buf.set_stringn(area.x + 3, y, &t.name, name_room, name_style);
            let rx = area.x + area.width.saturating_sub(right.len() as u16 + 1);
            if !badge.is_empty() {
                let bx = rx.saturating_sub(badge.chars().count() as u16);
                buf.set_stringn(
                    bx,
                    y,
                    &badge,
                    badge.chars().count(),
                    base.fg(Color::Magenta).add_modifier(Modifier::BOLD),
                );
            }
            let mark_color = match t.attention.as_ref().map(|a| a.reason.as_str()) {
                Some("blocked") => Color::Yellow,
                Some("error") | Some("exited") => Color::Red,
                Some("notice") => Color::LightRed,
                _ => Color::Green,
            };
            buf.set_stringn(
                rx,
                y,
                &right,
                right.len(),
                base.fg(mark_color).add_modifier(Modifier::BOLD),
            );
            let dim = base.fg(if t.attention.is_some() {
                color
            } else {
                Color::DarkGray
            });
            buf.set_stringn(area.x + 3, y + 1, detail(t), w.saturating_sub(4), dim);
        }
        if self.terms.is_empty() {
            buf.set_stringn(
                area.x + 1,
                area.y,
                "no terminals",
                w - 1,
                Style::default().fg(Color::DarkGray),
            );
        }
    }

    fn draw_header(&self, buf: &mut Buffer, area: Rect) {
        let style = Style::default().bg(Color::Indexed(235));
        fill(buf, area, style);
        let Some(t) = self.current() else { return };
        let (_, color) = label_of(t);
        let mut x = area.x + 1;
        let mut put = |buf: &mut Buffer, text: &str, st: Style| {
            let room = (area.x + area.width).saturating_sub(x) as usize;
            let (nx, _) = buf.set_stringn(x, area.y, text, room, st);
            x = nx;
        };
        put(buf, &t.name, style.add_modifier(Modifier::BOLD));
        put(buf, &format!(" {} · ", t.id), style.fg(Color::DarkGray));
        put(
            buf,
            &t.summary,
            style.fg(color).add_modifier(Modifier::BOLD),
        );
        if !t.reported && t.life == "running" {
            put(buf, " (inferred)", style.fg(Color::DarkGray));
        }
        if let Some(app) = t.app() {
            put(buf, &format!(" · {app}"), style.fg(Color::DarkGray));
        }
        let msg = t
            .attention
            .as_ref()
            .and_then(|a| a.msg.clone())
            .or_else(|| t.top_record().and_then(|r| r.msg.clone()));
        if let Some(m) = msg {
            put(buf, &format!(" · {m}"), style.fg(color));
        }
    }

    fn draw_footer(&self, buf: &mut Buffer, area: Rect) {
        let style = Style::default().fg(Color::DarkGray);
        fill(buf, area, Style::default());
        let text = match &self.flash {
            Some((m, at, ttl)) if at.elapsed() < *ttl => {
                buf.set_stringn(area.x + 1, area.y, m, area.width.saturating_sub(1) as usize, Style::default().fg(Color::Yellow));
                return;
            }
            _ if self.review.is_some() => {
                "y keep · u undo · U undo anyway · j/k move · J/K scroll · o open terminal · r refresh · q back".to_string()
            }
            _ if self.layout().sidebar.is_some() => {
                let waiting: u32 = self.terms.iter().map(|t| t.turns_unreviewed).sum();
                let review = if waiting > 0 { format!("v review ({waiting})") } else { "v review".into() };
                format!("^b c new · n/p switch · 1-9 pick · a needs-you · {review} · x kill · r restart · s sidebar · d detach")
            }
            _ => match self.current() {
                Some(t) => format!("{} {} · {} · ^b d detach · ^b s sidebar", t.name, t.id, t.summary),
                None => "^b d detach".to_string(),
            },
        };
        buf.set_stringn(
            area.x + 1,
            area.y,
            text,
            area.width.saturating_sub(1) as usize,
            style,
        );
    }
}

pub async fn run(client: Client, opts: Options) -> Result<i32> {
    let mut notes = client.take_notes();
    let hello = client
        .call("hello", json!({"client": "corral-tui"}))
        .await?;
    if hello["protocol"].as_u64() != Some(crate::proto::PROTOCOL as u64) {
        return Err(anyhow!(
            "server speaks protocol {}, this client speaks {}",
            hello["protocol"],
            crate::proto::PROTOCOL
        ));
    }
    let snap = client.call("events.subscribe", json!({})).await?;
    let mut terms: Vec<TerminalInfo> = serde_json::from_value(snap["terminals"].clone())?;
    terms.sort_by_key(|t| sort_key(&t.id));
    let (width, height) = crossterm::terminal::size().unwrap_or((80, 24));
    let mut ui = Ui {
        client,
        terms,
        selected: None,
        view: None,
        sidebar: opts.sidebar,
        exit_with_program: opts.exit_with_program,
        local: opts.local,
        review: None,
        flash: None,
        notices_shown: HashMap::new(),
        spin: 0,
        width,
        height,
    };

    crossterm::terminal::enable_raw_mode()?;
    let restore = Restore;
    crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    terminal.clear()?;

    let first = match opts.focus.clone() {
        Some(id) => Some(id),
        None => ui
            .terms
            .iter()
            .find(|t| t.attention.is_some())
            .or_else(|| ui.terms.first())
            .map(|t| t.id.clone()),
    };
    match first {
        Some(id) => ui.select(id).await?,
        None => ui.new_shell().await?,
    }
    if opts.review {
        ui.open_review().await?;
    }

    let result = event_loop(&mut ui, &mut terminal, &mut notes).await;
    drop(terminal);
    drop(restore);
    let code = result?;
    if opts.exit_with_program
        && let Some(id) = opts.focus
        && let Ok(r) = ui
            .client
            .call("terminal.read", json!({"id": id, "lines": 2000}))
            .await
    {
        println!("{}", r["text"].as_str().unwrap_or(""));
    }
    Ok(code)
}

async fn event_loop(
    ui: &mut Ui,
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    notes: &mut tokio::sync::mpsc::UnboundedReceiver<Note>,
) -> Result<i32> {
    let mut stdin = tokio::io::stdin();
    let mut buf = vec![0u8; 8192];
    let mut winch = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut prefix = false;
    let mut dirty = true;
    loop {
        if dirty {
            terminal.draw(|f| ui.draw(f))?;
            dirty = false;
        }
        tokio::select! {
            n = stdin.read(&mut buf) => {
                let n = n?;
                if n == 0 {
                    return Ok(0);
                }
                if let Flow::Quit(code) = ui.on_keys(&buf[..n], &mut prefix).await? {
                    return Ok(code);
                }
                dirty = true;
            }
            note = notes.recv() => {
                let Some(note) = note else { return Err(anyhow!("the server went away")) };
                if let Flow::Quit(code) = ui.on_note(note).await? {
                    return Ok(code);
                }
                // Apply everything already queued before drawing once.
                while let Ok(note) = notes.try_recv() {
                    if let Flow::Quit(code) = ui.on_note(note).await? {
                        return Ok(code);
                    }
                }
                dirty = true;
            }
            _ = winch.recv() => {
                let (w, h) = crossterm::terminal::size().unwrap_or((ui.width, ui.height));
                ui.width = w;
                ui.height = h;
                ui.resize_view().await;
                terminal.autoresize()?;
                dirty = true;
            }
            _ = tick.tick() => {
                ui.spin += 1;
                let animating = ui.terms.iter().any(|t| t.summary == "working");
                let flashing = ui.flash.as_ref().is_some_and(|(_, at, ttl)| at.elapsed() < *ttl + Duration::from_secs(1));
                dirty |= animating || flashing;
            }
        }
    }
}
