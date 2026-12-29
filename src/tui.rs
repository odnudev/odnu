//! The TUI — one client of the public API like any other. A sidebar shows every
//! terminal with its reported status (or inferred activity, marked as such) and
//! what needs you; the selected terminal is drawn from its own screen model.
//! Keys: Ctrl-b then c new · n/p next/prev · 1-9 pick · a attention · x end (on an
//! ended one, x twice removes it) · r restart · M merge its worktree · s sidebar ·
//! v review · [ scrollback · y copy view · m mouse · d detach · Ctrl-b sends Ctrl-b.
//!
//! Scrollback (Ctrl-b [ or Ctrl-b PgUp, or the wheel) reads a copy of the selected
//! terminal's history, taken when you start, drawn as it showed: j/k line, PgUp/PgDn
//! page, g/G top and bottom, / and ? search down and up, n/N the next match, q back.
//! The wheel scrolling down to the bottom goes back.
//!
//! The mouse is on by default: the wheel scrolls back (and the sidebar, over it), a
//! click in the sidebar picks a terminal, and a program that asked for the mouse gets
//! its clicks, drags and wheel, and every move if it asked for that (Shift and the
//! wheel still scroll back). Shift-drag selects text; Ctrl-b m turns the mouse off, so
//! a plain drag does. Either takes whole rows, the sidebar's too: the copy view
//! (Ctrl-b y) shows the selected terminal's text alone in the window, with scrollback's
//! keys, and hands the mouse back meanwhile, so a drag selects only that text.
//!
//! Review mode (Ctrl-b v, or `odnu review`) lists every finished agent turn
//! that changed files, across all terminals, with its diff: y keeps it, u undoes
//! it (U even over edits made since; a backup snapshot is kept), o opens its
//! terminal, q goes back.
//!
//! The other machines in the config (`[[machine]]`) join with their terminals, named
//! `NAME:ID` (see `far`): `odnu ui`, `odnu board` and `odnu review` show them after
//! this machine's, and every call about one goes to its machine.

use crate::client::{Client, Note};
use crate::far;
use crate::proto::{Event, TerminalInfo, TurnInfo, now_ms};
use crate::term::{OscEnd, OscGuard, mouse_bytes};
use anyhow::{Result, anyhow};
use base64::Engine;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::{Frame, Terminal};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::{Duration, Instant};
#[cfg(unix)]
use tokio::io::AsyncReadExt;

pub(crate) mod board;
mod panes;

pub struct Options {
    /// Start in the review queue.
    pub review: bool,
    /// Start on the board.
    pub board: bool,
    pub focus: Option<String>,
    /// The window clicked notifications open in: it shows each terminal clicked.
    pub clicks: bool,
    /// The sidebar as the window's width has it; false: hidden until Ctrl-b s.
    pub sidebar: bool,
    /// `odnu run`: leave when the program exits, with its exit code.
    pub exit_with_program: bool,
    /// The server is on this machine (not --via): new shells get our env and cwd.
    pub local: bool,
    /// How to reach the server again after it restarts.
    pub session: String,
    pub via: Option<String>,
    /// Show the terminals of the other machines in the config too, as `NAME:ID`.
    pub machines: bool,
}

const PREFIX: u8 = 0x02; // Ctrl-b
const SIDEBAR_W: u16 = 30;
/// A window this wide shows the sidebar by itself, and the panes beside it keep 69
/// columns. A narrower one (a phone) starts without it; Ctrl-b s shows it from
/// `SIDEBAR_MIN` up.
const SIDEBAR_FROM: u16 = 100;
/// The narrowest window the sidebar shows in.
const SIDEBAR_MIN: u16 = 60;
const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
/// What the TUI asks of the terminal it runs in: presses, releases, drags and the
/// wheel, as SGR reports. Every move (1003) only while the program in focus asked for
/// every move (`MOVES_ON`): otherwise the TUI would wake on each twitch for nothing.
const MOUSE_ON: &[u8] = b"\x1b[?1000h\x1b[?1002h\x1b[?1006h";
const MOUSE_OFF: &[u8] = b"\x1b[?1003l\x1b[?1006l\x1b[?1002l\x1b[?1000l";
const MOVES_ON: &[u8] = b"\x1b[?1003h";
/// Back to `MOUSE_ON`'s presses and drags: xterm and tmux take 1003l as every mouse
/// mode off, so those go back on after it.
const MOVES_OFF: &[u8] = b"\x1b[?1003l\x1b[?1000h\x1b[?1002h";
/// Lines a notch of the wheel moves.
const WHEEL_LINES: isize = 3;
const HELP: &str = "Ctrl-b then: c new · n/p switch · 1-9 pick · a attention · b board · % \" split · o or arrows pane · Alt or Ctrl+arrows resize · z zoom · ! close pane · [ scrollback · y copy view · v review · x end, twice to remove · r restart · , rename · M merge · s sidebar · m mouse · d detach";
const BOARD_KEYS: &str =
    "board · ←→↑↓ or hjkl move · Enter open · v review · r start again · M merge · c new · q back";
const SCROLL_KEYS: &str =
    "q back · ↑↓ j/k line · PgUp/PgDn page · g top · G bottom · / ? search · n N next";
const SELECT_HINT: &str =
    "Shift-drag selects text · Ctrl-b m hands the mouse back to your terminal";

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn nz(v: u64) -> NonZeroU16 {
    NonZeroU16::new((v as u16).max(1)).unwrap()
}

struct View {
    id: String,
    parser: vt100::Parser<Copies>,
    /// Raw program output reaches `parser`: its OSCs are kept short, as the server's.
    osc: OscGuard,
}

impl View {
    /// A program's output, drawn into the view; and what it asked to copy, if anything.
    fn feed(&mut self, data: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
        let View { parser, osc, .. } = self;
        osc.pass(data, |piece, end| {
            parser.callbacks_mut().ignore = end == OscEnd::Ignore;
            parser.process(piece);
            parser.callbacks_mut().ignore = false;
        });
        std::mem::take(&mut parser.callbacks_mut().found)
    }
}

/// What a program asked to copy to the clipboard (OSC 52), as the emulator found it:
/// which clipboard, and the text in base64. A read of the clipboard is never among
/// them, and an OSC cut short at `MAX_OSC` copies nothing.
#[derive(Default)]
struct Copies {
    found: Vec<(Vec<u8>, Vec<u8>)>,
    /// The OSC ending now was cut short, or cancelled.
    ignore: bool,
}

impl vt100::Callbacks for Copies {
    fn copy_to_clipboard(&mut self, _: &mut vt100::Screen, ty: &[u8], data: &[u8]) {
        if !self.ignore {
            self.found.push((ty.to_vec(), data.to_vec()));
        }
    }
}

/// A view's screen, `rows` by `cols`, drawn from a snapshot. A snapshot copies nothing.
fn screen_of(rows: u64, cols: u64, snapshot: &[u8]) -> vt100::Parser<Copies> {
    let mut parser = vt100::Parser::new_with_callbacks(nz(rows), nz(cols), 0, Copies::default());
    parser.process(snapshot);
    parser.callbacks_mut().found.clear();
    parser
}

enum Flow {
    Continue,
    Quit(i32),
}

/// What became of a read of keys: done, or a mode began (review, scrollback) and its
/// keys start at this index.
enum Step {
    Done(Flow),
    Rest(usize),
}

/// A terminal's scrollback being read: a copy taken when reading began, one string
/// per line with the escape codes that draw it.
struct Scrollback {
    id: String,
    lines: Vec<String>,
    /// The first line shown.
    top: usize,
    /// The width the lines were drawn at.
    cols: u16,
    /// The terminal has printed more since the copy was taken.
    newer: bool,
    /// A search being typed after `/` (down) or `?` (up): its bytes, and which way.
    typing: Option<(Vec<u8>, bool)>,
    /// The match shown, if a search found one.
    found: Option<Found>,
    /// The lines as plain text, made at the first search.
    plain: Option<Vec<Plain>>,
    /// The copy view (Ctrl-b y): the lines alone in the whole window, to select.
    whole: bool,
}

impl Scrollback {
    fn new(id: String, lines: Vec<String>, top: usize, cols: u16) -> Scrollback {
        Scrollback {
            id,
            lines,
            top,
            cols,
            newer: false,
            typing: None,
            found: None,
            plain: None,
            whole: false,
        }
    }

    fn max_top(&self, rows: usize) -> usize {
        self.lines.len().saturating_sub(rows)
    }
}

/// Where a search found its words: the line, the character they start at, and which
/// of how many matches that is.
struct Found {
    query: Vec<char>,
    line: usize,
    start: usize,
    index: usize,
    count: usize,
}

/// A scrollback line as plain text: its characters, and the column and width of the
/// cell each is in.
struct Plain {
    chars: Vec<char>,
    cells: Vec<(u16, u16)>,
}

/// Scrollback lines as plain text, each drawn on a row `cols` wide as it showed.
fn plain_lines(lines: &[String], cols: u16) -> Vec<Plain> {
    let mut parser = vt100::Parser::new(nz(1), nz(u64::from(cols)), 0);
    lines
        .iter()
        .map(|line| {
            parser.process(b"\x1b[H\x1b[2K\x1b[0m");
            parser.process(line.as_bytes());
            let screen = parser.screen();
            let mut plain = Plain {
                chars: Vec::new(),
                cells: Vec::new(),
            };
            for col in 0..cols {
                let Some(cell) = screen.cell(0, col) else {
                    break;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let width = if cell.is_wide() { 2 } else { 1 };
                let text = if cell.has_contents() {
                    cell.contents()
                } else {
                    " "
                };
                for c in text.chars() {
                    plain.chars.push(c);
                    plain.cells.push((col, width));
                }
            }
            while plain.chars.last() == Some(&' ') {
                plain.chars.pop();
                plain.cells.pop();
            }
            plain
        })
        .collect()
}

/// Each place `query` starts in `text`. A search in lower case matches either case;
/// one with a capital matches exactly, as `less -i` and vim's smartcase do.
fn starts(text: &[char], query: &[char]) -> Vec<usize> {
    if query.is_empty() || query.len() > text.len() {
        return Vec::new();
    }
    let fold = !query.iter().any(|c| c.is_uppercase());
    let lower = |c: char| c.to_lowercase().next().unwrap_or(c);
    let same = |a: char, b: char| a == b || (fold && lower(a) == lower(b));
    (0..=text.len() - query.len())
        .filter(|&i| query.iter().enumerate().all(|(k, &q)| same(text[i + k], q)))
        .collect()
}

/// The next match after `from` (a line, and a character in it) going down, or the
/// one before it going up, going round past the end: the line, the character, and
/// whether it went round.
fn find(
    plain: &[Plain],
    query: &[char],
    down: bool,
    from: (usize, i64),
) -> Option<(usize, usize, bool)> {
    let n = plain.len();
    if n == 0 {
        return None;
    }
    let at = |l: usize| starts(&plain[l].chars, query);
    let key = |l: usize, s: usize| (l, s as i64);
    let line = from.0.min(n - 1);
    if down {
        for l in line..n {
            if let Some(&s) = at(l).iter().find(|&&s| key(l, s) > from) {
                return Some((l, s, false));
            }
        }
        for l in 0..=line {
            if let Some(&s) = at(l).iter().find(|&&s| key(l, s) <= from) {
                return Some((l, s, true));
            }
        }
    } else {
        for l in (0..=line).rev() {
            if let Some(&s) = at(l).iter().rev().find(|&&s| key(l, s) < from) {
                return Some((l, s, false));
            }
        }
        for l in (line..n).rev() {
            if let Some(&s) = at(l).iter().rev().find(|&&s| key(l, s) >= from) {
                return Some((l, s, true));
            }
        }
    }
    None
}

/// Which match (from 1) the one at `line`, `start` is, of how many.
fn tally(plain: &[Plain], query: &[char], line: usize, start: usize) -> (usize, usize) {
    let mut index = 0;
    let mut count = 0;
    for (l, p) in plain.iter().enumerate() {
        for s in starts(&p.chars, query) {
            count += 1;
            if (l, s) <= (line, start) {
                index += 1;
            }
        }
    }
    (index, count)
}

/// A mouse report from the terminal the TUI runs in, at a 0-based cell.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mouse {
    /// As SGR reports it: the button in the low two bits (3 is none), then +4 Shift,
    /// +8 Alt, +16 Ctrl, +32 a move, +64 the wheel.
    code: u16,
    x: u16,
    y: u16,
    release: bool,
}

impl Mouse {
    /// A notch of the wheel: -1 up, 1 down.
    fn wheel(&self) -> Option<isize> {
        match self.code & (64 | 32 | 3) {
            64 => Some(-1),
            65 => Some(1),
            _ => None,
        }
    }

    fn left_press(&self) -> bool {
        !self.release && self.code & (64 | 32 | 3) == 0
    }

    /// A move with the left button held.
    fn left_drag(&self) -> bool {
        self.code & (64 | 32 | 3) == 32
    }

    /// A move with no button held: the terminal sends those only while the TUI asks
    /// for every move.
    fn hover(&self) -> bool {
        self.code & (64 | 32 | 3) == 32 | 3
    }

    fn shift(&self) -> bool {
        self.code & 4 != 0
    }

    fn within(&self, r: Rect) -> bool {
        self.x >= r.x && self.x < r.x + r.width && self.y >= r.y && self.y < r.y + r.height
    }
}

#[derive(Debug, PartialEq)]
enum Input {
    Keys(Vec<u8>),
    Mouse(Mouse),
}

/// A mouse report at the start of what was read.
#[derive(Debug, PartialEq)]
enum Report {
    /// A report, and how many bytes it took.
    Whole(Mouse, usize),
    /// The start of one, cut off by the end of the read.
    Partial,
    No,
}

/// What the review queue shows of a turn beside its diff: a change in any draws it again.
#[derive(PartialEq)]
struct ShownTurn {
    terminal: String,
    turn: u32,
    review: String,
    notes: usize,
    reviewing: bool,
    ran: usize,
    judged: Option<u32>,
}

/// The review queue: the turns waiting for review, then the latest kept and undone ones,
/// and the diff of the selected one.
struct ReviewView {
    items: Vec<TurnInfo>,
    sel: usize,
    /// The first turn in the list's window, so it stays put while the selection moves
    /// inside it.
    first: usize,
    /// What `lines` was drawn from.
    shown: Option<ShownTurn>,
    lines: Vec<String>,
    scroll: usize,
    /// R pressed once on this turn, at this time: a second R soon after rewinds from it.
    rewind: Option<(String, u32, Instant)>,
}

struct Ui {
    review: Option<ReviewView>,
    /// The board (Ctrl-b b), shown instead of the terminal.
    board: Option<board::Board>,
    client: Client,
    terms: Vec<TerminalInfo>,
    selected: Option<String>,
    /// What each pane shows: a terminal and its screen. A pane with none says how to
    /// start one.
    views: BTreeMap<u32, View>,
    /// How the screen right of the sidebar is split into panes, and which has the keys.
    panes: panes::Panes,
    /// Whether the sidebar shows: as Ctrl-b s last left it, or by the window's width
    /// (None) until then.
    sidebar: Option<bool>,
    /// The first terminal the sidebar shows, when they don't all fit.
    side_top: usize,
    /// The selection the sidebar last scrolled to: a new one is scrolled to once.
    side_follows: Option<String>,
    /// A border being dragged: the path to its split.
    dragging: Option<Vec<bool>>,
    /// When a border last moved by keys: more Alt or Ctrl arrows follow without Ctrl-b
    /// for a moment, as in tmux.
    resizing: Option<Instant>,
    /// An Enter typed into the reviewer, held until a second one sends it: its tasks
    /// come from Odnu. Which terminal, and since when.
    enter_held: Option<(String, Instant)>,
    /// The terminal you last sent a key or click to, and when: a copy it makes soon
    /// after goes on to your clipboard (`COPY_AFTER_INPUT`).
    typed: Option<(String, Instant)>,
    /// An ended terminal Ctrl-b x was pressed on, and when: a second Ctrl-b x on it
    /// soon after removes it (`REMOVE_AGAIN`).
    removing: Option<(String, Instant)>,
    /// Where the panes are kept between runs, and what was last written there.
    layout_file: Option<std::path::PathBuf>,
    layout_saved: String,
    exit_with_program: bool,
    /// The window clicked notifications open in.
    clicks: bool,
    local: bool,
    flash: Option<(String, Instant, Duration)>,
    /// The last desktop notification shown per terminal (its `at_ms`), so each shows once.
    notices_shown: HashMap<String, u64>,
    spin: usize,
    width: u16,
    height: u16,
    /// Scrollback being read, instead of the live screen.
    scroll: Option<Scrollback>,
    /// The last search in scrollback, and which way it went, for n and N.
    last_search: Option<(String, bool)>,
    /// A new name being typed (Ctrl-b `,`): the terminal's id, and the name so far.
    renaming: Option<(String, Vec<u8>)>,
    /// The mouse is ours (on by default); Ctrl-b m hands it back to the terminal.
    mouse: bool,
    /// What the TUI's terminal was last asked for: the mouse as Ctrl-b m left it, but
    /// handed back while the copy view shows.
    mouse_sent: bool,
    /// The terminal the TUI runs in reports every move (`MOVES_ON`), for the program in
    /// focus.
    moves: bool,
    /// A mouse report cut off at the end of the last read.
    pending: Vec<u8>,
    /// The server can give scrollback (a server started before 0.8 can't).
    history: bool,
    /// The server went away, since then: the TUI waits for the next one.
    away: Option<Instant>,
    /// The last server said it ended every terminal as it stopped.
    ended: bool,
    session: String,
    via: Option<String>,
    /// The other machines in the config, in its order: none over --via, nor when the
    /// TUI looks at one terminal.
    machines: Vec<crate::machines::Machine>,
    /// The connections to those that answered, by name.
    far: HashMap<String, Arc<Client>>,
    /// Where what happens with them comes, for reaching one again.
    far_tx: tokio::sync::mpsc::UnboundedSender<far::FarEvent>,
    /// What each connection to them is for: this machine's server, to know it again.
    far_follow: far::Follow,
    /// For each machine that went away or couldn't be reached: the tries since.
    far_tries: HashMap<String, u32>,
}

struct Layout {
    sidebar: Option<Rect>,
    /// Right of the sidebar and above the footer: where the panes go.
    main: Rect,
    footer: Rect,
}

/// Restores the real terminal however we leave (including panics).
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        set_mouse(false);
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

