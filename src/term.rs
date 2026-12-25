//! The screen model for one terminal: vt100 plus the side channel a terminal owes
//! its program — OSC 7501 reports and probes, OSC 133 prompts, the bell, titles,
//! and answers to device queries (DA1, DA2, DSR). Pure: no I/O, so it is testable.

use crate::status::{self, Parsed, Report};
use crate::visible::{self, Seen};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::num::NonZeroU16;

pub const SCROLLBACK: usize = 5000;

/// A terminal's screen as one server leaves it for the next: its scrollback, a line
/// each as the program wrote it (the rows it ran on to joined, so they run on again),
/// then the screen with its modes, as `snapshot` draws it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Carried {
    pub rows: u16,
    pub cols: u16,
    pub scrollback: Vec<String>,
    pub screen: String,
    pub alternate: bool,
}

/// Something the byte stream asked for, in stream order.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    Bell,
    Title(String),
    Status(Report),
    /// A 7501 report that was discarded, and why (kept for `explain`-style debugging).
    StatusIgnored(&'static str),
    /// OSC 133 A: a new shell prompt.
    Prompt,
    /// Bytes to write back to the program (query answers).
    Reply(Vec<u8>),
    /// RIS (`ESC c`).
    Reset,
    /// OSC 777 `notify`: a desktop notification. Termaxa sends one when it refuses a
    /// command under Claude Code, the only sign of a refusal, since the agent keeps
    /// working.
    Notice {
        title: String,
        body: String,
    },
}

/// How many `;`-separated fields of an OSC vte keeps (its `MAX_OSC_PARAMS`).
const OSC_FIELDS: usize = 16;

/// The longest OSC that reaches the parser. vte keeps every byte of an OSC until the
/// sequence ends, with no limit, so a program could make Odnu hold any amount. A
/// status report is at most 4096 bytes, and titles and notices far less.
pub const MAX_OSC: usize = 64 * 1024;

/// How the byte the guard hands on ends an OSC, if it ends one. The guard hands each
/// such byte on by itself, as vte acts on an OSC at the byte that ends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OscEnd {
    /// The piece ends no OSC.
    No,
    /// BEL ends it whole.
    Bel,
    /// The ESC of ST (`ESC \`) ends it whole.
    St,
    /// It ends cut short at `MAX_OSC`, or cancelled: by CAN, SUB, or an ESC that
    /// doesn't begin ST. vte acts on such an OSC all the same; the parser should end
    /// the sequence and not act on it, as xterm and the OSC 7501 spec do.
    Ignore,
}

/// Keeps OSCs that reach the parser to `MAX_OSC` bytes, and says how each OSC ends.
/// Where the parser stands is vtsift's to say: it reads as vte 0.15 does, to the byte,
/// so nothing outside an OSC is ever left out.
pub struct OscGuard {
    at: vtsift::State,
    /// The bytes of the OSC being read that went on to the parser.
    kept: usize,
    /// It went past `limit`: the rest is left out, and the parser, which holds its
    /// start, is told to ignore it when it ends.
    cut: bool,
    limit: usize,
    /// An ESC in an OSC came last in the bytes so far: whether it begins ST, the next
    /// byte tells, so it waits for that before going on.
    held: bool,
}

impl Default for OscGuard {
    fn default() -> OscGuard {
        OscGuard {
            at: vtsift::State::Ground,
            kept: 0,
            cut: false,
            limit: MAX_OSC,
            held: false,
        }
    }
}

impl OscGuard {
    /// In an OSC, or holding the ESC that ends one: what the parser is given next,
    /// other than the program's own bytes, would end that OSC, and it should be ignored.
    pub fn inside(&self) -> bool {
        self.held || self.at == vtsift::State::OscString
    }

    /// Hand `bytes` on in order, leaving out whatever would take an OSC past
    /// `MAX_OSC`, each byte that ends an OSC by itself, with how it ends it.
    pub fn pass(&mut self, bytes: &[u8], mut out: impl FnMut(&[u8], OscEnd)) {
        if self.held {
            let Some(&next) = bytes.first() else {
                return;
            };
            self.held = false;
            let end = if next == b'\\' {
                OscEnd::St
            } else {
                OscEnd::Ignore
            };
            out(b"\x1b", end);
        }
        let mut from = 0;
        let mut at = 0;
        while at < bytes.len() {
            // In text, only an ESC leads anywhere.
            if self.at == vtsift::State::Ground {
                match bytes[at..].iter().position(|&b| b == 0x1b) {
                    Some(n) => at += n,
                    None => break,
                }
            }
            let (i, b) = (at, bytes[at]);
            at += 1;
            let osc = self.at == vtsift::State::OscString;
            let (next, action) = vtsift::step(self.at, b);
            self.at = next;
            if !osc {
                if next == vtsift::State::OscString {
                    self.kept = 0;
                    self.cut = false;
                }
                continue;
            }
            if next == vtsift::State::OscString {
                // Controls in an OSC are dropped, and take no room.
                if action.act == vtsift::Act::Keep && !self.cut {
                    if self.kept < self.limit {
                        self.kept += 1;
                    } else {
                        self.cut = true;
                        if from < i {
                            out(&bytes[from..i], OscEnd::No);
                        }
                    }
                }
                if self.cut {
                    from = i + 1;
                }
                continue;
            }
            // It ends here: at BEL, CAN, SUB, or an ESC, which may begin ST.
            if from < i {
                out(&bytes[from..i], OscEnd::No);
            }
            from = i + 1;
            let end = match (b, bytes.get(i + 1)) {
                _ if self.cut => OscEnd::Ignore,
                (0x07, _) => OscEnd::Bel,
                (0x1b, Some(b'\\')) => OscEnd::St,
                (0x1b, None) => {
                    self.held = true;
                    continue;
                }
                _ => OscEnd::Ignore,
            };
            out(&bytes[i..=i], end);
        }
        if from < bytes.len() {
            out(&bytes[from..], OscEnd::No);
        }
    }
}

/// Text a program sent, made safe to show on one line: whitespace runs as one
/// space, no control characters, nothing that reorders text, hidden characters
/// marked (see `visible::seen`), and at most `max` characters, a cut marked with `…`.
pub(crate) fn shown(bytes: &[u8], max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in String::from_utf8_lossy(bytes).chars() {
        if c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        let mut one = [0; 4];
        let mark;
        let piece: &str = match visible::seen(c) {
            Seen::Dropped => continue,
            Seen::Kept => c.encode_utf8(&mut one),
            Seen::Hidden => {
                mark = visible::mark(c);
                &mark
            }
        };
        let len = piece.chars().count();
        if count + usize::from(gap) + len > max {
            out.push('…');
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push_str(piece);
        count += len;
    }
    out
}

#[derive(Default)]
pub struct Hooks {
    out: Vec<Effect>,
    /// The OSC ending now was cut at `MAX_OSC`, or cancelled: act on none of it.
    ignore_osc: bool,
    /// The OSC ending now ends with BEL, one byte, not ST's two.
    osc_bel: bool,
}

impl vt100::Callbacks for Hooks {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.out.push(Effect::Bell);
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        if self.ignore_osc {
            return;
        }
        // No controls, nothing that reorders text, and nothing hidden: a title is a
        // label, too short for marks.
        let title: String = String::from_utf8_lossy(title)
            .chars()
            .filter(|&c| visible::seen(c) == Seen::Kept)
            .take(200)
            .collect();
        self.out.push(Effect::Title(title));
    }

    fn unhandled_osc(&mut self, _: &mut vt100::Screen, params: &[&[u8]]) {
        if self.ignore_osc {
            return;
        }
        match params.first() {
            Some(&b"7501") => {
                let body = params[1..].join(&b';');
                // ESC ] 7 5 0 1 ; <body>, then BEL or ESC \: 8 or 9 bytes of framing.
                let framing = if self.osc_bel { 8 } else { 9 };
                match status::parse(&body, body.len() + framing) {
                    Parsed::Query => self.out.push(Effect::Reply(status::QUERY_REPLY.to_vec())),
                    Parsed::Report(r) => self.out.push(Effect::Status(r)),
                    Parsed::Ignored(why) => self.out.push(Effect::StatusIgnored(why)),
                }
            }
            Some(&b"133") if params.get(1).is_some_and(|p| p.first() == Some(&b'A')) => {
                self.out.push(Effect::Prompt);
            }
            // ESC ] 777 ; notify ; <title> ; <body> BEL. The body may itself hold `;`.
            Some(&b"777") if params.get(1) == Some(&&b"notify"[..]) => {
                let title = params.get(2).map(|t| shown(t, 80)).unwrap_or_default();
                let mut body = shown(
                    &params.get(3..).map(|b| b.join(&b';')).unwrap_or_default(),
                    500,
                );
                // vte keeps the first 16 fields and drops the rest: say the body was cut.
                if params.len() >= OSC_FIELDS && !body.ends_with('…') {
                    body.push('…');
                }
                if !title.is_empty() || !body.is_empty() {
                    self.out.push(Effect::Notice { title, body });
                }
            }
            _ => {}
        }
    }

    fn unhandled_csi(
        &mut self,
        screen: &mut vt100::Screen,
        i1: Option<u8>,
        _i2: Option<u8>,
        params: &[&[u16]],
        c: char,
    ) {
        let first = params.first().and_then(|p| p.first()).copied().unwrap_or(0);
        match (i1, c, first) {
            // Primary device attributes: VT220 with ANSI color.
            (None, 'c', 0) => self.out.push(Effect::Reply(b"\x1b[?62;22c".to_vec())),
            // Secondary device attributes.
            (Some(b'>'), 'c', 0) => self.out.push(Effect::Reply(b"\x1b[>1;10;0c".to_vec())),
            // Device status: OK.
            (None, 'n', 5) => self.out.push(Effect::Reply(b"\x1b[0n".to_vec())),
            // Cursor position report, 1-based.
            (None, 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.out.push(Effect::Reply(
                    format!("\x1b[{};{}R", row + 1, col + 1).into_bytes(),
                ));
            }
            (Some(b'?'), 'n', 6) => {
                let (row, col) = screen.cursor_position();
                self.out.push(Effect::Reply(
                    format!("\x1b[?{};{}R", row + 1, col + 1).into_bytes(),
                ));
            }
            _ => {}
        }
    }
}

