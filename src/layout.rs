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
}
