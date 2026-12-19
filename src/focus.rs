//! Keeping the focused control of the card in view.

use cosmic::iced::advanced::widget::{Id, Operation, operation};
use cosmic::iced::{Rectangle, Vector};

/// Space kept between the focused control and the edge of the view.
const MARGIN: f32 = 16.0;

/// How far to scroll (positive is down) so that a control at `top` (from the top of the content), `height` tall,
/// lies inside a view of `view_h` scrolled to `offset`. `None` when it is already inside.
pub fn scroll_delta(top: f32, height: f32, offset: f32, view_h: f32) -> Option<f32> {
    if top < offset {
        Some(top - MARGIN - offset)
    } else if top + height > offset + view_h {
        Some(top + height + MARGIN - offset - view_h)
    } else {
        None
    }
}

/// Distance an arrow key moves the card.
const LINE: f32 = 48.0;

/// A key that moves the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKey {
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}

/// How the card moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CardMove {
    /// By this much; positive is down.
    By(f32),
    /// To this offset from the top; larger than the content means the bottom.
    To(f32),
}

/// What a key does to a card in a view `view_h` tall. A page keeps one line of the old view.
pub fn card_move(key: CardKey, view_h: f32) -> CardMove {
    let page = (view_h - LINE).max(LINE);
    match key {
        CardKey::Up => CardMove::By(-LINE),
        CardKey::Down => CardMove::By(LINE),
        CardKey::PageUp => CardMove::By(-page),
        CardKey::PageDown => CardMove::By(page),
        CardKey::Home => CardMove::To(0.0),
        CardKey::End => CardMove::To(f32::MAX),
    }
}

/// Finds the focused control inside the scrollable `target` and works out how far that scrollable must move.
pub struct FocusInView {
    target: Id,
    focused: Option<Rectangle>,
    view: Option<(Rectangle, Rectangle, Vector)>,
}

impl FocusInView {
    pub fn new(target: Id) -> Self {
        Self {
            target,
            focused: None,
            view: None,
        }
    }
}

impl Operation<Option<f32>> for FocusInView {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Option<f32>>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn operation::Scrollable,
    ) {
        if id == Some(&self.target) {
            self.view = Some((bounds, content_bounds, translation));
        }
    }

    fn focusable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        state: &mut dyn operation::Focusable,
    ) {
        // Only controls drawn after the target scrollable are inside it.
        if self.view.is_some() && state.is_focused() {
            self.focused = Some(bounds);
        }
    }

    fn finish(&self) -> operation::Outcome<Option<f32>> {
        let (Some(f), Some((view, content, t))) = (self.focused, self.view) else {
            return operation::Outcome::Some(None);
        };
        // Bounds of what is inside a scrollable are reported where the content is drawn now, that is, moved up by
        // the scroll offset; adding it back gives the position within the content.
        let top = f.y - content.y + t.y;
        operation::Outcome::Some(scroll_delta(top, f.height, t.y, view.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_the_card_by_a_line_a_page_or_to_an_end() {
        assert_eq!(card_move(CardKey::Down, 600.0), CardMove::By(48.0));
        assert_eq!(card_move(CardKey::Up, 600.0), CardMove::By(-48.0));
        assert_eq!(card_move(CardKey::PageDown, 600.0), CardMove::By(552.0));
        assert_eq!(card_move(CardKey::PageUp, 600.0), CardMove::By(-552.0));
        assert_eq!(card_move(CardKey::PageDown, 60.0), CardMove::By(48.0));
        assert_eq!(card_move(CardKey::Home, 600.0), CardMove::To(0.0));
        assert_eq!(card_move(CardKey::End, 600.0), CardMove::To(f32::MAX));
    }

    #[test]
    fn a_control_inside_the_view_does_not_scroll() {
        assert_eq!(scroll_delta(100.0, 30.0, 50.0, 400.0), None);
        assert_eq!(scroll_delta(50.0, 30.0, 50.0, 400.0), None);
        assert_eq!(scroll_delta(420.0, 30.0, 50.0, 400.0), None);
    }

    #[test]
    fn a_control_below_the_view_scrolls_down_to_just_inside() {
        // Bottom at 800, view ends at 450: 350 plus the 16 margin.
        assert_eq!(scroll_delta(770.0, 30.0, 50.0, 400.0), Some(366.0));
    }

    #[test]
    fn a_control_above_the_view_scrolls_up_to_just_inside() {
        // Top at 20, view starts at 100: 80 plus the margin, upward.
        assert_eq!(scroll_delta(20.0, 30.0, 100.0, 400.0), Some(-96.0));
        // Near the very top the view stops at 0 by itself; the delta is still negative.
        assert_eq!(scroll_delta(0.0, 30.0, 10.0, 400.0), Some(-26.0));
    }
}
