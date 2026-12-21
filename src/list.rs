//! The contact list as a flat run of fixed-height lines, with the arithmetic for building only the visible
//! ones, keeping the scroll position when lines arrive, and jumping by letter or by typing.

use std::ops::Range;
use std::time::Duration;

use contacts_core::{ContactId, Heading};

/// Height of a letter heading.
pub const HEAD_H: f32 = 32.0;
/// Height of a contact row.
pub const ROW_H: f32 = 56.0;
/// Lines built beyond each edge of the view.
pub const OVERSCAN: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Heading(Heading),
    Contact(ContactId),
}

impl Line {
    pub fn height(&self) -> f32 {
        match self {
            Line::Heading(_) => HEAD_H,
            Line::Contact(_) => ROW_H,
        }
    }
}

/// A point in the list that survives lines being added or removed: the line at the top of the view and how far
/// it is scrolled.
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub line: Line,
    pub inside: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Lines {
    items: Vec<Line>,
    /// `tops[i]` is the top of line `i`; the last entry is the total height.
    tops: Vec<f32>,
}

impl Lines {
    pub fn new(items: Vec<Line>) -> Lines {
        let mut tops = Vec::with_capacity(items.len() + 1);
        let mut y = 0.0;
        tops.push(y);
        for l in &items {
            y += l.height();
            tops.push(y);
        }
        Lines { items, tops }
    }