/// The longest end of a read held back for the next: an OSC at the limit, with room
/// for how it starts and ends. Anything longer goes in as it comes.
const HOLD: usize = MAX_OSC + 64;

/// Where the escape sequence or character that `bytes` ends in the middle of begins,
/// if it ends in the middle of one: what the parser, standing at `at` before them, would
/// still be waiting to finish. None for a sequence begun before `bytes`: it was too long
/// to hold back, and goes on as it comes.
fn unfinished(at: vtsift::State, bytes: &[u8]) -> Option<usize> {
    use vtsift::State;
    let esc = |bytes: &[u8]| bytes.iter().rposition(|&b| b == 0x1b);
    let run = |at, bytes: &[u8]| bytes.iter().fold(at, |at, &b| vtsift::step(at, b).0);
    // An ESC begins a sequence whatever came before it, so only the last one counts.
    let (mut at, mut i) = (at, 0);
    let began = esc(bytes);
    if let Some(e) = began {
        if e + 1 == bytes.len() {
            // It may be ST's: then what ends in the middle is the string it ends, an OSC
            // say, from its own start.
            let string = esc(&bytes[..e]).filter(|&s| {
                matches!(
                    run(State::Escape, &bytes[s + 1..e]),
                    State::OscString
                        | State::DcsPassthrough
                        | State::DcsIgnore
                        | State::SosPmApcString
                )
            });
            return string.or(Some(e));
        }
        (at, i) = (State::Escape, e + 1);
    }
    while at != State::Ground {
        let Some(&b) = bytes.get(i) else {
            return began;
        };
        at = vtsift::step(at, b).0;
        i += 1;
    }
    // Text to the end: a character is begun by the last byte that can't go on with one.
    let first = i + bytes[i..].iter().rposition(|&b| b & 0xc0 != 0x80)?;
    (run(State::Ground, &bytes[first..]) != State::Ground).then_some(first)
}

pub struct Emulator {
    parser: vt100::Parser<Hooks>,
    osc: OscGuard,
    /// The end of the last read when it began an escape sequence or a character that
    /// the next read finishes. It waits for the rest, so between reads the screen is
    /// never in the middle of one: what is drawn then (a new size, a snapshot) can't
    /// land inside it.
    held: Vec<u8>,
    /// What the last `feed` put on the screen, for those who draw it to follow.
    fed: Vec<u8>,
}

fn nz(v: u16) -> NonZeroU16 {
    NonZeroU16::new(v.max(1)).unwrap()
}

impl Emulator {
    pub fn new(rows: u16, cols: u16) -> Emulator {
        Emulator {
            parser: vt100::Parser::new_with_callbacks(
                nz(rows),
                nz(cols),
                SCROLLBACK,
                Hooks::default(),
            ),
            osc: OscGuard::default(),
            held: Vec::new(),
            fed: Vec::new(),
        }
    }

    /// Feed program output; returns what it asked for, in order. An escape sequence or
    /// a character cut off at the end waits for the next read to finish it.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Effect> {
        let mut all = std::mem::take(&mut self.held);
        all.extend_from_slice(bytes);
        if let Some(at) = unfinished(self.osc.at, &all).filter(|at| all.len() - at <= HOLD) {
            self.held = all.split_off(at);
        }
        let mut effects = Vec::new();
        let (mut start, mut i) = (0, 0);
        // Split at every RIS so the reset lands in order with other effects.
        while i + 1 < all.len() {
            if all[i] == 0x1b && all[i + 1] == b'c' {
                self.process(&all[start..i + 2], &mut effects);
                effects.push(Effect::Reset);
                start = i + 2;
                i += 2;
            } else {
                i += 1;
            }
        }
        self.process(&all[start..], &mut effects);
        self.fed = all;
        effects
    }

    /// What the last `feed` put on the screen: what came in, after what the read before
    /// held back for it, and without what it holds back for the next.
    pub fn fed(&self) -> &[u8] {
        &self.fed
    }

    fn process(&mut self, bytes: &[u8], effects: &mut Vec<Effect>) {
        if bytes.is_empty() {
            return;
        }
        let parser = &mut self.parser;
        self.osc.pass(bytes, |piece, end| {
            let hooks = parser.callbacks_mut();
            hooks.ignore_osc = end == OscEnd::Ignore;
            hooks.osc_bel = end == OscEnd::Bel;
            parser.process(piece);
            parser.callbacks_mut().ignore_osc = false;
        });
        effects.append(&mut self.parser.callbacks_mut().out);
    }

    pub fn size(&self) -> (u16, u16) {
        let (r, c) = self.parser.screen().size();
        (r.get(), c.get())
    }

    /// A new width lays the normal screen's text out again, its scrollback's too: each
    /// line the program wrote runs from one row on to the next at the new width, as it
    /// does in a terminal window made wider or narrower. What the alternate screen shows
    /// is its program's to draw again; the screen behind it is laid out all the same.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        if cols.max(1) == self.size().1 {
            self.parser.set_size(nz(rows), nz(cols));
        } else {
            self.rewrap(rows.max(1), cols.max(1));
        }
    }

    /// The text of the normal screen, drawn again at a new size: read off the screen,
    /// cleared with its scrollback, then written back at the new width, the cursor and
    /// the saved cursor on the characters they were on. Done by writing to the screen,
    /// so the parser keeps the rest of its state (modes, the alternate screen); the
    /// screen is never in the middle of a sequence then, as `feed` holds one back.
    fn rewrap(&mut self, rows: u16, cols: u16) {
        let alternate = self.parser.screen().alternate_screen();
        let attrs = self.parser.screen().attributes_formatted();
        // What is written here may end an OSC the program left open. It isn't the
        // program's end of it, so that OSC is ignored.
        self.parser.callbacks_mut().ignore_osc = self.osc.inside();
        if alternate {
            self.parser.process(b"\x1b[?47l");
        }
        let cursor = self.parser.screen().cursor_position();
        // The saved cursor and its attributes, read the only way vt100 has: by restoring.
        self.parser.process(b"\x1b8");
        let saved = self.parser.screen().cursor_position();
        let saved_attrs = self.parser.screen().attributes_formatted();
        let text = Relaid::read(self.parser.screen_mut(), cols, cursor, saved);
        self.parser.set_size(nz(rows), nz(cols));
        let lo = text.rows.saturating_sub(rows as usize);
        // A screen that showed something down to its bottom row still does; on one that
        // didn't, the text stays where it began, unless that leaves the cursor or what
        // follows it below the bottom.
        let top = if text.full {
            lo
        } else {
            text.top.clamp(lo, text.cursor.0.max(lo))
        };
        let row = |r: usize| r.saturating_sub(top).min(rows as usize - 1) + 1;
        let mut out = String::from("\x1b[0m\x1b[H\x1b[2J\x1b[3J");
        out.push_str(&text.draw);
        if top > lo {
            let _ = write!(out, "\x1b[{rows};1H{}", "\n".repeat(top - lo));
        }
        let _ = write!(
            out,
            "\x1b[{};{}H{saved_attrs}\x1b7",
            row(text.saved.0),
            text.saved.1.min(cols - 1) + 1
        );
        match &text.again {
            // A cursor at the end of a full row waits there to wrap: writing what it
            // follows again puts it back in that state.
            Some((last, width)) if text.cursor.1 >= cols => {
                let _ = write!(
                    out,
                    "\x1b[{};{}H{last}",
                    row(text.cursor.0),
                    cols - width + 1
                );
            }
            _ => {
                let _ = write!(
                    out,
                    "\x1b[{};{}H",
                    row(text.cursor.0),
                    text.cursor.1.min(cols - 1) + 1
                );
            }
        }
        out.push_str(&attrs);
        if alternate {
            out.push_str("\x1b[?47h");
        }
        self.parser.process(out.as_bytes());
        self.parser.callbacks_mut().ignore_osc = false;
    }

    pub fn screen(&self) -> &vt100::Screen {
        self.parser.screen()
    }

    /// Escape sequences that redraw this screen and its input modes from scratch.
    pub fn snapshot(&self) -> Vec<u8> {
        let screen = self.parser.screen();
        let mut out = screen.state_formatted().into_bytes();
        if screen.hide_cursor() {
            out.extend_from_slice(b"\x1b[?25l");
        }
        out
    }

    /// The screen, its scrollback and its modes, to carry to the next server.
    pub fn carry(&mut self) -> Carried {
        let (rows, cols) = self.size();
        let mut scrollback = Vec::new();
        read_lines(self.parser.screen_mut(), false, |line, _| {
            let mut drawn = String::new();
            line.draw(line.shown(), &mut drawn);
            scrollback.push(drawn);
        });
        Carried {
            rows,
            cols,
            scrollback,
            screen: String::from_utf8_lossy(&self.snapshot()).into_owned(),
            alternate: self.parser.screen().alternate_screen(),
        }
    }

    /// An emulator showing what `carry` took. The scrollback's lines go in at the full
    /// size, so a line longer than a row runs on to the next as it did, then up into the
    /// scrollback, every row they took; then the screen is drawn, with its modes.
    pub fn restored(c: &Carried) -> Emulator {
        let mut e = Emulator::new(c.rows, c.cols);
        if !c.scrollback.is_empty() {
            let mut bytes = Vec::new();
            for (i, line) in c.scrollback.iter().enumerate() {
                if i > 0 {
                    bytes.extend_from_slice(b"\r\n");
                }
                bytes.extend_from_slice(b"\x1b[0m");
                bytes.extend_from_slice(line.as_bytes());
            }
            bytes.extend_from_slice(b"\x1b[0m");
            e.parser.process(&bytes);
            let took = e.parser.screen().cursor_position().0 as usize + 1;
            let up = format!("\x1b[{};1H{}", c.rows.max(1), "\n".repeat(took));
            e.parser.process(up.as_bytes());
        }
        let mut screen = Vec::new();
        if c.alternate {
            screen.extend_from_slice(b"\x1b[?1049h");
        }
        screen.extend_from_slice(b"\x1b[H\x1b[2J");
        screen.extend_from_slice(c.screen.as_bytes());
        e.parser.process(&screen);
        e
    }

    /// Up to `max` lines of scrollback, the oldest first, then every row of the screen,
    /// each with the escape codes that draw it as it showed (colours and all). Each
    /// starts from no attributes, and the cursor has to be placed before each.
    pub fn history(&mut self, max: usize) -> Vec<String> {
        let screen = self.parser.screen_mut();
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get() as usize, cols.get());
        let mut lines: Vec<String> = Vec::new();
        let mut offset = max.min(screen.scrollback_len());
        while offset > 0 {
            screen.set_scrollback(offset);
            let take = offset.min(rows);
            lines.extend(screen.rows_formatted(0, cols).take(take));
            offset -= take;
        }
        screen.set_scrollback(0);
        lines.extend(screen.rows_formatted(0, cols));
        lines
    }

    /// The screen as text, preceded by up to `history` lines of scrollback.
    pub fn text(&mut self, history: usize) -> String {
        let screen = self.parser.screen_mut();
        let (rows, cols) = screen.size();
        let (rows, cols) = (rows.get() as usize, cols.get());
        let mut lines: Vec<String> = Vec::new();
        let mut offset = history.min(screen.scrollback_len());
        while offset > 0 {
            screen.set_scrollback(offset);
            let take = offset.min(rows);
            lines.extend(screen.rows(0, cols).take(take));
            offset -= take;
        }
        screen.set_scrollback(0);
        lines.extend(screen.rows(0, cols));
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines
            .iter()
            .map(|l| l.trim_end())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// How a cell looks: its colours and attributes, all that vt100 keeps of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    fg: vt100::Color,
    bg: vt100::Color,
    bold: bool,
    dim: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
}

