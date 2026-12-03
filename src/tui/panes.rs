//! Splits, as in tmux: the screen right of the sidebar, split into panes that each show
//! a terminal. Ctrl-b % splits the focused pane left and right, Ctrl-b " top and
//! bottom, as deep as there is room; each split halves the pane it splits, and its
//! border can be moved from there (Ctrl-b and Alt or Ctrl with an arrow, or a drag).

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Dir {
    /// Side by side, left and right (Ctrl-b %).
    Across,
    /// One over the other, top and bottom (Ctrl-b ").
    Down,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Node {
    Pane(u32),
    Split {
        dir: Dir,
        /// The first half's part of the room, in thousandths: 500 halves it.
        #[serde(default = "half")]
        share: u16,
        a: Box<Node>,
        b: Box<Node>,
    },
}

fn half() -> u16 {
    500
}

/// The smallest pane: a header and three rows, twenty columns wide.
const MIN_W: u16 = 20;
const MIN_H: u16 = 4;

pub(super) struct Panes {
    tree: Node,
    /// The pane keys go to.
    pub focus: u32,
    next: u32,
    /// The focused pane fills the screen for now (Ctrl-b z); the others wait as they were.
    pub zoom: bool,
}

/// The room a split shares out: across, all but the border's column.
fn room(r: Rect, dir: Dir) -> u16 {
    match dir {
        Dir::Across => r.width.saturating_sub(1),
        Dir::Down => r.height,
    }
}

/// The first half's size for its `share` of the room; the second half gets the rest,
/// so an even split leaves it what an odd size leaves over.
fn first_size(r: Rect, dir: Dir, share: u16) -> u16 {
    (u32::from(room(r, dir)) * u32::from(share.min(1000)) / 1000) as u16
}

/// The share that gives the first half `size`: the smallest that rounds down to it.
fn share_for(r: Rect, dir: Dir, size: u16) -> u16 {
    let room = u32::from(room(r, dir).max(1));
    (u32::from(size) * 1000).div_ceil(room).min(1000) as u16
}

/// Split `r`: left and right with a column between them for the border, or top and
/// bottom, the first half getting its share.
fn halves(r: Rect, dir: Dir, share: u16) -> (Rect, Rect) {
    match dir {
        Dir::Across => {
            let w = first_size(r, dir, share);
            (
                Rect { width: w, ..r },
                Rect {
                    x: r.x + w + 1,
                    width: r.width.saturating_sub(w + 1),
                    ..r
                },
            )
        }
        Dir::Down => {
            let h = first_size(r, dir, share);
            (
                Rect { height: h, ..r },
                Rect {
                    y: r.y + h,
                    height: r.height - h,
                    ..r
                },
            )
        }
    }
}

fn leaves(n: &Node, out: &mut Vec<u32>) {
    match n {
        Node::Pane(id) => out.push(*id),
        Node::Split { a, b, .. } => {
            leaves(a, out);
            leaves(b, out);
        }
    }
}

fn place(n: &Node, area: Rect, out: &mut Vec<(u32, Rect)>, borders: &mut Vec<Rect>) {
    match n {
        Node::Pane(id) => out.push((*id, area)),
        Node::Split { dir, share, a, b } => {
            let (ra, rb) = halves(area, *dir, *share);
            if *dir == Dir::Across && area.width > ra.width {
                borders.push(Rect {
                    x: ra.x + ra.width,
                    width: 1,
                    ..area
                });
            }
            place(a, ra, out, borders);
            place(b, rb, out, borders);
        }
    }
}

/// Split the pane `id` into it and `new`, `new` second.
fn split_at(n: &mut Node, id: u32, dir: Dir, new: u32) {
    match n {
        Node::Pane(p) if *p == id => {
            *n = Node::Split {
                dir,
                share: half(),
                a: Box::new(Node::Pane(id)),
                b: Box::new(Node::Pane(new)),
            };
        }
        Node::Pane(_) => {}
        Node::Split { a, b, .. } => {
            split_at(a, id, dir, new);
            split_at(b, id, dir, new);
        }
    }
}

/// Take the pane `id` out: the split it was half of becomes its other half. Returns
/// the first pane of that other half, which takes its place.
fn remove(n: &mut Node, id: u32) -> Option<u32> {
    let Node::Split { a, b, .. } = n else {
        return None;
    };
    let keep = match (&**a, &**b) {
        (Node::Pane(p), _) if *p == id => Some((**b).clone()),
        (_, Node::Pane(p)) if *p == id => Some((**a).clone()),
        _ => None,
    };
    if let Some(keep) = keep {
        let mut first = Vec::new();
        leaves(&keep, &mut first);
        *n = keep;
        return first.first().copied();
    }
    remove(a, id).or_else(|| remove(b, id))
}

/// The least room `n` needs: each pane its smallest, a border between side by side.
fn min_size(n: &Node) -> (u16, u16) {
    match n {
        Node::Pane(_) => (MIN_W, MIN_H),
        Node::Split { dir, a, b, .. } => {
            let ((aw, ah), (bw, bh)) = (min_size(a), min_size(b));
            match dir {
                Dir::Across => (aw + 1 + bw, ah.max(bh)),
                Dir::Down => (aw.max(bw), ah + bh),
            }
        }
    }
}

fn holds(n: &Node, id: u32) -> bool {
    let mut all = Vec::new();
    leaves(n, &mut all);
    all.contains(&id)
}

/// Give the split `n` (placed in `area`) a first half of `size`, as near as the
/// smallest panes on either side allow. Whether its border moved.
fn set_size(n: &mut Node, area: Rect, size: i32) -> bool {
    let Node::Split { dir, share, a, b } = n else {
        return false;
    };
    let pick = |s: (u16, u16)| if *dir == Dir::Across { s.0 } else { s.1 };
    let (least_a, least_b) = (pick(min_size(a)), pick(min_size(b)));
    let room = room(area, *dir);
    if room < least_a + least_b {
        return false;
    }
    let size = size.clamp(i32::from(least_a), i32::from(room - least_b)) as u16;
    if size == first_size(area, *dir, *share) {
        return false;
    }
    *share = share_for(area, *dir, size);
    true
}

/// Move the border of the innermost split along `dir` that holds pane `id` by `by`
/// cells: right or down when positive. None if no such split holds it.
fn resize_in(n: &mut Node, area: Rect, id: u32, dir: Dir, by: i32) -> Option<bool> {
    let Node::Split {
        dir: d,
        share,
        a,
        b,
    } = n
    else {
        return None;
    };
    let (d, share) = (*d, *share);
    let (ra, rb) = halves(area, d, share);
    if let Some(moved) = resize_in(a, ra, id, dir, by).or_else(|| resize_in(b, rb, id, dir, by)) {
        return Some(moved);
    }
    if d != dir || !holds(n, id) {
        return None;
    }
    let size = i32::from(first_size(area, d, share)) + by;
    Some(set_size(n, area, size))
}

/// The split at `path` (false for the first half, true for the second) and its area.
fn at_path<'a>(n: &'a mut Node, area: Rect, path: &[bool]) -> Option<(&'a mut Node, Rect)> {
    let Some((&second, rest)) = path.split_first() else {
        return Some((n, area));
    };
    let Node::Split { dir, share, a, b } = n else {
        return None;
    };
    let (ra, rb) = halves(area, *dir, *share);
    if second {
        at_path(b, rb, rest)
    } else {
        at_path(a, ra, rest)
    }
}

