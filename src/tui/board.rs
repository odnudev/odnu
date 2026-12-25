//! The board (Ctrl-b b, or `odnu board`): every terminal, project by project, grouped
//! by what it needs from you, each in a few plain words: what it asks, the prompt it
//! works on, what waits for review. Each project is a band of its own under the line
//! the sidebar gives it. In a wide enough window the groups are columns, their headings
//! at the top; else each project's groups come one under another.

use super::{SPINNER, draw_project_line, fill, label_of, project_key, project_name, project_says};
use crate::proto::{TerminalInfo, TurnBrief};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

/// A column needs this many cells to say anything; narrower windows stack the groups.
const MIN_COL: u16 = 22;
/// Rows a card takes in a column: its title, two lines of words and a gap.
const CARD_H: u16 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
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
    /// Its name for a client that draws a board of its own (the phone's page).
    pub(crate) fn key(self) -> &'static str {
        match self {
            Group::NeedsYou => "needs",
            Group::Working => "working",
            Group::ToReview => "review",
            Group::Idle => "idle",
        }
    }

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
pub(crate) fn is_agent(t: &TerminalInfo) -> bool {
    t.reported || t.infer_turns || t.wrapped || t.brief.is_some()
}

/// How much it needs you, as attention ranks it; 0 for nothing that needs you.
fn need(t: &TerminalInfo) -> u8 {
    match t.attention.as_ref().map(|a| a.reason.as_str()) {
        Some("blocked") => 50,
        Some("error") => 40,
        Some("exited") => 30,
        Some("notice") => 25,
        Some("overlap") => 22,
        _ => 0,
    }
}

pub(crate) fn group(t: &TerminalInfo) -> Group {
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

/// One project's terminals on the board: its line, as the sidebar says it, and its
/// terminals in the four groups.
pub(super) struct Lane<'a> {
    name: String,
    says: Vec<(String, Color)>,
    cols: [Vec<&'a TerminalInfo>; 4],
}

/// The board's projects in the sidebar's order, which is the order the terminals come
/// in, each with its terminals in their groups.
pub(super) fn lanes(terms: &[TerminalInfo]) -> Vec<Lane<'_>> {
    type Key<'k> = (Option<&'k str>, &'k str);
    let mut found: Vec<(Key, Vec<&TerminalInfo>)> = Vec::new();
    for t in terms.iter().filter(|t| !t.restored) {
        let key = project_key(t);
        match found.iter_mut().find(|(k, _)| *k == key) {
            Some((_, members)) => members.push(t),
            None => found.push((key, vec![t])),
        }
    }
    found
        .into_iter()
        .map(|(_, members)| Lane {
            name: project_name(members[0]),
            says: project_says(members.iter().copied()),
            cols: sorted(&members),
        })
        .collect()
}

/// Terminals in their groups, in the board's order: the ones that need you most first,
/// then by id.
fn sorted<'a>(terms: &[&'a TerminalInfo]) -> [Vec<&'a TerminalInfo>; 4] {
    let mut cols: [Vec<&TerminalInfo>; 4] = Default::default();
    for &t in terms {
        let g = GROUPS.iter().position(|g| *g == group(t)).unwrap_or(3);
        cols[g].push(t);
    }
    cols[0].sort_by_key(|t| std::cmp::Reverse(need(t)));
    cols
}

/// A card's place: its project's band, its group, and its place in the group.
type At = (usize, usize, usize);

fn card<'a>(lanes: &[Lane<'a>], (l, c, i): At) -> &'a TerminalInfo {
    lanes[l].cols[c][i]
}

/// The card that needs you most: in the first group with cards in any project, the one
/// that needs you most (the earlier project's, between equals).
fn first_card(lanes: &[Lane]) -> Option<At> {
    (0..4).find_map(|c| {
        let mut best: Option<At> = None;
        for (l, lane) in lanes.iter().enumerate() {
            if let Some(t) = lane.cols[c].first()
                && best.is_none_or(|b| need(t) > need(card(lanes, b)))
            {
                best = Some((l, c, 0));
            }
        }
        best
    })
}