impl Look {
    fn of(cell: &vt100::Cell) -> Look {
        Look {
            fg: cell.fgcolor(),
            bg: cell.bgcolor(),
            bold: cell.bold(),
            dim: cell.dim(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
        }
    }

    /// The SGR that sets this look, whatever was set before.
    fn write(&self, out: &mut String) {
        out.push_str("\x1b[0");
        for (on, code) in [
            (self.bold, ";1"),
            (self.dim, ";2"),
            (self.italic, ";3"),
            (self.underline, ";4"),
            (self.inverse, ";7"),
        ] {
            if on {
                out.push_str(code);
            }
        }
        for (color, kind) in [(self.fg, 38), (self.bg, 48)] {
            let _ = match color {
                vt100::Color::Default => Ok(()),
                vt100::Color::Idx(i) => write!(out, ";{kind};5;{i}"),
                vt100::Color::Rgb(r, g, b) => write!(out, ";{kind};2;{r};{g};{b}"),
            };
        }
        out.push('m');
    }
}

/// A character of a line: where its text is in the line's, how it looks, and whether
/// it is two columns wide.
#[derive(Clone, Copy)]
struct Glyph {
    from: usize,
    to: usize,
    look: Look,
    wide: bool,
}

impl Glyph {
    fn cols(&self) -> usize {
        if self.wide { 2 } else { 1 }
    }
}

/// A line as the program wrote it: a row, and the rows it ran on to, joined.
#[derive(Default)]
struct Line {
    text: String,
    glyphs: Vec<Glyph>,
}

impl Line {
    /// A glyph's text; a space for an empty cell.
    fn of(&self, g: &Glyph) -> &str {
        match &self.text[g.from..g.to] {
            "" => " ",
            s => s,
        }
    }

    /// Whether a glyph shows nothing: no character or a space, with no colour behind
    /// it and no line under it.
    fn blank(&self, g: &Glyph) -> bool {
        let s = &self.text[g.from..g.to];
        (s.is_empty() || s == " ")
            && g.look.bg == vt100::Color::Default
            && !g.look.inverse
            && !(g.look.underline && !s.is_empty())
    }

    /// Its columns up to the end of the last glyph that shows something.
    fn shown(&self) -> usize {
        let (mut col, mut shown) = (0, 0);
        for g in &self.glyphs {
            col += g.cols();
            if !self.blank(g) {
                shown = col;
            }
        }
        shown
    }

    /// The escape codes and text that draw its first `cols` columns, starting from no
    /// attributes and going back to none.
    fn draw(&self, cols: usize, out: &mut String) {
        let mut look = Look::default();
        let mut col = 0;
        for g in &self.glyphs {
            if col >= cols {
                break;
            }
            if g.look != look {
                g.look.write(out);
                look = g.look;
            }
            out.push_str(self.of(g));
            col += g.cols();
        }
        if look != Look::default() {
            out.push_str("\x1b[0m");
        }
    }
}

/// Reads a screen's rows into the lines the program wrote.
struct Reader<F> {
    line: Line,
    /// The screen rows in the line so far, each with the column of the line it starts at.
    marks: Vec<(u16, usize)>,
    cols: usize,
    each: F,
}

impl<F: FnMut(&Line, &[(u16, usize)])> Reader<F> {
    /// Adds a row to the line, the screen row `mark` if it is one; ends the line unless
    /// the row runs on to the next.
    fn row(&mut self, screen: &vt100::Screen, row: u16, mark: Option<u16>) {
        if let Some(r) = mark {
            self.marks.push((r, self.cols));
        }
        for col in 0..screen.size().1.get() {
            let at = self.line.text.len();
            let glyph = match screen.cell(row, col) {
                Some(cell) if cell.is_wide_continuation() => continue,
                Some(cell) => {
                    self.line.text.push_str(cell.contents());
                    Glyph {
                        from: at,
                        to: self.line.text.len(),
                        look: Look::of(cell),
                        wide: cell.is_wide(),
                    }
                }
                None => Glyph {
                    from: at,
                    to: at,
                    look: Look::default(),
                    wide: false,
                },
            };
            self.cols += glyph.cols();
            self.line.glyphs.push(glyph);
        }
        if !screen.row_wrapped(row) {
            self.end();
        }
    }