/// The split whose border is at (x, y), and its path: the column between panes side
/// by side, or the top row (the title) of the lower one of two panes.
fn border_at(n: &Node, area: Rect, x: u16, y: u16, path: &mut Vec<bool>) -> bool {
    let Node::Split { dir, share, a, b } = n else {
        return false;
    };
    let (ra, rb) = halves(area, *dir, *share);
    let on = match dir {
        Dir::Across => x == ra.x + ra.width && y >= area.y && y < area.y + area.height,
        Dir::Down => y == rb.y && x >= area.x && x < area.x + area.width,
    };
    if on {
        return true;
    }
    for (second, half, r) in [(false, a, ra), (true, b, rb)] {
        path.push(second);
        if border_at(half, r, x, y, path) {
            return true;
        }
        path.pop();
    }
    false
}

/// The panes as the TUI keeps them between runs: the splits and where each border is,
/// which pane has the keys, and whether it is zoomed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Saved {
    tree: Node,
    focus: u32,
    zoom: bool,
}

impl Panes {
    pub fn new() -> Panes {
        Panes {
            tree: Node::Pane(0),
            focus: 0,
            next: 1,
            zoom: false,
        }
    }

    /// Every pane, in the order Ctrl-b o goes through them: left before right, top
    /// before bottom.
    pub fn order(&self) -> Vec<u32> {
        let mut out = Vec::new();
        leaves(&self.tree, &mut out);
        out
    }