/// Where a terminal goes in the list: this machine's first, then each other machine's
/// in the config's order, each by id.
fn order(machines: &[crate::machines::Machine], id: &str) -> (usize, u64) {
    match far::split(id) {
        None => (0, sort_key(id)),
        Some((m, rest)) => (
            1 + machines
                .iter()
                .position(|x| x.name == m)
                .unwrap_or(machines.len()),
            sort_key(rest),
        ),
    }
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
        // Brought back after the machine restarted: Ctrl-b r starts it again.
        "stopped" => ("□", Color::DarkGray),
        // A wrapped agent the server expects back.
        "waiting" => ("⋯", Color::Magenta),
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
    let prog = t.program();
    if t.to_merge {
        return format!("ready to merge · {prog}");
    }
    if let Some(m) = t.top_record().and_then(|r| r.msg.clone()) {
        return m;
    }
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

/// Beside a screen another client has at its own size, or below it, why it is so and how
/// to have it back.
fn draw_lent(buf: &mut Buffer, area: Rect, (rows, cols): (NonZeroU16, NonZeroU16), to: &str) {
    let dim = Style::default().fg(Color::DarkGray);
    let (rows, cols) = (rows.get().min(area.height), cols.get().min(area.width));
    let beside = Rect {
        x: area.x + cols + 2,
        y: area.y + 1,
        width: (area.width - cols).saturating_sub(3),
        height: area.height.saturating_sub(1),
    };
    let below = Rect {
        x: area.x + 1,
        y: area.y + rows + 1,
        width: area.width.saturating_sub(2),
        height: (area.height - rows).saturating_sub(1),
    };
    if cols < area.width {
        for y in area.y..area.y + rows {
            buf.set_stringn(area.x + cols, y, "│", 1, dim);
        }
    }
    let room = if beside.width >= 16 { beside } else { below };
    let words = format!(
        "Open on {to}, at the size of that screen. Click, scroll or type here to have it full size again."
    );
    let lines = board::wrap(&words, room.width as usize, usize::from(room.height));
    for (y, line) in (room.y..room.y + room.height).zip(lines) {
        buf.set_stringn(room.x, y, line, room.width as usize, dim);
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

fn set_mouse(on: bool) {
    write_out(if on { MOUSE_ON } else { MOUSE_OFF });
}

/// Straight to the terminal the TUI runs in, past the frame being drawn.
fn write_out(bytes: &[u8]) {
    use std::io::Write;
    let mut out = std::io::stdout();
    let _ = out.write_all(bytes);
    let _ = out.flush();
}

/// Splits a read into keys and mouse reports (SGR, or the old X10 form from terminals
/// without it). A report cut off at the end waits in `rest` for the next read. A lone
/// ESC never waits: it is the Escape key.
fn split_input(rest: &mut Vec<u8>, bytes: &[u8]) -> Vec<Input> {
    let mut data = std::mem::take(rest);
    data.extend_from_slice(bytes);
    let mut out = Vec::new();
    let mut keys = Vec::new();
    let mut i = 0;
    while i < data.len() {
        if data[i] == 0x1b && data.get(i + 1) == Some(&b'[') {
            match mouse_report(&data[i..]) {
                Report::Whole(m, len) => {
                    if !keys.is_empty() {
                        out.push(Input::Keys(std::mem::take(&mut keys)));
                    }
                    out.push(Input::Mouse(m));
                    i += len;
                    continue;
                }
                Report::Partial => {
                    rest.extend_from_slice(&data[i..]);
                    break;
                }
                Report::No => {}
            }
        }
        keys.push(data[i]);
        i += 1;
    }
    if !keys.is_empty() {
        out.push(Input::Keys(keys));
    }
    out
}

/// The mouse report at the start of `s`, which starts with ESC [.
fn mouse_report(s: &[u8]) -> Report {
    match s.get(2) {
        // ESC [ < code ; x ; y, then M (press) or m (release), 1-based.
        Some(b'<') => {
            let body = &s[3..];
            let Some(end) = body
                .iter()
                .position(|b| !(b.is_ascii_digit() || *b == b';'))
            else {
                return if body.len() < 16 {
                    Report::Partial
                } else {
                    Report::No
                };
            };
            if !matches!(body[end], b'M' | b'm') {
                return Report::No;
            }
            let nums: Option<Vec<u16>> = std::str::from_utf8(&body[..end])
                .ok()
                .and_then(|t| t.split(';').map(|n| n.parse().ok()).collect());
            match nums.as_deref() {
                Some(&[code, x, y]) if x > 0 && y > 0 => Report::Whole(
                    Mouse {
                        code,
                        x: x - 1,
                        y: y - 1,
                        release: body[end] == b'm',
                    },
                    3 + end + 1,
                ),
                _ => Report::No,
            }
        }
        // ESC [ M, then the code and the cell as bytes from 32 (cells from 1).
        Some(b'M') => {
            if s.len() < 6 {
                return Report::Partial;
            }
            let (b, x, y) = (s[3], s[4], s[5]);
            if b < 32 || x < 33 || y < 33 {
                return Report::No;
            }
            let code = u16::from(b - 32);
            Report::Whole(
                Mouse {
                    code,
                    x: u16::from(x - 33),
                    y: u16::from(y - 33),
                    // This form says only that a button went up, not which.
                    release: code & (64 | 32 | 3) == 3,
                },
                6,
            )
        }
        _ => Report::No,
    }
}

/// The key at `*i`: an escape sequence whole (CSI or SS3), else one byte. Moves `*i`
/// past it.
fn next_key<'a>(bytes: &'a [u8], i: &mut usize) -> &'a [u8] {
    let start = *i;
    let end = match (bytes[start], bytes.get(start + 1)) {
        (0x1b, Some(b'[')) => (start + 2..bytes.len())
            .find(|&j| (0x40..=0x7e).contains(&bytes[j]))
            .unwrap_or(bytes.len() - 1),
        (0x1b, Some(b'O')) if start + 2 < bytes.len() => start + 2,
        _ => start,
    };
    *i = end + 1;
    &bytes[start..=end]
}

/// Whether a turn in the review queue waits there, rather than being listed below the
/// ones that do, kept or undone.
fn waits(t: &TurnInfo) -> bool {
    !matches!(t.review.as_str(), "kept" | "undone")
}

/// A verdict's colour: green for fine, yellow for worth a look, red for a problem.
fn verdict_color(verdict: Option<&str>) -> Color {
    match verdict {
        Some("ok") => Color::Green,
        Some("look") => Color::Yellow,
        Some("problem") => Color::Red,
        _ => Color::Cyan,
    }
}

/// A note's first line in the review queue ("⚑ worth a look · reviewer t3 · 2m ago"),
/// and its verdict.
fn note_header(line: &str) -> Option<Option<&'static str>> {
    let (mark, rest) = line.split_once(' ')?;
    let verdict = match mark {
        "✓" => Some("ok"),
        "⚑" => Some("look"),
        "✗" => Some("problem"),
        "•" => None,
        _ => return None,
    };
    let word = ["fine ·", "worth a look ·", "a problem ·", "note ·"];
    word.iter().any(|w| rest.starts_with(w)).then_some(verdict)
}

/// The review list's width, and how many turns it has room for (two rows each).
fn review_list(w: u16, h: u16) -> (u16, usize) {
    let list_w = (w / 3).clamp(24, 46).min(w.saturating_sub(20));
    let body_h = h.max(3).saturating_sub(2);
    (list_w, (body_h / 2).max(1) as usize)
}

/// The first turn in the list's window: where it was, moved only as far as it takes
/// to show the selected one.
fn review_first(r: &ReviewView, visible: usize) -> usize {
    r.first.clamp(r.sel.saturating_sub(visible - 1), r.sel)
}

/// How long an Enter held back from the reviewer waits for the second one.
const ENTER_HOLD: Duration = Duration::from_secs(10);
/// How long the TUI waits at the start for the other machines to answer.
const FAR_FIRST_WAIT: Duration = Duration::from_millis(1500);
/// A notice younger than this isn't acknowledged by typing: the key was already on
/// its way when it arrived.
const NOTICE_FRESH_MS: u64 = 3_000;
/// How long more Alt or Ctrl arrows go on moving a border without Ctrl-b.
const RESIZE_REPEAT: Duration = Duration::from_millis(500);
/// How long after a key or click you sent a program a copy it makes goes on to your
/// clipboard.
const COPY_AFTER_INPUT: Duration = Duration::from_secs(5);

/// How soon a second Ctrl-b x on an ended terminal must come to remove it.
const REMOVE_AGAIN: Duration = Duration::from_secs(5);

/// Alt and an arrow moves a border five cells, Ctrl and an arrow one: which way, and
/// how far (right and down positive).
fn resize_key(key: &[u8]) -> Option<(panes::Dir, i32)> {
    let [0x1b, b'[', b'1', b';', m @ (b'3' | b'5'), arrow] = *key else {
        return None;
    };
    let by = if m == b'3' { 5 } else { 1 };
    match arrow {
        b'A' => Some((panes::Dir::Down, -by)),
        b'B' => Some((panes::Dir::Down, by)),
        b'C' => Some((panes::Dir::Across, by)),
        b'D' => Some((panes::Dir::Across, -by)),
        _ => None,
    }
}

/// Where the TUI keeps its panes for a session; one reached over `--via` has its
/// own, named by a hash of the command (FNV-1a, which stays the same everywhere).
fn layout_file(session: &str, via: Option<&str>) -> std::path::PathBuf {
    let name = match via {
        None => format!("panes-{session}.json"),
        Some(via) => {
            let hash = via.bytes().fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
            format!("panes-{session}-via-{hash:016x}.json")
        }
    };
    crate::paths::state_dir().join(name)
}

/// Write the kept panes; false if that failed, so the next change tries again.
fn paths_write(file: &std::path::Path, json: &str) -> bool {
    crate::paths::write_private(file, json.as_bytes()).is_ok()
}

/// The panes as they are kept between runs: where they are, and which terminal each
/// shows, by id and by name (ids start again after a reboot).
#[derive(serde::Serialize, serde::Deserialize)]
struct KeptLayout {
    panes: panes::Saved,
    shown: BTreeMap<u32, (String, String)>,
}

/// Rows the sidebar gives each terminal.
const SIDE_ROWS: u16 = 2;

/// One entry of the sidebar: a project's line, a terminal on two rows, or a project
/// where nothing runs, folded into one line.
#[derive(Clone, Debug, PartialEq)]
enum SideRow {
    /// A project (the git repository its terminals work in) and what it needs from
    /// you, most pressing first.
    Project {
        name: String,
        says: Vec<(String, Color)>,
    },
    /// A terminal, by its place in the list.
    Term(usize),
    /// A project where nothing runs: its name, how many terminals, and the first.
    Folded {
        name: String,
        count: usize,
        first: usize,
    },
}

impl SideRow {
    fn height(&self) -> u16 {
        match self {
            SideRow::Term(_) => SIDE_ROWS,
            _ => 1,
        }
    }

    /// The terminals it stands for, as "↑ 3 more" counts them.
    fn count(&self) -> usize {
        match self {
            SideRow::Term(_) => 1,
            SideRow::Folded { count, .. } => *count,
            SideRow::Project { .. } => 0,
        }
    }
}

/// Whether a terminal's program runs, or will again by itself.
fn runs(t: &TerminalInfo) -> bool {
    matches!(t.life.as_str(), "running" | "restarting" | "waiting")
}

/// Which project a terminal goes with: its machine, and its project's root.
fn project_key(t: &TerminalInfo) -> (Option<&str>, &str) {
    (
        far::machine_of(&t.id),
        t.project.as_ref().map_or("", |p| p.root.as_str()),
    )
}

/// A project's name in the sidebar, with its machine when that isn't this one.
fn project_name(t: &TerminalInfo) -> String {
    let name = t.project.as_ref().map_or("other", |p| p.name.as_str());
    match far::machine_of(&t.id) {
        Some(m) => format!("{name} · {m}"),
        None => name.to_string(),
    }
}

/// What a project needs from you, most pressing first: a terminal that needs you,
/// agents that changed the same files (at the same time, or in turns both waiting for
/// review), turns a review flagged, turns to review, worktrees ready to merge; then
/// whether its agents are working.
fn project_says<'a>(group: impl Iterator<Item = &'a TerminalInfo> + Clone) -> Vec<(String, Color)> {
    let needs = group.clone().filter(|t| t.attention.is_some()).count();
    let flagged: u32 = group.clone().map(|t| t.turns_flagged).sum();
    let review = group
        .clone()
        .map(|t| t.turns_unreviewed)
        .sum::<u32>()
        .saturating_sub(flagged);
    let merge = group.clone().filter(|t| t.to_merge).count();
    let working = group.clone().any(|t| t.summary == "working");
    // The files shared, and the agents sharing them, by id (another machine's with it).
    let (mut files, mut agents) = (HashSet::new(), HashSet::new());
    for t in group.clone() {
        let on = |id: &str| match far::machine_of(&t.id) {
            Some(m) => format!("{m}:{id}"),
            None => id.to_string(),
        };
        for f in &t.shared {
            files.insert(f.path.as_str());
            agents.insert(t.id.clone());
            agents.extend(f.with.iter().map(|w| on(w)));
        }
    }
    let mut says = Vec::new();
    if needs > 0 {
        says.push(("needs you".to_string(), Color::Yellow));
    }
    if !files.is_empty() {
        let n = files.len();
        let files = if n == 1 {
            "1 file".into()
        } else {
            format!("{n} files")
        };
        says.push((format!("{} agents, {files}", agents.len()), Color::Red));
    }
    if flagged > 0 {
        says.push((format!("{flagged} flagged"), Color::LightRed));
    }
    if review > 0 {
        says.push((format!("{review} to review"), Color::Magenta));
    }
    if merge > 0 {
        says.push((format!("{merge} to merge"), Color::Green));
    }
    if working {
        says.push(("working".to_string(), Color::Cyan));
    }
    if says.is_empty() {
        says.push(("idle".to_string(), Color::DarkGray));
    }
    says
}

/// The sidebar's entries for `terms`, which come grouped by project ([`group_order`]):
/// each project's line, then its terminals. A project where nothing runs is one folded
/// line, unless the terminal shown is in it.
fn side_rows(terms: &[TerminalInfo], selected: Option<&str>) -> Vec<SideRow> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < terms.len() {
        let key = project_key(&terms[i]);
        let end = (i..terms.len())
            .find(|&j| project_key(&terms[j]) != key)
            .unwrap_or(terms.len());
        let group = &terms[i..end];
        let name = project_name(&group[0]);
        let shown = group.iter().any(|t| Some(t.id.as_str()) == selected);
        if !group.iter().any(runs) && !shown {
            rows.push(SideRow::Folded {
                name,
                count: group.len(),
                first: i,
            });
        } else {
            rows.push(SideRow::Project {
                name,
                says: project_says(group.iter()),
            });
            rows.extend((i..end).map(SideRow::Term));
        }
        i = end;
    }
    rows
}

/// A terminal's place in the list: its machine, whether nothing runs in its project,
/// its project's first terminal, and its own place.
type Place = (usize, bool, (usize, u64), (usize, u64));

/// A project's first terminal, and whether anything in it runs.
type GroupStart = ((usize, u64), bool);

/// Where each terminal goes in the list: this machine's first, then each other
/// machine's; on each, its projects in the order their first terminal came, those
/// where nothing runs after the rest; in each, by id.
fn group_order(
    machines: &[crate::machines::Machine],
    terms: &[TerminalInfo],
) -> HashMap<String, Place> {
    let mut groups: HashMap<(Option<&str>, &str), GroupStart> = HashMap::new();
    for t in terms {
        let o = order(machines, &t.id);
        let g = groups.entry(project_key(t)).or_insert((o, false));
        g.0 = g.0.min(o);
        g.1 |= runs(t);
    }
    terms
        .iter()
        .map(|t| {
            let (first, running) = groups[&project_key(t)];
            let o = order(machines, &t.id);
            (t.id.clone(), (o.0, !running, first, o))
        })
        .collect()
}

/// What the sidebar shows of its entries in `height` rows, from entry `top`. When they
/// don't all fit, the first row says how many terminals more are above, and the row
/// after the last entry shown how many are below.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SideWindow {
    top: usize,
    /// The entry after the last one shown.
    end: usize,
    /// The first entry's row, from the sidebar's top.
    y0: u16,
    above: usize,
    below: usize,
}

impl SideWindow {
    /// The rows its entries take.
    fn rows(&self, entries: &[SideRow]) -> u16 {
        entries[self.top..self.end]
            .iter()
            .map(SideRow::height)
            .sum()
    }
}

fn side_window(height: u16, entries: &[SideRow], top: usize) -> SideWindow {
    let total: u32 = entries.iter().map(|r| u32::from(r.height())).sum();
    if total <= u32::from(height) {
        return SideWindow {
            top: 0,
            end: entries.len(),
            y0: 0,
            above: 0,
            below: 0,
        };
    }
    let room = height.saturating_sub(2).max(1);
    // From `last` on, everything fits: further down there is nothing to see.
    let (mut last, mut used) = (entries.len(), 0);
    while last > 0 && used + entries[last - 1].height() <= room {
        last -= 1;
        used += entries[last].height();
    }
    let top = top.min(last);
    let (mut end, mut used) = (top, 0);
    while end < entries.len() && used + entries[end].height() <= room {
        used += entries[end].height();
        end += 1;
    }
    let end = end.max((top + 1).min(entries.len()));
    SideWindow {
        top,
        end,
        y0: 1,
        above: entries[..top].iter().map(SideRow::count).sum(),
        below: entries[end..].iter().map(SideRow::count).sum(),
    }
}

/// The window that shows entry `at`, scrolled as little as it takes from `win`: down
/// so it is the last shown, or up so it is the first, with its project's line.
fn side_follow(height: u16, entries: &[SideRow], win: SideWindow, at: usize) -> usize {
    if at < win.top {
        let header = at > 0 && matches!(entries[at - 1], SideRow::Project { .. });
        return if header { at - 1 } else { at };
    }
    if at < win.end {
        return win.top;
    }
    let room = height.saturating_sub(2).max(1);
    let (mut top, mut used) = (at, entries[at].height());
    while top > 0 && used + entries[top - 1].height() <= room {
        top -= 1;
        used += entries[top].height();
    }
    top
}

/// The sidebar: its projects, each with its terminals on two rows, from entry `top`
/// on when they don't all fit.
fn draw_side(
    buf: &mut Buffer,
    area: Rect,
    terms: &[TerminalInfo],
    selected: Option<&str>,
    top: usize,
    spin: usize,
) {
    let w = area.width as usize;
    let entries = side_rows(terms, selected);
    let win = side_window(area.height, &entries, top);
    let dim = Style::default().fg(Color::DarkGray);
    if win.above > 0 {
        buf.set_stringn(
            area.x + 3,
            area.y,
            format!("↑ {} more", win.above),
            w - 3,
            dim,
        );
    }
    let bottom = area.y + area.height;
    let mut y = area.y + win.y0;
    for entry in &entries[win.top..win.end] {
        if y + entry.height() > bottom {
            break;
        }
        match entry {
            SideRow::Project { name, says } => {
                let line = Rect {
                    x: area.x + 1,
                    y,
                    width: area.width.saturating_sub(1),
                    height: 1,
                };
                draw_project_line(buf, line, name, says);
            }
            SideRow::Folded { name, count, .. } => {
                buf.set_stringn(
                    area.x + 1,
                    y,
                    format!("{name} · {count} stopped"),
                    w.saturating_sub(1),
                    dim,
                );
            }
            SideRow::Term(i) => {
                draw_side_term(buf, area, y, *i, &terms[*i], selected, spin);
            }
        }
        y += entry.height();
    }
    if win.below > 0 && y < bottom {
        buf.set_stringn(
            area.x + 3,
            y,
            format!("↓ {} more", win.below),
            w.saturating_sub(3),
            dim,
        );
    }
    if terms.is_empty() {
        buf.set_stringn(
            area.x + 1,
            area.y,
            "no terminals",
            w - 1,
            Style::default().fg(Color::DarkGray),
        );
    }
}

