//! How many panes fit: the three width layouts of the window. And where the card's rows sit: the card and its
//! edit form share one row grid, so a field keeps its place when Edit is pressed.

/// Width from which the sidebar, list and card sit side by side.
pub const WIDE_MIN: f32 = 960.0;
/// Width from which the list and card sit side by side.
pub const MEDIUM_MIN: f32 = 648.0;

// ---- the tile grid shared by the card and the edit form

/// The space above and below the content of a tile, and at its sides.
pub const TILE_PAD_V: f32 = 8.0;
pub const TILE_PAD_H: f32 = 14.0;
/// The height of the small label at the top of a tile: a caption on the card, the label menu in the form.
pub const LABEL_H: f32 = 22.0;
/// The height of one line of a value: an input, a menu button or a line of text.
pub const VALUE_H: f32 = 40.0;
/// The space between the lines of one value (the inputs of an address).
pub const LINE_GAP: f32 = 4.0;
/// The space between two tiles.
pub const TILE_GAP: f32 = 8.0;
/// The width of one cell at the right edge of a tile (copy, action, star, remove).
pub const CELL_W: f32 = 36.0;
/// The height of the notes box.
pub const NOTES_H: f32 = 120.0;
/// The height of the header: the picture, then the name (card) or the name inputs (form). The form's is the
/// taller, so the card centers its name and buttons in the room left under the picture.
pub const HEADER_H: f32 = 272.0;
/// The widest the name inputs of the header grow.
pub const NAME_INPUTS_W: f32 = 420.0;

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

/// The height of what a tile holds: its label and its value.
pub fn content_height(slot: Slot) -> f32 {
    match slot {
        Slot::Notes => LABEL_H + NOTES_H,
        _ => {
            let n = lines(slot) as f32;
            LABEL_H + n * VALUE_H + (n - 1.0) * LINE_GAP
        }
    }
}

/// The height of a tile: the same on the card and in the form.
pub fn tile_height(slot: Slot) -> f32 {
    content_height(slot) + 2.0 * TILE_PAD_V
}

/// The y of the top of each tile below `start`, with the gap between tiles.
pub fn tops(slots: &[Slot], start: f32) -> Vec<f32> {
    let mut y = start;
    slots
        .iter()
        .map(|s| {
            let top = y;
            y += tile_height(*s) + TILE_GAP;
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
    fn a_tile_is_its_label_and_its_lines_with_padding() {
        // Label 22, one line 40, padding 8 above and below.
        assert_eq!(tile_height(Slot::Line), 78.0);
        // Five lines of 40 with 4 between them: 216; a PO box adds 44.
        assert_eq!(
            tile_height(Slot::Address { po_box: false }),
            22.0 + 216.0 + 16.0
        );
        assert_eq!(
            tile_height(Slot::Address { po_box: true }),
            22.0 + 260.0 + 16.0
        );
        assert_eq!(tile_height(Slot::Notes), 22.0 + 120.0 + 16.0);
        assert_eq!(content_height(Slot::Line), 62.0);
    }

    #[test]
    fn tile_tops_add_each_tile_and_the_gap() {
        let slots = [
            Slot::Line,
            Slot::Line,
            Slot::Address { po_box: false },
            Slot::Line,
            Slot::Notes,
        ];
        // 100, +78+8, +78+8, +254+8, +78+8
        assert_eq!(tops(&slots, 100.0), vec![100.0, 186.0, 272.0, 534.0, 620.0]);
        assert_eq!(tops(&[], 100.0), Vec::<f32>::new());
    }
}