    pub fn count(&self) -> usize {
        self.order().len()
    }

    fn place_all(&self, area: Rect) -> (Vec<(u32, Rect)>, Vec<Rect>) {
        let (mut out, mut borders) = (Vec::new(), Vec::new());
        place(&self.tree, area, &mut out, &mut borders);
        (out, borders)
    }

    /// Each pane shown, and its area (its header row included). Zoomed, the focused
    /// pane alone, in all of `area`.
    pub fn place(&self, area: Rect) -> Vec<(u32, Rect)> {
        if self.zoom {
            return vec![(self.focus, area)];
        }
        self.place_all(area).0
    }

    /// The columns between panes side by side, where a border goes.
    pub fn borders(&self, area: Rect) -> Vec<Rect> {
        if self.zoom {
            return Vec::new();
        }
        self.place_all(area).1
    }

    /// Split the focused pane in two: the new pane goes right of it or under it, and
    /// gets the focus. None if either half would be too small.
    pub fn split(&mut self, area: Rect, dir: Dir) -> Option<u32> {
        let r = self
            .place_all(area)
            .0
            .into_iter()
            .find(|(id, _)| *id == self.focus)?
            .1;
        let (a, b) = halves(r, dir, half());
        if a.width.min(b.width) < MIN_W || a.height.min(b.height) < MIN_H {
            return None;
        }
        let new = self.next;
        self.next += 1;
        split_at(&mut self.tree, self.focus, dir, new);
        self.focus = new;
        self.zoom = false;
        Some(new)
    }

    /// Close a pane; the other half of its split takes its place, and the focus if it
    /// had it. The last pane stays: false.
    pub fn close(&mut self, id: u32) -> bool {
        if self.count() <= 1 || !self.order().contains(&id) {
            return false;
        }
        let heir = remove(&mut self.tree, id);
        if self.focus == id {
            self.focus = heir.unwrap_or_else(|| self.order()[0]);
        }
        self.zoom = false;
        true
    }