    pub fn items(&self) -> &[Line] {
        &self.items
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn total(&self) -> f32 {
        self.tops.last().copied().unwrap_or(0.0)
    }

    pub fn top(&self, i: usize) -> f32 {
        self.tops[i]
    }

    pub fn contact_count(&self) -> usize {
        self.items
            .iter()
            .filter(|l| matches!(l, Line::Contact(_)))
            .count()
    }

    /// The largest useful scroll offset for a view of height `vh`.
    pub fn max_offset(&self, vh: f32) -> f32 {
        (self.total() - vh).max(0.0)
    }

    /// The lines that touch the view `[offset, offset + vh)`.
    pub fn visible(&self, offset: f32, vh: f32) -> Range<usize> {
        if self.items.is_empty() {
            return 0..0;
        }
        let off = offset.clamp(0.0, self.max_offset(vh));
        let first = self
            .tops
            .partition_point(|&y| y <= off)
            .saturating_sub(1)
            .min(self.items.len() - 1);
        let end = self
            .tops
            .partition_point(|&y| y < off + vh)
            .min(self.items.len());
        first..end.max(first + 1).min(self.items.len())
    }

    /// The visible lines plus the overscan on each side.
    pub fn built(&self, offset: f32, vh: f32) -> Range<usize> {
        let v = self.visible(offset, vh);
        v.start.saturating_sub(OVERSCAN)..(v.end + OVERSCAN).min(self.items.len())
    }

    pub fn position(&self, id: &ContactId) -> Option<usize> {
        self.items
            .iter()
            .position(|l| matches!(l, Line::Contact(c) if c == id))
    }

    pub fn contains(&self, id: &ContactId) -> bool {
        self.position(id).is_some()
    }

    /// The index of the first heading with this letter.
    pub fn heading_position(&self, h: Heading) -> Option<usize> {
        self.items
            .iter()
            .position(|l| matches!(l, Line::Heading(x) if *x == h))
    }

    /// The headings in order, for the letter strip.
    pub fn headings(&self) -> Vec<Heading> {
        self.items
            .iter()
            .filter_map(|l| match l {
                Line::Heading(h) => Some(*h),
                _ => None,
            })
            .collect()
    }

    /// The heading above line `i`, if there is one.
    pub fn heading_of(&self, i: usize) -> Option<Heading> {
        self.items[..=i.min(self.items.len().saturating_sub(1))]
            .iter()
            .rev()
            .find_map(|l| match l {
                Line::Heading(h) => Some(*h),
                _ => None,
            })
    }

    /// Whether a separator is drawn under line `i`: between two contact rows, but not next to a heading, the
    /// selected row (`selected` is its line index) or the end of the list.
    pub fn separator_after(&self, i: usize, selected: Option<usize>) -> bool {
        let both_contacts = matches!(self.items.get(i), Some(Line::Contact(_)))
            && matches!(self.items.get(i + 1), Some(Line::Contact(_)));
        both_contacts && selected != Some(i) && selected != Some(i + 1)
    }

    /// The heading to pin over the top of a view at `offset`: the section of the first line whose top is at or below
    /// the top edge. `None` when that line is itself a heading, which is then in view and needs no copy.
    pub fn pinned_heading(&self, offset: f32, vh: f32) -> Option<Heading> {
        let last = self.items.len().checked_sub(1)?;
        let off = offset.clamp(0.0, self.max_offset(vh));
        let first = self.tops[..=last].partition_point(|&y| y < off).min(last);
        match self.items[first] {
            Line::Heading(_) => None,
            Line::Contact(_) => self.heading_of(first),
        }
    }

    /// The next contact line after `from` (or the first one for `None`) in direction `dir` (+1 or -1).
    pub fn step_contact(&self, from: Option<usize>, dir: i32) -> Option<usize> {
        let mut i = match from {
            Some(i) => i as i64 + dir as i64,
            None if dir >= 0 => 0,
            None => self.items.len() as i64 - 1,
        };
        while i >= 0 && (i as usize) < self.items.len() {
            if matches!(self.items[i as usize], Line::Contact(_)) {
                return Some(i as usize);
            }
            i += dir as i64;
        }
        None
    }

    pub fn first_contact(&self) -> Option<usize> {
        self.step_contact(None, 1)
    }

    pub fn last_contact(&self) -> Option<usize> {
        self.step_contact(None, -1)
    }

    /// The offset that brings line `i` into view with the least movement; a contact right under its heading
    /// brings the heading too. `None` when it is already visible.
    pub fn reveal(&self, i: usize, offset: f32, vh: f32) -> Option<f32> {
        let top = if i > 0 && matches!(self.items[i - 1], Line::Heading(_)) {
            self.tops[i - 1]
        } else {
            self.tops[i]
        };
        let bottom = self.tops[i + 1];
        if top < offset {
            Some(top)
        } else if bottom > offset + vh {
            Some((bottom - vh).max(0.0))
        } else {
            None
        }
    }

    /// The top line of the view and the distance scrolled into it.
    pub fn anchor(&self, offset: f32, vh: f32) -> Option<Anchor> {
        if self.items.is_empty() {
            return None;
        }
        let i = self.visible(offset, vh).start;
        Some(Anchor {
            line: self.items[i].clone(),
            inside: (offset - self.tops[i]).max(0.0),
        })
    }

    /// Where the anchored line is now, as a scroll offset; `None` when the line is gone.
    pub fn restore(&self, a: &Anchor) -> Option<f32> {
        let i = self.items.iter().position(|l| *l == a.line)?;
        Some(self.tops[i] + a.inside)
    }
}

/// Characters typed in a row, until a pause.
#[derive(Clone, Debug, Default)]
pub struct TypeAhead {
    text: String,
    last: Option<Duration>,
}

/// A pause this long starts a new word.
pub const TYPE_PAUSE: Duration = Duration::from_millis(1000);

impl TypeAhead {
    /// Adds a character typed at `now` (any monotonic clock) and returns the text typed so far.
    pub fn push(&mut self, c: &str, now: Duration) -> &str {
        if self.last.is_none_or(|t| now.saturating_sub(t) > TYPE_PAUSE) {
            self.text.clear();
        }
        self.text.push_str(c);
        self.last = Some(now);
        &self.text
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: u32) -> Line {
        Line::Contact(ContactId::new("b", &format!("u{n}")))
    }

    fn h(ch: char) -> Line {
        Line::Heading(Heading(ch))
    }

    /// A, a1 a2, B, b1 b2 b3: heights 32 56 56 32 56 56 56.
    fn sample() -> Lines {
        Lines::new(vec![h('A'), c(1), c(2), h('B'), c(3), c(4), c(5)])
    }