/// Every card's place, down the board as it reads stacked.
fn reading_order(lanes: &[Lane]) -> Vec<At> {
    let mut order = Vec::new();
    for (l, lane) in lanes.iter().enumerate() {
        for (c, col) in lane.cols.iter().enumerate() {
            order.extend((0..col.len()).map(|i| (l, c, i)));
        }
    }
    order
}

/// The group of `lane` with cards that is nearest group `c`, the left one between two.
fn nearest(lane: &Lane, c: usize) -> usize {
    (0..4)
        .filter(|&n| !lane.cols[n].is_empty())
        .min_by_key(|&n| (n.abs_diff(c), n))
        .unwrap_or(c)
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

/// What a card says about a terminal, and since when (ms, the server's clock).
pub(crate) fn words(t: &TerminalInfo) -> (String, Option<u64>) {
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
            "overlap" => {
                let msg = a.msg.clone();
                return (
                    msg.unwrap_or_else(|| "another agent changed its files too".into()),
                    None,
                );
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
            _ if is_agent(t) => {
                let state = match t.to_merge {
                    true => "ready to merge",
                    false => t.summary.as_str(),
                };
                match &t.brief {
                    Some(b) => (
                        format!("{state} · last: {}", prompt(b)),
                        since.or(b.ended_ms),
                    ),
                    None => (state.to_string(), since),
                }
            }
            _ => {
                let quiet_since =
                    (t.activity == "quiet" && t.last_output_ms > 0).then_some(t.last_output_ms);
                (format!("{} · {}", t.program(), t.activity), quiet_since)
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

/// A line of the board below its title, and in columns below the groups' headings too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// A project's line.
    Project(usize),
    /// Stacked: a group's heading in a project.
    Group(usize, usize),
    /// Stacked: a card, on one line.
    Card(At),
    /// In columns: a project's cards at one place down, one in each group that has one.
    Row(usize, usize),
}

impl Line {
    /// The rows it takes, and the fewest it can be shown in: a row of cards can do
    /// without the gap under it.
    fn rows(self) -> (u16, u16) {
        match self {
            Line::Row(..) => (CARD_H, CARD_H - 1),
            _ => (1, 1),
        }
    }

    /// Its project's band.
    fn lane(self) -> usize {
        match self {
            Line::Project(l) | Line::Group(l, _) | Line::Card((l, _, _)) | Line::Row(l, _) => l,
        }
    }
}

/// The board's lines, project by project: its line, then (stacked) each group with
/// cards, its heading and a line per card, or (in columns) a row per place down.
fn lines(lanes: &[Lane], stacked: bool) -> Vec<Line> {
    let mut out = Vec::new();
    for (l, lane) in lanes.iter().enumerate() {
        out.push(Line::Project(l));
        if stacked {
            for (c, col) in lane.cols.iter().enumerate() {
                if !col.is_empty() {
                    out.push(Line::Group(l, c));
                    out.extend((0..col.len()).map(|i| Line::Card((l, c, i))));
                }
            }
        } else {
            let deepest = lane.cols.iter().map(Vec::len).max().unwrap_or(0);
            out.extend((0..deepest).map(|k| Line::Row(l, k)));
        }
    }
    out
}

/// The line a card is on.
fn line_of(at: At, stacked: bool) -> Line {
    match stacked {
        true => Line::Card(at),
        false => Line::Row(at.0, at.2),
    }
}

/// How many cards a line holds.
fn cards_on(lanes: &[Lane], line: Line) -> usize {
    match line {
        Line::Card(_) => 1,
        Line::Row(l, k) => lanes[l].cols.iter().filter(|col| col.len() > k).count(),
        _ => 0,
    }
}

/// How many of the lines from `top` on fit in `room` rows.
fn fitting(lines: &[Line], top: usize, room: u16) -> usize {
    let mut used = 0u16;
    let mut n = 0;
    for line in lines.iter().skip(top) {
        let (full, least) = line.rows();
        if used.saturating_add(least) > room {
            break;
        }
        used = used.saturating_add(full);
        n += 1;
    }
    n
}

/// The furthest down the first line shown need go: there the board's end shows.
fn last_top(lines: &[Line], room: u16) -> usize {
    (0..lines.len())
        .find(|&t| t + fitting(lines, t, room) >= lines.len())
        .unwrap_or(0)
}

/// `top` moved as little as it takes to show line `at`; moving up, to its project's
/// line instead when `at` shows under it.
fn reveal(lines: &[Line], top: usize, at: usize, room: u16) -> usize {
    let mut top = top.min(last_top(lines, room));
    if at < top {
        let start = lines
            .iter()
            .position(|l| *l == Line::Project(lines[at].lane()))
            .unwrap_or(at);
        top = match at < start + fitting(lines, start, room) {
            true => start,
            false => at,
        };
    }
    while top < at && at >= top + fitting(lines, top, room) {
        top += 1;
    }
    top
}

/// What the board shows in an area: its lines from `top`, each at its row, and how
/// many cards are above and below them.
struct Plan {
    stacked: bool,
    top: usize,
    placed: Vec<(Line, u16)>,
    above: usize,
    below: usize,
}

pub(super) struct Board {
    /// The terminal the selection is on: it follows the terminal from group to group.
    pub selected: Option<String>,
    /// The first of the board's lines shown. The wheel moves it; the selection moves it
    /// only as far as it takes to show it.
    top: usize,
}

impl Board {
    /// A board with `want` selected if it is on it, else the card that needs you most.
    pub fn new(want: Option<&str>, terms: &[TerminalInfo]) -> Board {
        let lanes = lanes(terms);
        let on_board = |id: &str| {
            reading_order(&lanes)
                .iter()
                .any(|&a| card(&lanes, a).id == id)
        };
        let selected = want
            .filter(|id| on_board(id))
            .map(String::from)
            .or_else(|| first_card(&lanes).map(|a| card(&lanes, a).id.clone()));
        Board { selected, top: 0 }
    }

    /// The selection's place; the card that needs you most if it went away.
    fn at(&self, lanes: &[Lane]) -> Option<At> {
        let id = self.selected.as_deref();
        reading_order(lanes)
            .into_iter()
            .find(|&a| Some(card(lanes, a).id.as_str()) == id)
            .or_else(|| first_card(lanes))
    }

    /// The terminal selected now: the one chosen, or the card that needs you most if
    /// it went away.
    pub fn current(&self, terms: &[TerminalInfo]) -> Option<String> {
        let lanes = lanes(terms);
        self.at(&lanes).map(|a| card(&lanes, a).id.clone())
    }

    /// Move the selection `dx` groups across and `dy` cards along. In columns, across
    /// stays in the project (its next group with cards, at the same height, or its
    /// last card), and along goes on into the project above or below, to its group
    /// nearest this one. Stacked, along is the next card down the board, and across
    /// the first card of the next group.
    pub fn step(&mut self, terms: &[TerminalInfo], area: Rect, dx: isize, dy: isize) {
        let lanes = lanes(terms);
        let Some(mut at) = self.at(&lanes) else {
            self.selected = None;
            return;
        };
        if stacked(area) {
            let order = reading_order(&lanes);
            let mut pos = order.iter().position(|a| *a == at).unwrap_or(0);
            if dx != 0 {
                let starts: Vec<usize> = (0..order.len()).filter(|&k| order[k].2 == 0).collect();
                let g = starts.iter().rposition(|&k| k <= pos).unwrap_or(0) as isize;
                pos = starts[(g + dx.signum()).clamp(0, starts.len() as isize - 1) as usize];
            }
            pos = (pos as isize + dy).clamp(0, order.len() as isize - 1) as usize;
            at = order[pos];
        } else {
            let (mut l, mut c, mut i) = at;
            if dx != 0 {
                let mut n = c as isize + dx.signum();
                while (0..4).contains(&n) {
                    let col = &lanes[l].cols[n as usize];
                    if !col.is_empty() {
                        c = n as usize;
                        i = i.min(col.len() - 1);
                        break;
                    }
                    n += dx.signum();
                }
            }
            for _ in 0..dy.unsigned_abs() {
                let len = lanes[l].cols[c].len();
                if dy > 0 && i + 1 < len {
                    i += 1;
                } else if dy > 0 && l + 1 < lanes.len() {
                    l += 1;
                    c = nearest(&lanes[l], c);
                    i = 0;
                } else if dy < 0 && i > 0 {
                    i -= 1;
                } else if dy < 0 && l > 0 {
                    l -= 1;
                    c = nearest(&lanes[l], c);
                    i = lanes[l].cols[c].len() - 1;
                }
            }
            at = (l, c, i);
        }
        self.selected = Some(card(&lanes, at).id.clone());
        self.keep(area, &lanes);
    }

    /// Keep the view as it shows now, the selection in it.
    fn keep(&mut self, area: Rect, lanes: &[Lane]) {
        self.top = self.plan(area, lanes).top;
    }

    /// The wheel: move the board's lines by `dy`, and the selection along with them
    /// only if it would go out of sight, to the first or last card still shown.
    pub fn wheel(&mut self, terms: &[TerminalInfo], area: Rect, dy: isize) {
        let lanes = lanes(terms);
        self.keep(area, &lanes);
        let stacked = stacked(area);
        let lines = lines(&lanes, stacked);
        let room = body(area).height;
        let last = last_top(&lines, room);
        self.top = (self.top as isize + dy).clamp(0, last as isize) as usize;
        let shown = self.top..self.top + fitting(&lines, self.top, room);
        let Some(at) = self.at(&lanes) else {
            return;
        };
        let Some(pos) = lines.iter().position(|l| *l == line_of(at, stacked)) else {
            return;
        };
        if shown.contains(&pos) {
            return;
        }
        // The cards shown; in a row of cards, the one in the selection's group or the
        // group nearest it.
        let cards: Vec<At> = lines[shown.clone()]
            .iter()
            .filter_map(|line| match *line {
                Line::Card(a) => Some(a),
                Line::Row(l, k) => (0..4)
                    .filter(|&c| lanes[l].cols[c].len() > k)
                    .min_by_key(|&c| (c.abs_diff(at.1), c))
                    .map(|c| (l, c, k)),
                _ => None,
            })
            .collect();
        let to = match pos < shown.start {
            true => cards.first(),
            false => cards.last(),
        };
        if let Some(&a) = to {
            self.selected = Some(card(&lanes, a).id.clone());
        }
    }

    fn plan(&self, area: Rect, lanes: &[Lane]) -> Plan {
        let stacked = stacked(area);
        let lines = lines(lanes, stacked);
        let body = body(area);
        let mut top = self.top.min(last_top(&lines, body.height));
        if let Some(at) = self.at(lanes)
            && let Some(pos) = lines.iter().position(|l| *l == line_of(at, stacked))
            && body.height > 0
        {
            top = reveal(&lines, top, pos, body.height);
        }
        let n = fitting(&lines, top, body.height);
        let mut placed = Vec::new();
        let mut y = body.y;
        for line in &lines[top..top + n] {
            placed.push((*line, y));
            y += line.rows().0;
        }
        let count = |ls: &[Line]| ls.iter().map(|l| cards_on(lanes, *l)).sum();
        Plan {
            stacked,
            top,
            placed,
            above: count(&lines[..top]),
            below: count(&lines[top + n..]),
        }
    }

    /// The terminal whose card is at (x, y), if any.
    pub fn hit(&self, area: Rect, terms: &[TerminalInfo], x: u16, y: u16) -> Option<String> {
        let lanes = lanes(terms);
        let plan = self.plan(area, &lanes);
        slots(&plan, area, &lanes)
            .into_iter()
            .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .map(|(a, _)| card(&lanes, a).id.clone())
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
        let lanes = lanes(terms);
        let total: usize = lanes.iter().flat_map(|l| &l.cols).map(Vec::len).sum();
        let needs: usize = lanes.iter().map(|l| l.cols[0].len()).sum();
        let dim = Style::default().fg(Color::DarkGray);
        let mut title = format!(
            " Board · {total} terminal{}",
            if total == 1 { "" } else { "s" }
        );
        if needs > 0 {
            title.push_str(&format!(
                " · {needs} need{} you",
                if needs == 1 { "s" } else { "" }
            ));
        }
        let (end, _) = buf.set_stringn(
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
        let selected = self.at(&lanes);
        let plan = self.plan(area, &lanes);
        // How many cards are out of sight, at the title's right.
        let more = match (plan.above, plan.below) {
            (0, 0) => String::new(),
            (a, 0) => format!("↑ {a} more"),
            (0, b) => format!("↓ {b} more"),
            (a, b) => format!("↑ {a} · ↓ {b} more"),
        };
        let more_w = more.chars().count() as u16;
        if more_w > 0 && end + 2 + more_w < area.x + area.width {
            let x = area.x + area.width - more_w - 1;
            buf.set_stringn(x, area.y, &more, more_w as usize, dim);
        }
        if !plan.stacked {
            // The groups' headings, with how many each has on the whole board.
            let col_w = col_width(area);
            for (c, g) in GROUPS.iter().enumerate() {
                let x = area.x + c as u16 * (col_w + 1);
                let count: usize = lanes.iter().map(|l| l.cols[c].len()).sum();
                buf.set_stringn(
                    x + 1,
                    area.y + 1,
                    format!("{} {count}", g.title()),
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
            }
        }
        for &(line, y) in &plan.placed {
            match line {
                Line::Project(l) => {
                    let r = Rect {
                        x: area.x + 1,
                        y,
                        width: area.width.saturating_sub(1),
                        height: 1,
                    };
                    draw_project_line(buf, r, &lanes[l].name, &lanes[l].says);
                }
                Line::Group(l, c) => {
                    let g = GROUPS[c];
                    buf.set_stringn(
                        area.x + 2,
                        y,
                        format!("{} {}", g.title(), lanes[l].cols[c].len()),
                        area.width.saturating_sub(2) as usize,
                        Style::default().fg(g.color()).add_modifier(Modifier::BOLD),
                    );
                }
                Line::Card(_) | Line::Row(..) => {}
            }
        }
        for (a, r) in slots(&plan, area, &lanes) {
            let t = card(&lanes, a);
            let (g, on) = (GROUPS[a.1], selected == Some(a));
            match plan.stacked {
                true => draw_line(buf, r, t, g, on, now_ms, spin),
                false => draw_card(buf, r, t, g, on, now_ms, spin),
            }
        }
    }
}

/// Each card shown, and where: a line of the board when stacked, else three rows of
/// its group's column.
fn slots(plan: &Plan, area: Rect, lanes: &[Lane]) -> Vec<(At, Rect)> {
    let col_w = col_width(area);
    let mut out = Vec::new();
    for &(line, y) in &plan.placed {
        match line {
            Line::Card(a) => out.push((
                a,
                Rect {
                    x: area.x,
                    y,
                    width: area.width,
                    height: 1,
                },
            )),
            Line::Row(l, k) => {
                for (c, col) in lanes[l].cols.iter().enumerate() {
                    if col.len() > k {
                        let r = Rect {
                            x: area.x + c as u16 * (col_w + 1),
                            y,
                            width: col_w,
                            height: 3,
                        };
                        out.push(((l, c, k), r));
                    }
                }
            }
            Line::Project(_) | Line::Group(..) => {}
        }
    }
    out
}

/// Where the board's lines go: below its title, and in columns below the groups'
/// headings too.
fn body(area: Rect) -> Rect {
    let head = if stacked(area) { 1 } else { 3 };
    Rect {
        y: area.y + head,
        height: area.height.saturating_sub(head),
        ..area
    }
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
    use super::{Board, Group, age, group, lanes, words, wrap};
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
        let lanes = lanes(&terms);
        let ids: Vec<&str> = lanes[0].cols[0].iter().map(|t| t.id.as_str()).collect();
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
        // Another agent changed its files too: it needs you, and says who and which.
        let shared = agent(
            "t12",
            "cc",
            "idle",
            json!({"turns_unreviewed": 1,
            "attention": {"reason": "overlap", "from": "turns",
                          "msg": "claude-2 (t2) changed src/app.rs too"},
            "shared": [{"path": "src/app.rs", "with": ["t2"]}]}),
        );
        assert_eq!(group(&shared), Group::NeedsYou);
        assert_eq!(words(&shared).0, "claude-2 (t2) changed src/app.rs too");
        // Seen, it waits for review like any other turn.
        let seen = agent(
            "t12",
            "cc",
            "idle",
            json!({"turns_unreviewed": 1, "shared": [{"path": "src/app.rs", "with": ["t2"]}]}),
        );
        assert_eq!(group(&seen), Group::ToReview);
        // Its worktree's kept work is ready to merge.
        let ready = agent(
            "t13",
            "cc",
            "idle",
            json!({"to_merge": true,
            "brief": {"turn": 2, "state": "finished", "started_ms": NOW, "input": "fix the header",
                      "review": "kept"}}),
        );
        assert_eq!(group(&ready), Group::Idle);
        assert_eq!(words(&ready).0, "ready to merge · last: fix the header");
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
    fn the_wheel_scrolls_the_board_and_moves_the_selection_only_to_keep_it_shown() {
        // Ten idle shells: one project, its cards one under another in one column, with
        // room for its line and two rows of cards, or three rows of cards.
        let terms: Vec<TerminalInfo> = (1..=10)
            .map(|i| term(&format!("t{i}"), &format!("sh{i}"), json!({})))
            .collect();
        let area = Rect {
            x: 0,
            y: 0,
            width: 120,
            height: 14,
        };
        let top = |b: &Board| b.plan(area, &lanes(&terms)).top;
        let mut b = Board::new(Some("t1"), &terms);
        assert_eq!(top(&b), 0);
        b.wheel(&terms, area, 1);
        assert_eq!(
            (top(&b), b.selected.as_deref()),
            (1, Some("t1")),
            "still shown, so it stays"
        );
        b.wheel(&terms, area, 1);
        assert_eq!(
            (top(&b), b.selected.as_deref()),
            (2, Some("t2")),
            "pushed along"
        );
        b.wheel(&terms, area, 99);
        assert_eq!(
            (top(&b), b.selected.as_deref()),
            (8, Some("t8")),
            "the end holds"
        );
        // Keys move the view only as far as it takes to show the selection.
        b.step(&terms, area, 0, -1);
        assert_eq!((top(&b), b.selected.as_deref()), (7, Some("t7")));
        b.step(&terms, area, 0, 1);
        assert_eq!(
            (top(&b), b.selected.as_deref()),
            (7, Some("t8")),
            "no jump back"
        );
        // Up to a card that fits under its project's line, that line comes into sight.
        let mut b = Board::new(Some("t3"), &terms);
        b.wheel(&terms, area, 2);
        b.step(&terms, area, 0, -1);
        assert_eq!((top(&b), b.selected.as_deref()), (0, Some("t2")));
        // Stacked, the wheel moves the lines: the project's, a heading and ten cards,
        // five shown.
        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 6,
        };
        let mut b = Board::new(Some("t1"), &terms);
        b.wheel(&terms, narrow, 3);
        assert_eq!(b.plan(narrow, &lanes(&terms)).top, 3);
        assert_eq!(
            b.selected.as_deref(),
            Some("t2"),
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
        // The project's line, as the sidebar has it, then its cards: their titles, and
        // their words on the lines under them.
        assert_eq!(
            lines[3], " other  needs you · 2 to review · working",
            "{lines:#?}"
        );
        assert!(
            lines[4].contains("api t2") && lines[4].contains("30s"),
            "{}",
            lines[4]
        );
        assert!(
            lines[5].contains("Allow deleting") && lines[6].contains("build/?"),
            "{lines:#?}"
        );
        assert!(lines[4].contains("▌") && lines[4].contains("web t1") && lines[4].contains("2m"));
        assert!(
            lines[4].contains("docs t3") && lines[4].contains("◉2 3m"),
            "{}",
            lines[4]
        );
        assert!(
            lines[5].contains("3 files · add a") && lines[6].contains("README"),
            "{lines:#?}"
        );
        assert!(
            lines[8].contains("build t5") && lines[9].contains("exited 2"),
            "{lines:#?}"
        );
        // A click on a card is that terminal; between cards, nothing.
        assert_eq!(b.hit(wide, &terms, 30, 5).as_deref(), Some("t1"));
        assert_eq!(b.hit(wide, &terms, 5, 8).as_deref(), Some("t5"));
        assert_eq!(b.hit(wide, &terms, 30, 9), None);
        assert_eq!(
            b.hit(wide, &terms, 30, 3),
            None,
            "a project's line is no card"
        );

        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 14,
        };
        let mut buf = Buffer::empty(narrow);
        b.draw(&mut buf, narrow, &terms, NOW, 0);
        let lines = text(&buf);
        assert!(lines[1].starts_with(" other  needs you"), "{lines:#?}");
        assert_eq!(lines[2].trim(), "NEEDS YOU 2");
        assert!(
            lines[3].contains("api t2")
                && lines[3].contains("Allow deleting build/?")
                && lines[3].ends_with("30s"),
            "{lines:#?}"
        );
        assert_eq!(lines[5].trim(), "WORKING 1");
        assert!(
            lines[6].starts_with("▌") && lines[6].contains("fix the login bug"),
            "{lines:#?}"
        );
        assert_eq!(b.hit(narrow, &terms, 10, 6).as_deref(), Some("t1"));
        assert_eq!(b.hit(narrow, &terms, 10, 5), None, "a heading is no card");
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
        let lines = text(&buf);
        assert!(lines.iter().any(|l| l.contains("notes t6")), "{lines:#?}");
        assert!(lines[0].ends_with("↑ 4 more"), "{lines:#?}");
    }

    /// Two projects: web with an agent at work and a shell, and api with an agent that
    /// asks and one with a turn to review.
    fn two_projects() -> Vec<TerminalInfo> {
        let web = json!({"name": "web", "root": "/src/web"});
        let api = json!({"name": "api", "root": "/src/api"});
        vec![
            agent(
                "t1",
                "cc",
                "working",
                json!({"project": web, "turn_open": true,
                "brief": {"turn": 1, "state": "open", "started_ms": NOW - 60_000, "input": "fix the header"}}),
            ),
            term("t2", "dev", json!({"project": web, "argv": ["npm"]})),
            agent(
                "t3",
                "ask",
                "blocked",
                json!({"project": api,
                "attention": {"reason": "blocked", "kind": "permission", "msg": "Allow rm?", "from": "osc"}}),
            ),
            agent(
                "t4",
                "docs",
                "idle",
                json!({"project": api, "turns_unreviewed": 1,
                "brief": {"turn": 2, "state": "finished", "started_ms": 1, "ended_ms": 2,
                          "input": "add a README", "files": 1, "review": "unreviewed"}}),
            ),
        ]
    }

    #[test]
    fn each_project_has_a_band_of_its_own_with_its_line_from_the_sidebar() {
        let terms = two_projects();
        let lanes = lanes(&terms);
        let ids = |c: usize| -> Vec<Vec<&str>> {
            lanes
                .iter()
                .map(|l| l.cols[c].iter().map(|t| t.id.as_str()).collect())
                .collect()
        };
        assert_eq!(
            lanes.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["web", "api"],
            "in the order their first terminal came"
        );
        assert_eq!(ids(1), [vec!["t1"], vec![]]);
        assert_eq!(ids(0), [Vec::<&str>::new(), vec!["t3"]]);
        assert_eq!(ids(3), [vec!["t2"], vec![]]);
        let says =
            |l: usize| -> Vec<&str> { lanes[l].says.iter().map(|(s, _)| s.as_str()).collect() };
        assert_eq!(says(0), ["working"]);
        assert_eq!(says(1), ["needs you", "1 to review"]);
        // Wide: the groups' headings count the whole board; each project's line comes
        // above its cards.
        let wide = Rect {
            x: 0,
            y: 0,
            width: 100,
            height: 20,
        };
        let b = Board::new(None, &terms);
        assert_eq!(b.selected.as_deref(), Some("t3"), "the card that needs you");
        let mut buf = Buffer::empty(wide);
        b.draw(&mut buf, wide, &terms, NOW, 0);
        let lines = text(&buf);
        assert_eq!(&lines[1][1..12], "NEEDS YOU 1", "{lines:#?}");
        assert_eq!(lines[3], " web  working", "{lines:#?}");
        assert!(
            lines[4].contains("cc t1") && lines[4].contains("dev t2"),
            "{lines:#?}"
        );
        assert_eq!(lines[8], " api  needs you · 1 to review", "{lines:#?}");
        assert!(
            lines[9].contains("▌") && lines[9].contains("ask t3") && lines[9].contains("docs t4"),
            "{lines:#?}"
        );
        assert_eq!(b.hit(wide, &terms, 55, 10).as_deref(), Some("t4"));
        // Along a column goes on into the next project, to its group nearest.
        let mut b = Board::new(Some("t1"), &terms);
        b.step(&terms, wide, 0, 1);
        assert_eq!(b.selected.as_deref(), Some("t3"));
        b.step(&terms, wide, 1, 0);
        assert_eq!(b.selected.as_deref(), Some("t4"), "across stays in api");
        b.step(&terms, wide, 1, 0);
        assert_eq!(b.selected.as_deref(), Some("t4"), "api has no idle card");
        b.step(&terms, wide, 0, -1);
        assert_eq!(b.selected.as_deref(), Some("t1"), "back up to web, nearest");
        b.step(&terms, wide, 0, -1);
        assert_eq!(b.selected.as_deref(), Some("t1"), "nothing above web");
        // Stacked: each project's line, then its groups, the cards in reading order.
        let narrow = Rect {
            x: 0,
            y: 0,
            width: 60,
            height: 20,
        };
        let mut buf = Buffer::empty(narrow);
        b.draw(&mut buf, narrow, &terms, NOW, 0);
        let lines = text(&buf);
        let heads: Vec<&str> = lines[1..10].iter().map(|l| l.trim()).collect();
        assert_eq!(heads[0], "web  working");
        assert_eq!(heads[1], "WORKING 1");
        assert_eq!(heads[3], "IDLE 1");
        assert_eq!(heads[5], "api  needs you · 1 to review");
        assert_eq!(heads[6], "NEEDS YOU 1");
        assert_eq!(heads[8], "TO REVIEW 1");
        let mut b = Board::new(Some("t2"), &terms);
        b.step(&terms, narrow, 0, 1);
        assert_eq!(b.selected.as_deref(), Some("t3"), "down into api");
        b.step(&terms, narrow, 1, 0);
        assert_eq!(
            b.selected.as_deref(),
            Some("t4"),
            "the next group's first card"
        );
        b.step(&terms, narrow, -1, 0);
        b.step(&terms, narrow, -1, 0);
        assert_eq!(
            b.selected.as_deref(),
            Some("t2"),
            "back to web's idle group"
        );
    }
}