/// A project's line, in the sidebar and on the board: its name, then what it needs
/// from you. What it needs keeps its room: a long name gives way, down to half.
fn draw_project_line(buf: &mut Buffer, r: Rect, name: &str, says: &[(String, Color)]) {
    let dim = Style::default().fg(Color::DarkGray);
    let room = |x: u16| (r.x + r.width).saturating_sub(x) as usize;
    let said = says
        .iter()
        .map(|(t, _)| t.chars().count() + 3)
        .sum::<usize>()
        .saturating_sub(1);
    let all = room(r.x);
    let fits = all.saturating_sub(said).max(all / 2);
    let shown: String = match name.chars().count() > fits {
        true => name
            .chars()
            .take(fits.saturating_sub(1))
            .chain(['…'])
            .collect(),
        false => name.to_string(),
    };
    let (mut x, _) = buf.set_stringn(
        r.x,
        r.y,
        &shown,
        all,
        Style::default().add_modifier(Modifier::BOLD),
    );
    x += 2;
    for (k, (text, color)) in says.iter().enumerate() {
        if k > 0 {
            (x, _) = buf.set_stringn(x, r.y, " · ", room(x), dim);
        }
        (x, _) = buf.set_stringn(x, r.y, text, room(x), Style::default().fg(*color));
    }
}

/// A terminal in the sidebar, at row `y`: its status, name, number and badges, then
/// what it is doing.
fn draw_side_term(
    buf: &mut Buffer,
    area: Rect,
    y: u16,
    i: usize,
    t: &TerminalInfo,
    selected: Option<&str>,
    spin: usize,
) {
    let w = area.width as usize;
    let selected = selected == Some(t.id.as_str());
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
        icon = SPINNER[spin % SPINNER.len()];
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
        Some("overlap") => Color::Red,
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
    let mut x = area.x + 3;
    if let Some(m) = far::machine_of(&t.id) {
        let room = w.saturating_sub(4);
        (x, _) = buf.set_stringn(x, y + 1, format!("{m} · "), room, base.fg(Color::Blue));
    }
    if t.reviewer {
        let room = (area.x + area.width).saturating_sub(x + 1) as usize;
        (x, _) = buf.set_stringn(x, y + 1, "reviewer · ", room, base.fg(Color::Cyan));
    }
    let room = (area.x + area.width).saturating_sub(x + 1) as usize;
    buf.set_stringn(x, y + 1, detail(t), room, dim);
}

/// Scrollback lines drawn as they showed, with where they are in the top right if
/// `marker` (the copy view says it in the footer, out of the text to select).
fn draw_scrollback(buf: &mut Buffer, area: Rect, s: &Scrollback, marker: bool) {
    let rows = area.height.max(1) as usize;
    let top = s.top.min(s.max_top(rows));
    let mut parser = vt100::Parser::new(nz(rows as u64), nz(u64::from(s.cols)), 0);
    for (i, line) in s.lines.iter().skip(top).take(rows).enumerate() {
        parser.process(format!("\x1b[{};1H\x1b[0m", i + 1).as_bytes());
        parser.process(line.as_bytes());
    }
    draw_screen(buf, area, parser.screen());
    // Every match on screen in yellow, the one found in magenta.
    if let (Some(f), Some(plain)) = (&s.found, &s.plain) {
        for (i, p) in plain.iter().enumerate().skip(top).take(rows) {
            for start in starts(&p.chars, &f.query) {
                let current = (i, start) == (f.line, f.start);
                let bg = if current {
                    Color::LightMagenta
                } else {
                    Color::Yellow
                };
                let style = Style::default().fg(Color::Black).bg(bg);
                for &(col, width) in &p.cells[start..start + f.query.len()] {
                    for x in col..(col + width).min(area.width) {
                        buf[(area.x + x, area.y + (i - top) as u16)].set_style(style);
                    }
                }
            }
        }
    }
    if !marker {
        return;
    }
    let last = (top + rows).min(s.lines.len());
    let marker = format!(" lines {}–{last} of {} ", top + 1, s.lines.len());
    let w = marker.chars().count() as u16;
    if area.width > w {
        buf.set_stringn(
            area.x + area.width - w,
            area.y,
            &marker,
            w as usize,
            Style::default().fg(Color::Black).bg(Color::Yellow),
        );
    }
}