    /// The pane next to the focused one in a direction (dx, dy each -1, 0 or 1): of the
    /// panes on that side that share rows (or columns) with it, the nearest, and of
    /// those the one beside its top (or left) edge.
    pub fn toward(&self, area: Rect, dx: i32, dy: i32) -> Option<u32> {
        let placed = self.place_all(area).0;
        let me = placed.iter().find(|(id, _)| *id == self.focus)?.1;
        let (l, t, r, b) = (
            me.x as i32,
            me.y as i32,
            (me.x + me.width) as i32,
            (me.y + me.height) as i32,
        );
        placed
            .iter()
            .filter(|(id, _)| *id != self.focus)
            .filter_map(|(id, c)| {
                let (cl, ct, cr, cb) = (
                    c.x as i32,
                    c.y as i32,
                    (c.x + c.width) as i32,
                    (c.y + c.height) as i32,
                );
                let (gap, beside, edge) = match (dx, dy) {
                    (1, 0) if cl >= r => (cl - r, ct < b && cb > t, (ct - t).abs()),
                    (-1, 0) if cr <= l => (l - cr, ct < b && cb > t, (ct - t).abs()),
                    (0, 1) if ct >= b => (ct - b, cl < r && cr > l, (cl - l).abs()),
                    (0, -1) if cb <= t => (t - cb, cl < r && cr > l, (cl - l).abs()),
                    _ => return None,
                };
                beside.then_some((gap, edge, *id))
            })
            .min()
            .map(|(_, _, id)| id)
    }

    /// Move the border of the focused pane's innermost split along `dir` by `by` cells,
    /// right or down when positive, keeping every pane at its smallest or more. False
    /// if no split along `dir` holds it, or the border can't go further.
    pub fn resize(&mut self, area: Rect, dir: Dir, by: i32) -> bool {
        if self.zoom {
            return false;
        }
        resize_in(&mut self.tree, area, self.focus, dir, by).unwrap_or(false)
    }

    /// The border at (x, y), as a path to its split: the column between panes side by
    /// side, or the title row of the lower of two panes. None when zoomed.
    pub fn border_at(&self, area: Rect, x: u16, y: u16) -> Option<Vec<bool>> {
        let mut path = Vec::new();
        (!self.zoom && border_at(&self.tree, area, x, y, &mut path)).then_some(path)
    }

    /// Drag the border of the split at `path` to (x, y), as near as the smallest panes
    /// allow. Whether it moved.
    pub fn drag(&mut self, area: Rect, path: &[bool], x: u16, y: u16) -> bool {
        let Some((split, r)) = at_path(&mut self.tree, area, path) else {
            return false;
        };
        let size = match split {
            Node::Split {
                dir: Dir::Across, ..
            } => i32::from(x) - i32::from(r.x),
            Node::Split { dir: Dir::Down, .. } => i32::from(y) - i32::from(r.y),
            Node::Pane(_) => return false,
        };
        set_size(split, r, size)
    }

    pub fn saved(&self) -> Saved {
        Saved {
            tree: self.tree.clone(),
            focus: self.focus,
            zoom: self.zoom,
        }
    }