    fn end(&mut self) {
        (self.each)(&self.line, &self.marks);
        self.line.text.clear();
        self.line.glyphs.clear();
        self.marks.clear();
        self.cols = 0;
    }
}

/// The lines of a screen's text, its scrollback's first, then its own rows' if
/// `rows_too`: each goes to `each`, with the screen rows in it.
fn read_lines(
    screen: &mut vt100::Screen,
    rows_too: bool,
    each: impl FnMut(&Line, &[(u16, usize)]),
) {
    let rows = screen.size().0.get();
    let mut r = Reader {
        line: Line::default(),
        marks: Vec::new(),
        cols: 0,
        each,
    };
    let mut offset = screen.scrollback_len();
    while offset > 0 {
        screen.set_scrollback(offset);
        let take = offset.min(rows as usize) as u16;
        for row in 0..take {
            r.row(screen, row, None);
        }
        offset -= take as usize;
    }
    screen.set_scrollback(0);
    if rows_too {
        for row in 0..rows {
            r.row(screen, row, Some(row));
        }
    }
    if !r.line.glyphs.is_empty() {
        r.end();
    }
}

/// The normal screen's text, its scrollback first, laid out again at another width.
struct Relaid {
    /// What draws it on a cleared screen from the top left: each line the program
    /// wrote, and CR LF before the next. Lines below the last one that shows something
    /// or holds the cursor are left out.
    draw: String,
    /// The rows it takes.
    rows: usize,
    /// Where the cursor is in it, row and column. At the width it waits at the end of
    /// a full row, for the next character to wrap.
    cursor: (usize, u16),
    /// When the cursor waits so: what it follows, to write again, and its width.
    again: Option<(String, u16)>,
    saved: (usize, u16),
    /// The row that the screen's top row now starts in.
    top: usize,
    /// The screen showed something on its bottom row, or had the cursor there.
    full: bool,
}

impl Relaid {
    /// The text of `screen`, laid out `cols` wide, with where its `cursor` and `saved`
    /// cursor go.
    fn read(
        screen: &mut vt100::Screen,
        cols: u16,
        cursor: (u16, u16),
        saved: (u16, u16),
    ) -> Relaid {
        let bottom = screen.size().0.get() - 1;
        let width = cols as usize;
        let mut out = Relaid {
            draw: String::new(),
            rows: 0,
            cursor: (0, 0),
            again: None,
            saved: (0, 0),
            top: 0,
            full: false,
        };
        // The end of the draw, and the rows to it, after the last line that counts.
        let mut end = (0, 0);
        let mut shown_row = 0;
        let mut first = true;
        read_lines(screen, true, |line, marks| {
            let at = |p: (u16, u16)| {
                marks
                    .iter()
                    .find(|(r, _)| *r == p.0)
                    .map(|(_, c)| c + p.1 as usize)
            };
            let (on_cursor, on_saved, on_top) = (at(cursor), at(saved), at((0, 0)));
            let shown = line.shown();
            if let Some((r, _)) = marks.iter().rev().find(|(_, c)| *c < shown) {
                shown_row = shown_row.max(*r);
            }
            // A line's blanks after what it shows are left out, unless a cursor is past them.
            let keep = shown.max(on_cursor.unwrap_or(0)).max(on_saved.unwrap_or(0));
            if !first {
                out.draw.push_str("\r\n");
            }
            first = false;
            let base = out.rows;
            let (mut row, mut col, mut from) = (0, 0, 0);
            let mut look = Look::default();
            let mut last = None;
            for g in &line.glyphs {
                if from >= keep {
                    break;
                }
                let w = g.cols();
                // vt100 leaves out a character wider than the screen.
                if w > width {
                    from += w;
                    continue;
                }
                if col + w > width {
                    row += 1;
                    col = 0;
                }
                let here = (base + row, col as u16);
                let on = |k: Option<usize>| k.is_some_and(|k| (from..from + w).contains(&k));
                if on(on_cursor) {
                    out.cursor = here;
                }
                if on(on_saved) {
                    out.saved = here;
                }
                if on(on_top) {
                    out.top = here.0;
                }
                if g.look != look {
                    g.look.write(&mut out.draw);
                    look = g.look;
                }
                out.draw.push_str(line.of(g));
                col += w;
                from += w;
                last = Some(g);
            }
            let here = (base + row, col as u16);
            let past = |k: Option<usize>| k.is_some_and(|k| k >= from);
            if past(on_cursor) {
                out.cursor = here;
                if col == width
                    && let Some(g) = last
                {
                    let mut again = String::new();
                    g.look.write(&mut again);
                    again.push_str(line.of(g));
                    out.again = Some((again, g.cols() as u16));
                }
            }
            if past(on_saved) {
                out.saved = here;
            }
            if past(on_top) {
                out.top = here.0;
            }
            if look != Look::default() {
                out.draw.push_str("\x1b[0m");
            }
            out.rows += row + 1;
            if shown > 0 || on_cursor.is_some() {
                end = (out.draw.len(), out.rows);
            }
        });
        out.draw.truncate(end.0);
        out.rows = end.1;
        out.full = shown_row.max(cursor.0) == bottom;
        out
    }
}

/// The mouse report a program asked for, by its mouse mode and encoding, of the button
/// `code` (pressed, let go of, moved or turned) at `col`, `row` of its screen (1-based).
/// None when its mode leaves this one out.
pub fn mouse_bytes(
    code: u16,
    release: bool,
    (col, row): (u16, u16),
    mode: vt100::MouseProtocolMode,
    encoding: vt100::MouseProtocolEncoding,
) -> Option<Vec<u8>> {
    use vt100::MouseProtocolEncoding as Enc;
    use vt100::MouseProtocolMode as Mode;
    let moved = code & 32 != 0;
    let held = code & 3 != 3;
    let wanted = match mode {
        Mode::None => false,
        Mode::Press => !release && !moved,
        Mode::PressRelease => !moved,
        Mode::ButtonMotion => !moved || held,
        Mode::AnyMotion => true,
    };
    if !wanted {
        return None;
    }
    let mut code = code;
    if mode == Mode::Press {
        // The oldest mode reports no modifier keys.
        code &= !(4 | 8 | 16);
    }
    if encoding == Enc::Sgr {
        let end = if release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{col};{row}{end}").into_bytes());
    }
    if release {
        // The other encodings say only that a button went up.
        code = (code & !3) | 3;
    }
    let mut out = b"\x1b[M".to_vec();
    for v in [code, col, row] {
        let v = u32::from(v) + 32;
        match encoding {
            Enc::Utf8 => out.extend(char::from_u32(v).filter(|_| v < 2048)?.to_string().bytes()),
            _ => out.push(u8::try_from(v).ok()?),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{Record, State};

    fn feed_all(e: &mut Emulator, chunks: &[&[u8]]) -> Vec<Effect> {
        chunks.iter().flat_map(|c| e.feed(c)).collect()
    }

    #[test]
    fn reports_survive_being_split_across_reads() {
        let mut e = Emulator::new(24, 80);
        let fx = feed_all(
            &mut e,
            &[
                b"hello \x1b]75",
                b"01;state=work",
                b"ing:app=x\x1b",
                b"\\ world",
            ],
        );
        let mut r = Record::new(State::Working);
        r.app = Some("x".into());
        assert_eq!(
            fx,
            vec![Effect::Status(Report::Set {
                id: String::new(),
                record: r
            })]
        );
        assert!(e.text(0).contains("hello  world"));
    }

    #[test]
    fn bel_terminates_osc_without_ringing() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(b"\x1b]7501;state=idle\x07\x1b]0;my title\x07");
        assert_eq!(
            fx,
            vec![
                Effect::Status(Report::Set {
                    id: String::new(),
                    record: Record::new(State::Idle)
                }),
                Effect::Title("my title".into())
            ]
        );
        assert_eq!(e.feed(b"\x07"), vec![Effect::Bell]);
    }

    #[test]
    fn probe_is_answered_before_device_attributes() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(b"\x1b]7501;?\x1b\\\x1b[c");
        assert_eq!(
            fx,
            vec![
                Effect::Reply(status::QUERY_REPLY.to_vec()),
                Effect::Reply(b"\x1b[?62;22c".to_vec())
            ]
        );
    }

    #[test]
    fn cursor_position_report_is_one_based() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(b"\x1b[5;10Habc\x1b[6n");
        assert_eq!(fx, vec![Effect::Reply(b"\x1b[5;13R".to_vec())]);
    }