    #[test]
    fn tops_are_running_sums_of_the_heights() {
        let l = sample();
        assert_eq!(l.top(0), 0.0);
        assert_eq!(l.top(1), 32.0);
        assert_eq!(l.top(3), 144.0);
        assert_eq!(l.top(4), 176.0);
        assert_eq!(l.total(), 176.0 + 168.0);
    }

    #[test]
    fn visible_lines_are_those_touching_the_view() {
        let l = sample();
        // View 0..100 touches A (0..32), 1 (32..88), 2 (88..144).
        assert_eq!(l.visible(0.0, 100.0), 0..3);
        // View 88..188 starts exactly at line 2's top and ends inside line 4 (176..232).
        assert_eq!(l.visible(88.0, 100.0), 2..5);
        // View 87..100 still shows a sliver of line 1.
        assert_eq!(l.visible(87.0, 13.0), 1..3);
    }

    #[test]
    fn the_view_is_clamped_to_the_end_of_the_list() {
        let l = sample();
        // Total 344; a view of 100 can start at 244 at most, inside line 5 (232..288).
        assert_eq!(l.visible(10_000.0, 100.0), 5..7);
        assert_eq!(l.max_offset(100.0), 244.0);
        assert_eq!(l.max_offset(1000.0), 0.0);
    }

    #[test]
    fn an_empty_list_has_nothing_visible() {
        let l = Lines::new(vec![]);
        assert_eq!(l.visible(0.0, 100.0), 0..0);
        assert_eq!(l.built(0.0, 100.0), 0..0);
        assert_eq!(l.total(), 0.0);
    }

    #[test]
    fn built_lines_add_overscan_but_stay_in_range() {
        let items: Vec<Line> = (0..100).map(c).collect();
        let l = Lines::new(items);
        let v = l.visible(56.0 * 50.0, 56.0 * 5.0);
        assert_eq!(v, 50..55);
        assert_eq!(l.built(56.0 * 50.0, 56.0 * 5.0), 47..58);
        assert_eq!(l.built(0.0, 56.0 * 5.0), 0..8);
    }

    #[test]
    fn only_the_visible_window_is_built_for_five_thousand_lines() {
        let items: Vec<Line> = (0..5000).map(c).collect();
        let l = Lines::new(items);
        let b = l.built(56.0 * 2500.0 + 10.0, 680.0);
        assert!(b.len() <= 12 + 2 * OVERSCAN + 1, "built {}", b.len());
        assert!(b.contains(&2500));
    }

    #[test]
    fn stepping_skips_headings_and_stops_at_the_ends() {
        let l = sample();
        assert_eq!(l.first_contact(), Some(1));
        assert_eq!(l.last_contact(), Some(6));
        assert_eq!(l.step_contact(Some(2), 1), Some(4));
        assert_eq!(l.step_contact(Some(4), -1), Some(2));
        assert_eq!(l.step_contact(Some(6), 1), None);
        assert_eq!(l.step_contact(Some(1), -1), None);
        assert_eq!(l.step_contact(None, 1), Some(1));
        assert_eq!(l.step_contact(None, -1), Some(6));
    }

    #[test]
    fn reveal_moves_the_least_and_brings_the_heading_along() {
        let l = sample();
        // Already visible: no movement.
        assert_eq!(l.reveal(1, 0.0, 100.0), None);
        // Line 4 (176..232), first under heading B (144..176), view 0..100: scroll so its bottom is at the edge.
        assert_eq!(l.reveal(4, 0.0, 100.0), Some(132.0));
        // Scrolling back up to line 4 from below shows the heading above it.
        assert_eq!(l.reveal(4, 200.0, 100.0), Some(144.0));
        // A line that is not under a heading does not.
        assert_eq!(l.reveal(5, 240.0, 100.0), Some(232.0));
    }

