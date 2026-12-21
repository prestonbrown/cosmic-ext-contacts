//! How many panes fit: the three width layouts of the window. And where the card's rows sit: the card and its
//! edit form share one row grid, so a field keeps its place when Edit is pressed.

/// Width from which the sidebar, list and card sit side by side.
pub const WIDE_MIN: f32 = 960.0;
/// Width from which the list and card sit side by side.
pub const MEDIUM_MIN: f32 = 648.0;

// ---- the row grid shared by the card and the edit form

/// The width of the column of labels (captions and label menus).
pub const LABEL_W: f32 = 120.0;
/// The same in the narrow layout.
pub const LABEL_W_NARROW: f32 = 92.0;
/// The width of one cell of the gutter after the values (copy button, star, remove button).
pub const CELL_W: f32 = 36.0;
pub const CELL_W_NARROW: f32 = 32.0;
/// The height of one line of a field: an input, a menu button or an icon button, with their padding.
pub const ROW_H: f32 = 40.0;
/// The space between the lines of one field (the inputs of an address).
pub const LINE_GAP: f32 = 4.0;
/// The space between two fields.
pub const FIELD_GAP: f32 = 8.0;
/// The width of the picture column of the header, and its height: the picture and the buttons under it.
pub const PHOTO_COL_W: f32 = 136.0;
pub const HEADER_H: f32 = 160.0;
/// The height of the notes box.
pub const NOTES_H: f32 = 120.0;

pub fn label_w(narrow: bool) -> f32 {
    if narrow { LABEL_W_NARROW } else { LABEL_W }
}

pub fn cell_w(narrow: bool) -> f32 {
    if narrow { CELL_W_NARROW } else { CELL_W }
}

/// What a field takes up on the card and in the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// One line: a single input, a menu and an input, a date.
    Line,
    /// An address: street, second street line, an optional PO box, city, region and postal code, country.
    Address { po_box: bool },
    /// The notes box.
    Notes,
}

/// The number of input lines of a slot.
pub fn lines(slot: Slot) -> usize {
    match slot {
        Slot::Line => 1,
        Slot::Address { po_box } => 5 + usize::from(po_box),
        Slot::Notes => 1,
    }
}

/// The height of a slot: the same on the card and in the form, whichever shows more.
pub fn slot_height(slot: Slot) -> f32 {
    match slot {
        Slot::Notes => NOTES_H,
        _ => {
            let n = lines(slot) as f32;
            n * ROW_H + (n - 1.0) * LINE_GAP
        }
    }
}

/// The y of the top of each slot below `start`, with the gap between fields.
pub fn tops(slots: &[Slot], start: f32) -> Vec<f32> {
    let mut y = start;
    slots
        .iter()
        .map(|s| {
            let top = y;
            y += slot_height(*s) + FIELD_GAP;
            top
        })
        .collect()
}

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

    #[test]
    fn a_slot_is_as_tall_as_its_lines() {
        // One line is 40; an address is five lines (40 each, 4 between) and a PO box adds one.
        assert_eq!(slot_height(Slot::Line), 40.0);
        assert_eq!(slot_height(Slot::Address { po_box: false }), 216.0);
        assert_eq!(slot_height(Slot::Address { po_box: true }), 260.0);
        assert_eq!(slot_height(Slot::Notes), 120.0);
    }

    #[test]
    fn field_tops_add_each_slot_and_the_gap() {
        let slots = [
            Slot::Line,
            Slot::Line,
            Slot::Address { po_box: false },
            Slot::Line,
            Slot::Notes,
        ];
        // 100, +40+8, +40+8, +216+8, +40+8
        assert_eq!(tops(&slots, 100.0), vec![100.0, 148.0, 196.0, 420.0, 468.0]);
        assert_eq!(tops(&[], 100.0), Vec::<f32>::new());
    }

    #[test]
    fn the_label_column_and_gutter_are_narrower_in_a_narrow_window() {
        assert_eq!(label_w(false), 120.0);
        assert_eq!(label_w(true), 92.0);
        assert_eq!(cell_w(false), 36.0);
        assert_eq!(cell_w(true), 32.0);
    }
}
