//! How many panes fit: the three width layouts of the window.

/// Width from which the sidebar, list and card sit side by side.
pub const WIDE_MIN: f32 = 960.0;
/// Width from which the list and card sit side by side.
pub const MEDIUM_MIN: f32 = 648.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Sidebar, list and card.
    Wide,
    /// List and card; the sidebar opens over the list.
    Medium,
    /// One of list and card at a time; the sidebar opens over the window.
    Narrow,
}

impl Layout {
    pub fn for_width(width: f32) -> Layout {
        if width >= WIDE_MIN {
            Layout::Wide
        } else if width >= MEDIUM_MIN {
            Layout::Medium
        } else {
            Layout::Narrow
        }
    }
}

/// Width of the letter strip at the right edge of the list.
pub const STRIP_W: f32 = 20.0;
/// Height of the line between two rows; it is part of the row's height.
pub const SEPARATOR_H: f32 = 1.0;

/// Height of one slot of the letter strip at its smallest.
pub const STRIP_SLOT_MIN: f32 = 16.0;

/// What the letter strip shows in one of its equal slots, top to bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripSlot {
    /// The strip entry with this index.
    Letter(usize),
    /// A gap standing for the entries left out.
    Dot,
}

/// The slots of a strip of `entries` entries in a column `height` tall. All entries when each can have a slot of
/// at least `STRIP_SLOT_MIN`; otherwise an odd number of slots, letters spread evenly from the first entry to the
/// last with a dot between each two.
pub fn strip_slots(entries: usize, height: f32) -> Vec<StripSlot> {
    if entries == 0 {
        return Vec::new();
    }
    let fit = (height / STRIP_SLOT_MIN).max(0.0) as usize;
    if fit >= entries || entries <= 2 {
        return (0..entries).map(StripSlot::Letter).collect();
    }
    let letters = fit.div_ceil(2).clamp(2, entries);
    let mut out = Vec::with_capacity(letters * 2 - 1);
    for i in 0..letters {
        if i > 0 {
            out.push(StripSlot::Dot);
        }
        // Rounded: index = i * (entries - 1) / (letters - 1).
        let span = entries - 1;
        let denom = letters - 1;
        out.push(StripSlot::Letter((i * span * 2 + denom) / (denom * 2)));
    }
    out
}

/// The pane a narrow window shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pane {
    #[default]
    List,
    Card,
}

/// Where the arrow keys act.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Zone {
    Sidebar,
    #[default]
    List,
    Card,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_pick_the_layout_at_the_documented_edges() {
        assert_eq!(Layout::for_width(1080.0), Layout::Wide);
        assert_eq!(Layout::for_width(960.0), Layout::Wide);
        assert_eq!(Layout::for_width(959.5), Layout::Medium);
        assert_eq!(Layout::for_width(800.0), Layout::Medium);
        assert_eq!(Layout::for_width(648.0), Layout::Medium);
        assert_eq!(Layout::for_width(647.9), Layout::Narrow);
        assert_eq!(Layout::for_width(400.0), Layout::Narrow);
        assert_eq!(Layout::for_width(360.0), Layout::Narrow);
    }

    use StripSlot::{Dot, Letter};

    #[test]
    fn a_tall_strip_shows_every_entry() {
        // 28 entries need 28 * 16 = 448.
        assert_eq!(
            strip_slots(28, 448.0),
            (0..28).map(Letter).collect::<Vec<_>>()
        );
        assert_eq!(strip_slots(28, 900.0).len(), 28);
    }

    #[test]
    fn a_short_strip_keeps_the_ends_and_puts_dots_between() {
        // 447 px fits 27 slots: 14 letters, 13 dots.
        let s = strip_slots(28, 447.0);
        assert_eq!(s.len(), 27);
        assert_eq!((s[0], s[26]), (Letter(0), Letter(27)));
        assert!(s.iter().skip(1).step_by(2).all(|x| *x == Dot));
        // 160 px fits 10 slots: odd count 9 = 5 letters at 0, 7, 14 (13.5 rounds up), 20 (20.25), 27.
        assert_eq!(
            strip_slots(28, 160.0),
            vec![
                Letter(0),
                Dot,
                Letter(7),
                Dot,
                Letter(14),
                Dot,
                Letter(20),
                Dot,
                Letter(27)
            ]
        );
        // 64 px fits 4 slots: 3 slots.
        assert_eq!(strip_slots(28, 64.0), vec![Letter(0), Dot, Letter(27)]);
    }

    #[test]
    fn a_tiny_strip_still_has_its_first_and_last_entry() {
        assert_eq!(strip_slots(28, 10.0), vec![Letter(0), Dot, Letter(27)]);
        assert_eq!(strip_slots(28, 0.0), vec![Letter(0), Dot, Letter(27)]);
        assert_eq!(strip_slots(1, 5.0), vec![Letter(0)]);
        assert_eq!(strip_slots(0, 500.0), vec![]);
    }
}