    #[test]
    fn an_anchor_keeps_the_top_row_in_place_when_a_row_is_added_above() {
        let before = sample();
        // Scrolled 20 px into line 2 (top 88).
        let a = before.anchor(108.0, 100.0).unwrap();
        assert_eq!(a.line, c(2));
        assert_eq!(a.inside, 20.0);
        // A new contact lands under heading A, above the view.
        let after = Lines::new(vec![h('A'), c(0), c(1), c(2), h('B'), c(3), c(4), c(5)]);
        assert_eq!(after.restore(&a), Some(164.0));
    }

    #[test]
    fn an_anchor_whose_line_is_gone_gives_no_position() {
        let before = sample();
        let a = before.anchor(108.0, 100.0).unwrap();
        let after = Lines::new(vec![h('A'), c(1), h('B'), c(3)]);
        assert_eq!(after.restore(&a), None);
    }

    #[test]
    fn anchors_work_on_headings_too() {
        let l = sample();
        let a = l.anchor(150.0, 100.0).unwrap();
        assert_eq!(a.line, h('B'));
        assert_eq!(a.inside, 6.0);
    }

    #[test]
    fn headings_and_their_positions() {
        let l = sample();
        assert_eq!(l.headings(), vec![Heading('A'), Heading('B')]);
        assert_eq!(l.heading_position(Heading('B')), Some(3));
        assert_eq!(l.heading_position(Heading('Z')), None);
        assert_eq!(l.heading_of(5), Some(Heading('B')));
        assert_eq!(l.heading_of(2), Some(Heading('A')));
    }

    #[test]
    fn separators_sit_between_contacts_only() {
        // Lines: A, 1, 2, B, 3, 4, 5 (indices 0..=6).
        let l = sample();
        assert!(!l.separator_after(0, None), "under a heading");
        assert!(l.separator_after(1, None));
        assert!(!l.separator_after(2, None), "above a heading");
        assert!(l.separator_after(4, None));
        assert!(l.separator_after(5, None));
        assert!(!l.separator_after(6, None), "last line");
        assert!(!l.separator_after(7, None), "past the end");
        // The selected row and the one above it have none.
        assert!(!l.separator_after(4, Some(4)));
        assert!(!l.separator_after(4, Some(5)));
        assert!(l.separator_after(4, Some(6)));
        assert!(!l.separator_after(5, Some(6)));
    }

    #[test]
    fn the_pinned_heading_is_the_section_of_the_first_line_at_or_below_the_top() {
        // A 0..32, c1 32..88, c2 88..144, B 144..176, c3 176..232, c4 232..288, c5 288..344.
        let l = sample();
        // At the very top the heading A is in view itself.
        assert_eq!(l.pinned_heading(0.0, 100.0), None);
        // A is partly scrolled off: the first line at or below the top is c1, in A.
        assert_eq!(l.pinned_heading(10.0, 100.0), Some(Heading('A')));
        // Inside c1 and inside c2: the next line down is a contact of A.
        assert_eq!(l.pinned_heading(50.0, 100.0), Some(Heading('A')));
        // Inside c2, with B's heading next: B is in view, so nothing is pinned.
        assert_eq!(l.pinned_heading(100.0, 100.0), None);
        // Exactly at B.
        assert_eq!(l.pinned_heading(144.0, 100.0), None);
        // B scrolled off a little: its first contact is the first line below the top.
        assert_eq!(l.pinned_heading(150.0, 100.0), Some(Heading('B')));
        // Past the end the view is clamped (max offset 244): c5 is the first line at or below.
        assert_eq!(l.pinned_heading(10_000.0, 100.0), Some(Heading('B')));
        assert_eq!(Lines::new(vec![]).pinned_heading(0.0, 100.0), None);
    }

    #[test]
    fn typing_builds_a_word_until_a_pause() {
        let mut t = TypeAhead::default();
        let ms = Duration::from_millis;
        assert_eq!(t.push("a", ms(0)), "a");
        assert_eq!(t.push("n", ms(400)), "an");
        assert_eq!(t.push("n", ms(1400)), "ann");
        assert_eq!(t.push("b", ms(2401)), "b");
    }
}
