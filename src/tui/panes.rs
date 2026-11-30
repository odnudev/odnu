//! Splits, as in tmux: the screen right of the sidebar, split into panes that each show
//! a terminal. Ctrl-b % splits the focused pane left and right, Ctrl-b " top and
//! bottom, as deep as there is room; each split halves the pane it splits.

use ratatui::layout::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Dir {
    /// Side by side, left and right (Ctrl-b %).
    Across,
    /// One over the other, top and bottom (Ctrl-b ").
    Down,
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    Pane(u32),
    Split {
        dir: Dir,
        a: Box<Node>,
        b: Box<Node>,
    },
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

/// Split `r`: left and right with a column between them for the border, or top and
/// bottom. The second half gets what an odd size leaves over.
fn halves(r: Rect, dir: Dir) -> (Rect, Rect) {
    match dir {
        Dir::Across => {
            let w = r.width.saturating_sub(1) / 2;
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
            let h = r.height / 2;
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
        Node::Split { dir, a, b } => {
            let (ra, rb) = halves(area, *dir);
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
        let (a, b) = halves(r, dir);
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
}
