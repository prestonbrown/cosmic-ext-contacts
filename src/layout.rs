//! How many panes fit: the three width layouts of the window. And where the card's rows sit: the card and its
//! edit form share one row grid, so a field keeps its place when Edit is pressed.

/// Width from which the sidebar, list and card sit side by side.
pub const WIDE_MIN: f32 = 960.0;
/// Width from which the list and card sit side by side.
pub const MEDIUM_MIN: f32 = 648.0;

// ---- pane widths

/// The sidebar's and the list's widths until the user drags a divider.
pub const SIDEBAR_W: f32 = 240.0;
pub const LIST_W: f32 = 300.0;
/// The narrowest and widest the sidebar and the list can be dragged.
pub const SIDEBAR_MIN: f32 = 180.0;
pub const SIDEBAR_MAX: f32 = 360.0;
/// The list holds the photo, a name and the letter strip.
pub const LIST_MIN: f32 = 240.0;
pub const LIST_MAX: f32 = 480.0;
/// The card never gets narrower than this.
pub const CARD_MIN: f32 = 360.0;
/// The width of a divider between two panes.
pub const DIVIDER_W: f32 = 7.0;
/// Room taken by the dividers and the focus rings of the panes.
pub const PANES_SLACK: f32 = 28.0;

/// Which divider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Divider {
    /// Between the sidebar and the list.
    Sidebar,
    /// Between the list and the card.
    List,
}

/// The widths the sidebar and the list get in a window `window` wide: the wanted widths, held between their
/// minimum and maximum, with room left for the card. The sidebar counts only in the wide layout.
pub fn pane_widths(layout: Layout, window: f32, sidebar: f32, list: f32) -> (f32, f32) {
    let sidebar_max = SIDEBAR_MAX.min(window - LIST_MIN - CARD_MIN - PANES_SLACK);
    let sidebar = sidebar.clamp(SIDEBAR_MIN, sidebar_max.max(SIDEBAR_MIN));
    let taken = if layout == Layout::Wide { sidebar } else { 0.0 };
    let list_max = LIST_MAX.min(window - taken - CARD_MIN - PANES_SLACK);
    let list = list.clamp(LIST_MIN, list_max.max(LIST_MIN));
    (sidebar, list)
}

/// The width a saved setting stands for: 0 means the default.
pub fn saved_width(saved: u32, default: f32) -> f32 {
    if saved == 0 { default } else { saved as f32 }
}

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

    #[test]
    fn widths_are_held_between_their_limits() {
        // Wide, 1200 px: limits apply to the wanted widths.
        assert_eq!(
            pane_widths(Layout::Wide, 1200.0, 100.0, 100.0),
            (180.0, 240.0)
        );
        assert_eq!(
            pane_widths(Layout::Wide, 1600.0, 500.0, 900.0),
            (360.0, 480.0)
        );
        assert_eq!(
            pane_widths(Layout::Wide, 1200.0, 240.0, 300.0),
            (240.0, 300.0)
        );
    }

    #[test]
    fn the_card_keeps_its_room_when_the_window_shrinks() {
        // 960 px wide: the sidebar may take at most 960 - 240 - 360 - 28 = 332.
        assert_eq!(pane_widths(Layout::Wide, 960.0, 360.0, 300.0).0, 332.0);
        // With the sidebar at 332, the list may take 960 - 332 - 360 - 28 = 240.
        assert_eq!(
            pane_widths(Layout::Wide, 960.0, 360.0, 480.0),
            (332.0, 240.0)
        );
        // A saved 300 / 480 pair in a 1000 px window: list max is 1000 - 300 - 360 - 28 = 312.
        assert_eq!(
            pane_widths(Layout::Wide, 1000.0, 300.0, 480.0),
            (300.0, 312.0)
        );
    }

    #[test]
    fn medium_ignores_the_sidebar_and_narrow_edge_never_breaks() {
        // Medium at its smallest, 648: the list may take 648 - 360 - 28 = 260.
        assert_eq!(pane_widths(Layout::Medium, 648.0, 240.0, 480.0).1, 260.0);
        assert_eq!(pane_widths(Layout::Medium, 800.0, 240.0, 480.0).1, 412.0);
        // Narrow windows still give sane numbers: the minimums.
        let (s, l) = pane_widths(Layout::Narrow, 400.0, 360.0, 480.0);
        assert_eq!((s, l), (180.0, 240.0));
    }

    #[test]
    fn a_saved_zero_is_the_default() {
        assert_eq!(saved_width(0, 300.0), 300.0);
        assert_eq!(saved_width(412, 300.0), 412.0);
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
