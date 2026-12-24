//! Fixed places for parts that come and go.
//!
//! The toolkit finds the state of a widget (keyboard focus, cursor, scroll position) by the widget's position among
//! its siblings. A part that is only sometimes there would move everything after it to another position, and a field
//! would lose the keyboard while someone types in it. So a part that is not shown leaves an empty place.

use std::hash::{DefaultHasher, Hash, Hasher};

use cosmic::Element;
use cosmic::iced::widget::keyed;
use cosmic::iced::{Length, Padding};
use cosmic::widget::{self, Column, Row, container};

/// `body` under the parts of `above`, each followed by `gap`. A part that is `None` takes no room and keeps its
/// place; pass the same number of parts every time.
pub fn under<'a, M: 'a, const N: usize>(
    above: [Option<Element<'a, M>>; N],
    gap: f32,
    body: impl Into<Element<'a, M>>,
) -> Column<'a, M, cosmic::Theme> {
    let mut col = widget::column::with_capacity(N + 1).width(Length::Fill);
    for part in above {
        // An element with a fixed size of zero would be left out of the column, and its place with it.
        col = col.push(match part {
            Some(p) => container(p).padding(Padding::ZERO.bottom(gap)).into(),
            None => Element::from(widget::space::horizontal()),
        });
    }
    col.push(body)
}

/// `cells` side by side. A cell that is `None` takes no room and keeps its place.
pub fn beside<'a, M: 'a, const N: usize>(
    cells: [Option<Element<'a, M>>; N],
) -> Row<'a, M, cosmic::Theme> {
    let mut row = widget::row::with_capacity(N).height(Length::Fill);
    for cell in cells {
        row = row.push(cell.unwrap_or_else(|| widget::space::vertical().into()));
    }
    row
}

/// `parts` under each other, `gap` apart. Each is known by its name, so the others keep their state when one of them
/// goes away. All parts must be the same kind of widget: one that takes over another's place is not checked
/// against its state, and a different kind would panic.
pub fn named<'a, M: 'a>(parts: Vec<(&str, Element<'a, M>)>, gap: f32) -> Element<'a, M> {
    keyed::Column::with_children(parts.into_iter().map(|(name, part)| {
        let mut h = DefaultHasher::new();
        name.hash(&mut h);
        (h.finish(), part)
    }))
    .spacing(gap)
    .width(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::iced::Size;
    use cosmic::iced::advanced::layout::Limits;
    use cosmic::iced::advanced::renderer::Headless;
    use cosmic::iced::advanced::widget::{Tree, tree::Tag};
    use cosmic::widget::text_input::{State, cursor};

    type El = Element<'static, ()>;

    fn field(value: &'static str) -> El {
        widget::text_input("", value).on_input(|_| ()).into()
    }

    fn bar() -> El {
        container(widget::row::with_capacity(1).push(widget::button::standard("Close"))).into()
    }

    /// The text fields of a view from top to bottom.
    fn fields(tree: &mut Tree) -> Vec<&mut State> {
        if tree.tag == Tag::of::<State>() {
            return vec![tree.state.downcast_mut::<State>()];
        }
        tree.children.iter_mut().flat_map(fields).collect()
    }

    /// Puts the keyboard into field `field` of the first view with the cursor after two letters, shows the other
    /// views one after the other, and checks field `then` after each.
    fn stays(views: Vec<(El, usize)>) {
        let renderer = futures::executor::block_on(<cosmic::Renderer as Headless>::new(
            cosmic::font::default(),
            14.0.into(),
            Some("tiny-skia"),
        ))
        .expect("the software renderer needs no window");
        // A field learns the length of its text when it is laid out.
        let draw = |tree: &mut Tree, view: &mut El| {
            tree.diff(view.as_widget_mut());
            let limits = Limits::new(Size::ZERO, Size::new(800.0, 600.0));
            view.as_widget_mut().layout(tree, &renderer, &limits);
        };
        let mut views = views.into_iter();
        let (mut first, n) = views.next().unwrap();
        let mut tree = Tree::new(first.as_widget());
        draw(&mut tree, &mut first);
        let mut all = fields(&mut tree);
        all[n].focus();
        all[n].move_cursor_to(2);
        for (step, (mut view, n)) in views.enumerate() {
            draw(&mut tree, &mut view);
            for (i, f) in fields(&mut tree).into_iter().enumerate() {
                assert_eq!(f.is_focused(), i == n, "view {step}, field {i}: the focus");
                if i == n {
                    let at = f
                        .cursor()
                        .state(&cosmic::widget::text_input::Value::new("Haxy"));
                    assert_eq!(at, cursor::State::Index(2), "view {step}: the cursor");
                }
            }
        }
    }

    fn form() -> El {
        widget::column::with_capacity(2)
            .push(field("Ann"))
            .push(field("Haxy"))
            .into()
    }

    #[test]
    fn a_field_keeps_the_keyboard_while_parts_above_it_come_and_go() {
        let view = |a: bool, b: bool| {
            let above = [a.then(bar), b.then(bar)];
            (under(above, 8.0, form()).into(), 1)
        };
        stays(vec![
            view(false, false),
            view(true, false),
            view(true, true),
            view(false, true),
            view(false, false),
        ]);
    }

    #[test]
    fn a_field_keeps_the_keyboard_while_cells_before_it_come_and_go() {
        let view = |a: bool, b: bool| {
            let cells = [a.then(bar), b.then(bar), Some(form())];
            (beside(cells).into(), 1)
        };
        stays(vec![
            view(true, true),
            view(false, true),
            view(false, false),
            view(true, false),
        ]);
    }

    #[test]
    fn a_named_part_keeps_the_keyboard_when_another_goes_away() {
        let part = |n: &'static str| (n, field("Haxy"));
        stays(vec![
            (named(vec![part("a"), part("b"), part("c")], 4.0), 1),
            (named(vec![part("b"), part("c")], 4.0), 0),
            (named(vec![part("b")], 4.0), 0),
            (named(vec![part("a"), part("b")], 4.0), 1),
        ]);
    }
}
