//! The board (Ctrl-b b, or `odnu board`): every terminal, grouped by what it needs
//! from you, each in a few plain words: what it asks, the prompt it works on, what
//! waits for review. Columns when the window is wide enough, else the groups one under
//! another.

use super::{SPINNER, fill, label_of};
use crate::proto::{TerminalInfo, TurnBrief};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

/// A column needs this many cells to say anything; narrower windows stack the groups.
const MIN_COL: u16 = 22;
/// Rows a card takes in a column: its title, two lines of words and a gap.
const CARD_H: u16 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Group {
    NeedsYou,
    Working,
    ToReview,
    Idle,
}

pub(super) const GROUPS: [Group; 4] = [
    Group::NeedsYou,
    Group::Working,
    Group::ToReview,
    Group::Idle,
];

impl Group {
    fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "NEEDS YOU",
            Group::Working => "WORKING",
            Group::ToReview => "TO REVIEW",
            Group::Idle => "IDLE",
        }
    }

    fn color(self) -> Color {
        match self {
            Group::NeedsYou => Color::Yellow,
            Group::Working => Color::Cyan,
            Group::ToReview => Color::Green,
            Group::Idle => Color::Gray,
        }
    }
}

/// Its program works in turns: it reports its status, its turns are inferred, it runs
/// through `odnu wrap`, or it has had a turn.
fn is_agent(t: &TerminalInfo) -> bool {
    t.reported || t.infer_turns || t.wrapped || t.brief.is_some()
}

/// How much it needs you, as attention ranks it; 0 for nothing that needs you.
fn need(t: &TerminalInfo) -> u8 {
    match t.attention.as_ref().map(|a| a.reason.as_str()) {
        Some("blocked") => 50,
        Some("error") => 40,
        Some("exited") => 30,
        Some("notice") => 25,
        _ => 0,
    }
}

pub(super) fn group(t: &TerminalInfo) -> Group {
    if need(t) > 0 || t.summary == "blocked" {
        return Group::NeedsYou;
    }
    if t.life == "running" && (t.summary == "working" || t.turn_open) {
        return Group::Working;
    }
    let to_look_at = matches!(
        t.attention.as_ref().map(|a| a.reason.as_str()),
        Some("done" | "bell")
    );
    if t.turns_unreviewed > 0 || to_look_at {
        return Group::ToReview;
    }
    Group::Idle
}

/// Each group's terminals, in the board's order: the ones that need you most first,
/// then by id.
pub(super) fn columns(terms: &[TerminalInfo]) -> [Vec<&TerminalInfo>; 4] {
    let mut cols: [Vec<&TerminalInfo>; 4] = Default::default();
    for t in terms.iter().filter(|t| !t.restored) {
        let g = GROUPS.iter().position(|g| *g == group(t)).unwrap_or(3);
        cols[g].push(t);
    }
    cols[0].sort_by_key(|t| std::cmp::Reverse(need(t)));
    cols
}

fn prompt(b: &TurnBrief) -> String {
    if b.input.is_empty() {
        "(started by the agent)".into()
    } else {
        b.input.clone()
    }
}

fn ended(t: &TerminalInfo) -> String {
    match (&t.exit_signal, t.exit_code) {
        (Some(s), _) => format!("killed by {s}"),
        (None, Some(c)) => format!("exited {c}"),
        _ => "exited".into(),
    }
}

fn program(t: &TerminalInfo) -> String {
    t.argv
        .first()
        .map(|a| a.rsplit('/').next().unwrap_or(a).to_string())
        .unwrap_or_default()
}

/// What a card says about a terminal, and since when (ms, the server's clock).
pub(super) fn words(t: &TerminalInfo) -> (String, Option<u64>) {
    let (text, since) = plain_words(t);
    match t.reviewer {
        true => (format!("reviewer · {text}"), since),
        false => (text, since),
    }
}

