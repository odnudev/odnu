//! A terminal's lines for a page that draws them itself: what changed since the last
//! time, so a spinner costs one line and a screenful scrolled by costs the new lines
//! only.

/// How to make the new lines from the old: take `drop` off the front, then put each of
/// `set` in its place. There are `total` lines then.
#[derive(Debug, Default, PartialEq)]
pub struct Delta {
    pub drop: usize,
    pub set: Vec<(usize, String)>,
    pub total: usize,
}

impl Delta {
    pub fn is_empty(&self, shown: usize) -> bool {
        self.drop == 0 && self.set.is_empty() && self.total == shown
    }
}

/// This few changed lines are sent as they are, without looking for a scroll.
const FEW: usize = 3;

pub fn delta(old: &[String], new: &[String]) -> Delta {
    // Lines that scrolled off the front move every other line up: the drop that leaves
    // the fewest lines to set.
    let changed = |drop: usize, most: usize| {
        let mut n = 0;
        for (i, line) in new.iter().enumerate() {
            if old.get(drop + i) != Some(line) {
                n += 1;
                if n >= most {
                    break;
                }
            }
        }
        n
    };
    let (mut drop, mut fewest) = (0, changed(0, usize::MAX));
    if fewest > FEW {
        for d in 1..=old.len() {
            // No later drop leaves fewer lines than are missing at the end.
            let missing = new.len().saturating_sub(old.len() - d);
            if missing >= fewest {
                break;
            }
            let n = changed(d, fewest);
            if n < fewest {
                (drop, fewest) = (d, n);
            }
        }
    }
    let set = new
        .iter()
        .enumerate()
        .filter(|(i, line)| old.get(drop + i) != Some(line))
        .map(|(i, line)| (i, line.clone()))
        .collect();
    Delta {
        drop,
        set,
        total: new.len(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    /// What the page does with one.
    fn apply(old: &[String], d: &Delta) -> Vec<String> {
        let mut now: Vec<String> = old[d.drop..].to_vec();
        now.resize(d.total, "?".into());
        for (i, line) in &d.set {
            now[*i] = line.clone();
        }
        now
    }

    #[test]
    fn a_spinner_costs_a_line_and_a_scroll_only_the_new_lines() {
        let old = lines("a b c d e f g h spin1 prompt");
        let d = delta(&old, &lines("a b c d e f g h spin2 prompt"));
        assert_eq!((d.drop, d.set.len(), d.total), (0, 1, 10));
        // Two lines scrolled by, in a view that holds ten.
        let new = lines("c d e f g h i j spin2 prompt");
        let d = delta(&old, &new);
        assert_eq!((d.drop, d.total), (2, 10));
        assert_eq!(d.set.len(), 4, "i, j, spin2, prompt: {d:?}");
        // Two more lines, in a view with room for them.
        let new = lines("a b c d e f g h i j spin1 prompt");
        let d = delta(&old, &new);
        assert_eq!((d.drop, d.set.len(), d.total), (0, 4, 12));
        assert!(delta(&old, &old).is_empty(old.len()));
        assert!(!delta(&old, &old[..9]).is_empty(old.len()), "a line went");
    }

    #[test]
    fn whatever_changed_the_page_ends_with_the_new_lines() {
        // A small generator of our own: the same runs every time.
        let mut seed = 7u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let mut now: Vec<String> = Vec::new();
        for round in 0..3000 {
            let mut new = now.clone();
            match next(5) {
                0 => new
                    .drain(..(next(6) as usize).min(new.len()))
                    .for_each(|_| {}),
                1 => (0..next(8)).for_each(|i| new.push(format!("{round}.{i}"))),
                2 if !new.is_empty() => {
                    let at = next(new.len() as u64) as usize;
                    new[at] = format!("changed {round}");
                }
                3 => new.truncate(next(40) as usize),
                _ => {
                    // A scroll and a change in the middle at once.
                    new.drain(..(next(3) as usize).min(new.len()));
                    new.push(String::new());
                    let at = next(new.len() as u64) as usize;
                    new[at] = format!("both {round}");
                }
            }
            let d = delta(&now, &new);
            assert_eq!(apply(&now, &d), new, "round {round}: {d:?}");
            assert!(d.set.len() <= new.len());
            now = new;
        }
    }
}