    /// Panes as they were saved; None if what was saved makes no sense.
    pub fn from_saved(saved: Saved) -> Option<Panes> {
        let mut ids = Vec::new();
        leaves(&saved.tree, &mut ids);
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() != ids.len() || !ids.contains(&saved.focus) {
            return None;
        }
        Some(Panes {
            next: unique.last().map_or(0, |m| m + 1),
            tree: saved.tree,
            focus: saved.focus,
            zoom: saved.zoom && ids.len() > 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Dir, Panes};
    use ratatui::layout::Rect;

    const AREA: Rect = Rect {
        x: 31,
        y: 0,
        width: 89,
        height: 23,
    };

    fn rect(x: u16, y: u16, width: u16, height: u16) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn splits_halve_the_focused_pane_and_the_new_half_gets_the_focus() {
        let mut p = Panes::new();
        assert_eq!(p.place(AREA), [(0, AREA)]);
        assert_eq!(p.split(AREA, Dir::Across), Some(1));
        assert_eq!(p.focus, 1);
        assert_eq!(
            p.place(AREA),
            [(0, rect(31, 0, 44, 23)), (1, rect(76, 0, 44, 23))]
        );
        assert_eq!(p.borders(AREA), [rect(75, 0, 1, 23)]);
        // Top and bottom inside the left pane: the bottom half gets the odd row.
        p.focus = 0;
        assert_eq!(p.split(AREA, Dir::Down), Some(2));
        assert_eq!(
            p.place(AREA),
            [
                (0, rect(31, 0, 44, 11)),
                (2, rect(31, 11, 44, 12)),
                (1, rect(76, 0, 44, 23))
            ]
        );
        assert_eq!(p.order(), [0, 2, 1], "left before right, top before bottom");
        // No room for a pane under twenty columns or four rows.
        p.focus = 2;
        assert_eq!(p.split(AREA, Dir::Across), Some(3));
        assert_eq!(p.split(AREA, Dir::Across), None);
        let mut q = Panes::new();
        assert_eq!(q.split(rect(0, 0, 80, 7), Dir::Down), None);
        assert_eq!(q.split(rect(0, 0, 80, 8), Dir::Down), Some(1));
    }

    #[test]
    fn closing_a_pane_gives_its_place_to_the_other_half() {
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.focus = 0;
        p.split(AREA, Dir::Down);
        // Closing the bottom left gives the top left all of the left again.
        assert!(p.close(2));
        assert_eq!(p.focus, 0);
        assert_eq!(
            p.place(AREA),
            [(0, rect(31, 0, 44, 23)), (1, rect(76, 0, 44, 23))]
        );
        // Closing the left gives the right the whole screen, and the focus.
        assert!(p.close(0));
        assert_eq!((p.focus, p.place(AREA)), (1, vec![(1, AREA)]));
        assert!(!p.close(1), "the last pane stays");
        // A pane not focused closes without moving the focus.
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.split(AREA, Dir::Down);
        assert_eq!((p.focus, p.order()), (2, vec![0, 1, 2]));
        assert!(p.close(0));
        assert_eq!(p.focus, 2);
        assert_eq!(
            p.place(AREA),
            [(1, rect(31, 0, 89, 11)), (2, rect(31, 11, 89, 12))]
        );
    }

    #[test]
    fn arrows_go_to_the_pane_on_that_side() {
        // Left: 0 over 2; right: 1.
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.focus = 0;
        p.split(AREA, Dir::Down);
        assert_eq!(p.focus, 2);
        assert_eq!(p.toward(AREA, 0, -1), Some(0));
        assert_eq!(p.toward(AREA, 1, 0), Some(1));
        assert_eq!(p.toward(AREA, 0, 1), None);
        assert_eq!(p.toward(AREA, -1, 0), None);
        // From the right, left goes to the pane beside its top edge.
        p.focus = 1;
        assert_eq!(p.toward(AREA, -1, 0), Some(0));
    }

    #[test]
    fn zoomed_the_focused_pane_fills_the_screen_until_the_layout_changes() {
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.zoom = true;
        assert_eq!((p.place(AREA), p.borders(AREA)), (vec![(1, AREA)], vec![]));
        // Arrows still know where the others are.
        assert_eq!(p.toward(AREA, -1, 0), Some(0));
        p.split(AREA, Dir::Down);
        assert!(!p.zoom, "a split shows every pane again");
    }

    #[test]
    fn borders_move_by_keys_as_far_as_the_smallest_pane_allows() {
        // Left (0) and right (1), 44 columns each.
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.focus = 0;
        assert!(p.resize(AREA, Dir::Across, 5));
        assert_eq!(
            p.place(AREA),
            [(0, rect(31, 0, 49, 23)), (1, rect(81, 0, 39, 23))]
        );
        assert_eq!(p.borders(AREA), [rect(80, 0, 1, 23)]);
        // From the right pane the same border moves: left makes the right one wider.
        p.focus = 1;
        assert!(p.resize(AREA, Dir::Across, -9));
        assert_eq!(p.place(AREA)[1], (1, rect(72, 0, 48, 23)));
        // No pane goes under twenty columns.
        assert!(p.resize(AREA, Dir::Across, -99));
        assert_eq!(p.place(AREA)[0], (0, rect(31, 0, 20, 23)));
        assert!(!p.resize(AREA, Dir::Across, -1), "it can't go further");
        assert!(!p.resize(AREA, Dir::Down, 1), "no split top and bottom");
        // Nested, the innermost split along that way moves.
        p.split(AREA, Dir::Down);
        assert_eq!(p.focus, 2);
        assert!(p.resize(AREA, Dir::Down, -3));
        assert_eq!(
            p.place(AREA)[1..],
            [(1, rect(52, 0, 68, 8)), (2, rect(52, 8, 68, 15))]
        );
        assert!(p.resize(AREA, Dir::Across, 10), "the outer split, across");
        assert_eq!(p.place(AREA)[0], (0, rect(31, 0, 30, 23)));
        // A split side by side needs room for both halves of the other side.
        let mut q = Panes::new();
        q.split(AREA, Dir::Across);
        q.split(AREA, Dir::Across);
        q.focus = 0;
        assert!(q.resize(AREA, Dir::Across, 99));
        assert_eq!(
            q.place(AREA)[0],
            (0, rect(31, 0, 47, 23)),
            "41 left for 20, a border, 20"
        );
    }

    #[test]
    fn a_border_can_be_dragged_and_found_where_it_is_drawn() {
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.split(AREA, Dir::Down);
        // The column between left and right; the title row of the lower right pane.
        assert_eq!(p.border_at(AREA, 75, 10), Some(vec![]));
        assert_eq!(p.border_at(AREA, 90, 11), Some(vec![true]));
        assert_eq!(p.border_at(AREA, 90, 12), None);
        assert_eq!(
            p.border_at(AREA, 40, 11),
            None,
            "the left pane has no split"
        );
        assert!(p.drag(AREA, &[], 60, 3));
        assert_eq!(p.place(AREA)[0], (0, rect(31, 0, 29, 23)));
        assert!(p.drag(AREA, &[true], 90, 5));
        assert_eq!(
            p.place(AREA)[1..],
            [(1, rect(61, 0, 59, 5)), (2, rect(61, 5, 59, 18))]
        );
        assert!(p.drag(AREA, &[true], 90, 0), "as far as four rows allow");
        assert_eq!(p.place(AREA)[1], (1, rect(61, 0, 59, 4)));
        assert!(!p.drag(AREA, &[true, true], 90, 9), "no split there");
        // Zoomed, there are no borders to drag.
        p.zoom = true;
        assert_eq!(p.border_at(AREA, 60, 3), None);
    }

    #[test]
    fn panes_come_back_as_they_were_saved() {
        let mut p = Panes::new();
        p.split(AREA, Dir::Across);
        p.split(AREA, Dir::Down);
        p.resize(AREA, Dir::Down, 4);
        p.zoom = true;
        let json = serde_json::to_string(&p.saved()).unwrap();
        let back = Panes::from_saved(serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!(back.saved(), p.saved());
        assert_eq!(
            (back.focus, back.zoom, back.order()),
            (2, true, vec![0, 1, 2])
        );
        p.zoom = false;
        let mut back = Panes::from_saved(p.saved()).unwrap();
        assert_eq!(back.place(AREA), p.place(AREA));
        assert_eq!(
            back.split(AREA, Dir::Across),
            Some(3),
            "new panes get new ids"
        );
        // A split saved before borders moved is an even one.
        let old = r#"{"tree":{"split":{"dir":"across","a":{"pane":0},"b":{"pane":1}}},"focus":1,"zoom":false}"#;
        let old = Panes::from_saved(serde_json::from_str(old).unwrap()).unwrap();
        assert_eq!(old.place(AREA)[1], (1, rect(76, 0, 44, 23)));
        // One that makes no sense is not used.
        let twice = r#"{"tree":{"split":{"dir":"down","a":{"pane":4},"b":{"pane":4}}},"focus":4,"zoom":false}"#;
        assert!(Panes::from_saved(serde_json::from_str(twice).unwrap()).is_none());
    }
}