    #[test]
    fn shell_prompts_and_resets_are_seen_in_order() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(b"\x1b]133;A\x07$ \x1b]7501;state=working\x1b\\\x1bc");
        assert_eq!(fx[0], Effect::Prompt);
        assert!(matches!(fx[1], Effect::Status(_)));
        assert_eq!(fx[2], Effect::Reset);
        // RIS split across reads.
        assert_eq!(feed_all(&mut e, &[b"x\x1b", b"c"]), vec![Effect::Reset]);
    }

    #[test]
    fn discarded_reports_say_why() {
        let mut e = Emulator::new(24, 80);
        assert_eq!(
            e.feed(b"\x1b]7501;state=paused\x1b\\"),
            vec![Effect::StatusIgnored("unrecognized state")]
        );
    }

    #[test]
    fn text_includes_scrollback_when_asked() {
        let mut e = Emulator::new(3, 20);
        for i in 0..10 {
            e.feed(format!("line {i}\r\n").as_bytes());
        }
        let screen_only = e.text(0);
        assert!(!screen_only.contains("line 0"));
        let all = e.text(100);
        let lines: Vec<_> = all.lines().collect();
        assert_eq!(lines.first(), Some(&"line 0"));
        assert_eq!(lines.last(), Some(&"line 9"));
        assert_eq!(lines.len(), 10);
        assert_eq!(
            e.text(0),
            screen_only,
            "reading history leaves the view live"
        );
    }

    #[test]
    fn history_draws_every_line_as_it_showed_colours_included() {
        let mut e = Emulator::new(3, 20);
        e.feed(b"\x1b[31mred line\x1b[0m\r\n");
        for i in 1..10 {
            e.feed(format!("line {i}\r\n").as_bytes());
        }
        let lines = e.history(1000);
        // 8 lines went into scrollback; the screen's 3 rows follow (the last one empty).
        assert_eq!(lines.len(), 8 + 3);
        // Drawn back row by row, the first line is red and the rest are plain.
        let mut p = vt100::Parser::new(nz(11), nz(20), 0);
        for (i, line) in lines.iter().enumerate() {
            p.process(format!("\x1b[{};1H\x1b[0m{line}", i + 1).as_bytes());
        }
        let s = p.screen();
        assert_eq!(s.contents_between(0, 0, 0, 20).trim_end(), "red line");
        assert_eq!(s.cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(1));
        assert_eq!(s.contents_between(9, 0, 9, 20).trim_end(), "line 9");
        assert_eq!(s.cell(9, 0).unwrap().fgcolor(), vt100::Color::Default);
        assert_eq!(e.history(2).len(), 2 + 3, "at most the lines asked for");
        assert_eq!(e.screen().scrollback(), 0, "the view stays live");
    }

    #[test]
    fn a_carried_screen_comes_back_with_its_scrollback_colours_and_modes() {
        let mut e = Emulator::new(4, 30);
        e.feed(b"\x1b[31mred one\x1b[0m\r\n");
        for i in 2..=9 {
            e.feed(format!("line {i}\r\n").as_bytes());
        }
        e.feed(b"\x1b[?2004h\x1b[?1000h\x1b[?1006hprompt> ");
        let before = e.history(1000);
        let c = e.carry();
        assert_eq!(
            c.scrollback.len(),
            before.len() - 4,
            "the screen's rows aren't scrollback"
        );
        let mut back = Emulator::restored(&c);
        assert_eq!(
            back.history(1000),
            before,
            "the same lines, in the same colours"
        );
        let (a, b) = (e.screen(), back.screen());
        assert_eq!(a.contents(), b.contents());
        assert_eq!(a.cursor_position(), b.cursor_position());
        assert_eq!(
            b.cell(0, 0).map(|c| c.fgcolor()),
            a.cell(0, 0).map(|c| c.fgcolor())
        );
        assert!(b.bracketed_paste());
        assert_eq!(
            b.mouse_protocol_mode(),
            vt100::MouseProtocolMode::PressRelease
        );
        assert_eq!(
            b.mouse_protocol_encoding(),
            vt100::MouseProtocolEncoding::Sgr
        );
        // A full-screen program comes back in the alternate screen.
        e.feed(b"\x1b[?1049h\x1b[Hediting");
        let back = Emulator::restored(&e.carry());
        assert!(back.screen().alternate_screen());
        assert!(back.screen().contents().starts_with("editing"));
    }

    #[test]
    fn snapshot_redraws_the_same_screen() {
        let mut a = Emulator::new(5, 30);
        a.feed(b"\x1b[31mred\x1b[0m plain\r\n\x1b[1mbold\x1b[2;3H");
        let mut b = Emulator::new(5, 30);
        b.feed(&a.snapshot());
        assert_eq!(a.text(0), b.text(0));
        assert_eq!(a.screen().cursor_position(), b.screen().cursor_position());
        assert_eq!(
            b.screen().cell(0, 0).unwrap().fgcolor(),
            vt100::Color::Idx(1)
        );
    }

    fn notice(title: &str, body: &str) -> Effect {
        Effect::Notice {
            title: title.into(),
            body: body.into(),
        }
    }

    #[test]
    fn termaxa_refusal_is_a_notice_and_draws_nothing() {
        let mut e = Emulator::new(24, 80);
        // The bytes Termaxa 930f6eb puts in a PreToolUse hook's `terminalSequence` when its
        // policy refuses a force push: the reason first, then the call, and no `;`.
        let fx = e.feed(
            b"\x1b]777;notify;Termaxa;refused: Force pushes are blocked by policy. \
              Open a PR instead. (git push --force origin main)\x07",
        );
        assert_eq!(
            fx,
            vec![notice(
                "Termaxa",
                "refused: Force pushes are blocked by policy. Open a PR instead. \
                 (git push --force origin main)"
            )]
        );
        assert_eq!(e.text(0), "");
    }

    #[test]
    fn notice_ends_at_st_and_survives_a_split_read() {
        let mut e = Emulator::new(24, 80);
        assert_eq!(e.feed(b"\x1b]777;notify;T;b\x1b\\"), vec![notice("T", "b")]);
        let fx = feed_all(
            &mut e,
            &[b"x\x1b]777;noti", b"fy;Termaxa;refu", b"sed: no (ls)\x07y"],
        );
        assert_eq!(fx, vec![notice("Termaxa", "refused: no (ls)")]);
        assert_eq!(e.text(0), "xy");
    }

    #[test]
    fn notice_body_keeps_its_semicolons() {
        let mut e = Emulator::new(24, 80);
        // Termaxa sends none since 930f6eb, but other programs may.
        let fx = e.feed(b"\x1b]777;notify;CI;make test; make lint: 2 failures\x07");
        assert_eq!(fx, vec![notice("CI", "make test; make lint: 2 failures")]);
    }

    #[test]
    fn notice_cut_by_the_field_limit_says_so() {
        let mut e = Emulator::new(24, 80);
        // 20 commands: vte keeps 13 body fields (12 semicolons) and drops the rest.
        let call = (1..=20)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(";");
        let fx = e.feed(format!("\x1b]777;notify;CI;ran {call}: the summary\x07").as_bytes());
        let kept = (1..=13)
            .map(|i| format!("c{i}"))
            .collect::<Vec<_>>()
            .join(";");
        assert_eq!(fx, vec![notice("CI", &format!("ran {kept}…"))]);
    }

    #[test]
    fn other_777_sequences_and_empty_notices_are_ignored() {
        let mut e = Emulator::new(24, 80);
        assert_eq!(
            e.feed(b"\x1b]777;precmd\x07\x1b]777;preexec;ls\x07"),
            vec![]
        );
        assert_eq!(e.feed(b"\x1b]777;notify\x07\x1b]777;notify;;\x07"), vec![]);
        assert_eq!(
            e.feed(b"\x1b]777;notify;;only a body\x07"),
            vec![notice("", "only a body")]
        );
    }

    #[test]
    fn notice_text_cannot_reorder_or_control_the_screen() {
        let mut e = Emulator::new(24, 80);
        // U+202E flips text, U+061C marks it, U+009B is a C1 CSI; a run of spaces is one.
        let fx = e.feed(
            "\x1b]777;notify;Ter\u{202e}maxa;re\u{9b}fused:  no \u{061c}(ls)   \x07".as_bytes(),
        );
        assert_eq!(fx, vec![notice("Termaxa", "refused: no (ls)")]);
    }

    /// Hidden characters used to pass `shown()` unseen, and a title used to keep
    /// characters that reorder it.
    #[test]
    fn hidden_characters_are_marked_in_notices_and_left_out_of_titles() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(
            "\x1b]777;notify;Ter\u{200b}maxa;refused\u{e0049}\u{e0067}: no\u{e0100}\x07".as_bytes(),
        );
        assert_eq!(
            fx,
            vec![notice(
                "Ter⟨U+200B⟩maxa",
                "refused⟨U+E0049⟩⟨U+E0067⟩: no⟨U+E0100⟩"
            )]
        );
        let fx = e.feed("\x1b]2;build \u{202e}gol\u{e0041}\u{2060} ok\x07".as_bytes());
        assert_eq!(fx, vec![Effect::Title("build gol ok".into())]);
        // A mark that won't fit is cut whole.
        assert_eq!(super::shown("ab\u{e0049}".as_bytes(), 5), "ab…");
    }

    #[test]
    fn notice_text_is_capped() {
        let mut e = Emulator::new(24, 80);
        let fx = e.feed(
            format!(
                "\x1b]777;notify;{};{}\x07",
                "t".repeat(200),
                "b".repeat(2000)
            )
            .as_bytes(),
        );
        assert_eq!(
            fx,
            vec![notice(
                &format!("{}…", "t".repeat(80)),
                &format!("{}…", "b".repeat(500))
            )]
        );
    }

    /// A screen as a plain parser draws it, or as one behind a guard that cuts every
    /// OSC past `limit` bytes. vt100 draws no OSC, so the two differ only if the
    /// guard left out something that wasn't in an OSC.
    fn drawn(chunks: &[&[u8]], limit: Option<usize>) -> String {
        let mut p = vt100::Parser::new(nz(6), nz(40), 0);
        let mut g = OscGuard {
            limit: limit.unwrap_or(MAX_OSC),
            ..OscGuard::default()
        };
        for c in chunks {
            if limit.is_some() {
                g.pass(c, |piece, _| p.process(piece));
            } else {
                p.process(c);
            }
        }
        let s = p.screen();
        format!("{:?} at {:?}", s.contents_formatted(), s.cursor_position())
    }

    /// Where vte enters and leaves an OSC, as vte 0.15 does it: each case has text
    /// before and after, and most an OSC longer than the limits below.
    const TRICKY: &[&[u8]] = &[
        b"a\x1b]0;title\x07b",
        b"a\x1b]2;t\x1b\\b",
        b"a\x1b\x07]0;title\x07b",
        b"a\x1b\x07]never ended",
        b"a\x1b(]b",
        b"a\x1b[1;2]b",
        b"a\x1bP1;2|x\x1b]0;title\x07b",
        b"\xe2\x82\x1b]0;title\x07\xacb",
        b"a\x9d0;xyz\x07b",
        b"a\x1b\x1b]0;title\x07b",
        b"a\x1b\x18]b",
        b"a\x1b\x7f]0;title\x07b",
        b"a\x1b\xc3]0;title\x07b",
        b"a\x1b]0;title\x18b",
        b"a\x1b]0;title\x1a\x1b]2;untitled\x07b",
        b"a\x1b]0;\x01\x02title\x7f\x07b",
        b"a\x1b]0;ti\x9ctle\x07b",
        b"a\x1bX sos \x1b]0;title\x07b",
        b"a\x1b^pm\x9c]b\x1b\\c",
        b"a\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\b",
        b"a\x1b]0;title\x1bcb",
    ];

    #[test]
    fn the_guard_never_leaves_out_what_is_not_in_an_osc() {
        for case in TRICKY {
            let whole = drawn(&[case], None);
            for limit in [MAX_OSC, 3, 1, 0] {
                assert_eq!(drawn(&[case], Some(limit)), whole, "{case:?} limit {limit}");
                for at in 0..=case.len() {
                    let (x, y) = case.split_at(at);
                    assert_eq!(
                        drawn(&[x, y], Some(limit)),
                        whole,
                        "{case:?} limit {limit} split at {at}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_guard_cuts_every_osc_vte_would_keep() {
        // The cases above where vte never enters an OSC.
        let no_osc: [&[u8]; 5] = [
            b"a\x1b(]b",
            b"a\x1b[1;2]b",
            b"a\x9d0;xyz\x07b",
            b"a\x1b\x18]b",
            b"a\x1b^pm\x9c]b\x1b\\c",
        ];
        for case in TRICKY {
            let mut g = OscGuard {
                limit: 1,
                ..OscGuard::default()
            };
            let mut passed = 0;
            g.pass(case, |p, _| passed += p.len());
            assert_eq!(passed < case.len(), !no_osc.contains(case), "{case:?}");
        }
    }

    #[test]
    fn an_osc_cancelled_or_cut_off_by_another_escape_is_not_acted_on() {
        let oscs: [&[u8]; 3] = [
            b"\x1b]0;title",
            b"\x1b]7501;state=working",
            b"\x1b]777;notify;t;b",
        ];
        for end in [&b"\x18"[..], b"\x1a", b"\x1b[1m", b"\x1b]0;x\x07"] {
            for osc in oscs {
                let mut e = Emulator::new(6, 40);
                let fx = e.feed(&[osc, end].concat());
                let acted = fx.iter().any(|f| match f {
                    Effect::Title(t) => t == "title",
                    Effect::Status(_) | Effect::Notice { .. } => true,
                    _ => false,
                });
                assert!(!acted, "{osc:?} then {end:?}: {fx:?}");
            }
        }
        for end in [&b"\x07"[..], b"\x1b\\"] {
            let mut e = Emulator::new(6, 40);
            let fx: Vec<Effect> = oscs
                .iter()
                .flat_map(|osc| e.feed(&[*osc, end].concat()))
                .collect();
            assert_eq!(fx.len(), 3, "{end:?}: {fx:?}");
        }
    }

    #[test]
    fn a_report_is_measured_with_the_terminator_it_has() {
        // 4096 bytes in all is the limit: 7 before the body, then BEL (1) or ST (2).
        for (end, room) in [(&b"\x07"[..], 4088), (b"\x1b\\", 4087)] {
            let body = format!("state=done:x={}", "a".repeat(room - 13));
            let mut e = Emulator::new(6, 40);
            let fx = e.feed(&[b"\x1b]7501;", body.as_bytes(), end].concat());
            assert!(matches!(fx[..], [Effect::Status(_)]), "{end:?}: {fx:?}");
            let fx = e.feed(&[b"\x1b]7501;", body.as_bytes(), b"a", end].concat());
            assert!(
                matches!(fx[..], [Effect::StatusIgnored(_)]),
                "{end:?} +1: {fx:?}"
            );
        }
    }

    #[test]
    fn the_guard_waits_for_the_byte_after_an_esc_that_ends_an_osc() {
        for (next, want) in [(&b"\\"[..], OscEnd::St), (b"[0m", OscEnd::Ignore)] {
            let mut g = OscGuard::default();
            let mut ends = Vec::new();
            g.pass(b"\x1b]52;c;aGk=\x1b", |p, end| ends.push((p.to_vec(), end)));
            assert!(g.inside());
            g.pass(next, |p, end| ends.push((p.to_vec(), end)));
            assert_eq!(
                ends,
                vec![
                    (b"\x1b]52;c;aGk=".to_vec(), OscEnd::No),
                    (b"\x1b".to_vec(), want),
                    (next.to_vec(), OscEnd::No),
                ]
            );
            assert!(!g.inside());
        }
    }

    #[test]
    fn an_osc_past_the_limit_is_cut_ignored_and_never_shown() {
        for end in [&b"\x07"[..], b"\x1b\\", b"\x18"] {
            let mut e = Emulator::new(6, 40);
            let mut bytes = b"\x1b]0;".to_vec();
            bytes.resize(bytes.len() + MAX_OSC + 10, b'x');
            bytes.extend_from_slice(end);
            bytes.extend_from_slice(b"after\x1b]0;next\x07");
            assert_eq!(e.feed(&bytes), vec![Effect::Title("next".into())]);
            assert!(e.screen().contents().starts_with("after"), "{end:?}");
        }
    }

    #[test]
    fn an_osc_at_the_limit_is_whole_and_one_byte_more_is_not() {
        let head = "777;notify;t;";
        for (extra, whole) in [(0, true), (1, false)] {
            let mut e = Emulator::new(6, 40);
            let body = "b".repeat(MAX_OSC - head.len() + extra);
            let fx = e.feed(format!("\x1b]{head}{body}\x07").as_bytes());
            assert_eq!(!fx.is_empty(), whole, "{extra} past the limit");
        }
    }

    #[test]
    fn a_long_osc_split_across_reads_is_cut_and_the_next_report_still_counts() {
        let mut e = Emulator::new(6, 40);
        let mut fx = e.feed(b"\x1b]777;notify;");
        let chunk = vec![b'x'; 1000];
        for _ in 0..(MAX_OSC / 1000 + 50) {
            fx.extend(e.feed(&chunk));
        }
        fx.extend(e.feed(b"\x1b\\\x1b]7501;state=idle\x07"));
        assert_eq!(
            fx,
            vec![Effect::Status(Report::Set {
                id: String::new(),
                record: Record::new(State::Idle)
            })]
        );
    }

    #[test]
    fn the_parser_never_gets_more_than_the_limit_of_one_osc() {
        let mut g = OscGuard::default();
        let mut passed = 0;
        let mut ignored = Vec::new();
        let chunk = vec![b'x'; 4096];
        g.pass(b"\x1b]0;", |p, _| passed += p.len());
        for _ in 0..1024 {
            g.pass(&chunk, |p, _| passed += p.len());
        }
        g.pass(b"\x07", |p, end| {
            passed += p.len();
            ignored.push(end == OscEnd::Ignore);
        });
        assert_eq!(passed, 2 + MAX_OSC + 1);
        assert_eq!(ignored, vec![true]);
    }

    /// The screen's rows as they show, each without the blanks at its end.
    fn shown(e: &Emulator) -> Vec<String> {
        let cols = e.size().1;
        e.screen()
            .rows(0, cols)
            .map(|r| r.trim_end().to_string())
            .collect()
    }

    /// What the screen holds, its scrollback first, a row a line.
    fn all_rows(e: &mut Emulator) -> Vec<String> {
        e.text(SCROLLBACK).lines().map(str::to_string).collect()
    }

    #[test]
    fn a_line_written_narrow_reads_whole_on_a_wider_screen_and_wraps_again_on_a_narrow_one() {
        let long = "abcdefghij".repeat(7) + "abcdef";
        let mut e = Emulator::new(6, 30);
        e.feed(format!("{long}\r\n$ ").as_bytes());
        let narrow = [&long[..30], &long[30..60], &long[60..], "$"];
        assert_eq!(shown(&e)[..4], narrow);
        e.resize(6, 100);
        assert_eq!(shown(&e)[..3], [long.as_str(), "$", ""]);
        assert_eq!(e.screen().cursor_position(), (1, 2));
        e.resize(6, 30);
        assert_eq!(
            shown(&e)[..5],
            [&long[..30], &long[30..60], &long[60..], "$", ""]
        );
        assert_eq!(e.screen().cursor_position(), (3, 2));
        // What the program writes next goes where it would have.
        e.feed(b"ls");
        assert_eq!(shown(&e)[3], "$ ls");
    }

    #[test]
    fn lines_the_program_ended_stay_apart_even_one_as_wide_as_the_screen() {
        let mut e = Emulator::new(5, 20);
        let full = "a".repeat(20);
        e.feed(format!("{full}\r\nbbb\r\nccc").as_bytes());
        e.resize(5, 40);
        assert_eq!(shown(&e)[..4], [full.as_str(), "bbb", "ccc", ""]);
        e.resize(5, 10);
        assert_eq!(
            shown(&e)[..5],
            [
                "a".repeat(10),
                "a".repeat(10),
                "bbb".into(),
                "ccc".into(),
                String::new()
            ]
        );
    }

    #[test]
    fn colours_and_wide_characters_go_with_the_text() {
        let mut e = Emulator::new(5, 10);
        // Red to the end of the first row, where the wide 漢 just fits; green 字 wraps.
        e.feed("\x1b[31mabcdefgh\x1b[42m漢\x1b[0;1m字\x1b[0m".as_bytes());
        assert_eq!(shown(&e)[..2], ["abcdefgh漢", "字"]);
        e.resize(5, 20);
        assert_eq!(shown(&e)[..2], ["abcdefgh漢字", ""]);
        let s = e.screen();
        assert_eq!(s.cell(0, 7).unwrap().fgcolor(), vt100::Color::Idx(1));
        assert_eq!(s.cell(0, 8).unwrap().bgcolor(), vt100::Color::Idx(2));
        assert!(s.cell(0, 8).unwrap().is_wide());
        assert!(s.cell(0, 10).unwrap().bold());
        assert_eq!(s.cell(0, 10).unwrap().fgcolor(), vt100::Color::Default);
        // Nine wide, 漢 has one column left on the first row: it goes to the second.
        e.resize(5, 9);
        assert_eq!(shown(&e)[..2], ["abcdefgh", "漢字"]);
        assert_eq!(
            e.screen().cell(1, 0).unwrap().bgcolor(),
            vt100::Color::Idx(2)
        );
        // Colours of every kind, the cursor's own included.
        let mut e = Emulator::new(3, 10);
        e.feed(b"\x1b[38;2;1;2;3;48;5;200;3;4;7mxyz\x1b[0m \x1b[2;38;5;9mrest");
        e.resize(3, 4);
        e.feed(b"!");
        let s = e.screen();
        let x = s.cell(0, 0).unwrap();
        assert_eq!(x.fgcolor(), vt100::Color::Rgb(1, 2, 3));
        assert_eq!(x.bgcolor(), vt100::Color::Idx(200));
        assert!(x.italic() && x.underline() && x.inverse());
        let bang = s.cell(2, 0).unwrap();
        assert_eq!(
            (bang.contents(), bang.fgcolor(), bang.dim()),
            ("!", vt100::Color::Idx(9), true)
        );
    }

    #[test]
    fn the_scrollback_is_laid_out_again_too() {
        let mut e = Emulator::new(3, 10);
        let lines: Vec<String> = (0..6).map(|i| format!("{i}{}", "x".repeat(14))).collect();
        for l in &lines {
            e.feed(format!("{l}\r\n").as_bytes());
        }
        e.resize(3, 20);
        assert_eq!(all_rows(&mut e), lines);
        assert_eq!(
            e.history(SCROLLBACK).len(),
            4 + 3,
            "a row a line, then the empty one"
        );
        e.resize(3, 8);
        let halves: Vec<String> = lines
            .iter()
            .flat_map(|l| [l[..8].to_string(), l[8..].to_string()])
            .collect();
        assert_eq!(all_rows(&mut e), halves);
        e.resize(3, 15);
        assert_eq!(all_rows(&mut e), lines, "and back, whole");
    }

    #[test]
    fn a_screen_full_to_the_bottom_keeps_its_last_row_there() {
        let mut e = Emulator::new(4, 10);
        let lines: Vec<String> = (0..5).map(|i| format!("{i}{}", "y".repeat(14))).collect();
        for l in &lines {
            e.feed(format!("{l}\r\n").as_bytes());
        }
        e.feed(b"$ ");
        // Each line was two rows; one each, the screen shows more of them.
        e.resize(4, 20);
        assert_eq!(shown(&e), [&lines[2], &lines[3], &lines[4], "$"]);
        assert_eq!(e.screen().cursor_position(), (3, 2));
        e.resize(4, 10);
        assert_eq!(
            shown(&e),
            [&lines[3][10..], &lines[4][..10], &lines[4][10..], "$"]
        );
        assert_eq!(e.screen().cursor_position(), (3, 2));
    }

    #[test]
    fn a_cleared_screen_keeps_its_prompt_at_the_top_and_what_went_before_above_it() {
        let mut e = Emulator::new(5, 10);
        for i in 0..8 {
            e.feed(format!("old {i}\r\n").as_bytes());
        }
        let line = "0123456789abcde";
        e.feed(format!("\x1b[H\x1b[2J{line}\r\n$ ").as_bytes());
        e.resize(5, 20);
        assert_eq!(shown(&e), [line, "$", "", "", ""]);
        assert_eq!(e.screen().cursor_position(), (1, 2));
        e.resize(5, 6);
        assert_eq!(shown(&e), ["012345", "6789ab", "cde", "$", ""]);
        assert_eq!(e.screen().cursor_position(), (3, 2));
        e.resize(5, 10);
        assert_eq!(shown(&e), ["0123456789", "abcde", "$", "", ""]);
        assert_eq!(
            all_rows(&mut e),
            [
                "old 0",
                "old 1",
                "old 2",
                "old 3",
                "0123456789",
                "abcde",
                "$"
            ]
        );
    }

    #[test]
    fn the_cursor_stays_on_the_character_it_was_on() {
        let mut e = Emulator::new(5, 10);
        // A command being edited: the cursor back on its f.
        e.feed(b"$ echo abcdefghijkl\x1b[2;3H");
        assert_eq!(e.screen().cell(1, 2).unwrap().contents(), "f");
        e.resize(5, 30);
        assert_eq!(e.screen().cursor_position(), (0, 12));
        e.resize(5, 7);
        assert_eq!(e.screen().cursor_position(), (1, 5));
        assert_eq!(e.screen().cell(1, 5).unwrap().contents(), "f");
        // At the end of a full row, it waits to wrap with the next character.
        let mut e = Emulator::new(5, 10);
        e.feed(b"abcdefghij");
        e.resize(5, 5);
        e.feed(b"X");
        assert_eq!(shown(&e)[..3], ["abcde", "fghij", "X"]);
        e.resize(5, 20);
        assert_eq!(shown(&e)[..2], ["abcdefghijX", ""]);
        // Past what a row shows, it stays where it was on it.
        let mut e = Emulator::new(5, 10);
        e.feed(b"ab\x1b[1;8H");
        e.resize(5, 4);
        assert_eq!(e.screen().cursor_position(), (1, 3));
        e.feed(b"Z");
        assert_eq!(e.screen().cell(1, 3).unwrap().contents(), "Z");
    }

    #[test]
    fn the_screen_behind_a_full_screen_program_is_laid_out_again_for_when_it_ends() {
        let mut e = Emulator::new(5, 10);
        e.feed(b"0123456789abcde\r\n$ \x1b[?1049h\x1b[Hediting");
        e.resize(5, 20);
        assert!(e.screen().alternate_screen());
        assert_eq!(shown(&e)[0], "editing");
        e.feed(b"\x1b[?1049l");
        assert_eq!(shown(&e)[..3], ["0123456789abcde", "$", ""]);
        assert_eq!(e.screen().cursor_position(), (1, 2));
    }

    #[test]
    fn a_saved_cursor_and_the_attributes_being_drawn_with_are_kept() {
        let mut e = Emulator::new(5, 10);
        e.feed(b"0123456789abc\x1b[2;2H\x1b[4m\x1b7\x1b[1;1H\x1b[0;35m");
        e.resize(5, 20);
        e.feed(b"P\x1b8Q");
        let s = e.screen();
        assert_eq!(s.cell(0, 0).unwrap().contents(), "P");
        assert_eq!(s.cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(5));
        // Saved on the b, the second row's second column; now the first row's twelfth.
        assert_eq!(s.cell(0, 11).unwrap().contents(), "Q");
        assert!(s.cell(0, 11).unwrap().underline());
    }

    /// Escape sequences, whole, cut short and malformed, and characters, in any order.
    #[test]
    fn wherever_output_is_cut_it_reads_the_same_and_never_stops_inside_a_sequence() {
        const BITS: [&[u8]; 36] = [
            b"\x1b",
            b"\x1b[",
            b"\x1b]",
            b"\x1bP",
            b"\x1b_",
            b"\x1bX",
            b"\x1b\\",
            b"\x07",
            b"\x18",
            b"\x9c",
            b"\x9b",
            b"0;t",
            b"7501;state=done",
            b"777;notify;a;b",
            b"133;A",
            b";",
            b":",
            b"m",
            b"31",
            b"H",
            b"?",
            b" ",
            b"$",
            b"\xe2\x94\x80",
            b"\xe2\x94",
            b"\xc3",
            b"\xa9",
            b"\xf0\x9f\x98\x80",
            b"\xe0\x80",
            b"\r\n",
            b"hello",
            b"c",
            b"7",
            b"8",
            b"\x1bP 0@",
            b"\xff",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut effects = 0;
        for _ in 0..5000 {
            let mut bytes = Vec::new();
            for _ in 0..=below(40) {
                bytes.extend_from_slice(BITS[below(BITS.len())]);
            }
            let mut whole = Emulator::new(6, 30);
            let want = whole.feed(&bytes);
            let mut cut = Emulator::new(6, 30);
            let mut got = Vec::new();
            let mut rest = &bytes[..];
            while !rest.is_empty() {
                let (piece, after) = rest.split_at((1 + below(9)).min(rest.len()));
                got.extend(cut.feed(piece));
                // Between reads the parser waits for nothing, unless the ESC held back
                // abandons what it's in, and isn't one that may end it whole.
                let maybe_st = cut.osc.at == vtsift::State::OscString && cut.held == b"\x1b";
                assert!(
                    cut.osc.at == vtsift::State::Ground
                        || cut.held.starts_with(b"\x1b") && !maybe_st,
                    "{bytes:?}"
                );
                rest = after;
            }
            assert_eq!(got, want, "{bytes:?}");
            assert_eq!(cut.snapshot(), whole.snapshot(), "{bytes:?}");
            effects += want.len();
        }
        assert!(effects > 1000, "{effects} effects");
    }

    #[test]
    fn a_malformed_dcs_ends_where_vte_ends_it() {
        // vte ignores this DCS up to ST, 9C and all, so the text after 9C is in it too,
        // and a redraw between reads mustn't let it out.
        let mut e = Emulator::new(3, 20);
        e.feed(b"a\x1bP 0@\x9cin");
        e.resize(3, 30);
        e.feed(b"side\x1b\\b");
        assert_eq!(shown(&e)[0], "ab");
    }

    #[test]
    fn a_report_whose_st_is_split_between_reads_survives_a_resize_there() {
        for (osc, what) in [
            (&b"\x1b]7501;state=blocked\x1b"[..], "report"),
            (b"\x1b]0;hi\x1b", "title"),
        ] {
            let mut e = Emulator::new(3, 20);
            assert_eq!(e.feed(osc), vec![], "{what}");
            e.resize(3, 30);
            assert_eq!(e.feed(b"\\").len(), 1, "{what}");
            e.feed(b"ok");
            assert_eq!(shown(&e)[0], "ok");
        }
    }

    #[test]
    fn a_read_cut_off_in_a_sequence_or_a_character_waits_for_the_rest() {
        for (bytes, at) in [
            (&b"abc"[..], None),
            (b"abc\x1b", Some(3)),
            (b"\x1b[31", Some(0)),
            (b"x\x1b[31m", None),
            (b"\x1b[1;2\x18", None),
            (b"\x1b(", Some(0)),
            (b"\x1b(B", None),
            (b"\x1b]0;title", Some(0)),
            (b"\x1b]0;title\x07", None),
            (b"\x1b]0;t\x1b\\", None),
            (b"\x1b]0;t\x1b", Some(0)),
            (b"\x1bP1$rx\x1b", Some(0)),
            (b"\x1b]0;t\x1b\x1b", Some(6)),
            (b"\x1b]0;t\x1b[", Some(5)),
            (b"\xe0\x80", None),
            (b"\x1bP1$r", Some(0)),
            (b"\x1bP1$rx\x9c", None),
            (b"\x1b_apc\x07", Some(0)),
            (b"x\xc3", Some(1)),
            (b"x\xc3\xa9", None),
            (b"\xe2\x94", Some(0)),
            (b"\xe2\x94\x80", None),
            (b"\xf0\x9f\x98", Some(0)),
            (b"\xf0\x9f\x98\x80", None),
            (b"\x1b[31m\xc3", Some(5)),
        ] {
            assert_eq!(unfinished(vtsift::State::Ground, bytes), at, "{bytes:?}");
        }
        // Read in pieces with the screen made wider and narrower between them, the text
        // and its colour come out as they went in, and what is passed on is whole.
        let mut e = Emulator::new(5, 20);
        let mut passed = Vec::new();
        for (piece, cols) in [
            (&b"one \x1b[3"[..], 30),
            (b"1mred\x1b[0m \xc3", 25),
            (b"\xa9t\xc3", 20),
            (b"\xa9", 20),
        ] {
            e.feed(piece);
            passed.extend_from_slice(e.fed());
            e.resize(5, cols);
        }
        assert_eq!(shown(&e)[0], "one red été");
        assert_eq!(
            e.screen().cell(0, 4).unwrap().fgcolor(),
            vt100::Color::Idx(1)
        );
        assert_eq!(passed, "one \x1b[31mred\x1b[0m été".as_bytes());
    }

    #[test]
    fn a_carried_screen_keeps_the_lines_that_ran_on_so_they_lay_out_again() {
        let mut e = Emulator::new(3, 10);
        let lines: Vec<String> = (0..4).map(|i| format!("{i}{}", "z".repeat(14))).collect();
        for l in &lines {
            e.feed(format!("{l}\r\n").as_bytes());
        }
        e.feed(b"$ ");
        let mut back = Emulator::restored(&e.carry());
        assert_eq!(all_rows(&mut back), all_rows(&mut e));
        back.resize(3, 20);
        let mut want = lines.clone();
        want.push("$".into());
        assert_eq!(all_rows(&mut back), want);
    }

    #[test]
    fn programs_get_the_mouse_in_the_mode_and_encoding_they_asked_for() {
        use vt100::MouseProtocolEncoding as Enc;
        use vt100::MouseProtocolMode as Mode;
        // The left button down and up, a drag with it, the wheel, a move with none held.
        let (press, release) = ((0, false), (0, true));
        let (drag, wheel, hover) = ((32, false), (64, false), (35, false));
        let sgr = |(code, up): (u16, bool), mode| {
            mouse_bytes(code, up, (10, 5), mode, Enc::Sgr).map(|b| String::from_utf8(b).unwrap())
        };
        assert_eq!(sgr(press, Mode::None), None);
        assert_eq!(sgr(press, Mode::PressRelease).unwrap(), "\x1b[<0;10;5M");
        assert_eq!(sgr(release, Mode::PressRelease).unwrap(), "\x1b[<0;10;5m");
        assert_eq!(sgr(wheel, Mode::PressRelease).unwrap(), "\x1b[<64;10;5M");
        assert_eq!(sgr(drag, Mode::PressRelease), None);
        assert_eq!(sgr(drag, Mode::ButtonMotion).unwrap(), "\x1b[<32;10;5M");
        assert_eq!(sgr(hover, Mode::ButtonMotion), None);
        assert_eq!(sgr(hover, Mode::AnyMotion).unwrap(), "\x1b[<35;10;5M");
        // The oldest mode: presses only, and no modifier keys.
        assert_eq!(sgr(release, Mode::Press), None);
        assert_eq!(sgr((4, false), Mode::Press).unwrap(), "\x1b[<0;10;5M");
        // X10: bytes from 32, and a release is button 3.
        let x10 = |(code, up): (u16, bool), col, enc| {
            mouse_bytes(code, up, (col, 5), Mode::PressRelease, enc)
        };
        assert_eq!(x10(press, 10, Enc::Default).unwrap(), b"\x1b[M *%");
        assert_eq!(x10(release, 10, Enc::Default).unwrap(), b"\x1b[M#*%");
        // Past column 223 a byte can't say where; UTF-8 can.
        assert_eq!(x10(press, 300, Enc::Default), None);
        assert_eq!(x10(press, 300, Enc::Utf8).unwrap(), "\x1b[M Ō%".as_bytes());
    }
}
