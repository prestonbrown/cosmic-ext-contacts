//! Fixed places for parts that come and go.
//!
//! The toolkit finds the state of a widget (keyboard focus, cursor, scroll position) by the widget's position among
//! its siblings. A part that is only sometimes there would move everything after it to another position, and a field
//! would lose the keyboard while someone types in it. So a part that is not shown leaves an empty place.

use std::hash::{DefaultHasher, Hash, Hasher};

use cosmic::Element;
use cosmic::iced::advanced::widget::{Operation, Tree, tree};
use cosmic::iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use cosmic::iced::widget::keyed;
use cosmic::iced::{Event, Length, Padding, Rectangle, Size, Vector};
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

/// `part` while `shown`, else an empty place of exactly its size: nothing is drawn there and it takes neither
/// the pointer nor the keyboard. What stands around it stays where it is.
pub fn reserve<'a, M: 'a>(part: impl Into<Element<'a, M>>, shown: bool) -> Element<'a, M> {
    Element::new(Reserve {
        part: part.into(),
        shown,
    })
}

struct Reserve<'a, M> {
    part: Element<'a, M>,
    shown: bool,
}

/// The part's own tag and state, so it is the same widget to the toolkit whether shown or not.
impl<M> Widget<M, cosmic::Theme, cosmic::Renderer> for Reserve<'_, M> {
    fn tag(&self) -> tree::Tag {
        self.part.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.part.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.part.as_widget().children()
    }

    fn diff(&mut self, tree: &mut Tree) {
        self.part.as_widget_mut().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.part.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &cosmic::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.part.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &cosmic::Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.shown {
            self.part
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &cosmic::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        if self.shown {
            self.part.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &cosmic::Renderer,
    ) -> mouse::Interaction {
        if !self.shown {
            return mouse::Interaction::None;
        }
        self.part
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut cosmic::Renderer,
        theme: &cosmic::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if self.shown {
            self.part
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &cosmic::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, cosmic::Theme, cosmic::Renderer>> {
        if !self.shown {
            return None;
        }
        self.part
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic::iced::advanced::layout::Limits;
    use cosmic::iced::advanced::renderer::Headless;
    use cosmic::iced::advanced::widget::tree::Tag;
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

    #[test]
    fn a_reserved_place_is_as_large_as_its_part_and_out_of_reach() {
        struct Count(usize);
        impl Operation for Count {
            fn focusable(
                &mut self,
                _id: Option<&cosmic::widget::Id>,
                _bounds: Rectangle,
                _state: &mut dyn cosmic::iced::advanced::widget::operation::Focusable,
            ) {
                self.0 += 1;
            }

            fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
                operate(self);
            }
        }
        let renderer = futures::executor::block_on(<cosmic::Renderer as Headless>::new(
            cosmic::font::default(),
            14.0.into(),
            Some("tiny-skia"),
        ))
        .expect("the software renderer needs no window");
        let measure = |shown: bool| {
            let mut view = reserve(field("Haxy"), shown);
            let mut tree = Tree::new(view.as_widget());
            tree.diff(view.as_widget_mut());
            let limits = Limits::new(Size::ZERO, Size::new(800.0, 600.0));
            let node = view.as_widget_mut().layout(&mut tree, &renderer, &limits);
            let mut count = Count(0);
            view.as_widget_mut()
                .operate(&mut tree, Layout::new(&node), &renderer, &mut count);
            (node.size(), count.0)
        };
        let (shown, hidden) = (measure(true), measure(false));
        assert_eq!(hidden.0, shown.0);
        assert!(hidden.0.height > 20.0);
        assert_eq!((shown.1, hidden.1), (1, 0));
    }
}