/// Whether the sidebar shows in a window `w` columns wide: as Ctrl-b s left it, else
/// once the panes beside it keep enough room.
fn side_shows(choice: Option<bool>, w: u16) -> bool {
    w >= SIDEBAR_MIN && choice.unwrap_or(w >= SIDEBAR_FROM)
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
        if side_shows(self.sidebar, w) {
            let main_x = SIDEBAR_W + 1;
            Layout {
                sidebar: Some(Rect {
                    x: 0,
                    y: 0,
                    width: SIDEBAR_W,
                    height: h - 1,
                }),
                main: Rect {
                    x: main_x,
                    y: 0,
                    width: w - main_x,
                    height: h - 1,
                },
                footer,
            }
        } else {
            Layout {
                sidebar: None,
                main: Rect {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h - 1,
                },
                footer,
            }
        }
    }

    /// Each pane shown: its title row, and where its terminal is drawn. Panes have a
    /// title when the sidebar shows, or when there is more than one.
    fn placed(&self) -> Vec<(u32, Option<Rect>, Rect)> {
        let l = self.layout();
        let titled = l.sidebar.is_some() || self.panes.count() > 1;
        self.panes
            .place(l.main)
            .into_iter()
            .map(|(id, r)| {
                if titled && r.height >= 2 {
                    let title = Rect { height: 1, ..r };
                    let body = Rect {
                        y: r.y + 1,
                        height: r.height - 1,
                        ..r
                    };
                    (id, Some(title), body)
                } else {
                    (id, None, r)
                }
            })
            .collect()
    }

    /// Where the focused pane's terminal is drawn.
    fn body(&self) -> Rect {
        self.placed()
            .into_iter()
            .find(|(id, _, _)| *id == self.panes.focus)
            .map_or(self.layout().main, |(_, _, body)| body)
    }

    fn pane_size(&self) -> (u16, u16) {
        let b = self.body();
        (b.height.max(2), b.width.max(2))
    }

    /// The focused pane's terminal.
    fn view(&self) -> Option<&View> {
        self.views.get(&self.panes.focus)
    }

    /// The pane that shows a terminal: one at most.
    fn pane_of(&self, id: &str) -> Option<u32> {
        self.views.iter().find(|(_, v)| v.id == id).map(|(p, _)| *p)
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

    /// What a program asked to copy (OSC 52) goes on to the terminal the TUI runs in, and
    /// so to your clipboard, when it follows a key or click you sent that program, as
    /// Claude Code's copy of what you dragged over does. One it makes on its own is left
    /// out: a command waiting in your clipboard to be pasted should be one you chose.
    fn pass_copies(&mut self, id: &str, copies: Vec<(Vec<u8>, Vec<u8>)>) {
        let label = self
            .terms
            .iter()
            .find(|t| t.id == id)
            .map_or_else(|| id.to_string(), |t| format!("{} {}", t.name, t.id));
        let asked = self
            .typed
            .as_ref()
            .is_some_and(|(t, at)| t == id && at.elapsed() < COPY_AFTER_INPUT);
        for (ty, data) in copies.into_iter().filter(|(_, data)| !data.is_empty()) {
            if !asked {
                self.flash(format!(
                    "{label} tried to copy to your clipboard without a key or click from you: left out"
                ));
                continue;
            }
            let mut copy = b"\x1b]52;".to_vec();
            copy.extend_from_slice(if ty.is_empty() { b"c" } else { &ty });
            copy.push(b';');
            copy.extend_from_slice(&data);
            copy.push(0x07);
            write_out(&copy);
            let chars = b64()
                .decode(&data)
                .map_or(0, |text| String::from_utf8_lossy(&text).chars().count());
            self.flash(format!(
                "{label} copied {chars} characters: sent to your terminal's clipboard"
            ));
        }
    }

    fn sort_terms(&mut self) {
        let place = group_order(&self.machines, &self.terms);
        self.terms.sort_by_key(|t| place[&t.id]);
    }

    /// A call about the terminal its `id` names goes to that terminal's machine; any
    /// other is this machine's.
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let machine = params["id"]
            .as_str()
            .and_then(far::machine_of)
            .map(str::to_string);
        self.call_on(machine.as_deref(), method, params).await
    }

    /// A call to machine `m`'s server (None: this machine's), with the id it has there,
    /// and what comes back named as the TUI names it.
    async fn call_on(&self, m: Option<&str>, method: &str, mut params: Value) -> Result<Value> {
        let Some(m) = m else {
            return self.client.call(method, params).await;
        };
        let client = self
            .far
            .get(m)
            .cloned()
            .ok_or_else(|| anyhow!("{m} can't be reached now"))?;
        let there = params["id"]
            .as_str()
            .and_then(far::split)
            .map(|(_, id)| id.to_string());
        if let Some(id) = there {
            params["id"] = json!(id);
        }
        let mut v = client.call(method, params).await?;
        far::rename(m, &mut v);
        Ok(v)
    }

    /// The turns waiting for review, this machine's then each other machine's that
    /// answers; then the latest kept and undone turns, newest first, so that undoing or
    /// redoing one stays a key away.
    async fn unreviewed(&self) -> Result<Vec<TurnInfo>> {
        let ask = json!({"unreviewed": true, "kept": crate::proto::RECENT_KEPT,
                         "undone": crate::proto::RECENT_KEPT});
        let mut items: Vec<TurnInfo> =
            serde_json::from_value(self.client.call("turns.list", ask.clone()).await?)?;
        for m in &self.machines {
            if self.far.contains_key(&m.name)
                && let Ok(v) = self.call_on(Some(&m.name), "turns.list", ask.clone()).await
                && let Ok(more) = serde_json::from_value::<Vec<TurnInfo>>(v)
            {
                items.extend(more);
            }
        }
        let (mut waiting, mut done): (Vec<TurnInfo>, Vec<TurnInfo>) =
            items.into_iter().partition(waits);
        done.sort_by_key(|t| std::cmp::Reverse(t.ended_ms));
        done.truncate(crate::proto::RECENT_KEPT);
        waiting.extend(done);
        Ok(waiting)
    }

    /// What happens with the other machines: one that answers joins with its
    /// terminals, one that goes takes them along and is tried again later.
    async fn on_far(&mut self, ev: far::FarEvent) -> Result<Flow> {
        match ev {
            far::FarEvent::Up {
                machine,
                client,
                terms,
                ..
            } => {
                let back = self.far_tries.remove(&machine).is_some();
                self.far.insert(machine.clone(), client);
                self.terms
                    .retain(|t| far::machine_of(&t.id) != Some(machine.as_str()));
                let n = terms.len();
                self.terms.extend(terms);
                self.sort_terms();
                if back {
                    self.flash(format!(
                        "{machine} answers again: {n} terminal{}",
                        if n == 1 { "" } else { "s" }
                    ));
                }
                if self.review.is_some() {
                    self.refresh_review().await?;
                }
            }
            far::FarEvent::Note(note) => {
                // Its connection ending says the rest, and only this machine's server says
                // what to show: another's could change it as you type.
                if matches!(note.method.as_str(), "server.stopping" | "ui.show") {
                    return Ok(Flow::Continue);
                }
                return self.on_note(note).await;
            }
            far::FarEvent::Down { machine, why } => {
                let was_up = self.far.remove(&machine).is_some();
                let there: Vec<String> = self
                    .terms
                    .iter()
                    .filter(|t| far::machine_of(&t.id) == Some(machine.as_str()))
                    .map(|t| t.id.clone())
                    .collect();
                self.terms
                    .retain(|t| far::machine_of(&t.id) != Some(machine.as_str()));
                for id in there {
                    if let Flow::Quit(code) = self.gone(&id).await? {
                        return Ok(Flow::Quit(code));
                    }
                }
                let tries = self.far_tries.get(&machine).copied().unwrap_or(0);
                // Said when it goes, and the first time it can't be reached.
                if was_up {
                    self.flash(format!("{machine} went away: {why} · trying again"));
                } else if tries == 0 {
                    self.flash(format!("{machine} can't be reached: {why}"));
                }
                self.far_tries.insert(machine.clone(), tries + 1);
                if let Some(m) = self.machines.iter().find(|m| m.name == machine) {
                    far::reach(
                        m.clone(),
                        far::again_after(tries),
                        self.far_follow.clone(),
                        self.far_tx.clone(),
                    );
                }
                if self.review.is_some() {
                    self.refresh_review().await?;
                }
            }
            // Its terminals are this machine's, listed already: once is enough.
            far::FarEvent::Itself { machine } => {
                self.far_tries.remove(&machine);
                self.flash(format!(
                    "{machine} is this machine: its terminals are listed once"
                ));
            }
        }
        Ok(Flow::Continue)
    }

    fn current(&self) -> Option<&TerminalInfo> {
        let id = self.selected.as_ref()?;
        self.terms.iter().find(|t| &t.id == id)
    }

    fn upsert(&mut self, t: TerminalInfo) {
        match self.terms.iter_mut().find(|x| x.id == t.id) {
            Some(slot) => *slot = t,
            None => self.terms.push(t),
        }
        // Its project, or whether anything there still runs, may have changed.
        self.sort_terms();
    }

    async fn select(&mut self, id: String) -> Result<()> {
        self.scroll = None;
        // Picking the terminal you're already on attaches nothing new, but it still
        // counts as looking at it: Ctrl-b a clears a refusal on the terminal you're on.
        // One shown in another pane is gone to there; any other comes to this pane.
        match self.pane_of(&id) {
            Some(p) if p != self.panes.focus => {
                let zoomed = self.panes.zoom;
                self.panes.focus = p;
                self.panes.zoom = false;
                if zoomed {
                    self.resize_view().await;
                }
            }
            Some(_) => {}
            None => self.attach(&id).await?,
        }
        self.selected = Some(id.clone());
        self.take_size(&id).await;
        if let Some(t) = self.terms.iter().find(|t| t.id == id).cloned()
            && t.attention.as_ref().is_some_and(|a| a.reason == "notice")
        {
            self.notices_shown.remove(&t.id);
            self.flash_notice(&t);
        }
        if let Ok(v) = self.call("terminal.ack", json!({"id": id})).await
            && let Ok(t) = serde_json::from_value::<TerminalInfo>(v)
        {
            self.upsert(t);
        }
        Ok(())
    }

    /// Show a terminal in the focused pane, instead of the one it showed.
    async fn attach(&mut self, id: &str) -> Result<()> {
        if let Some(v) = self.views.remove(&self.panes.focus) {
            let _ = self.call("terminal.detach", json!({"id": v.id})).await;
        }
        let (rows, cols) = self.pane_size();
        let r = self
            .call(
                "terminal.attach",
                json!({"id": id, "rows": rows, "cols": cols}),
            )
            .await?;
        let parser = screen_of(
            r["rows"].as_u64().unwrap_or(24),
            r["cols"].as_u64().unwrap_or(80),
            &b64()
                .decode(r["snapshot"].as_str().unwrap_or(""))
                .unwrap_or_default(),
        );
        self.views.insert(
            self.panes.focus,
            View {
                id: id.to_string(),
                parser,
                osc: OscGuard::default(),
            },
        );
        Ok(())
    }

    async fn new_shell(&mut self) -> Result<()> {
        let (rows, cols) = self.pane_size();
        // New shells start where the current one works now, on its machine. Only a local
        // server gets our env; another machine's uses its own login env.
        let machine = self
            .current()
            .and_then(|t| far::machine_of(&t.id))
            .map(str::to_string);
        let here = |t: &TerminalInfo| match t.dir.is_empty() {
            true => t.cwd.clone(),
            false => t.dir.clone(),
        };
        let params = if self.local && machine.is_none() {
            let cwd = self
                .current()
                .map(here)
                .filter(|c| std::path::Path::new(c).is_dir())
                .or_else(|| {
                    std::env::current_dir()
                        .ok()
                        .map(|d| d.display().to_string())
                });
            json!({"cwd": cwd, "env": std::env::vars().collect::<BTreeMap<_, _>>(), "rows": rows, "cols": cols,
                   "parent": std::env::var("ODNU_TERMINAL_ID").ok()})
        } else {
            json!({"cwd": self.current().map(here), "rows": rows, "cols": cols})
        };
        let v = self
            .call_on(machine.as_deref(), "terminal.run", params)
            .await?;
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
        // The next one not shown in another pane: this pane goes through the rest.
        let next = (1..=n)
            .map(|k| &self.terms[((at + delta * k).rem_euclid(n)) as usize])
            .find(|t| self.pane_of(&t.id).is_none_or(|p| p == self.panes.focus))
            .map(|t| t.id.clone());
        match next {
            Some(id) => self.select(id).await,
            None => Ok(()),
        }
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

    /// Ctrl-b x: end the program, which leaves the terminal to restart or read. On one
    /// that has ended, the first Ctrl-b x says what a second one soon after removes for
    /// good: the terminal, its command and its output.
    async fn kill_or_remove(&mut self) -> Result<()> {
        let Some(t) = self.current().cloned() else {
            return Ok(());
        };
        if t.life == "running" || t.life == "restarting" {
            self.call("terminal.kill", json!({"id": t.id})).await?;
            self.flash(format!("ending {} ({})", t.name, t.id));
        } else {
            let again = self
                .removing
                .take()
                .is_some_and(|(id, at)| id == t.id && at.elapsed() < REMOVE_AGAIN);
            if !again {
                self.removing = Some((t.id.clone(), Instant::now()));
                self.flash(format!(
                    "Ctrl-b x again to remove {} ({}) for good, with its command and output",
                    t.name, t.id
                ));
                return Ok(());
            }
            let v = self.call("terminal.rm", json!({"id": t.id})).await?;
            let w = &v["worktree"];
            if w["removed"] == true {
                self.flash(format!(
                    "{} removed, and its worktree and branch, all of it merged",
                    t.name
                ));
            } else if let Some(why) = w["kept"].as_str() {
                self.flash(format!("{} removed; its worktree stays ({why})", t.name));
            }
            self.terms.retain(|x| x.id != t.id);
            self.gone(&t.id).await?;
        }
        Ok(())
    }

    /// Merge a terminal's worktree into the branch it was made from, as `odnu merge`
    /// does (Ctrl-b M, or M on the board), and say how it went. A conflict changes
    /// nothing, and says where.
    async fn merge(&mut self, t: &TerminalInfo) -> Result<()> {
        if t.worktree.is_none() {
            self.flash(format!(
                "{} {} works in no worktree of its own: odnu run --worktree starts one that does",
                t.name, t.id
            ));
            return Ok(());
        }
        let v = self.call("terminal.merge", json!({"id": t.id})).await?;
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let files = v["files"].as_u64().unwrap_or(0);
        // The merge first: a narrow window cuts the end off.
        self.flash(format!(
            "{} merged into {} as {}: {files} file{}{}",
            s("branch"),
            s("into"),
            s("commit"),
            if files == 1 { "" } else { "s" },
            match v["committed"] == true {
                true => ", with what it hadn't committed",
                false => "",
            }
        ));
        Ok(())
    }

    /// A terminal went away: its pane closes, or, the last pane, shows the first
    /// terminal left (`odnu run` leaves instead).
    async fn gone(&mut self, id: &str) -> Result<Flow> {
        let Some(p) = self.pane_of(id) else {
            return Ok(Flow::Continue);
        };
        self.views.remove(&p);
        if self.scroll.as_ref().is_some_and(|s| s.id == id) {
            self.scroll = None;
        }
        let focused = p == self.panes.focus;
        if self.panes.close(p) {
            self.resize_view().await;
            if focused {
                self.scroll = None;
                match self.view().map(|v| v.id.clone()) {
                    Some(next) => self.select(next).await?,
                    None => self.selected = None,
                }
            }
            return Ok(Flow::Continue);
        }
        self.scroll = None;
        self.selected = None;
        if self.exit_with_program {
            return Ok(Flow::Quit(0));
        }
        if let Some(first) = self.first().map(|t| t.id.clone()) {
            self.select(first).await?;
        }
        Ok(Flow::Continue)
    }

    /// The first terminal there is to show: an earlier run's only holds turns.
    fn first(&self) -> Option<&TerminalInfo> {
        self.terms.iter().find(|t| !t.restored)
    }

    async fn send_input(&mut self, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        if self.away.is_some() {
            bytes.clear();
            self.flash("the server is restarting: one moment");
            return;
        }
        let Some(t) = self.current() else {
            bytes.clear();
            return;
        };
        if t.life != "running" {
            bytes.clear();
            self.flash("not running: Ctrl-b r restarts, Ctrl-b x twice removes");
            return;
        }
        // The reviewer's tasks come from Odnu: an Enter typed into it (a prompt, not an
        // answer to its menu) waits for a second one.
        let (reviewer, blocked) = (t.reviewer, t.summary == "blocked");
        let label = format!("{} {}", t.name, t.id);
        let id = t.id.clone();
        let held = self
            .enter_held
            .take()
            .filter(|(h, at)| *h == id && at.elapsed() < ENTER_HOLD);
        if held.is_some() && bytes.first() == Some(&b'\r') {
            // Sent anyway: the second Enter is the first one.
        } else if reviewer
            && !blocked
            && let Some(at) = bytes.iter().position(|b| *b == b'\r')
        {
            bytes.truncate(at);
            self.enter_held = Some((id.clone(), Instant::now()));
            self.flash(format!(
                "{label} is the reviewer: Odnu types its tasks in · Enter again sends this to it anyway"
            ));
        }
        if bytes.is_empty() {
            return;
        }
        self.take_size(&id).await;
        let data = b64().encode(&*bytes);
        bytes.clear();
        let Some(t) = self.current() else { return };
        let notice = t.attention.as_ref().is_some_and(|a| a.reason == "notice")
            && t.notice
                .as_ref()
                .is_some_and(|n| now_ms().saturating_sub(n.at_ms) >= NOTICE_FRESH_MS);
        match self
            .call("terminal.send", json!({"id": id, "data": data}))
            .await
        {
            Ok(_) => self.typed = Some((id.clone(), Instant::now())),
            Err(e) => self.flash(format!("{e}")),
        }
        // A notice on the terminal you're on waits until you look: typing into it is
        // looking, once the notice has been up long enough to be seen.
        if notice {
            let _ = self.call("terminal.ack", json!({"id": id})).await;
        }
    }

    /// The terminal used here (picked, typed into, clicked, scrolled) takes the size of
    /// its pane, when another screen showing it (a phone's, say) has made it that
    /// screen's size: the screen in use decides, and the server lays the text out again
    /// for it.
    async fn take_size(&mut self, id: &str) {
        let size = self.pane_size();
        let fits = |v: &View| {
            let (rows, cols) = v.parser.screen().size();
            (rows.get(), cols.get()) == size
        };
        if self.current().is_some_and(|t| t.wrapped)
            || self
                .views
                .get(&self.panes.focus)
                .is_none_or(|v| v.id != id || fits(v))
        {
            return;
        }
        let asked = json!({"id": id, "rows": size.0, "cols": size.1});
        if let Ok(r) = self.call("terminal.resize", asked).await
            && let Some(v) = self.views.get_mut(&self.panes.focus)
            && v.id == id
        {
            // The snapshot that follows draws it at that size; until it comes, the view
            // is that size, so the next key doesn't ask again.
            let rows = r["rows"].as_u64().unwrap_or(u64::from(size.0));
            let cols = r["cols"].as_u64().unwrap_or(u64::from(size.1));
            v.parser.set_size(nz(rows), nz(cols));
        }
    }

    /// Every pane's terminal at its pane's size (zoomed: the focused one; the others
    /// keep theirs until they show again).
    async fn resize_view(&mut self) {
        for (p, _, body) in self.placed() {
            let Some(id) = self.views.get(&p).map(|v| v.id.clone()) else {
                continue;
            };
            let _ = self
                .call(
                    "terminal.resize",
                    json!({"id": id, "rows": body.height.max(2), "cols": body.width.max(2)}),
                )
                .await;
        }
    }

    /// What was read from the terminal: keys, and mouse reports while the mouse is ours.
    /// With it, whether there may be something new to draw: not when all of it was the
    /// pointer moving with no button held, which only goes on to a program that asked
    /// for every move (and that program draws whatever it does with them).
    async fn on_input(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<(Flow, bool)> {
        let mut changed = false;
        for input in split_input(&mut self.pending, bytes) {
            match input {
                Input::Keys(keys) => {
                    changed = true;
                    if let Flow::Quit(code) = self.on_keys(&keys, prefix).await? {
                        return Ok((Flow::Quit(code), true));
                    }
                }
                Input::Mouse(m) => {
                    changed |= !m.hover();
                    if let Err(e) = self.on_mouse(m).await {
                        self.flash(format!("{e:#}"));
                        changed = true;
                    }
                }
            }
        }
        Ok((Flow::Continue, changed))
    }

    async fn on_keys(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<Flow> {
        let mut rest = bytes;
        loop {
            if self.renaming.is_some() {
                match self.on_rename_keys(rest).await {
                    Some(at) => rest = &rest[at..],
                    None => return Ok(Flow::Continue),
                }
                continue;
            }
            if self.review.is_some() {
                return self.on_review_keys(rest, prefix).await;
            }
            if self.board.is_some() {
                return self.on_board_keys(rest, prefix).await;
            }
            if self.reading().is_some() {
                match self.on_scroll_keys(rest) {
                    Some(at) => rest = &rest[at..],
                    None => return Ok(Flow::Continue),
                }
                continue;
            }
            match self.on_terminal_keys(rest, prefix).await? {
                Step::Done(flow) => return Ok(flow),
                Step::Rest(at) => rest = &rest[at..],
            }
        }
    }

    /// Keys for the selected terminal, and Ctrl-b commands.
    async fn on_terminal_keys(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<Step> {
        let mut pass = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if !*prefix {
                // Just after a border moved by keys, more of the same keys move it on.
                let key = &bytes[i..(i + 6).min(bytes.len())];
                if let Some((dir, by)) = resize_key(key)
                    && self.resizing.is_some_and(|t| t.elapsed() < RESIZE_REPEAT)
                {
                    self.send_input(&mut pass).await;
                    self.resize_pane(dir, by).await;
                    i += 6;
                    continue;
                }
                self.resizing = None;
                if bytes[i] == PREFIX {
                    *prefix = true;
                } else {
                    pass.push(bytes[i]);
                }
                i += 1;
                continue;
            }
            *prefix = false;
            self.send_input(&mut pass).await;
            let result = match next_key(bytes, &mut i) {
                b"d" => return Ok(Step::Done(Flow::Quit(0))),
                b"c" => self.new_shell().await,
                b"n" | b"j" => self.cycle(1).await,
                b"p" | b"k" => self.cycle(-1).await,
                b"a" => self.next_attention().await,
                b"v" => {
                    self.open_review().await?;
                    // Whatever followed in this read belongs to the review keys.
                    return Ok(Step::Rest(i));
                }
                b"%" => self.split(panes::Dir::Across).await,
                b"\"" => self.split(panes::Dir::Down).await,
                b"o" => self.next_pane().await,
                b"z" => self.zoom().await,
                key if resize_key(key).is_some() => {
                    if let Some((dir, by)) = resize_key(key) {
                        self.resize_pane(dir, by).await;
                    }
                    Ok(())
                }
                b"!" => self.close_pane().await,
                key @ (b"\x1b[A" | b"\x1b[B" | b"\x1b[C" | b"\x1b[D" | b"\x1bOA" | b"\x1bOB"
                | b"\x1bOC" | b"\x1bOD") => {
                    let (dx, dy) = match key[2] {
                        b'A' => (0, -1),
                        b'B' => (0, 1),
                        b'C' => (1, 0),
                        _ => (-1, 0),
                    };
                    match self.panes.toward(self.layout().main, dx, dy) {
                        Some(p) => self.focus_pane(p).await,
                        None => Ok(()),
                    }
                }
                b"b" => {
                    self.open_board(self.selected.clone());
                    // Whatever followed in this read belongs to the board's keys.
                    return Ok(Step::Rest(i));
                }
                // Scrollback; PgUp starts a page up, as in tmux.
                key @ (b"[" | b"\x1b[5~") => match self.open_scrollback(true).await {
                    Ok(true) => {
                        if key != b"[" {
                            let rows = self.body().height as isize;
                            self.scroll_by(-rows, false);
                        }
                        // Whatever followed in this read belongs to the scrollback keys.
                        return Ok(Step::Rest(i));
                    }
                    Ok(false) => Ok(()),
                    Err(e) => Err(e),
                },
                b"y" => match self.open_copy_view().await {
                    // Whatever followed in this read belongs to its keys.
                    Ok(true) => return Ok(Step::Rest(i)),
                    Ok(false) => Ok(()),
                    Err(e) => Err(e),
                },
                b"m" => {
                    self.toggle_mouse();
                    Ok(())
                }
                b"x" => self.kill_or_remove().await,
                b"," => {
                    if let Some(t) = self.current() {
                        self.renaming = Some((t.id.clone(), t.name.clone().into_bytes()));
                    }
                    // Whatever followed in this read is the name being typed.
                    return Ok(Step::Rest(i));
                }
                b"M" => match self.current().cloned() {
                    Some(t) => self.merge(&t).await,
                    None => Ok(()),
                },
                b"r" => match self.current().map(|t| t.id.clone()) {
                    Some(id) => self
                        .call("terminal.restart", json!({"id": id}))
                        .await
                        .map(|_| ()),
                    None => Ok(()),
                },
                b"s" => {
                    let shown = self.layout().sidebar.is_some();
                    self.sidebar = Some(!shown);
                    if !shown && self.width < SIDEBAR_MIN {
                        self.flash(format!(
                            "the sidebar needs a window {SIDEBAR_MIN} columns wide"
                        ));
                    }
                    self.side_follows = None;
                    self.resize_view().await;
                    Ok(())
                }
                &[n @ b'1'..=b'9'] => {
                    match self.terms.get((n - b'1') as usize).map(|t| t.id.clone()) {
                        Some(id) => self.select(id).await,
                        None => Ok(()),
                    }
                }
                &[PREFIX] => {
                    pass.push(PREFIX);
                    Ok(())
                }
                _ => {
                    self.flash(HELP);
                    Ok(())
                }
            };
            if let Err(e) = result {
                self.flash(format!("{e:#}"));
            }
        }
        self.send_input(&mut pass).await;
        Ok(Step::Done(Flow::Continue))
    }

    /// The scrollback being read, if it is the selected terminal's.
    /// A new selection: the sidebar scrolls as little as it takes to show it, once,
    /// so the wheel can still look elsewhere afterwards.
    fn follow_selection(&mut self) {
        if self.side_follows == self.selected {
            return;
        }
        let Some(sb) = self.layout().sidebar else {
            return;
        };
        self.side_follows = self.selected.clone();
        let entries = side_rows(&self.terms, self.selected.as_deref());
        let Some(at) = self.selected.as_ref().and_then(|id| {
            entries
                .iter()
                .position(|e| matches!(e, SideRow::Term(i) if &self.terms[*i].id == id))
        }) else {
            return;
        };
        let win = side_window(sb.height, &entries, self.side_top);
        self.side_top = side_follow(sb.height, &entries, win, at);
    }

    fn reading(&self) -> Option<&Scrollback> {
        let s = self.scroll.as_ref()?;
        (self.view()?.id == s.id).then_some(s)
    }

    /// The copy view shows.
    fn copying(&self) -> bool {
        self.reading().is_some_and(|s| s.whole)
    }

    /// Where scrollback is drawn: the focused pane, or the whole window above the
    /// footer in the copy view.
    fn reading_area(&self) -> Rect {
        let footer = self.layout().footer;
        match self.copying() {
            true => Rect {
                x: 0,
                y: 0,
                width: footer.width,
                height: footer.y,
            },
            false => self.body(),
        }
    }

    /// Starts reading the selected terminal's scrollback, from a copy taken now, at the
    /// bottom. `say` why not when there is nothing to read (Ctrl-b [ asked; the wheel
    /// says only when the program draws a full screen of its own).
    async fn open_scrollback(&mut self, say: bool) -> Result<bool> {
        if self.reading().is_some() {
            return Ok(true);
        }
        let Some(id) = self.view().map(|v| v.id.clone()) else {
            return Ok(false);
        };
        if !self.history {
            self.flash("no scrollback from this server: it started before corral 0.8, and has it once it restarts");
            return Ok(false);
        }
        self.take_size(&id).await;
        let r = self.call("terminal.history", json!({"id": id})).await?;
        if r["alternate_screen"].as_bool() == Some(true) {
            self.flash("this program draws a full screen of its own: its own keys scroll it");
            return Ok(false);
        }
        let lines = strings(&r["lines"]);
        let rows = self.body().height as usize;
        if lines.len() <= rows {
            if say {
                self.flash("nothing has scrolled off this screen yet");
            }
            return Ok(false);
        }
        let top = lines.len() - rows;
        let cols = r["cols"].as_u64().unwrap_or(80) as u16;
        self.scroll = Some(Scrollback::new(id, lines, top, cols));
        Ok(true)
    }

    /// The copy view (Ctrl-b y): the selected terminal's history and screen, from a copy
    /// taken now, alone in the window and at the bottom, with scrollback's keys. The
    /// mouse goes back to your terminal meanwhile (`sync_mouse`), so a drag, or a press
    /// and hold on a phone, selects only that text.
    async fn open_copy_view(&mut self) -> Result<bool> {
        let Some(v) = self.view() else {
            self.flash("no terminal to copy from: Ctrl-b c starts a shell");
            return Ok(false);
        };
        let id = v.id.clone();
        let screen = v.parser.screen();
        let cols = screen.size().1.get();
        let shown: Vec<String> = screen.rows_formatted(0, cols).collect();
        // A server before 0.8 gives no history: the screen alone, then.
        let (lines, cols) = match self.history {
            true => {
                let r = self.call("terminal.history", json!({"id": id})).await?;
                let cols = r["cols"].as_u64().map_or(cols, |c| c as u16);
                (strings(&r["lines"]), cols)
            }
            false => (shown, cols),
        };
        let rows = self.layout().footer.y as usize;
        let mut s = Scrollback::new(id, lines, 0, cols);
        s.top = s.max_top(rows);
        s.whole = true;
        self.scroll = Some(s);
        Ok(true)
    }

    /// Moves through the scrollback. The wheel scrolling down to the bottom goes back to
    /// the live screen, as in most terminals; keys stay until q.
    fn scroll_by(&mut self, delta: isize, wheel: bool) {
        let rows = self.reading_area().height as usize;
        let Some(s) = self.scroll.as_mut() else {
            return;
        };
        let max = s.max_top(rows);
        s.top = (s.top.min(max) as isize)
            .saturating_add(delta)
            .clamp(0, max as isize) as usize;
        if wheel && delta > 0 && s.top == max {
            self.scroll = None;
        }
    }

    /// Keys while reading scrollback. If one leaves it, returns where the rest of
    /// `bytes` starts, to go on as ordinary input.
    fn on_scroll_keys(&mut self, bytes: &[u8]) -> Option<usize> {
        let rows = self.reading_area().height.max(1) as isize;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == PREFIX {
                // Ctrl-b works as ever.
                self.scroll = None;
                return Some(i);
            }
            if self.scroll.as_ref().is_some_and(|s| s.typing.is_some()) {
                let key = next_key(bytes, &mut i);
                self.type_search(key);
                continue;
            }
            match next_key(bytes, &mut i) {
                // Nothing here reaches the program: not even Ctrl-c, which leaves.
                b"q" | b"\x1b" | b"\r" | b"\x03" => {
                    self.scroll = None;
                    return Some(i);
                }
                b"j" | b"\x1b[B" | b"\x1bOB" => self.scroll_by(1, false),
                b"k" | b"\x1b[A" | b"\x1bOA" => self.scroll_by(-1, false),
                b" " | b"f" | b"\x1b[6~" => self.scroll_by(rows, false),
                b"b" | b"\x1b[5~" => self.scroll_by(-rows, false),
                b"d" | b"\x04" => self.scroll_by(rows / 2, false),
                b"u" | b"\x15" => self.scroll_by(-rows / 2, false),
                b"g" | b"\x1b[H" | b"\x1b[1~" | b"\x1bOH" => self.scroll_by(isize::MIN, false),
                b"G" | b"\x1b[F" | b"\x1b[4~" | b"\x1bOF" => self.scroll_by(isize::MAX, false),
                b"/" | b"?" => {
                    if let Some(s) = self.scroll.as_mut() {
                        s.typing = Some((Vec::new(), bytes[i - 1] == b'/'));
                    }
                }
                b"n" | b"N" => match self.last_search.clone() {
                    Some((query, down)) => self.search(&query, down == (bytes[i - 1] == b'n')),
                    None => self.flash("no search yet: / searches down, ? up"),
                },
                _ => self.flash(format!("scrollback: {SCROLL_KEYS}")),
            }
        }
        None
    }

    /// A key while `/` or `?` types a search: Enter looks, Esc lets it go.
    fn type_search(&mut self, key: &[u8]) {
        let Some(s) = self.scroll.as_mut() else {
            return;
        };
        let Some((text, down)) = s.typing.as_mut() else {
            return;
        };
        match key {
            b"\r" => {
                let (query, down) = (String::from_utf8_lossy(text).into_owned(), *down);
                s.typing = None;
                match (query.is_empty(), self.last_search.clone()) {
                    // An empty search looks for the last one again, this way.
                    (true, Some((last, _))) => self.search(&last, down),
                    (true, None) => {}
                    (false, _) => {
                        self.last_search = Some((query.clone(), down));
                        self.search(&query, down);
                    }
                }
            }
            b"\x1b" | b"\x03" => s.typing = None,
            b"\x7f" | b"\x08" => {
                let mut t = String::from_utf8_lossy(text).into_owned();
                t.pop();
                *text = t.into_bytes();
            }
            b"\x15" => text.clear(),
            [b] if *b >= 0x20 => text.push(*b),
            _ => {}
        }
    }

    /// Keys while a new name is typed: Enter names the terminal (an empty name gives
    /// back the automatic one), Esc lets it go. Returns where the keys after it start,
    /// or None when the read ended first.
    async fn on_rename_keys(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut i = 0;
        while i < bytes.len() {
            let key = next_key(bytes, &mut i);
            let Some((id, text)) = self.renaming.as_mut() else {
                return Some(i);
            };
            match key {
                b"\r" => {
                    let (id, name) = (id.clone(), String::from_utf8_lossy(text).trim().to_string());
                    self.renaming = None;
                    match self
                        .call("terminal.rename", json!({"id": id, "name": name}))
                        .await
                    {
                        Ok(info) if name.is_empty() => self.flash(format!(
                            "{id} is {}, after what runs in it",
                            info["name"].as_str().unwrap_or("")
                        )),
                        Ok(_) => {}
                        Err(e) => self.flash(format!("{e:#}")),
                    }
                    return Some(i);
                }
                b"\x1b" | b"\x03" => {
                    self.renaming = None;
                    return Some(i);
                }
                b"\x7f" | b"\x08" => {
                    let mut t = String::from_utf8_lossy(text).into_owned();
                    t.pop();
                    *text = t.into_bytes();
                }
                b"\x15" => text.clear(),
                [b] if *b >= 0x20 => text.push(*b),
                _ => {}
            }
        }
        None
    }

    /// Look for `query` going down or up: on from the match shown, or from the edge of
    /// the screen it goes toward; then show where it was found.
    fn search(&mut self, query: &str, down: bool) {
        let rows = self.body().height.max(1) as usize;
        let Some(s) = self.scroll.as_mut() else {
            return;
        };
        let plain = s.plain.get_or_insert_with(|| plain_lines(&s.lines, s.cols));
        let q: Vec<char> = query.chars().collect();
        let top = s.top.min(s.lines.len().saturating_sub(rows));
        let from = match &s.found {
            Some(f) if f.query == q => (f.line, f.start as i64),
            _ if down => (top, -1),
            _ => ((top + rows).min(s.lines.len()).saturating_sub(1), i64::MAX),
        };
        let say = match find(plain, &q, down, from) {
            None => {
                s.found = None;
                Some(format!("not found: {query}"))
            }
            Some((line, start, round)) => {
                let (index, count) = tally(plain, &q, line, start);
                s.found = Some(Found {
                    query: q,
                    line,
                    start,
                    index,
                    count,
                });
                if line < top || line >= top + rows {
                    s.top = line.saturating_sub(rows / 2).min(s.max_top(rows));
                }
                round.then(|| {
                    if down {
                        "past the last line: on from the first".to_string()
                    } else {
                        "past the first line: on from the last".to_string()
                    }
                })
            }
        };
        if let Some(msg) = say {
            self.flash(msg);
        }
    }

    /// The program in focus asked for every move, and its live screen is in front: the
    /// TUI's own terminal should report every move too, for it. Not while the server
    /// is away, when a move has nowhere to go.
    fn want_moves(&self) -> bool {
        self.mouse
            && self.away.is_none()
            && self.review.is_none()
            && self.board.is_none()
            && self.reading().is_none()
            && self.current().is_some_and(|t| t.life == "running")
            && self.view().is_some_and(|v| {
                v.parser.screen().mouse_protocol_mode() == vt100::MouseProtocolMode::AnyMotion
            })
    }

    /// Asks the TUI's terminal for every move, or stops, when that changed: the program
    /// in focus asked or stopped asking, focus moved, or the review queue, the board or
    /// scrollback came in front of it.
    fn sync_moves(&mut self) {
        let want = self.want_moves();
        if want != self.moves {
            self.moves = want;
            write_out(if want { MOVES_ON } else { MOVES_OFF });
        }
    }

    /// The TUI's terminal reports the mouse as Ctrl-b m left it, except in the copy view,
    /// which hands it back so that a plain drag selects. Off takes every move with it,
    /// and on is presses and drags: the next draw asks for moves again if the program
    /// wants them.
    fn sync_mouse(&mut self) {
        let want = self.mouse && !self.copying();
        if want != self.mouse_sent {
            self.mouse_sent = want;
            set_mouse(want);
            self.moves = false;
        }
    }

    fn toggle_mouse(&mut self) {
        self.mouse = !self.mouse;
        self.sync_mouse();
        self.flash(if self.mouse {
            "mouse on: the wheel scrolls back, a click picks a terminal · Shift-drag selects text"
        } else {
            "mouse off: drag to select text as usual · Ctrl-b m turns it back on"
        });
    }

    async fn on_mouse(&mut self, m: Mouse) -> Result<()> {
        if self.review.is_some() {
            return self.on_review_mouse(m).await;
        }
        if self.board.is_some() {
            return self.on_board_mouse(m).await;
        }
        let l = self.layout();
        if let Some(sb) = l.sidebar
            && m.within(sb)
        {
            let entries = side_rows(&self.terms, self.selected.as_deref());
            let win = side_window(sb.height, &entries, self.side_top);
            let page = (win.end - win.top).saturating_sub(1).max(1);
            let row = m.y - sb.y;
            match m.wheel() {
                Some(d) => self.side_top = win.top.saturating_add_signed(d),
                None if !m.left_press() => {}
                // A click on "↑ n more" or "↓ n more" turns a page.
                None if row < win.y0 => self.side_top = win.top.saturating_sub(page),
                None if row >= win.y0 + win.rows(&entries) => self.side_top = win.top + page,
                None => {
                    // The entry at that row: a terminal opens; a project's line opens
                    // its first terminal, and a folded project unfolds with it.
                    let mut y = win.y0;
                    let mut at = win.top;
                    while at + 1 < win.end && row >= y + entries[at].height() {
                        y += entries[at].height();
                        at += 1;
                    }
                    let pick = match &entries[at] {
                        SideRow::Term(i) => Some(*i),
                        SideRow::Folded { first, .. } => Some(*first),
                        SideRow::Project { .. } => match entries.get(at + 1) {
                            Some(SideRow::Term(i)) => Some(*i),
                            _ => None,
                        },
                    };
                    if let Some(id) = pick.and_then(|i| self.terms.get(i)).map(|t| t.id.clone()) {
                        self.select(id).await?;
                    }
                }
            }
            // Past the end, the next draw stops at the last entry.
            let entries = side_rows(&self.terms, self.selected.as_deref());
            self.side_top = side_window(sb.height, &entries, self.side_top).top;
            return Ok(());
        }
        // A border: the column between panes side by side, or the title of the lower of
        // two, follows a drag.
        if let Some(path) = self.dragging.clone() {
            // A move with no button: it went up outside the terminal, unseen.
            if m.release || m.hover() {
                self.dragging = None;
            } else if m.left_drag() && self.panes.drag(l.main, &path, m.x, m.y) {
                self.resize_view().await;
            }
            return Ok(());
        }
        if m.left_press()
            && let Some(path) = self.panes.border_at(l.main, m.x, m.y)
        {
            self.dragging = Some(path);
            if self.panes.borders(l.main).iter().any(|b| m.within(*b)) {
                return Ok(());
            }
        }
        // A press or the wheel on another pane goes there; its title row only focuses.
        let Some((p, _, body)) = self
            .placed()
            .into_iter()
            .find(|(_, title, body)| m.within(*body) || title.is_some_and(|t| m.within(t)))
        else {
            return Ok(());
        };
        if p != self.panes.focus {
            if m.left_press() || m.wheel().is_some() {
                self.focus_pane(p).await?;
            }
            return Ok(());
        }
        if !m.within(body) {
            return Ok(());
        }
        if self.reading().is_some() {
            match m.wheel() {
                Some(d) => self.scroll_by(d * WHEEL_LINES, true),
                None if m.left_drag() => self.flash(SELECT_HINT),
                None => {}
            }
            return Ok(());
        }
        if (m.left_press() || m.wheel().is_some())
            && let Some(id) = self.view().map(|v| v.id.clone())
        {
            self.take_size(&id).await;
        }
        let Some(v) = self.view() else { return Ok(()) };
        let screen = v.parser.screen();
        let (mode, encoding) = (
            screen.mouse_protocol_mode(),
            screen.mouse_protocol_encoding(),
        );
        let (rows, cols) = screen.size();
        // A program that asked for the mouse gets it, at its own cells; Shift and the
        // wheel still read Odnu's scrollback.
        if mode != vt100::MouseProtocolMode::None && !(m.wheel().is_some() && m.shift()) {
            let (col, row) = (m.x - body.x + 1, m.y - body.y + 1);
            let running = self.current().is_some_and(|t| t.life == "running");
            if running
                && col <= cols.get()
                && row <= rows.get()
                && let Some(mut bytes) = mouse_bytes(m.code, m.release, (col, row), mode, encoding)
            {
                self.send_input(&mut bytes).await;
            }
            return Ok(());
        }
        match m.wheel() {
            Some(-1) => {
                if self.open_scrollback(false).await? {
                    self.scroll_by(-WHEEL_LINES, true);
                }
            }
            None if m.left_drag() => self.flash(SELECT_HINT),
            _ => {}
        }
        Ok(())
    }

    async fn on_review_mouse(&mut self, m: Mouse) -> Result<()> {
        let (list_w, visible) = review_list(self.width, self.height);
        let Some(r) = self.review.as_mut() else {
            return Ok(());
        };
        if r.items.is_empty() {
            return Ok(());
        }
        // The wheel scrolls the diff over the diff, and moves through the list over it.
        if m.x >= list_w {
            if let Some(d) = m.wheel() {
                self.scroll_review(d * WHEEL_LINES);
            }
            return Ok(());
        }
        if let Some(d) = m.wheel() {
            return self.move_review(d).await;
        }
        if m.left_press() && m.y >= 1 {
            let first = review_first(r, visible);
            let at = first + ((m.y - 1) / 2) as usize;
            if at < r.items.len() && at < first + visible {
                r.sel = at;
                r.first = first;
                return self.load_diff().await;
            }
        }
        Ok(())
    }

    async fn on_note(&mut self, note: Note) -> Result<Flow> {
        let p = &note.params;
        // Output goes to the pane that shows its terminal.
        let shown = p["id"].as_str().and_then(|id| self.pane_of(id));
        match note.method.as_str() {
            "terminal.output" if shown.is_some() => {
                let data = b64()
                    .decode(p["data"].as_str().unwrap_or(""))
                    .unwrap_or_default();
                let copies = match shown.and_then(|pane| self.views.get_mut(&pane)) {
                    Some(v) => v.feed(&data),
                    None => Vec::new(),
                };
                if !copies.is_empty()
                    && let Some(id) = p["id"].as_str()
                {
                    self.pass_copies(id, copies);
                }
                if let Some(s) = &mut self.scroll
                    && p["id"].as_str() == Some(s.id.as_str())
                {
                    s.newer = true;
                }
            }
            "terminal.snapshot" if shown.is_some() => {
                let parser = screen_of(
                    p["rows"].as_u64().unwrap_or(24),
                    p["cols"].as_u64().unwrap_or(80),
                    &b64()
                        .decode(p["snapshot"].as_str().unwrap_or(""))
                        .unwrap_or_default(),
                );
                if let Some(v) = shown.and_then(|pane| self.views.get_mut(&pane)) {
                    v.parser = parser;
                    v.osc = OscGuard::default();
                }
            }
            "event" => {
                let ev: Event = serde_json::from_value(p.clone())?;
                let id = ev.terminal.id.clone();
                let mine = self.selected.as_deref() == Some(id.as_str());
                if ev.kind == "removed" {
                    self.terms.retain(|t| t.id != id);
                    return self.gone(&id).await;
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
                    let _ = self.call("terminal.ack", json!({"id": id})).await;
                }
                if turns_changed && self.review.is_some() {
                    self.refresh_review().await?;
                }
            }
            "events.resync" => {
                // One machine's terminals: another machine's resync says which.
                let fresh: Vec<TerminalInfo> =
                    serde_json::from_value(p["terminals"].clone()).unwrap_or_default();
                let machine = p["machine"].as_str().map(str::to_string);
                self.terms
                    .retain(|t| far::machine_of(&t.id) != machine.as_deref());
                self.terms.extend(fresh);
                self.sort_terms();
            }
            "ui.show" => {
                if let Some(id) = p["id"].as_str().map(String::from) {
                    self.show_clicked(id).await;
                }
            }
            _ => {}
        }
        Ok(Flow::Continue)
    }

    /// Whether terminal `id` is there to show: not one that only left its turns.
    fn has(&self, id: &str) -> bool {
        self.terms.iter().any(|t| t.id == id && !t.restored)
    }

    /// Why terminal `id`, whose notification was clicked, can't be shown.
    fn why_not(&self, id: &str) -> String {
        match far::machine_of(id) {
            Some(m) if !self.far.contains_key(m) => {
                format!("{id} can't be shown: {m} isn't connected")
            }
            _ => format!("{id} is gone"),
        }
    }

    /// The notification of terminal `id` was clicked: show it, instead of the board, the
    /// review or whatever else is open.
    async fn show_clicked(&mut self, id: String) {
        if !self.has(&id) {
            return self.flash(self.why_not(&id));
        }
        self.board = None;
        self.review = None;
        self.renaming = None;
        if let Err(e) = self.select(id).await {
            self.flash(format!("{e:#}"));
        }
    }

    /// Split the focused pane (Ctrl-b % or "). The new pane shows the next terminal not
    /// on screen, or a new shell if every one is, and gets the keys.
    async fn split(&mut self, dir: panes::Dir) -> Result<()> {
        let before = self.view().map(|v| v.id.clone());
        if self.panes.split(self.layout().main, dir).is_none() {
            self.flash("no room to split this pane");
            return Ok(());
        }
        self.scroll = None;
        self.resize_view().await;
        let at = before
            .and_then(|id| self.terms.iter().position(|t| t.id == id))
            .unwrap_or(0);
        let n = self.terms.len();
        let next = (1..=n)
            .map(|k| &self.terms[(at + k) % n])
            .find(|t| !t.restored && self.pane_of(&t.id).is_none())
            .map(|t| t.id.clone());
        match next {
            Some(id) => self.select(id).await,
            None => {
                self.selected = None;
                self.new_shell().await
            }
        }
    }

    /// Give a pane the keys (Ctrl-b o, an arrow, a click). Zoomed, every pane shows again.
    async fn focus_pane(&mut self, p: u32) -> Result<()> {
        if p == self.panes.focus {
            return Ok(());
        }
        let zoomed = self.panes.zoom;
        self.panes.focus = p;
        self.panes.zoom = false;
        self.scroll = None;
        if zoomed {
            self.resize_view().await;
        }
        match self.view().map(|v| v.id.clone()) {
            Some(id) => self.select(id).await,
            None => {
                self.selected = None;
                Ok(())
            }
        }
    }

    async fn next_pane(&mut self) -> Result<()> {
        let order = self.panes.order();
        if order.len() < 2 {
            self.flash("one pane: Ctrl-b % or \" splits it");
            return Ok(());
        }
        let at = order
            .iter()
            .position(|p| *p == self.panes.focus)
            .unwrap_or(0);
        self.focus_pane(order[(at + 1) % order.len()]).await
    }

    /// The panes as they are now, kept for the next `odnu ui`: written when they
    /// change, and only while a pane shows a terminal.
    fn save_layout(&mut self) {
        let Some(file) = &self.layout_file else {
            return;
        };
        let shown: BTreeMap<u32, (String, String)> = self
            .views
            .iter()
            .filter_map(|(p, v)| {
                let t = self.terms.iter().find(|t| t.id == v.id)?;
                Some((*p, (t.id.clone(), t.name.clone())))
            })
            .collect();
        if shown.is_empty() {
            return;
        }
        let kept = KeptLayout {
            panes: self.panes.saved(),
            shown,
        };
        let Ok(json) = serde_json::to_string(&kept) else {
            return;
        };
        if json != self.layout_saved && paths_write(file, &json) {
            self.layout_saved = json;
        }
    }

    /// The panes as the last `odnu ui` left them, each showing its terminal again,
    /// found by id or else by name. A pane whose terminal is gone closes. False when
    /// there was nothing to bring back.
    async fn restore_layout(&mut self) -> bool {
        let Some(kept) = self
            .layout_file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice::<KeptLayout>(&b).ok())
        else {
            return false;
        };
        let Some(saved) = panes::Panes::from_saved(kept.panes) else {
            return false;
        };
        let live: Vec<&TerminalInfo> = self.terms.iter().filter(|t| !t.restored).collect();
        let mut found: BTreeMap<u32, String> = BTreeMap::new();
        for p in saved.order() {
            let Some((id, name)) = kept.shown.get(&p) else {
                continue;
            };
            let t = live.iter().find(|t| &t.id == id).or_else(|| {
                live.iter()
                    .find(|t| &t.name == name && far::machine_of(&t.id) == far::machine_of(id))
            });
            if let Some(t) = t
                && !found.values().any(|v| v == &t.id)
            {
                found.insert(p, t.id.clone());
            }
        }
        if found.is_empty() {
            return false;
        }
        let focus = saved.focus;
        self.panes = saved;
        for p in self.panes.order() {
            if !found.contains_key(&p) {
                self.panes.close(p);
            }
        }
        for (p, id) in &found {
            self.panes.focus = *p;
            if self.attach(id).await.is_err() {
                self.panes.close(*p);
            }
        }
        let Some((&p, id)) = found
            .get_key_value(&focus)
            .filter(|(p, _)| self.views.contains_key(p))
            .or_else(|| found.iter().find(|(p, _)| self.views.contains_key(p)))
        else {
            self.panes = panes::Panes::new();
            self.views.clear();
            return false;
        };
        self.panes.focus = p;
        let id = id.clone();
        self.resize_view().await;
        self.select(id).await.is_ok()
    }

    /// Move the focused pane's border along `dir` (Ctrl-b and Alt or Ctrl with an
    /// arrow); for a moment more of those keys go on moving it without Ctrl-b.
    async fn resize_pane(&mut self, dir: panes::Dir, by: i32) {
        self.resizing = Some(Instant::now());
        if self.panes.count() < 2 {
            self.flash("one pane: Ctrl-b % or \" splits it");
        } else if self.panes.resize(self.layout().main, dir, by) {
            self.resize_view().await;
        }
    }

    /// The focused pane fills the screen, or every pane shows again (Ctrl-b z).
    async fn zoom(&mut self) -> Result<()> {
        if self.panes.count() < 2 {
            self.flash("one pane: nothing to zoom");
            return Ok(());
        }
        self.panes.zoom = !self.panes.zoom;
        self.scroll = None;
        self.resize_view().await;
        Ok(())
    }

    /// Close the focused pane (Ctrl-b !). Its terminal keeps running, in the sidebar.
    async fn close_pane(&mut self) -> Result<()> {
        if self.panes.count() < 2 {
            self.flash("the last pane stays (Ctrl-b x ends its program)");
            return Ok(());
        }
        let p = self.panes.focus;
        if let Some(v) = self.views.remove(&p) {
            let _ = self.call("terminal.detach", json!({"id": v.id})).await;
        }
        self.panes.close(p);
        self.scroll = None;
        self.resize_view().await;
        match self.view().map(|v| v.id.clone()) {
            Some(id) => self.select(id).await,
            None => {
                self.selected = None;
                Ok(())
            }
        }
    }

    /// The board fills the screen above the footer.
    fn board_area(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: self.width,
            height: self.height.saturating_sub(1),
        }
    }

    /// The board, on `want` if it is there, else on the card that needs you most.
    fn open_board(&mut self, want: Option<String>) {
        self.scroll = None;
        self.board = Some(board::Board::new(want.as_deref(), &self.terms));
    }

    /// The terminal selected on the board.
    fn board_pick(&self) -> Option<TerminalInfo> {
        let id = self.board.as_ref()?.current(&self.terms)?;
        self.terms.iter().find(|t| t.id == id).cloned()
    }

    /// The board's keys: move, open a terminal or its turn's diff, start a stopped one.
    async fn on_board_keys(&mut self, bytes: &[u8], prefix: &mut bool) -> Result<Flow> {
        let area = self.board_area();
        let mut i = 0;
        while i < bytes.len() {
            let key = next_key(bytes, &mut i);
            if *prefix {
                *prefix = false;
                match key {
                    b"d" => return Ok(Flow::Quit(0)),
                    b"b" => {
                        self.board = None;
                        return Ok(Flow::Continue);
                    }
                    b"v" => {
                        self.board = None;
                        self.open_review().await?;
                        return Ok(Flow::Continue);
                    }
                    _ => {}
                }
                continue;
            }
            let step = match key {
                b"h" | b"\x1b[D" | b"\x1bOD" => Some((-1, 0)),
                b"l" | b"\x1b[C" | b"\x1bOC" => Some((1, 0)),
                b"k" | b"\x1b[A" | b"\x1bOA" => Some((0, -1)),
                b"j" | b"\x1b[B" | b"\x1bOB" => Some((0, 1)),
                _ => None,
            };
            if let Some((dx, dy)) = step {
                if let Some(b) = self.board.as_mut() {
                    b.step(&self.terms, area, dx, dy);
                }
                continue;
            }
            match key {
                [PREFIX] => *prefix = true,
                // Back to the terminal shown before; with none (`odnu board`), out.
                b"q" | b"\x1b" if self.view().is_none() => return Ok(Flow::Quit(0)),
                b"q" | b"\x1b" => {
                    self.board = None;
                    return Ok(Flow::Continue);
                }
                b"\r" | b"o" => {
                    if let Some(t) = self.board_pick() {
                        self.board = None;
                        self.select(t.id).await?;
                        return Ok(Flow::Continue);
                    }
                }
                b"v" => {
                    let Some(t) = self.board_pick() else { continue };
                    if t.turns_unreviewed == 0 {
                        self.flash(format!("{} {}: no turn waits for review", t.name, t.id));
                        continue;
                    }
                    self.board = None;
                    self.open_review().await?;
                    if let Some(r) = self.review.as_mut()
                        && let Some(at) = r.items.iter().position(|x| x.terminal == t.id)
                    {
                        r.sel = at;
                        self.load_diff().await?;
                    }
                    return Ok(Flow::Continue);
                }
                b"r" => {
                    let Some(t) = self.board_pick() else { continue };
                    if t.life == "running" || t.life == "restarting" {
                        self.flash(format!(
                            "{} {} is running; Ctrl-b r in its terminal restarts it",
                            t.name, t.id
                        ));
                        continue;
                    }
                    if let Err(e) = self.call("terminal.restart", json!({"id": t.id})).await {
                        self.flash(format!("{e:#}"));
                    }
                }
                b"M" => {
                    let Some(t) = self.board_pick() else { continue };
                    if let Err(e) = self.merge(&t).await {
                        self.flash(format!("{e:#}"));
                    }
                }
                b"c" => {
                    self.board = None;
                    self.new_shell().await?;
                    return Ok(Flow::Continue);
                }
                _ => self.flash(BOARD_KEYS),
            }
        }
        Ok(Flow::Continue)
    }

    /// On the board, a click opens a card's terminal and the wheel moves along.
    async fn on_board_mouse(&mut self, m: Mouse) -> Result<()> {
        let area = self.board_area();
        if let Some(d) = m.wheel() {
            if let Some(b) = self.board.as_mut() {
                b.wheel(&self.terms, area, d);
            }
            return Ok(());
        }
        if m.left_press()
            && let Some(id) = self
                .board
                .as_ref()
                .and_then(|b| b.hit(area, &self.terms, m.x, m.y))
        {
            self.board = None;
            self.select(id).await?;
        }
        Ok(())
    }

    async fn open_review(&mut self) -> Result<()> {
        self.scroll = None;
        self.review = Some(ReviewView {
            items: Vec::new(),
            sel: 0,
            first: 0,
            shown: None,
            lines: Vec::new(),
            scroll: 0,
            rewind: None,
        });
        self.refresh_review().await
    }

    async fn refresh_review(&mut self) -> Result<()> {
        let items = self.unreviewed().await?;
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
        // What it ran, and Termaxa's verdicts, can come in later.
        let key = ShownTurn {
            terminal: t.terminal.clone(),
            turn: t.turn,
            review: t.review.clone(),
            notes: t.notes.len(),
            reviewing: t.reviewing,
            ran: t.ran.len(),
            judged: t.termaxa.as_ref().map(|g| g.judged),
        };
        if r.shown.as_ref() == Some(&key) {
            return Ok(());
        }
        let diff = self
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
        if t.review == "kept" {
            let fine = crate::proto::leading_note(&t.notes)
                .is_some_and(|n| n.verdict.as_deref() == Some("ok"));
            lines.push(match (t.auto_kept, fine) {
                (true, true) => "kept automatically: the review found it fine · u undoes it".into(),
                (true, false) => "kept automatically: no review was coming · u undoes it".into(),
                (false, _) => "kept · u undoes it".into(),
            });
        } else if t.review == "undone" {
            lines.push("undone · y redoes it".into());
        }
        if let Some(a) = &t.after {
            lines.push(format!(
                "⚠ after {} turn {}, {} {}: this turn may be built on it · R there rewinds both",
                a.name,
                a.turn,
                crate::proto::verdict_mark(a.verdict.as_deref()),
                match a.verdict.as_deref() {
                    Some("look") => "worth a look",
                    _ => "a problem",
                }
            ));
        }
        // What reviews found, the latest last, each wrapped to the pane.
        let (list_w, _) = review_list(self.width, self.height);
        let room = self.width.saturating_sub(list_w + 4) as usize;
        for n in &t.notes {
            let when = board::age(n.at_ms, now_ms());
            lines.push(format!("{} {} · {} · {when} ago", n.mark(), n.word(), n.by));
            for para in n.text.lines() {
                for line in board::wrap(para, room, usize::MAX) {
                    lines.push(format!("  {line}"));
                }
            }
        }
        if t.reviewing {
            lines.push("⧗ being reviewed: its answer comes here".into());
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
        // What Termaxa did with those calls, and what enforcement would have done.
        if let Some(g) = &t.termaxa {
            lines.extend(g.lines());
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

    /// Ask the review command for a second opinion on the selected turn (`a`).
    async fn ask_review(&mut self) {
        let Some(t) = self
            .review
            .as_ref()
            .and_then(|r| r.items.get(r.sel))
            .cloned()
        else {
            return;
        };
        let asked = self
            .call("turns.ask", json!({"id": t.terminal, "turn": t.turn}))
            .await;
        match asked {
            Ok(v) => self.flash(format!(
                "asked {} to review {} turn {}",
                v["by"].as_str().unwrap_or("the review command"),
                t.name,
                t.turn
            )),
            Err(e) => self.flash(format!("{e:#}")),
        }
    }

    async fn move_review(&mut self, delta: isize) -> Result<()> {
        let (_, visible) = review_list(self.width, self.height);
        if let Some(r) = self.review.as_mut() {
            if r.items.is_empty() {
                return Ok(());
            }
            r.sel = (r.sel as isize + delta).clamp(0, r.items.len() as isize - 1) as usize;
            r.first = review_first(r, visible);
        }
        self.load_diff().await
    }

    fn scroll_review(&mut self, delta: isize) {
        if let Some(r) = self.review.as_mut() {
            let max = r.lines.len().saturating_sub(1) as isize;
            r.scroll = (r.scroll as isize + delta).clamp(0, max.max(0)) as usize;
        }
    }

    /// y, u and U: keep or undo the selected turn, or redo it if it was undone.
    async fn review_key(&mut self, key: u8) -> Result<()> {
        let review = self
            .review
            .as_ref()
            .and_then(|r| r.items.get(r.sel))
            .map(|t| t.review.clone());
        match (key, review.as_deref()) {
            (b'y', Some("kept")) => self.flash("already kept · u undoes it"),
            (b'u', Some("undone")) => self.flash("already undone · y redoes it"),
            (b'y', Some("undone")) => self.review_action("redo", false).await?,
            (b'U', Some("undone")) => self.review_action("redo", true).await?,
            (b'y', _) => self.review_action("keep", false).await?,
            _ => self.review_action("undo", key == b'U').await?,
        }
        Ok(())
    }

    async fn review_action(&mut self, action: &str, force: bool) -> Result<()> {
        let Some(t) = self
            .review
            .as_ref()
            .and_then(|r| r.items.get(r.sel).cloned())
        else {
            return Ok(());
        };
        let (did, does) = match action {
            "redo" => ("redid", "redoes"),
            _ => ("undid", "undoes"),
        };
        let res = self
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
                        "{did} {} turn {} · left another agent's {} · backup {backup}",
                        t.name,
                        t.turn,
                        left.join(", ")
                    ),
                    _ => format!("{did} {} turn {} · backup {backup}", t.name, t.turn),
                });
                // On to the next one that waits. With none left, or among those done with,
                // it stays on this one, a key from taking it back.
                if let Some(r) = self.review.as_mut()
                    && waits(&t)
                    && let Some(next) = (r.sel + 1..r.items.len())
                        .chain(0..r.sel)
                        .find(|i| waits(&r.items[*i]))
                {
                    r.sel = next;
                }
                self.refresh_review().await?;
            }
            Ok(v) if !strings(&v["busy"]).is_empty() => {
                self.flash(format!(
                    "{} working in this checkout: wait for its turn to end · U {does} it anyway (its turn would count that as its own change)",
                    strings(&v["busy"]).join(", ")
                ));
            }
            Ok(v) if !strings(&v["shared"]).is_empty() => {
                self.flash(format!(
                    "another agent wrote these too: {} · U {does} it anyway (what it wrote goes to a backup)",
                    strings(&v["shared"]).join(", ")
                ));
            }
            Ok(v) => {
                self.flash(format!(
                    "edited since the turn: {} · U {does} it anyway (your edits go to a backup)",
                    strings(&v["conflicts"]).join(", ")
                ));
            }
            Err(e) => self.flash(format!("{e}")),
        }
        Ok(())
    }

    /// Y: keep every turn the review found fine, in each checkout as far as the first
    /// that has to wait.
    async fn keep_fine(&mut self) -> Result<()> {
        let v = match self.call("turns.keep_fine", json!({})).await {
            Ok(v) => v,
            Err(e) => {
                self.flash(format!("{e}"));
                return Ok(());
            }
        };
        let kept = v["kept"].as_array().map_or(0, |a| a.len());
        let waits: Vec<String> = v["waiting"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| {
                let t: TurnInfo = serde_json::from_value(w["turn"].clone()).ok()?;
                Some(match w["behind"].as_u64().unwrap_or(0) {
                    0 => format!("{} turn {}", t.name, t.turn),
                    n => format!("{} turn {} and {n} after it", t.name, t.turn),
                })
            })
            .collect();
        let s = if kept == 1 { "" } else { "s" };
        self.flash(match (kept, waits.is_empty()) {
            (0, true) => "nothing to keep: no turn waiting has a ✓".to_string(),
            (0, false) => format!("nothing to keep · waiting: {}", waits.join(", ")),
            (k, true) => format!("kept {k} ✓ turn{s}"),
            (k, false) => format!("kept {k} ✓ turn{s} · still waiting: {}", waits.join(", ")),
        });
        if let Some(r) = self.review.as_mut() {
            r.shown = None;
        }
        self.refresh_review().await
    }

    /// R: undo the selected turn and every later one in its checkout, newest first.
    /// The first R says which; a second one soon after does it.
    async fn rewind(&mut self) -> Result<()> {
        let Some(t) = self
            .review
            .as_ref()
            .and_then(|r| r.items.get(r.sel).cloned())
        else {
            return Ok(());
        };
        let names = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| serde_json::from_value::<TurnInfo>(x.clone()).ok())
                .map(|x| format!("{} turn {}", x.name, x.turn))
                .collect()
        };
        let armed = self
            .review
            .as_mut()
            .and_then(|r| r.rewind.take())
            .is_some_and(|(term, turn, at)| {
                term == t.terminal && turn == t.turn && at.elapsed() < Duration::from_secs(5)
            });
        let params = json!({"id": t.terminal, "turn": t.turn, "dry": !armed});
        let v = match self.call("turns.rewind", params).await {
            Ok(v) => v,
            Err(e) => {
                self.flash(format!("{e}"));
                return Ok(());
            }
        };
        if !armed {
            let list = names(&v["turns"]);
            if list.is_empty() {
                self.flash("nothing to undo from this turn");
            } else {
                if let Some(r) = self.review.as_mut() {
                    r.rewind = Some((t.terminal.clone(), t.turn, Instant::now()));
                }
                self.flash(format!(
                    "R again to undo, newest first: {}",
                    list.join(", ")
                ));
            }
            return Ok(());
        }
        let undone = names(&v["undone"]);
        let backup: String = v["backup"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(10)
            .collect();
        let stopped = &v["stopped"];
        let why = if stopped.is_null() {
            None
        } else if let Some(e) = stopped["error"].as_str() {
            Some(e.to_string())
        } else if !strings(&stopped["busy"]).is_empty() {
            Some(format!(
                "{} working in this checkout: wait for its turn to end",
                strings(&stopped["busy"]).join(", ")
            ))
        } else if !strings(&stopped["shared"]).is_empty() {
            Some(format!(
                "another agent wrote these too: {}",
                strings(&stopped["shared"]).join(", ")
            ))
        } else {
            Some(format!(
                "edited since: {}",
                strings(&stopped["conflicts"]).join(", ")
            ))
        };
        self.flash(match (undone.is_empty(), why) {
            (false, None) => format!("undid {} · backup {backup}", undone.join(", ")),
            (true, None) => "nothing to undo from this turn".to_string(),
            (false, Some(why)) => format!(
                "undid {} · then stopped: {why} · odnu rewind --force undoes anyway",
                undone.join(", ")
            ),
            (true, Some(why)) => {
                format!("nothing undone: {why} · odnu rewind --force undoes anyway")
            }
        });
        if let Some(r) = self.review.as_mut() {
            r.shown = None;
        }
        self.refresh_review().await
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
            match next_key(bytes, &mut i) {
                [PREFIX] => *prefix = true,
                b"q" | b"\x1b" => {
                    self.review = None;
                    return Ok(Flow::Continue);
                }
                b"j" | b"\x1b[B" => self.move_review(1).await?,
                b"k" | b"\x1b[A" => self.move_review(-1).await?,
                b"J" | b" " | b"\x1b[6~" => self.scroll_review(page),
                b"K" | b"b" | b"\x1b[5~" => self.scroll_review(-page),
                [k @ (b'y' | b'u' | b'U')] => self.review_key(*k).await?,
                b"Y" => self.keep_fine().await?,
                b"R" => self.rewind().await?,
                b"r" => self.refresh_review().await?,
                b"a" => self.ask_review().await,
                b"o" | b"\r" => {
                    let target = self.review.as_ref().and_then(|r| r.items.get(r.sel)).map(|t| t.terminal.clone());
                    if let Some(id) = target {
                        if let Ok(v) = self.call("terminal.get", json!({"id": id})).await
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
                _ => self.flash("review: y keep or redo · u undo · R rewind · Y keep all ✓ · U undo anyway · a ask for a review · j/k move · J/K scroll · o open · q back"),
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
        let count = |review: &str| r.items.iter().filter(|t| t.review == review).count();
        let (kept, undone) = (count("kept"), count("undone"));
        let n = r.items.len() - kept - undone;
        // Who reviews them, when agents were marked as reviewers (one per project), and
        // whether they can: one that isn't running takes nothing.
        let marked: Vec<String> = self
            .terms
            .iter()
            .filter(|t| t.reviewer)
            .map(|t| {
                let off = if runs(t) { "" } else { " isn't running" };
                format!("{} {}{off}", t.name, t.id)
            })
            .collect();
        let by = match marked.len() {
            0 => String::new(),
            1 => format!(" · reviewer {}", marked[0]),
            _ => format!(" · reviewers {}", marked.join(", ")),
        };
        let waiting = match n {
            0 => "nothing waiting".to_string(),
            1 => "1 turn waiting".to_string(),
            n => format!("{n} turns waiting"),
        };
        let lately = match (kept, undone) {
            (0, 0) => String::new(),
            (k, 0) => format!(" · {k} kept lately"),
            (0, u) => format!(" · {u} undone lately"),
            (k, u) => format!(" · {k} kept and {u} undone lately"),
        };
        let title = format!(" Review · {waiting}{lately}{by}");
        buf.set_stringn(0, 0, &title, w as usize, head.add_modifier(Modifier::BOLD));
        if r.items.is_empty() {
            let msg = "Nothing waiting, and nothing kept or undone lately. Finished agent turns that change files show up here, and u undoes one. q goes back.";
            buf.set_stringn(2, 2, msg, w.saturating_sub(2) as usize, dim);
            return;
        }
        let (list_w, visible) = review_list(w, h);
        let body_h = h.saturating_sub(2);
        let first = review_first(r, visible);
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
                "{}{} · turn {}{}",
                far::machine_of(&t.terminal)
                    .map(|m| format!("{m}:"))
                    .unwrap_or_default(),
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
            // The latest review's verdict leads, in its colour.
            let mut x = 2;
            // Kept or undone, it says so first; behind a turn with ⚑ or ✗, it says which.
            let lead = if !waits(t) {
                Some((format!("{} ·", t.review), Color::DarkGray))
            } else {
                t.after.as_ref().map(|a| {
                    let mark = crate::proto::verdict_mark(a.verdict.as_deref());
                    (
                        format!("after {} {} {mark} ·", a.name, a.turn),
                        Color::Yellow,
                    )
                })
            };
            if let Some((lead, colour)) = &lead {
                let room = (list_w as usize).saturating_sub(x as usize + 1);
                buf.set_stringn(x, y + 1, lead, room, base.fg(*colour));
                x += lead.chars().count() as u16 + 1;
            }
            if t.reviewing {
                buf.set_stringn(x, y + 1, "⧗", 1, base.fg(Color::Cyan));
                x += 2;
            } else if let Some(n) = crate::proto::leading_note(&t.notes) {
                let style = base
                    .fg(verdict_color(n.verdict.as_deref()))
                    .add_modifier(Modifier::BOLD);
                buf.set_stringn(x, y + 1, n.mark(), 1, style);
                x += 2;
            }
            buf.set_stringn(
                x,
                y + 1,
                format!("{warn}{files} · {what}"),
                (list_w as usize).saturating_sub(x as usize + 1),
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
            } else if let Some(verdict) = note_header(line) {
                Style::default()
                    .fg(verdict_color(verdict))
                    .add_modifier(Modifier::BOLD)
            } else if line.starts_with('⚠') {
                Style::default().fg(Color::Yellow)
            } else if line.starts_with('⧗') {
                Style::default().fg(Color::Cyan)
            } else {
                Style::default()
            };
            buf.set_stringn(dx, 1 + row as u16, line, dw, style);
        }
    }

    fn draw(&self, f: &mut Frame) {
        // Laid out for the size the TUI last took (see `fit`). A terminal that changed
        // since gets nothing this time and is drawn again at once, at its new size:
        // drawing past its edge is a panic in ratatui. Under 3 rows there is no room.
        let area = f.area();
        if area.height < 3 || (area.width, area.height) != (self.width, self.height) {
            return;
        }
        let l = self.layout();
        if self.review.is_some() {
            let area = f.area();
            let buf = f.buffer_mut();
            self.draw_review(buf, area);
            self.draw_footer(buf, l.footer);
            return;
        }
        if let Some(b) = &self.board {
            let area = self.board_area();
            let buf = f.buffer_mut();
            b.draw(buf, area, &self.terms, now_ms(), self.spin);
            self.draw_footer(buf, l.footer);
            return;
        }
        if self.copying()
            && let Some(s) = self.reading()
        {
            let area = self.reading_area();
            let buf = f.buffer_mut();
            fill(buf, area, Style::default());
            draw_scrollback(buf, area, s, false);
            self.draw_footer(buf, l.footer);
            return;
        }
        let mut cursor = None;
        {
            let buf = f.buffer_mut();
            let dim = Style::default().fg(Color::DarkGray);
            if let Some(sb) = l.sidebar {
                self.draw_sidebar(buf, sb);
                for y in 0..sb.height {
                    buf.set_stringn(sb.width, y, "│", 1, dim);
                }
            }
            for b in self.panes.borders(l.main) {
                for y in b.y..b.y + b.height {
                    buf.set_stringn(b.x, y, "│", 1, dim);
                }
            }
            // With more than one pane on screen, the focused one's title says so.
            let many = self.panes.place(l.main).len() > 1;
            for (p, title, body) in self.placed() {
                let focused = p == self.panes.focus;
                let view = self.views.get(&p);
                if let Some(title) = title {
                    let t = view.and_then(|v| self.terms.iter().find(|t| t.id == v.id));
                    self.draw_header(buf, title, t, many.then_some(focused));
                }
                match (view, if focused { self.reading() } else { None }) {
                    (Some(_), Some(s)) => draw_scrollback(buf, body, s, true),
                    (Some(v), None) => {
                        let screen = v.parser.screen();
                        draw_screen(buf, body, screen);
                        let t = self.terms.iter().find(|t| t.id == v.id);
                        if let Some(to) = t.and_then(|t| t.lent_to.as_deref()) {
                            draw_lent(buf, body, screen.size(), to);
                        }
                        let (r, c) = screen.cursor_position();
                        if focused && !screen.hide_cursor() && r < body.height && c < body.width {
                            cursor = Some((body.x + c, body.y + r));
                        }
                    }
                    (None, _) => {
                        let msg = "No terminal selected. Ctrl-b c starts a shell.";
                        buf.set_stringn(
                            body.x + 2,
                            body.y + 1,
                            msg,
                            body.width.saturating_sub(2) as usize,
                            dim,
                        );
                    }
                }
            }
            self.draw_footer(buf, l.footer);
        }
        if let Some(pos) = cursor {
            f.set_cursor_position(pos);
        }
    }

    /// Takes the terminal's size as it is now, should a resize have gone unheard: one
    /// that came before the TUI listened for them, as when it starts in a pane that is
    /// laid out again meanwhile, or one whose signal waits behind other events.
    async fn fit(&mut self) {
        let Ok((w, h)) = crossterm::terminal::size() else {
            return;
        };
        if (w, h) != (self.width, self.height) {
            self.width = w;
            self.height = h;
            self.side_follows = None;
            self.resize_view().await;
        }
    }

    fn draw_sidebar(&self, buf: &mut Buffer, area: Rect) {
        let selected = self.selected.as_deref();
        draw_side(buf, area, &self.terms, selected, self.side_top, self.spin);
    }

    /// A pane's title: its terminal's name, id and status. `focus` is set when panes
    /// share the screen: the focused one is marked, the others dimmed.
    fn draw_header(
        &self,
        buf: &mut Buffer,
        area: Rect,
        t: Option<&TerminalInfo>,
        focus: Option<bool>,
    ) {
        let style = match focus {
            Some(true) => Style::default().bg(Color::Indexed(238)),
            _ => Style::default().bg(Color::Indexed(235)),
        };
        fill(buf, area, style);
        if focus == Some(true) {
            buf.set_stringn(area.x, area.y, "▌", 1, style.fg(Color::Cyan));
        }
        let Some(t) = t else { return };
        let style = if focus == Some(false) {
            style.fg(Color::Gray)
        } else {
            style
        };
        let (_, color) = label_of(t);
        let mut x = area.x + 1;
        let mut put = |buf: &mut Buffer, text: &str, st: Style| {
            let room = (area.x + area.width).saturating_sub(x) as usize;
            let (nx, _) = buf.set_stringn(x, area.y, text, room, st);
            x = nx;
        };
        put(buf, &t.name, style.add_modifier(Modifier::BOLD));
        put(buf, &format!(" {} · ", t.id), style.fg(Color::DarkGray));
        if t.reviewer {
            put(
                buf,
                "reviewer · ",
                style.fg(Color::Cyan).add_modifier(Modifier::BOLD),
            );
        }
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
        if let Some(w) = &t.worktree {
            put(buf, &format!(" · {}", w.branch), style.fg(Color::DarkGray));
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
        if let Some(since) = self.away {
            let msg = format!(
                "the server went away ({}s ago): its terminals are still running; reconnecting · ^b d detach",
                since.elapsed().as_secs()
            );
            buf.set_stringn(
                area.x + 1,
                area.y,
                msg,
                area.width.saturating_sub(1) as usize,
                Style::default().fg(Color::Yellow),
            );
            return;
        }
        if let Some((id, text)) = &self.renaming {
            let prompt = format!("rename {id}: {}", String::from_utf8_lossy(text));
            buf.set_stringn(
                area.x + 1,
                area.y,
                &prompt,
                area.width.saturating_sub(1) as usize,
                Style::default(),
            );
            let w = prompt.chars().count() as u16 + 1;
            buf.set_stringn(
                area.x + w,
                area.y,
                " Enter names it · empty: named after what runs in it · Esc lets go",
                area.width.saturating_sub(w) as usize,
                style,
            );
            return;
        }
        let text = match &self.flash {
            Some((m, at, ttl)) if at.elapsed() < *ttl => {
                buf.set_stringn(area.x + 1, area.y, m, area.width.saturating_sub(1) as usize, Style::default().fg(Color::Yellow));
                return;
            }
            _ if self.review.is_some() => {
                "y keep or redo · u undo · R rewind · Y keep all ✓ · U undo anyway · a ask for a review · j/k move · J/K scroll · o open terminal · r refresh · q back".to_string()
            }
            _ if self.board.is_some() => BOARD_KEYS.to_string(),
            _ if self.reading().is_some() => {
                let Some(s) = self.reading() else { return };
                if let Some((text, down)) = &s.typing {
                    let prompt = format!("{}{}", if *down { "/" } else { "?" }, String::from_utf8_lossy(text));
                    buf.set_stringn(area.x + 1, area.y, &prompt, area.width.saturating_sub(1) as usize, Style::default());
                    let w = prompt.chars().count() as u16 + 1;
                    buf.set_stringn(area.x + w, area.y, " Enter looks · Esc lets go", area.width.saturating_sub(w) as usize, style);
                    return;
                }
                let since = if s.newer { " · more output since: q shows it" } else { "" };
                let found = match &s.found {
                    Some(f) => format!(" · {}: {} of {}", f.query.iter().collect::<String>(), f.index, f.count),
                    None => String::new(),
                };
                if s.whole {
                    // What leaves first: a phone shows only the start.
                    let rows = self.reading_area().height as usize;
                    let top = s.top.min(s.max_top(rows));
                    let last = (top + rows).min(s.lines.len());
                    let keys = SCROLL_KEYS.trim_start_matches("q back · ");
                    format!("copy view · q back · select as usual: drag, or press and hold · lines {}–{last} of {}{since}{found} · {keys}", top + 1, s.lines.len())
                } else {
                    format!("scrollback{since}{found} · {SCROLL_KEYS}")
                }
            }
            _ if self.layout().sidebar.is_some() => {
                let waiting: u32 = self.terms.iter().map(|t| t.turns_unreviewed).sum();
                let review = if waiting > 0 { format!("v review ({waiting})") } else { "v review".into() };
                format!("^b c new · n/p switch · 1-9 pick · a needs-you · b board · {review} · % \" split · o pane · [ scroll · y copy · x kill · r restart · , rename · s sidebar · d detach")
            }
            _ => match self.current() {
                Some(t) if t.reviewer => format!("{} {} · the reviewer: Odnu types its tasks in · {} · ^b d detach · ^b [ scroll · ^b y copy · ^b s sidebar", t.name, t.id, t.summary),
                Some(t) => format!("{} {} · {} · ^b d detach · ^b [ scroll · ^b y copy · ^b s sidebar", t.name, t.id, t.summary),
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

/// Greet a server and take its terminals: whether it gives scrollback, its instance,
/// and the list.
async fn greet(client: &Client) -> Result<(bool, Option<String>, Vec<TerminalInfo>)> {
    let hello = client.call("hello", json!({"client": "odnu-tui"})).await?;
    if hello["protocol"].as_u64() != Some(crate::proto::PROTOCOL as u64) {
        return Err(anyhow!(
            "server speaks protocol {}, this client speaks {}",
            hello["protocol"],
            crate::proto::PROTOCOL
        ));
    }
    let history = strings(&hello["features"]).iter().any(|f| f == "history");
    let instance = hello["instance"].as_str().map(String::from);
    let snap = client.call("events.subscribe", json!({})).await?;
    let mut terms: Vec<TerminalInfo> = serde_json::from_value(snap["terminals"].clone())?;
    terms.sort_by_key(|t| sort_key(&t.id));
    Ok((history, instance, terms))
}

/// Tell the server this is the window clicked notifications open in: the terminal clicked
/// for it, if one was. A server from before 0.27 has none to tell of.
async fn window_for_clicks(client: &Client) -> Option<String> {
    let v = client.call("ui.window", json!({})).await.ok()?;
    v["id"].as_str().map(String::from)
}

impl Ui {
    /// Try once to reach the next server (starting one if need be). Back, the same
    /// terminal is on screen, or the first if it's gone.
    async fn reconnect(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<Note>> {
        let client = Client::open(&self.session, self.via.as_deref())
            .await
            .ok()?;
        let notes = client.take_notes();
        let (history, instance, terms) = greet(&client).await.ok()?;
        let clicked = match self.clicks {
            true => window_for_clicks(&client).await,
            false => None,
        };
        self.client = client;
        self.history = history;
        self.far_follow.own = instance;
        // The other machines' terminals stay: only this machine's server restarted.
        self.terms.retain(|t| far::machine_of(&t.id).is_some());
        self.terms.extend(terms);
        self.sort_terms();
        self.away = None;
        self.ended = false;
        self.scroll = None;
        // Each pane shows its terminal again, at its size; a pane whose terminal is gone
        // closes, unless it is the last.
        let shown: Vec<(u32, String)> =
            self.views.iter().map(|(p, v)| (*p, v.id.clone())).collect();
        let focus = self.panes.focus;
        self.views.clear();
        for (p, id) in shown {
            if p == focus {
                continue;
            }
            if self.terms.iter().any(|t| t.id == id) {
                self.panes.focus = p;
                let _ = self.attach(&id).await;
            } else {
                self.panes.close(p);
            }
        }
        self.panes.focus = focus;
        let pick = [clicked, self.selected.clone()]
            .into_iter()
            .flatten()
            .find(|id| self.has(id))
            .or_else(|| self.first().map(|t| t.id.clone()));
        self.selected = None;
        if let Some(id) = pick {
            let _ = self.select(id).await;
        }
        if self.review.is_some() {
            let _ = self.refresh_review().await;
        }
        self.flash("back: the server restarted, and the terminals are as they were");
        Some(notes)
    }

    /// `odnu run`, and its program ended while the server was away: leave with its code.
    fn program_gone(&self) -> Option<i32> {
        let t = self.current()?;
        (self.exit_with_program && t.life == "exited").then(|| {
            t.exit_code
                .unwrap_or(if t.exit_signal.is_some() { 128 } else { 0 })
        })
    }
}

pub async fn run(client: Client, opts: Options) -> Result<i32> {
    let mut notes = client.take_notes();
    let (history, instance, terms) = greet(&client).await?;
    let clicked = match opts.clicks {
        true => window_for_clicks(&client).await,
        false => None,
    };
    let (width, height) = crossterm::terminal::size().unwrap_or((80, 24));
    let (far_tx, mut far_rx) = tokio::sync::mpsc::unbounded_channel();
    let (machines, unread) = match opts.machines {
        true => match crate::machines::load() {
            Ok(list) => (list, None),
            Err(e) => (Vec::new(), Some(format!("{e:#}"))),
        },
        false => (Vec::new(), None),
    };
    let far_follow = far::Follow {
        client: "odnu-tui",
        subscribe: json!({}),
        own: instance,
    };
    for m in &machines {
        far::reach(
            m.clone(),
            Duration::ZERO,
            far_follow.clone(),
            far_tx.clone(),
        );
    }
    let mut ui = Ui {
        client,
        terms,
        selected: None,
        views: BTreeMap::new(),
        panes: panes::Panes::new(),
        sidebar: (!opts.sidebar).then_some(false),
        side_top: 0,
        side_follows: None,
        dragging: None,
        resizing: None,
        enter_held: None,
        typed: None,
        removing: None,
        // `odnu ui` keeps its panes; `odnu run`, `odnu attach` and `odnu board` look at
        // one terminal or none, and leave them be. So does the window for clicks.
        layout_file: (!opts.board
            && !opts.clicks
            && opts.focus.is_none()
            && !opts.exit_with_program)
            .then(|| layout_file(&opts.session, opts.via.as_deref())),
        layout_saved: String::new(),
        exit_with_program: opts.exit_with_program,
        clicks: opts.clicks,
        local: opts.local,
        review: None,
        board: None,
        flash: None,
        notices_shown: HashMap::new(),
        spin: 0,
        width,
        height,
        scroll: None,
        last_search: None,
        renaming: None,
        mouse: true,
        mouse_sent: true,
        moves: false,
        pending: Vec::new(),
        history,
        away: None,
        ended: false,
        session: opts.session.clone(),
        via: opts.via.clone(),
        machines,
        far: HashMap::new(),
        far_tx,
        far_follow,
        far_tries: HashMap::new(),
    };
    if let Some(e) = unread {
        ui.flash(format!("other machines: {e}"));
    }
    // A moment for the other machines to answer, so the panes that showed their
    // terminals come back too. One that answers later joins then.
    let until = tokio::time::Instant::now() + FAR_FIRST_WAIT;
    let mut heard = 0;
    while heard < ui.machines.len() {
        let Ok(Some(ev)) = tokio::time::timeout_at(until, far_rx.recv()).await else {
            break;
        };
        if !matches!(ev, far::FarEvent::Note(_)) {
            heard += 1;
        }
        ui.on_far(ev).await?;
    }

    // A console on Windows, as a terminal: how it was comes back after `restore`.
    #[cfg(windows)]
    let _console = crate::sys::ConsoleModes::set();
    crossterm::terminal::enable_raw_mode()?;
    let restore = Restore;
    crossterm::execute!(std::io::stdout(), crossterm::terminal::EnterAlternateScreen)?;
    set_mouse(ui.mouse);
    let mut terminal = Terminal::new(CrosstermBackend::new(std::io::stdout()))?;
    terminal.clear()?;

    if opts.board {
        // The board looks at no terminal: none is resized, acknowledged or started
        // until one is opened from it.
        ui.open_board(None);
    } else {
        let clicked = clicked.filter(|id| {
            let here = ui.has(id);
            if !here {
                ui.flash(ui.why_not(id));
            }
            here
        });
        let first = clicked.or(opts.focus.clone()).or_else(|| {
            let asks = ui.terms.iter().find(|t| t.attention.is_some());
            asks.or(ui.first()).map(|t| t.id.clone())
        });
        if !ui.restore_layout().await {
            match first {
                Some(id) => ui.select(id).await?,
                None => ui.new_shell().await?,
            }
        }
        if opts.review {
            ui.open_review().await?;
        }
    }

    let result = event_loop(&mut ui, &mut terminal, &mut notes, &mut far_rx).await;
    drop(terminal);
    drop(restore);
    let code = result?;
    if ui.ended {
        outln!("the server stopped, and ended every terminal");
        return Ok(code);
    }
    if opts.exit_with_program
        && let Some(id) = opts.focus
        && let Ok(r) = ui
            .call("terminal.read", json!({"id": id, "lines": 2000}))
            .await
    {
        outln!("{}", r["text"].as_str().unwrap_or(""));
    }
    Ok(code)
}

async fn event_loop(
    ui: &mut Ui,
    terminal: &mut Terminal<CrosstermBackend<std::io::Stdout>>,
    notes: &mut tokio::sync::mpsc::UnboundedReceiver<Note>,
    far: &mut tokio::sync::mpsc::UnboundedReceiver<far::FarEvent>,
) -> Result<i32> {
    #[cfg(unix)]
    let mut stdin = tokio::io::stdin();
    #[cfg(windows)]
    let mut stdin = crate::sys::Keys::new()?;
    let mut buf = vec![0u8; 8192];
    let mut winch = crate::sys::Resizes::new()?;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut prefix = false;
    let mut dirty = true;
    loop {
        if dirty {
            ui.fit().await;
            ui.follow_selection();
            ui.save_layout();
            ui.sync_mouse();
            ui.sync_moves();
            let area = terminal.draw(|f| ui.draw(f))?.area;
            // Resized between `fit` and the draw: drawn empty, so again at once.
            if (area.width, area.height) != (ui.width, ui.height) {
                continue;
            }
            dirty = false;
        }
        tokio::select! {
            n = stdin.read(&mut buf) => {
                let n = n?;
                if n == 0 {
                    return Ok(0);
                }
                let (flow, changed) = ui.on_input(&buf[..n], &mut prefix).await?;
                if let Flow::Quit(code) = flow {
                    return Ok(code);
                }
                dirty |= changed;
            }
            note = notes.recv(), if ui.away.is_none() => {
                // The server went away. If it ended every terminal, so does this view;
                // otherwise they're all still running, and the TUI waits for the next.
                let Some(note) = note else {
                    if ui.ended {
                        return Ok(0);
                    }
                    ui.away = Some(Instant::now());
                    dirty = true;
                    continue;
                };
                if note.method == "server.stopping" {
                    ui.ended = note.params["terminals"] == "ended";
                    continue;
                }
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
            Some(ev) = far.recv() => {
                if let Flow::Quit(code) = ui.on_far(ev).await? {
                    return Ok(code);
                }
                dirty = true;
            }
            _ = winch.next() => {
                ui.fit().await;
                terminal.autoresize()?;
                dirty = true;
            }
            _ = tick.tick() => {
                if let Some(since) = ui.away {
                    dirty = true;
                    if since.elapsed() >= Duration::from_millis(300)
                        && let Some(n) = ui.reconnect().await
                    {
                        *notes = n;
                        if let Some(code) = ui.program_gone() {
                            return Ok(code);
                        }
                    }
                    continue;
                }
                ui.spin += 1;
                let animating = ui.terms.iter().any(|t| t.summary == "working");
                let flashing = ui.flash.as_ref().is_some_and(|(_, at, ttl)| at.elapsed() < *ttl + Duration::from_secs(1));
                dirty |= animating || flashing;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vt100::MouseProtocolEncoding as Enc;
    use vt100::MouseProtocolMode as Mode;

    fn mouse(code: u16, x: u16, y: u16, release: bool) -> Mouse {
        Mouse {
            code,
            x,
            y,
            release,
        }
    }

    fn keys(b: &[u8]) -> Input {
        Input::Keys(b.to_vec())
    }

    #[test]
    fn the_sidebar_shows_by_itself_where_the_panes_keep_room_beside_it() {
        // By the width: from 100 columns, where the panes keep 69.
        assert!(!side_shows(None, 67), "a phone held upright");
        assert!(!side_shows(None, 99));
        assert!(side_shows(None, 100));
        assert!(side_shows(None, 140), "the phone on its side");
        // Ctrl-b s's choice holds at any width the sidebar fits in.
        assert!(side_shows(Some(true), 67));
        assert!(!side_shows(Some(false), 200));
        assert!(!side_shows(Some(true), 59), "too narrow for it at all");
    }

    #[test]
    fn mouse_reports_come_out_from_between_the_keys() {
        let mut rest = Vec::new();
        let got = split_input(&mut rest, b"ab\x1b[<0;12;5Mc\x1b[<0;12;5m\x1b[A");
        assert_eq!(
            got,
            [
                keys(b"ab"),
                Input::Mouse(mouse(0, 11, 4, false)),
                keys(b"c"),
                Input::Mouse(mouse(0, 11, 4, true)),
                keys(b"\x1b[A"),
            ]
        );
        assert!(rest.is_empty());
        let m = mouse(64, 0, 0, false);
        assert_eq!(m.wheel(), Some(-1));
        assert_eq!(mouse(65, 0, 0, false).wheel(), Some(1));
        assert!(mouse(0, 0, 0, false).left_press() && !mouse(0, 0, 0, true).left_press());
        assert!(mouse(32, 0, 0, false).left_drag() && mouse(68, 0, 0, false).shift());
    }

    #[test]
    fn a_report_cut_off_by_the_read_waits_for_the_rest_but_the_escape_key_never_does() {
        let mut rest = Vec::new();
        assert_eq!(split_input(&mut rest, b"x\x1b[<64;3"), [keys(b"x")]);
        assert_eq!(rest, b"\x1b[<64;3");
        assert_eq!(
            split_input(&mut rest, b"0;7M"),
            [Input::Mouse(mouse(64, 29, 6, false))]
        );
        assert!(rest.is_empty());
        assert_eq!(split_input(&mut rest, b"\x1b"), [keys(b"\x1b")]);
        assert_eq!(split_input(&mut rest, b"\x1b["), [keys(b"\x1b[")]);
        assert!(rest.is_empty());
    }

    #[test]
    fn the_old_x10_form_is_read_too_and_anything_else_stays_keys() {
        let mut rest = Vec::new();
        // A left press at column 1, row 1, then a release (button 3: it can't say which).
        assert_eq!(
            split_input(&mut rest, b"\x1b[M !!\x1b[M#!!"),
            [
                Input::Mouse(mouse(0, 0, 0, false)),
                Input::Mouse(mouse(3, 0, 0, true))
            ]
        );
        for not_a_report in [&b"\x1b[<1;2Mz"[..], b"\x1b[<1;2;3X", b"\x1b[<0;0;5M"] {
            assert_eq!(split_input(&mut rest, not_a_report), [keys(not_a_report)]);
            assert!(rest.is_empty());
        }
    }

    #[test]
    fn only_a_move_with_no_button_held_is_a_hover() {
        assert!(mouse(35, 0, 0, false).hover());
        // With Shift and Ctrl held.
        assert!(mouse(35 | 4 | 16, 0, 0, false).hover());
        // Presses, a release, drags with the left and right buttons, the wheel.
        for code in [0, 2, 32, 34, 64, 65] {
            assert!(!mouse(code, 0, 0, false).hover(), "{code}");
        }
        // The old X10 form's release is button 3 with no move.
        assert!(!mouse(3, 0, 0, true).hover());
    }

    #[test]
    fn every_move_goes_on_and_off_and_presses_and_drags_stay() {
        // vt100, like xterm and tmux, keeps one mouse mode: after 1003l alone the
        // terminal would report nothing.
        let mut p = vt100::Parser::new(nz(5), nz(20), 0);
        let mode = |p: &vt100::Parser| p.screen().mouse_protocol_mode();
        p.process(MOUSE_ON);
        assert_eq!(mode(&p), Mode::ButtonMotion);
        p.process(MOVES_ON);
        assert_eq!(mode(&p), Mode::AnyMotion);
        p.process(MOVES_OFF);
        assert_eq!(mode(&p), Mode::ButtonMotion);
        assert_eq!(p.screen().mouse_protocol_encoding(), Enc::Sgr);
        // Leaving, or Ctrl-b m, turns everything off, every move included.
        p.process(MOVES_ON);
        p.process(MOUSE_OFF);
        assert_eq!(mode(&p), Mode::None);
        assert_eq!(p.screen().mouse_protocol_encoding(), Enc::Default);
    }

    #[test]
    fn a_programs_copy_is_found_whole_and_a_read_or_a_cut_one_is_not() {
        let mut v = View {
            id: "t1".into(),
            parser: screen_of(5, 20, b""),
            osc: OscGuard::default(),
        };
        // Split across two reads, as output comes.
        assert!(v.feed(b"hi \x1b]52;c;aGVs").is_empty());
        assert_eq!(
            v.feed(b"bG8=\x07there"),
            [(b"c".to_vec(), b"aGVsbG8=".to_vec())]
        );
        // A read of the clipboard is never passed on.
        assert!(v.feed(b"\x1b]52;c;?\x07").is_empty());
        // Past MAX_OSC it is cut short, so it copies nothing.
        let long = "A".repeat(crate::term::MAX_OSC + 8);
        assert!(
            v.feed(format!("\x1b]52;c;{long}\x1b\\").as_bytes())
                .is_empty()
        );
        assert_eq!(v.parser.screen().contents().trim(), "hi there");
        // A snapshot copies nothing either.
        let p = screen_of(5, 20, b"\x1b]52;c;aGVsbG8=\x07x");
        assert!(p.callbacks().found.is_empty());
    }

    #[test]
    fn keys_come_whole() {
        let b = b"a\x1b[5~\x1bOAq\x1b";
        let mut i = 0;
        let mut got = Vec::new();
        while i < b.len() {
            got.push(next_key(b, &mut i).to_vec());
        }
        assert_eq!(got, [&b"a"[..], b"\x1b[5~", b"\x1bOA", b"q", b"\x1b"]);
    }

    #[test]
    fn scrollback_draws_its_lines_as_they_showed_and_says_where_they_are() {
        let lines = (1..=10).map(|i| format!("\x1b[31mline {i}")).collect();
        let s = Scrollback::new("t1".into(), lines, 4, 40);
        let area = Rect {
            x: 2,
            y: 1,
            width: 40,
            height: 3,
        };
        let mut buf = Buffer::empty(Rect {
            x: 0,
            y: 0,
            width: 42,
            height: 4,
        });
        draw_scrollback(&mut buf, area, &s, true);
        fn row(buf: &Buffer, y: u16) -> String {
            (2..42).map(|x| buf[(x, y)].symbol().to_string()).collect()
        }
        assert!(row(&buf, 1).starts_with("line 5 "), "{}", row(&buf, 1));
        assert!(
            row(&buf, 1).ends_with(" lines 5–7 of 10 "),
            "{}",
            row(&buf, 1)
        );
        assert!(row(&buf, 3).starts_with("line 7 "), "{}", row(&buf, 3));
        assert_eq!(buf[(2, 2)].fg, Color::Indexed(1));
        // A window past the end (the pane grew) shows the last lines.
        let s = Scrollback { top: 99, ..s };
        draw_scrollback(&mut buf, area, &s, true);
        assert!(row(&buf, 3).starts_with("line 10"), "{}", row(&buf, 3));
        // The copy view leaves where they are out of the text, for the footer to say.
        let mut buf = Buffer::empty(buf.area);
        draw_scrollback(&mut buf, area, &s, false);
        assert_eq!(row(&buf, 1).trim_end(), "line 8", "{}", row(&buf, 1));
    }

    fn rows(buf: &Buffer) -> Vec<String> {
        let a = buf.area;
        (a.y..a.y + a.height)
            .map(|y| {
                (a.x..a.x + a.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn the_sidebar_scrolls_when_its_entries_do_not_fit() {
        // A project's line, then twenty terminals of two rows each.
        let mut entries = vec![SideRow::Project {
            name: "app".into(),
            says: Vec::new(),
        }];
        entries.extend((0..20).map(SideRow::Term));
        let all = SideWindow {
            top: 0,
            end: 5,
            y0: 0,
            above: 0,
            below: 0,
        };
        assert_eq!(
            side_window(10, &entries[..5], 3),
            all,
            "all fit: nothing to scroll"
        );
        // In 13 rows: a row for each "more", and eleven for the entries between.
        let at = |top, end, above, below| SideWindow {
            top,
            end,
            y0: 1,
            above,
            below,
        };
        assert_eq!(side_window(13, &entries, 0), at(0, 6, 0, 15));
        assert_eq!(side_window(13, &entries, 8), at(8, 13, 7, 8));
        assert_eq!(
            side_window(13, &entries, 99),
            at(16, 21, 15, 0),
            "past the end: the last five"
        );
        // One below the window: down just far enough that it is the last shown.
        let win = side_window(13, &entries, 0);
        assert_eq!(side_follow(13, &entries, win, 8), 4);
        // One above: up to it, with its project's line.
        let win = side_window(13, &entries, 10);
        assert_eq!(side_follow(13, &entries, win, 1), 0);
        // One in the window: nothing moves.
        assert_eq!(side_follow(13, &entries, win, 12), 10);
    }

    #[test]
    fn the_sidebar_says_how_many_more_are_above_and_below() {
        let terms: Vec<TerminalInfo> = (1..=20)
            .map(|i| {
                serde_json::from_value(json!({"id": format!("t{i}"), "name": format!("term{i}"),
                    "life": "running", "summary": "quiet", "activity": "quiet", "argv": ["bash"]}))
                .unwrap()
            })
            .collect();
        let area = Rect {
            x: 0,
            y: 0,
            width: 30,
            height: 13,
        };
        let mut buf = Buffer::empty(area);
        draw_side(&mut buf, area, &terms, Some("t9"), 8, 0);
        let lines = rows(&buf);
        assert_eq!(lines[0].trim(), "↑ 7 more", "{lines:#?}");
        assert!(
            lines[1].contains("term8") && lines[1].ends_with('8'),
            "{lines:#?}"
        );
        assert!(
            lines[3].starts_with('▌') && lines[3].contains("term9 "),
            "{lines:#?}"
        );
        assert!(lines[9].contains("term12"), "{lines:#?}");
        assert_eq!(lines[11].trim(), "↓ 8 more", "{lines:#?}");
        // From the top, their project's line comes first.
        let mut buf = Buffer::empty(area);
        draw_side(&mut buf, area, &terms, Some("t1"), 0, 0);
        let lines = rows(&buf);
        assert_eq!(lines[1].trim(), "other  idle", "{lines:#?}");
        assert!(lines[2].contains("term1 "), "{lines:#?}");
    }

    #[test]
    fn the_sidebar_groups_terminals_by_project_and_folds_what_stopped() {
        let term = |id: &str, root: &str, life: &str, waiting: u32, flagged: u32, needs: bool| {
            let attention = needs.then(|| json!({"reason": "blocked", "from": "osc"}));
            serde_json::from_value::<TerminalInfo>(json!({
                "id": id, "name": id, "life": life, "summary": "quiet", "activity": "quiet",
                "argv": ["bash"], "turns_unreviewed": waiting, "turns_flagged": flagged,
                "attention": attention,
                "project": {"name": root.rsplit('/').next().unwrap(), "root": root},
            }))
            .unwrap()
        };
        let mut terms = vec![
            term("t5", "/code/app", "running", 2, 1, false),
            term("t1", "/code/old", "stopped", 0, 0, false),
            term("t2", "/code/old", "exited", 0, 0, false),
            term("t6", "/code/app", "running", 0, 0, false),
            term("t3", "/code/api", "running", 0, 0, true),
        ];
        let place = group_order(&[], &terms);
        terms.sort_by_key(|t| place[&t.id]);
        let ids: Vec<&str> = terms.iter().map(|t| t.id.as_str()).collect();
        // Projects in the order their first terminal came; where nothing runs, last.
        assert_eq!(ids, ["t3", "t5", "t6", "t1", "t2"]);
        let says = |list: &[(&str, Color)]| -> Vec<(String, Color)> {
            list.iter().map(|(s, c)| (s.to_string(), *c)).collect()
        };
        assert_eq!(
            side_rows(&terms, Some("t5")),
            vec![
                SideRow::Project {
                    name: "api".into(),
                    says: says(&[("needs you", Color::Yellow)]),
                },
                SideRow::Term(0),
                SideRow::Project {
                    name: "app".into(),
                    says: says(&[
                        ("1 flagged", Color::LightRed),
                        ("1 to review", Color::Magenta)
                    ]),
                },
                SideRow::Term(1),
                SideRow::Term(2),
                SideRow::Folded {
                    name: "old".into(),
                    count: 2,
                    first: 3,
                },
            ]
        );
        // Showing a terminal of the folded project unfolds it.
        let rows = side_rows(&terms, Some("t2"));
        assert_eq!(
            rows[5],
            SideRow::Project {
                name: "old".into(),
                says: says(&[("idle", Color::DarkGray)]),
            }
        );
        assert_eq!(rows[6..], [SideRow::Term(3), SideRow::Term(4)]);
    }

    #[test]
    fn a_projects_line_says_which_agents_changed_the_same_files_and_what_is_ready_to_merge() {
        let term = |id: &str, extra: Value| {
            let mut v = json!({"id": id, "name": "claude", "life": "running", "summary": "idle",
                               "activity": "quiet", "argv": ["claude"], "reported": true,
                               "project": {"name": "app", "root": "/code/app"}});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            serde_json::from_value::<TerminalInfo>(v).unwrap()
        };
        let says = |list: &[(&str, Color)]| -> Vec<(String, Color)> {
            list.iter().map(|(s, c)| (s.to_string(), *c)).collect()
        };
        let terms = [
            term(
                "t1",
                json!({"turns_unreviewed": 1,
                "attention": {"reason": "overlap", "from": "turns",
                              "msg": "claude-2 (t2) changed src/app.rs and 1 more of its files too"},
                "shared": [{"path": "src/app.rs", "with": ["t2"]},
                           {"path": "src/lib.rs", "with": ["t2", "t3"]}]}),
            ),
            term(
                "t2",
                json!({"turns_unreviewed": 1, "shared": [{"path": "src/app.rs", "with": ["t1"]}]}),
            ),
            term("t4", json!({"to_merge": true})),
            term("t5", json!({"summary": "working"})),
        ];
        // In the order they press: needs you, the files shared, the turns to review,
        // what is ready to merge, and whether its agents work.
        assert_eq!(
            project_says(terms.iter()),
            says(&[
                ("needs you", Color::Yellow),
                ("3 agents, 2 files", Color::Red),
                ("2 to review", Color::Magenta),
                ("1 to merge", Color::Green),
                ("working", Color::Cyan),
            ])
        );
        assert_eq!(
            detail(&terms[0]),
            "overlap: claude-2 (t2) changed src/app.rs and 1 more of its files too"
        );
        assert_eq!(detail(&terms[2]), "ready to merge · claude");
        // On another machine, the agents are its terminals, whatever their ids say.
        let far = [
            term(
                "box:t1",
                json!({"shared": [{"path": "a.rs", "with": ["t2"]}]}),
            ),
            term(
                "box:t2",
                json!({"shared": [{"path": "a.rs", "with": ["t1"]}]}),
            ),
        ];
        assert_eq!(
            project_says(far.iter()),
            says(&[("2 agents, 1 file", Color::Red)])
        );
    }

    fn reading(lines: &[&str]) -> Scrollback {
        let lines = lines.iter().map(|l| l.to_string()).collect();
        Scrollback::new("t1".into(), lines, 0, 20)
    }

    #[test]
    fn scrollback_lines_become_plain_text_with_their_cells() {
        let s = reading(&["\x1b[31mred\x1b[0m and 日本 x  "]);
        let plain = plain_lines(&s.lines, s.cols);
        assert_eq!(plain[0].chars.iter().collect::<String>(), "red and 日本 x");
        let cells: Vec<(u16, u16)> = plain[0].cells.clone();
        assert_eq!(cells[8], (8, 2), "日 is two cells wide");
        assert_eq!(cells[9], (10, 2));
        assert_eq!(cells[11], (13, 1), "x after the wide pair");
    }

    #[test]
    fn a_search_goes_either_way_round_past_the_ends_and_minds_capitals_only_if_given() {
        let s = reading(&["alpha one", "beta Alpha", "gamma", "alphabet alpha"]);
        let plain = plain_lines(&s.lines, s.cols);
        let q: Vec<char> = "alpha".chars().collect();
        // Down from the top of the screen: the first, then on, then round again.
        assert_eq!(find(&plain, &q, true, (0, -1)), Some((0, 0, false)));
        assert_eq!(find(&plain, &q, true, (0, 0)), Some((1, 5, false)));
        assert_eq!(find(&plain, &q, true, (1, 5)), Some((3, 0, false)));
        assert_eq!(find(&plain, &q, true, (3, 0)), Some((3, 9, false)));
        assert_eq!(find(&plain, &q, true, (3, 9)), Some((0, 0, true)));
        // Up from the bottom of the screen: the last first.
        assert_eq!(find(&plain, &q, false, (3, i64::MAX)), Some((3, 9, false)));
        assert_eq!(find(&plain, &q, false, (0, 0)), Some((3, 9, true)));
        // With a capital, only that.
        let exact: Vec<char> = "Alpha".chars().collect();
        assert_eq!(find(&plain, &exact, true, (0, -1)), Some((1, 5, false)));
        assert_eq!(find(&plain, &exact, true, (1, 5)), Some((1, 5, true)));
        assert_eq!(tally(&plain, &q, 3, 0), (3, 4));
        let none: Vec<char> = "delta".chars().collect();
        assert_eq!(find(&plain, &none, true, (0, -1)), None);
    }

    #[test]
    fn matches_on_screen_are_marked_and_the_one_found_most() {
        let mut s = reading(&["one alpha", "two", "alpha alpha"]);
        let plain = plain_lines(&s.lines, s.cols);
        s.found = Some(Found {
            query: "alpha".chars().collect(),
            line: 2,
            start: 6,
            index: 3,
            count: 3,
        });
        s.plain = Some(plain);
        // Wide enough that the line count in the top right stays clear of the words.
        let area = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 3,
        };
        let mut buf = Buffer::empty(area);
        draw_scrollback(&mut buf, area, &s, true);
        assert_eq!(buf[(4, 0)].bg, Color::Yellow);
        assert_eq!(buf[(8, 0)].bg, Color::Yellow);
        assert_eq!(buf[(9, 0)].bg, Color::Reset, "only the word");
        assert_eq!(buf[(0, 2)].bg, Color::Yellow);
        assert_eq!(buf[(6, 2)].bg, Color::LightMagenta, "the one found");
        assert_eq!(buf[(10, 2)].bg, Color::LightMagenta);
        assert_eq!(buf[(0, 1)].bg, Color::Reset);
    }

    #[test]
    fn the_review_list_stays_put_while_the_selection_moves_inside_it() {
        let mut r = ReviewView {
            items: Vec::new(),
            sel: 7,
            first: 0,
            shown: None,
            lines: Vec::new(),
            scroll: 0,
            rewind: None,
        };
        // Five fit: the window follows the selection down...
        assert_eq!(review_first(&r, 5), 3);
        r.first = 3;
        // ...but not back up while it is still in sight.
        r.sel = 4;
        assert_eq!(review_first(&r, 5), 3);
        r.sel = 1;
        assert_eq!(review_first(&r, 5), 1);
    }
}