fn plain_words(t: &TerminalInfo) -> (String, Option<u64>) {
    let rec = t.top_record();
    let since = rec.map(|r| r.at_ms);
    let rec_msg = || rec.and_then(|r| r.msg.clone());
    if let Some(a) = &t.attention {
        match a.reason.as_str() {
            "blocked" => {
                let msg = a.msg.clone().or_else(rec_msg);
                return (msg.unwrap_or_else(|| "waits for you".into()), since);
            }
            "error" => {
                let msg = a.msg.clone().or_else(rec_msg);
                let text = msg.map_or_else(|| "error".into(), |m| format!("error: {m}"));
                return (text, since);
            }
            "exited" => return (ended(t), None),
            "notice" => {
                if let Some(n) = &t.notice {
                    return (n.text(), Some(n.at_ms));
                }
            }
            _ => {}
        }
    }
    match group(t) {
        Group::NeedsYou => (rec_msg().unwrap_or_else(|| "waits for you".into()), since),
        Group::Working => match &t.brief {
            Some(b) if b.state == "open" => (prompt(b), Some(b.started_ms)),
            _ => (rec_msg().unwrap_or_else(|| "working".into()), since),
        },
        Group::ToReview => {
            if let Some(b) = t.brief.as_ref().filter(|b| b.review == "unreviewed") {
                let files = match b.files {
                    1 => "1 file".to_string(),
                    n => format!("{n} files"),
                };
                // The count first, as in the review queue: a long prompt is what gets cut.
                // A review's verdict before it.
                let mark = match b.verdict.as_deref() {
                    Some(v) => format!("{} ", crate::proto::verdict_mark(Some(v))),
                    None => String::new(),
                };
                return (format!("{mark}{files} · {}", prompt(b)), b.ended_ms);
            }
            match (t.attention.as_ref().map(|a| a.reason.as_str()), &t.brief) {
                (Some("bell"), _) => ("rang the bell".into(), None),
                (_, Some(b)) => (format!("done: {}", prompt(b)), b.ended_ms),
                (_, None) => ("done".into(), since),
            }
        }
        Group::Idle => match t.life.as_str() {
            "stopped" => ("stopped · r starts it again".into(), None),
            "waiting" => ("waiting for its `odnu wrap` to come back".into(), None),
            "restarting" => (format!("restarting ({} so far)", t.restarts), None),
            "exited" => (ended(t), None),
            _ if is_agent(t) => match &t.brief {
                Some(b) => (
                    format!("{} · last: {}", t.summary, prompt(b)),
                    since.or(b.ended_ms),
                ),
                None => (t.summary.clone(), since),
            },
            _ => {
                let quiet_since =
                    (t.activity == "quiet" && t.last_output_ms > 0).then_some(t.last_output_ms);
                (format!("{} · {}", program(t), t.activity), quiet_since)
            }
        },
    }
}

