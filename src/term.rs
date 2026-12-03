//! The screen model for one terminal: vt100 plus the side channel a terminal owes
//! its program — OSC 7501 reports and probes, OSC 133 prompts, the bell, titles,
//! and answers to device queries (DA1, DA2, DSR). Pure: no I/O, so it is testable.

use crate::status::{self, Parsed, Report};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

pub const SCROLLBACK: usize = 5000;

/// A terminal's screen as one server leaves it for the next: its scrollback, a line
/// each as `history` gives it, then the screen with its modes, as `snapshot` draws it.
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

/// Where vte stands, as far as OSCs go. Every other state of vte's behaves as `Out`
/// here: only ESC leads anywhere, and only `ESC ]` to an OSC.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum OscAt {
    #[default]
    Out,
    Esc,
    /// In an OSC, this many bytes in.
    In(usize),
    /// In an OSC past `MAX_OSC`: the rest is left out, and the parser, which holds
    /// its start, is told to ignore it when it ends.
    Cut,
}

/// Keeps OSCs that reach the parser to `MAX_OSC` bytes, following vte 0.15's state
/// machine to the byte, so nothing outside an OSC is ever left out.
pub struct OscGuard {
    at: OscAt,
    limit: usize,
}

impl Default for OscGuard {
    fn default() -> OscGuard {
        OscGuard {
            at: OscAt::Out,
            limit: MAX_OSC,
        }
    }
}

impl OscGuard {
    /// Hand `bytes` on in order, leaving out whatever would take an OSC past
    /// `MAX_OSC`. `ignore` is true for the byte that ends such an OSC: the parser
    /// should end the sequence and not act on it.
    pub fn pass(&mut self, bytes: &[u8], mut out: impl FnMut(&[u8], bool)) {
        let mut from = 0;
        for (i, &b) in bytes.iter().enumerate() {
            self.at = match self.at {
                OscAt::Out if b == 0x1b => OscAt::Esc,
                OscAt::Out => OscAt::Out,
                // C0 controls run without leaving ESC; CAN and SUB cancel it.
                OscAt::Esc => match b {
                    b']' => OscAt::In(0),
                    0x18 | 0x1a | 0x20..=0x7e => OscAt::Out,
                    _ => OscAt::Esc,
                },
                OscAt::In(n) => match b {
                    0x07 | 0x18 | 0x1a => OscAt::Out,
                    0x1b => OscAt::Esc,
                    0x00..=0x06 | 0x08..=0x17 | 0x19 | 0x1c..=0x1f => OscAt::In(n),
                    _ if n < self.limit => OscAt::In(n + 1),
                    _ => {
                        out(&bytes[from..i], false);
                        from = i + 1;
                        OscAt::Cut
                    }
                },
                OscAt::Cut => {
                    from = i + 1;
                    match b {
                        0x07 | 0x18 | 0x1a | 0x1b => {
                            out(&bytes[i..=i], true);
                            if b == 0x1b { OscAt::Esc } else { OscAt::Out }
                        }
                        _ => OscAt::Cut,
                    }
                }
            };
        }
        if from < bytes.len() {
            out(&bytes[from..], false);
        }
    }
}

/// Text a program sent, made safe to show on one line: whitespace runs as one
/// space, no control characters, nothing that reorders text, and at most `max`
/// characters, a cut marked with `…`.
pub(crate) fn shown(bytes: &[u8], max: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut gap = false;
    for c in String::from_utf8_lossy(bytes).chars() {
        if c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        let reorders = matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        );
        if c.is_control() || reorders {
            continue;
        }
        if count + usize::from(gap) + 1 > max {
            out.push('…');
            return out;
        }
        if gap {
            out.push(' ');
            count += 1;
            gap = false;
        }
        out.push(c);
        count += 1;
    }
    out
}

#[derive(Default)]
pub struct Hooks {
    out: Vec<Effect>,
    /// The OSC ending now was cut at `MAX_OSC`: act on none of it.
    ignore_osc: bool,
}