/// How long ago, in one unit: 40s, 12m, 3h, 2d.
pub(super) fn age(since_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(since_ms) / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

/// `text` in at most `max_lines` lines of `width` characters, broken between words
/// where it can, the last line cut with an ellipsis if there is more.
pub(super) fn wrap(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let width = width.max(2);
    let mut lines: Vec<Vec<char>> = vec![Vec::new()];
    for word in text.split_whitespace() {
        let w: Vec<char> = word.chars().collect();
        let line = lines.last_mut().unwrap();
        let fits = if line.is_empty() {
            w.len() <= width
        } else {
            line.len() + 1 + w.len() <= width
        };
        if fits {
            if !line.is_empty() {
                line.push(' ');
            }
            line.extend(&w);
            continue;
        }
        if !line.is_empty() {
            lines.push(Vec::new());
        }
        let mut rest = &w[..];
        while rest.len() > width {
            lines.last_mut().unwrap().extend(&rest[..width]);
            lines.push(Vec::new());
            rest = &rest[width..];
        }
        lines.last_mut().unwrap().extend(rest);
    }
    let cut = lines.len() > max_lines.max(1);
    lines.truncate(max_lines.max(1));
    if cut {
        let last = lines.last_mut().unwrap();
        while last.len() >= width {
            last.pop();
        }
        last.push('…');
    }
    lines.into_iter().map(|l| l.into_iter().collect()).collect()
}

/// Where a card is drawn.
struct Slot {
    rect: Rect,
    col: usize,
    idx: usize,
}

/// What the board shows in an area: where each card goes, and how.
struct Plan {
    stacked: bool,
    slots: Vec<Slot>,
    /// Stacked: the first line shown. Columns: the first card shown in each.
    top: usize,
    first: [usize; 4],
}

pub(super) struct Board {
    /// The terminal the selection is on: it follows the terminal from group to group.
    pub selected: Option<String>,
    /// Stacked: the first line shown. Columns: the first card shown in each. The wheel
    /// moves them; the selection moves them only as far as it takes to show it.
    top: usize,
    first: [usize; 4],
}

impl Board {
    /// A board with `want` selected if it is on it, else the card that needs you most.
    pub fn new(want: Option<&str>, terms: &[TerminalInfo]) -> Board {
        let cols = columns(terms);
        let on_board = |id: &str| cols.iter().flatten().any(|t| t.id == id);
        let selected = want
            .filter(|id| on_board(id))
            .map(String::from)
            .or_else(|| cols.iter().flatten().next().map(|t| t.id.clone()));
        Board {
            selected,
            top: 0,
            first: [0; 4],
        }
    }

    /// The selection's column and place in it; the first card if it went away.
    fn at(&self, cols: &[Vec<&TerminalInfo>; 4]) -> Option<(usize, usize)> {
        let id = self.selected.as_deref();
        cols.iter()
            .enumerate()
            .find_map(|(c, col)| {
                col.iter()
                    .position(|t| Some(t.id.as_str()) == id)
                    .map(|i| (c, i))
            })
            .or_else(|| cols.iter().position(|c| !c.is_empty()).map(|c| (c, 0)))
    }

    /// The terminal selected now: the one chosen, or the first card if it went away.
    pub fn current(&self, terms: &[TerminalInfo]) -> Option<String> {
        let cols = columns(terms);
        self.at(&cols).map(|(c, i)| cols[c][i].id.clone())
    }

    /// Move the selection `dx` groups across (to the next group with cards, at the
    /// same height) and `dy` cards along; stacked, along goes on into the next group.
    pub fn step(&mut self, terms: &[TerminalInfo], area: Rect, dx: isize, dy: isize) {
        let cols = columns(terms);
        let Some((mut c, mut i)) = self.at(&cols) else {
            self.selected = None;
            return;
        };
        let stacked = stacked(area);
        if dx != 0 {
            let mut n = c as isize + dx.signum();
            while (0..4).contains(&n) {
                if !cols[n as usize].is_empty() {
                    c = n as usize;
                    i = if stacked { 0 } else { i.min(cols[c].len() - 1) };
                    break;
                }
                n += dx.signum();
            }
        }
        if dy != 0 {
            if stacked {
                let flat: Vec<(usize, usize)> = (0..4)
                    .flat_map(|c| (0..cols[c].len()).map(move |i| (c, i)))
                    .collect();
                let pos = flat.iter().position(|p| *p == (c, i)).unwrap_or(0) as isize;
                (c, i) = flat[(pos + dy).clamp(0, flat.len() as isize - 1) as usize];
            } else {
                i = (i as isize + dy).clamp(0, cols[c].len() as isize - 1) as usize;
            }
        }
        self.selected = Some(cols[c][i].id.clone());
        self.keep(area, &cols);
    }

    /// Keep the view as it shows now, the selection in it.
    fn keep(&mut self, area: Rect, cols: &[Vec<&TerminalInfo>; 4]) {
        let plan = self.plan(area, cols);
        self.top = plan.top;
        self.first = plan.first;
    }

    /// The wheel: move the list (stacked) or the column at `x` by `dy`, the selection
    /// along with it only if it would go off the board.
    pub fn wheel(&mut self, terms: &[TerminalInfo], area: Rect, x: u16, dy: isize) {
        let cols = columns(terms);
        self.keep(area, &cols);
        let sel = self.at(&cols);
        if stacked(area) {
            let lines = stacked_lines(&cols);
            let room = area.height.saturating_sub(1).max(1) as usize;
            let max = lines.len().saturating_sub(room);
            self.top = (self.top as isize + dy).clamp(0, max as isize) as usize;
            let shown = self.top..(self.top + room).min(lines.len());
            let at = sel.and_then(|s| lines.iter().position(|l| *l == Some(s)));
            if let Some(at) = at
                && !shown.contains(&at)
            {
                let mut cards = lines[shown].iter().flatten();
                let card = if at < self.top {
                    cards.next()
                } else {
                    cards.last()
                };
                if let Some(&(c, i)) = card {
                    self.selected = Some(cols[c][i].id.clone());
                }
            }
            return;
        }
        let c = (x.saturating_sub(area.x) / (col_width(area) + 1)) as usize;
        let Some(col) = cols.get(c).filter(|col| !col.is_empty()) else {
            return;
        };
        let fit = fit(area);
        let max = col.len().saturating_sub(fit);
        self.first[c] = (self.first[c] as isize + dy).clamp(0, max as isize) as usize;
        if let Some((sc, si)) = sel
            && sc == c
        {
            let si = si.clamp(self.first[c], self.first[c] + fit - 1);
            self.selected = Some(col[si.min(col.len() - 1)].id.clone());
        }
    }

    fn plan(&self, area: Rect, cols: &[Vec<&TerminalInfo>; 4]) -> Plan {
        let sel = self.at(cols);
        let mut plan = Plan {
            stacked: stacked(area),
            slots: Vec::new(),
            top: 0,
            first: [0; 4],
        };
        if plan.stacked {
            let lines = stacked_lines(cols);
            let room = area.height.saturating_sub(1) as usize;
            let at = sel.and_then(|s| lines.iter().position(|l| *l == Some(s)));
            plan.top = self.top.min(lines.len().saturating_sub(room));
            if let Some(at) = at
                && room > 0
            {
                plan.top = plan.top.clamp((at + 1).saturating_sub(room), at);
            }
            for (n, line) in lines.iter().enumerate().skip(plan.top).take(room) {
                if let Some((col, idx)) = *line {
                    plan.slots.push(Slot {
                        rect: Rect {
                            x: area.x,
                            y: area.y + 1 + (n - plan.top) as u16,
                            width: area.width,
                            height: 1,
                        },
                        col,
                        idx,
                    });
                }
            }
            return plan;
        }
        let col_w = col_width(area);
        let fit = fit(area);
        for (c, col) in cols.iter().enumerate() {
            let mut first = self.first[c].min(col.len().saturating_sub(fit));
            if let Some((sc, si)) = sel
                && sc == c
            {
                first = first.clamp((si + 1).saturating_sub(fit), si);
            }
            plan.first[c] = first;
            for (k, idx) in (first..col.len()).take(fit).enumerate() {
                let y = area.y + 3 + k as u16 * CARD_H;
                if y + 3 > area.y + area.height {
                    break;
                }
                plan.slots.push(Slot {
                    rect: Rect {
                        x: area.x + c as u16 * (col_w + 1),
                        y,
                        width: col_w,
                        height: 3,
                    },
                    col: c,
                    idx,
                });
            }
        }
        plan
    }

    /// The terminal whose card is at (x, y), if any.
    pub fn hit(&self, area: Rect, terms: &[TerminalInfo], x: u16, y: u16) -> Option<String> {
        let cols = columns(terms);
        self.plan(area, &cols)
            .slots
            .iter()
            .find(|s| {
                let r = s.rect;
                x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height
            })
            .map(|s| cols[s.col][s.idx].id.clone())
    }

    pub fn draw(
        &self,
        buf: &mut Buffer,
        area: Rect,
        terms: &[TerminalInfo],
        now_ms: u64,
        spin: usize,
    ) {
        fill(buf, area, Style::default());
        let cols = columns(terms);
        let total: usize = cols.iter().map(Vec::len).sum();
        let dim = Style::default().fg(Color::DarkGray);
        let mut title = format!(
            " Board · {total} terminal{}",
            if total == 1 { "" } else { "s" }
        );
        if !cols[0].is_empty() {
            title.push_str(&format!(
                " · {} need{} you",
                cols[0].len(),
                if cols[0].len() == 1 { "s" } else { "" }
            ));
        }
        buf.set_stringn(
            area.x,
            area.y,
            &title,
            area.width as usize,
            Style::default().add_modifier(Modifier::BOLD),
        );
        if total == 0 {
            buf.set_stringn(
                area.x + 1,
                area.y + 2,
                "No terminals. c starts a shell.",
                area.width.saturating_sub(1) as usize,
                dim,
            );
            return;
        }
        let selected = self.at(&cols);
        let plan = self.plan(area, &cols);
        if plan.stacked {
            let mut n = 0;
            for (c, col) in cols.iter().enumerate().filter(|(_, col)| !col.is_empty()) {
                if n >= plan.top && n < plan.top + area.height.saturating_sub(1) as usize {
                    let g = GROUPS[c];
                    let y = area.y + 1 + (n - plan.top) as u16;
                    buf.set_stringn(
                        area.x + 1,
                        y,
                        format!("{} {}", g.title(), col.len()),
                        area.width.saturating_sub(1) as usize,
                        Style::default().fg(g.color()).add_modifier(Modifier::BOLD),
                    );
                }
                n += 1 + col.len();
            }
            for s in &plan.slots {
                let t = cols[s.col][s.idx];
                draw_line(
                    buf,
                    s.rect,
                    t,
                    GROUPS[s.col],
                    selected == Some((s.col, s.idx)),
                    now_ms,
                    spin,
                );
            }
            return;
        }
        let col_w = col_width(area);
        for (c, col) in cols.iter().enumerate() {
            let g = GROUPS[c];
            let x = area.x + c as u16 * (col_w + 1);
            let mut head = format!("{} {}", g.title(), col.len());
            if plan.first[c] > 0 {
                head.push_str(&format!(" ↑{}", plan.first[c]));
            }
            buf.set_stringn(
                x + 1,
                area.y + 1,
                &head,
                col_w.saturating_sub(1) as usize,
                Style::default().fg(g.color()).add_modifier(Modifier::BOLD),
            );
            buf.set_stringn(
                x,
                area.y + 2,
                "─".repeat(col_w as usize),
                col_w as usize,
                dim,
            );
            let shown = plan.slots.iter().filter(|s| s.col == c).count();
            let below = col.len().saturating_sub(plan.first[c] + shown);
            if below > 0 && shown > 0 {
                let y = area.y + 3 + shown as u16 * CARD_H - 1;
                if y < area.y + area.height {
                    buf.set_stringn(
                        x + 3,
                        y,
                        format!("↓ {below} more"),
                        col_w.saturating_sub(3) as usize,
                        dim,
                    );
                }
            }
        }
        for s in &plan.slots {
            let t = cols[s.col][s.idx];
            draw_card(
                buf,
                s.rect,
                t,
                GROUPS[s.col],
                selected == Some((s.col, s.idx)),
                now_ms,
                spin,
            );
        }
    }
}

/// Stacked, the board's lines below its title: a heading per group with cards, then a
/// line per card.
fn stacked_lines(cols: &[Vec<&TerminalInfo>; 4]) -> Vec<Option<(usize, usize)>> {
    let mut lines = Vec::new();
    for (c, col) in cols.iter().enumerate().filter(|(_, col)| !col.is_empty()) {
        lines.push(None);
        lines.extend((0..col.len()).map(|i| Some((c, i))));
    }
    lines
}

/// In columns, how many cards a column shows.
fn fit(area: Rect) -> usize {
    let room = area.height.saturating_sub(3);
    ((room + 1) / CARD_H).max(1) as usize
}

fn stacked(area: Rect) -> bool {
    area.width < 4 * MIN_COL + 3
}

fn col_width(area: Rect) -> u16 {
    area.width.saturating_sub(3) / 4
}

/// The icon, and what goes on the right of a card's title: reviews waiting, and how long.
fn marks(
    t: &TerminalInfo,
    since: Option<u64>,
    now_ms: u64,
    spin: usize,
) -> (&'static str, Color, String) {
    let (mut icon, color) = label_of(t);
    if t.summary == "working" {
        icon = SPINNER[spin % SPINNER.len()];
    }
    let mut right = String::new();
    if t.turns_unreviewed > 0 {
        right.push_str(&format!("◉{}", t.turns_unreviewed));
    }
    if let Some(ms) = since.filter(|ms| *ms > 0) {
        if !right.is_empty() {
            right.push(' ');
        }
        right.push_str(&age(ms, now_ms));
    }
    (icon, color, right)
}

fn word_style(base: Style, g: Group, color: Color) -> Style {
    match g {
        Group::NeedsYou => base.fg(color),
        Group::Idle => base.fg(Color::DarkGray),
        _ => base,
    }
}

/// A card in a column: the title line, then two lines of words.
fn draw_card(
    buf: &mut Buffer,
    r: Rect,
    t: &TerminalInfo,
    g: Group,
    selected: bool,
    now_ms: u64,
    spin: usize,
) {
    let base = if selected {
        Style::default().bg(Color::Indexed(236))
    } else {
        Style::default()
    };
    fill(buf, r, base);
    let (text, since) = words(t);
    let (icon, color, right) = marks(t, since, now_ms, spin);
    title_line(
        buf,
        Rect { height: 1, ..r },
        t,
        icon,
        color,
        &right,
        base,
        selected,
    );
    for (k, line) in wrap(&text, r.width.saturating_sub(3) as usize, 2)
        .iter()
        .enumerate()
    {
        buf.set_stringn(
            r.x + 3,
            r.y + 1 + k as u16,
            line,
            r.width.saturating_sub(3) as usize,
            word_style(base, g, color),
        );
    }
}

/// A card on one line, for a stacked board.
fn draw_line(
    buf: &mut Buffer,
    r: Rect,
    t: &TerminalInfo,
    g: Group,
    selected: bool,
    now_ms: u64,
    spin: usize,
) {
    let base = if selected {
        Style::default().bg(Color::Indexed(236))
    } else {
        Style::default()
    };
    fill(buf, r, base);
    let (text, since) = words(t);
    let (icon, color, right) = marks(t, since, now_ms, spin);
    let x = title_line(buf, r, t, icon, color, &right, base, selected);
    let right_w = right.chars().count() as u16;
    let end = (r.x + r.width).saturating_sub(right_w + 1);
    if x + 2 < end {
        let room = (end - x - 2) as usize;
        let line = wrap(&text, room, 1).remove(0);
        buf.set_stringn(x + 2, r.y, line, room, word_style(base, g, color));
    }
}

/// The selection mark, icon, name and id, with `right` at the right; where the id ends.
#[allow(clippy::too_many_arguments)]
fn title_line(
    buf: &mut Buffer,
    r: Rect,
    t: &TerminalInfo,
    icon: &str,
    color: Color,
    right: &str,
    base: Style,
    selected: bool,
) -> u16 {
    buf.set_stringn(
        r.x,
        r.y,
        if selected { "▌" } else { " " },
        1,
        base.fg(Color::Cyan),
    );
    buf.set_stringn(r.x + 1, r.y, icon, 1, base.fg(color));
    let right_w = right.chars().count() as u16;
    let end = (r.x + r.width).saturating_sub(right_w + 1);
    let name_style = if selected {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    };
    let (nx, _) = buf.set_stringn(
        r.x + 3,
        r.y,
        &t.name,
        end.saturating_sub(r.x + 3) as usize,
        name_style,
    );
    let (ix, _) = buf.set_stringn(
        nx + 1,
        r.y,
        &t.id,
        end.saturating_sub(nx + 1) as usize,
        base.fg(Color::DarkGray),
    );
    if right_w > 0 && r.width > right_w {
        let rs = if t.turns_unreviewed > 0 {
            base.fg(Color::Magenta).add_modifier(Modifier::BOLD)
        } else {
            base.fg(Color::DarkGray)
        };
        buf.set_stringn(r.x + r.width - right_w, r.y, right, right_w as usize, rs);
    }
    ix
}

#[cfg(test)]
mod tests {
    use super::{Board, Group, age, col_width, columns, group, words, wrap};
    use crate::proto::TerminalInfo;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use serde_json::{Value, json};

    const NOW: u64 = 1_000_000_000;

    /// A terminal as the server describes it: `extra` over a quiet, running shell.
    fn term(id: &str, name: &str, extra: Value) -> TerminalInfo {
        let mut v = json!({"id": id, "name": name, "life": "running", "summary": "quiet",
                           "activity": "quiet", "argv": ["bash"]});
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        serde_json::from_value(v).unwrap()
    }

    fn agent(id: &str, name: &str, summary: &str, extra: Value) -> TerminalInfo {
        let mut t = term(id, name, extra);
        t.reported = true;
        t.summary = summary.into();
        t.argv = vec!["claude".into()];
        t
    }

    fn board_terms() -> Vec<TerminalInfo> {
        vec![
            agent(
                "t1",
                "web",
                "working",
                json!({"turn_open": true,
                "brief": {"turn": 2, "state": "open", "started_ms": NOW - 125_000, "input": "fix the login bug"}}),
            ),
            agent(
                "t2",
                "api",
                "blocked",
                json!({
                "attention": {"reason": "blocked", "kind": "permission", "msg": "Allow deleting build/?", "from": "osc"},
                "records": [{"via": "osc", "state": "blocked", "msg": "Allow deleting build/?", "at_ms": NOW - 30_000}]}),
            ),
            agent(
                "t3",
                "docs",
                "idle",
                json!({"turns_unreviewed": 2,
                "brief": {"turn": 4, "state": "finished", "started_ms": NOW - 400_000, "ended_ms": NOW - 180_000,
                          "input": "add a README", "files": 3, "review": "unreviewed"}}),
            ),
            term("t4", "shell", json!({"last_output_ms": NOW - 720_000})),
            term(
                "t5",
                "build",
                json!({"life": "exited", "summary": "exited", "exit_code": 2,
                "attention": {"reason": "exited", "from": "process"}}),
            ),
            agent(
                "t6",
                "notes",
                "idle",
                json!({
                "records": [{"via": "osc", "state": "idle", "at_ms": NOW - 3_600_000}],
                "brief": {"turn": 1, "state": "finished", "started_ms": 1, "ended_ms": 2, "input": "summarise the notes",
                          "review": "empty"}}),
            ),
        ]
    }

    #[test]
    fn terminals_go_where_they_need_you() {
        let terms = board_terms();
        let groups: Vec<Group> = terms.iter().map(group).collect();
        assert_eq!(
            groups,
            [
                Group::Working,
                Group::NeedsYou,
                Group::ToReview,
                Group::Idle,
                Group::NeedsYou,
                Group::Idle
            ]
        );
        // A turn the agent finished, unseen, is there to look at even with no files.
        let done = agent(
            "t7",
            "q",
            "done",
            json!({"attention": {"reason": "done", "from": "osc"}}),
        );
        assert_eq!(group(&done), Group::ToReview);
        // A shell printing away isn't an agent at work.
        let busy = term(
            "t8",
            "dev",
            json!({"activity": "active", "summary": "active"}),
        );
        assert_eq!(group(&busy), Group::Idle);
        // An agent whose turn is inferred (it reports nothing) works while the turn is open.
        let gemini = term(
            "t9",
            "gemini",
            json!({"infer_turns": true, "turn_open": true, "summary": "active"}),
        );
        assert_eq!(group(&gemini), Group::Working);
        // The ones that need you most come first: a question before a failed exit.
        let cols = columns(&terms);
        let ids: Vec<&str> = cols[0].iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["t2", "t5"]);
    }

    #[test]
    fn cards_say_what_each_needs_in_plain_words() {
        let terms = board_terms();
        let said: Vec<(String, Option<String>)> = terms
            .iter()
            .map(|t| {
                let (text, since) = words(t);
                (text, since.map(|ms| age(ms, NOW)))
            })
            .collect();
        let want = [
            ("fix the login bug", Some("2m")),
            ("Allow deleting build/?", Some("30s")),
            ("3 files · add a README", Some("3m")),
            ("bash · quiet", Some("12m")),
            ("exited 2", None),
            ("idle · last: summarise the notes", Some("1h")),
        ];
        for ((text, since), (w, s)) in said.iter().zip(want) {
            assert_eq!((text.as_str(), since.as_deref()), (w, s));
        }
        let stopped = term(
            "t9",
            "srv",
            json!({"life": "stopped", "summary": "stopped"}),
        );
        assert_eq!(words(&stopped).0, "stopped · r starts it again");
        let refused = agent(
            "t10",
            "cc",
            "working",
            json!({
            "attention": {"reason": "notice", "from": "notify"},
            "notice": {"title": "Termaxa", "body": "refused: force pushes are blocked (git push -f)", "at_ms": NOW - 5_000}}),
        );
        assert_eq!(group(&refused), Group::NeedsYou);
        assert_eq!(
            words(&refused).0,
            "Termaxa: refused: force pushes are blocked (git push -f)"
        );
        let own = agent(
            "t11",
            "cc",
            "working",
            json!({"turn_open": true,
            "brief": {"turn": 3, "state": "open", "started_ms": NOW, "input": ""}}),
        );
        assert_eq!(words(&own).0, "(started by the agent)");
    }

    #[test]
    fn words_wrap_between_words_and_the_last_line_says_there_is_more() {
        assert_eq!(wrap("fix the login bug", 9, 2), ["fix the", "login bug"]);
        assert_eq!(
            wrap("fix the login bug in the api", 9, 2),
            ["fix the", "login bu…"]
        );
        assert_eq!(
            wrap("src/very/long/path.rs", 8, 3),
            ["src/very", "/long/pa", "th.rs"]
        );
        assert_eq!(wrap("", 8, 2), [""]);
        assert_eq!(
            (age(NOW - 59_999, NOW), age(NOW - 60_000, NOW)),
            ("59s".into(), "1m".into())
        );
        assert_eq!(
            (age(NOW - 7_200_000, NOW), age(NOW - 200_000_000, NOW)),
            ("2h".into(), "2d".into())
        );
    }

    #[test]
    fn the_selection_moves_across_groups_and_stays_with_its_terminal() {
        let mut terms = board_terms();
        let wide = Rect {
            x: 0,
            y: 0,
            width: 120,
            height: 30,
        };
        // Opened on nothing in particular: the card that needs you most.
        let mut b = Board::new(None, &terms);
        assert_eq!(b.selected.as_deref(), Some("t2"));
        b.step(&terms, wide, 0, 1);
        assert_eq!(b.selected.as_deref(), Some("t5"));
        b.step(&terms, wide, 0, 1);
        assert_eq!(
            b.selected.as_deref(),
            Some("t5"),
            "the end of a column holds"
        );
        b.step(&terms, wide, 1, 0);
        assert_eq!(
            b.selected.as_deref(),
            Some("t1"),
            "the same height, or the last card"
        );
        b.step(&terms, wide, 1, 0);
        b.step(&terms, wide, 1, 0);
        assert_eq!(b.selected.as_deref(), Some("t4"));
        b.step(&terms, wide, 1, 0);
        assert_eq!(b.selected.as_deref(), Some("t4"), "no column past the last");
        // The agent at work finishes: its card moves to review, and the selection goes with it.
        let mut b = Board::new(Some("t1"), &terms);
        terms[0].summary = "idle".into();
        terms[0].turn_open = false;
        terms[0].turns_unreviewed = 1;
        assert_eq!(group(&terms[0]), Group::ToReview);
        assert_eq!(b.current(&terms).as_deref(), Some("t1"));
        b.step(&terms, wide, 0, -1);
        assert_eq!(
            b.selected.as_deref(),
            Some("t1"),
            "it is first in its new column"
        );
        // Stacked, down goes on into the next group, and across jumps to a group's first card.
        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 30,
        };
        let mut b = Board::new(Some("t5"), &terms);
        b.step(&terms, narrow, 0, 1);
        assert_eq!(b.selected.as_deref(), Some("t1"));
        b.step(&terms, narrow, 1, 0);
        assert_eq!(b.selected.as_deref(), Some("t4"));
        // Its terminal gone, the selection falls to the first card.
        let b = Board::new(Some("t4"), &terms);
        terms.retain(|t| t.id != "t4");
        assert_eq!(b.current(&terms).as_deref(), Some("t2"));
    }

    #[test]
    fn the_wheel_scrolls_a_column_and_moves_the_selection_only_to_keep_it_shown() {
        // Ten idle shells: one column with more cards than fit, three here.
        let terms: Vec<TerminalInfo> = (1..=10)
            .map(|i| term(&format!("t{i}"), &format!("sh{i}"), json!({})))
            .collect();
        let area = Rect {
            x: 0,
            y: 0,
            width: 120,
            height: 14,
        };
        let idle = 3 * (col_width(area) + 1) + 2;
        let first = |b: &Board| b.plan(area, &columns(&terms)).first[3];
        let mut b = Board::new(Some("t1"), &terms);
        b.wheel(&terms, area, idle, 1);
        assert_eq!(
            (first(&b), b.selected.as_deref()),
            (1, Some("t2")),
            "pushed along"
        );
        b.wheel(&terms, area, idle, 2);
        assert_eq!((first(&b), b.selected.as_deref()), (3, Some("t4")));
        b.wheel(&terms, area, idle, 1);
        assert_eq!((first(&b), b.selected.as_deref()), (4, Some("t5")));
        b.wheel(&terms, area, idle, -2);
        assert_eq!(
            (first(&b), b.selected.as_deref()),
            (2, Some("t5")),
            "still shown, so it stays"
        );
        b.wheel(&terms, area, idle, 99);
        assert_eq!(
            (first(&b), b.selected.as_deref()),
            (7, Some("t8")),
            "the end holds"
        );
        // The wheel over another column leaves this one be.
        b.wheel(&terms, area, 2, -5);
        assert_eq!((first(&b), b.selected.as_deref()), (7, Some("t8")));
        // Keys move the view only as far as it takes to show the selection.
        b.step(&terms, area, 0, -1);
        assert_eq!((first(&b), b.selected.as_deref()), (6, Some("t7")));
        b.step(&terms, area, 0, 1);
        assert_eq!(
            (first(&b), b.selected.as_deref()),
            (6, Some("t8")),
            "no jump back"
        );
        // Stacked, the wheel moves the whole list: a heading and ten lines, five shown.
        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 6,
        };
        let mut b = Board::new(Some("t1"), &terms);
        b.wheel(&terms, narrow, 0, 3);
        assert_eq!(b.plan(narrow, &columns(&terms)).top, 3);
        assert_eq!(
            b.selected.as_deref(),
            Some("t3"),
            "the first card still shown"
        );
    }

    fn text(buf: &Buffer) -> Vec<String> {
        let a = buf.area;
        (0..a.height)
            .map(|y| {
                (0..a.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn the_board_draws_columns_when_wide_and_stacks_when_narrow() {
        let terms = board_terms();
        let b = Board::new(Some("t1"), &terms);
        let wide = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 14,
        };
        let mut buf = Buffer::empty(wide);
        b.draw(&mut buf, wide, &terms, NOW, 0);
        let lines = text(&buf);
        assert_eq!(lines[0], " Board · 6 terminals · 2 need you");
        for (heading, x) in [
            ("NEEDS YOU 2", 1),
            ("WORKING 1", 26),
            ("TO REVIEW 1", 51),
            ("IDLE 2", 76),
        ] {
            assert_eq!(&lines[1][x..x + heading.len()], heading, "{lines:#?}");
        }
        // Each card: its title, and its words on the lines under it.
        assert!(
            lines[3].contains("api t2") && lines[3].contains("30s"),
            "{}",
            lines[3]
        );
        assert!(
            lines[4].contains("Allow deleting") && lines[5].contains("build/?"),
            "{lines:#?}"
        );
        assert!(lines[3].contains("▌") && lines[3].contains("web t1") && lines[3].contains("2m"));
        assert!(
            lines[3].contains("docs t3") && lines[3].contains("◉2 3m"),
            "{}",
            lines[3]
        );
        assert!(
            lines[4].contains("3 files · add a") && lines[5].contains("README"),
            "{lines:#?}"
        );
        assert!(
            lines[7].contains("build t5") && lines[8].contains("exited 2"),
            "{lines:#?}"
        );
        // A click on a card is that terminal; between cards, nothing.
        assert_eq!(b.hit(wide, &terms, 30, 4).as_deref(), Some("t1"));
        assert_eq!(b.hit(wide, &terms, 5, 7).as_deref(), Some("t5"));
        assert_eq!(b.hit(wide, &terms, 30, 9), None);

        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 14,
        };
        let mut buf = Buffer::empty(narrow);
        b.draw(&mut buf, narrow, &terms, NOW, 0);
        let lines = text(&buf);
        assert_eq!(lines[1].trim(), "NEEDS YOU 2");
        assert!(
            lines[2].contains("api t2")
                && lines[2].contains("Allow deleting build/?")
                && lines[2].ends_with("30s"),
            "{lines:#?}"
        );
        assert_eq!(lines[4].trim(), "WORKING 1");
        assert!(
            lines[5].starts_with("▌") && lines[5].contains("fix the login bug"),
            "{lines:#?}"
        );
        assert_eq!(b.hit(narrow, &terms, 10, 5).as_deref(), Some("t1"));
        assert_eq!(b.hit(narrow, &terms, 10, 4), None, "a heading is no card");
        // Too short for every card: the selected one stays in sight.
        let short = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 4,
        };
        let b = Board::new(Some("t6"), &terms);
        let mut buf = Buffer::empty(short);
        b.draw(&mut buf, short, &terms, NOW, 0);
        assert!(
            text(&buf).iter().any(|l| l.contains("notes t6")),
            "{:#?}",
            text(&buf)
        );
    }
}