impl vt100::Callbacks for Hooks {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.out.push(Effect::Bell);
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        if self.ignore_osc {
            return;
        }
        let title: String = String::from_utf8_lossy(title)
            .chars()
            .filter(|c| !c.is_control())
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
                // ESC ] 7 5 0 1 ; <body> ESC \  — 9 bytes of framing.
                match status::parse(&body, body.len() + 9) {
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

pub struct Emulator {
    parser: vt100::Parser<Hooks>,
    osc: OscGuard,
    /// The previous chunk ended in ESC, for spotting RIS across reads.
    pending_esc: bool,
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
            pending_esc: false,
        }
    }

    /// Feed program output; returns what it asked for, in order.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Effect> {
        let mut effects = Vec::new();
        let mut start = 0;
        let mut i = 0;
        // Split at every RIS so the reset lands in order with other effects.
        if self.pending_esc && bytes.first() == Some(&b'c') {
            self.process(&bytes[..1], &mut effects);
            effects.push(Effect::Reset);
            start = 1;
            i = 1;
        }
        while i + 1 < bytes.len() {
            if bytes[i] == 0x1b && bytes[i + 1] == b'c' {
                self.process(&bytes[start..i + 2], &mut effects);
                effects.push(Effect::Reset);
                start = i + 2;
                i += 2;
            } else {
                i += 1;
            }
        }
        self.process(&bytes[start..], &mut effects);
        self.pending_esc = bytes.last() == Some(&0x1b);
        effects
    }

    fn process(&mut self, bytes: &[u8], effects: &mut Vec<Effect>) {
        if bytes.is_empty() {
            return;
        }
        let parser = &mut self.parser;
        self.osc.pass(bytes, |piece, ignore| {
            parser.callbacks_mut().ignore_osc = ignore;
            parser.process(piece);
            parser.callbacks_mut().ignore_osc = false;
        });
        effects.append(&mut self.parser.callbacks_mut().out);
    }

    pub fn size(&self) -> (u16, u16) {
        let (r, c) = self.parser.screen().size();
        (r.get(), c.get())
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.parser.set_size(nz(rows), nz(cols));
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
        let mut scrollback = self.history(SCROLLBACK);
        scrollback.truncate(scrollback.len().saturating_sub(rows as usize));
        Carried {
            rows,
            cols,
            scrollback,
            screen: String::from_utf8_lossy(&self.snapshot()).into_owned(),
            alternate: self.parser.screen().alternate_screen(),
        }
    }

    /// An emulator showing what `carry` took. Scrollback lines go in through a screen
    /// one row tall, so each scrolls off on its own and none comes in blank. Growing a
    /// screen pulls rows back out of the scrollback, so blank rows go in last, for the
    /// growth to take; then the screen is drawn, with its modes.
    pub fn restored(c: &Carried) -> Emulator {
        let mut e = Emulator::new(1, c.cols);
        let mut bytes = Vec::new();
        for line in &c.scrollback {
            bytes.extend_from_slice(b"\r\x1b[0m");
            bytes.extend_from_slice(line.as_bytes());
            bytes.extend_from_slice(b"\x1b[0m\n");
        }
        bytes.extend(std::iter::repeat_n(
            b'\n',
            c.rows.saturating_sub(1) as usize,
        ));
        e.parser.process(&bytes);
        e.resize(c.rows, c.cols);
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
            at: OscAt::Out,
            limit: limit.unwrap_or(MAX_OSC),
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
                at: OscAt::Out,
                limit: 1,
            };
            let mut passed = 0;
            g.pass(case, |p, _| passed += p.len());
            assert_eq!(passed < case.len(), !no_osc.contains(case), "{case:?}");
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
        g.pass(b"\x07", |p, ignore| {
            passed += p.len();
            ignored.push(ignore);
        });
        assert_eq!(passed, 2 + MAX_OSC + 1);
        assert_eq!(ignored, vec![true]);
    }
}
