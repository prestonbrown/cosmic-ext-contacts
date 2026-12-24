//! The tile that every field of the card and of the edit form is built from: a small label on top, the value
//! under it, and two cells at the right edge for buttons. The card puts its copy and action buttons there; the
//! form puts the star and the remove button, so nothing shifts when Edit is pressed.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, container, row, text};
use cosmic::{Element, theme};

use crate::app::Message;
use crate::layout::{self, LABEL_H, Slot};

/// The space above a line of text so that it sits at the middle of the first input line of its field.
const TEXT_TOP: f32 = 7.0;

/// The side of a radio mark, and of the dot inside a chosen one.
const MARK: f32 = 16.0;
const DOT: f32 = 8.0;

/// One of a few choices, as a radio row. It is a button, so that Tab reaches it.
pub fn radio<'a>(label: String, chosen: bool, on: Message) -> Element<'a, Message> {
    let sp = theme::spacing();
    let dot = container(widget::space::horizontal())
        .width(Length::Fixed(DOT))
        .height(Length::Fixed(DOT))
        .class(theme::Container::custom(move |t| {
            let c = t.cosmic();
            cosmic::iced::widget::container::Style {
                background: chosen.then(|| cosmic::iced::Color::from(c.accent.base).into()),
                border: cosmic::iced::Border {
                    radius: (DOT / 2.0).into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }));
    let mark = container(dot)
        .center(Length::Fixed(MARK))
        .class(theme::Container::custom(move |t| {
            let c = t.cosmic();
            cosmic::iced::widget::container::Style {
                border: cosmic::iced::Border {
                    radius: (MARK / 2.0).into(),
                    width: 2.0,
                    color: if chosen {
                        c.accent.base.into()
                    } else {
                        c.palette.neutral_7.into()
                    },
                },
                ..Default::default()
            }
        }));
    widget::button::custom(
        widget::row::with_capacity(2)
            .spacing(sp.space_xs)
            .align_y(Alignment::Center)
            .push(mark)
            .push(text::body(label)),
    )
    .padding([sp.space_xxs, sp.space_xs])
    .class(theme::Button::ListItem([8.0; 4]))
    .on_press(on)
    .into()
}

/// The small label at the top of a tile.
pub fn caption<'a>(label: String) -> Element<'a, Message> {
    container(text::caption(label))
        .height(Length::Fixed(LABEL_H))
        .align_y(Alignment::Center)
        .into()
}

/// A text value on the card, at the height of the first line of an input.
pub fn top_text<'a>(value: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(value)
        .padding(cosmic::iced::Padding::ZERO.top(TEXT_TOP))
        .into()
}

/// The text of the notes, at the height of the first line of the notes box, whose padding is its own.
pub fn notes_text<'a>(value: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(value)
        .padding(cosmic::iced::Padding::ZERO.top(TEXT_TOP + 5.0))
        .into()
}

/// A cell at the right edge, as tall as the content of the tile, holding `b` at its middle.
fn cell<'a>(b: Option<Element<'a, Message>>, slot: Slot) -> Element<'a, Message> {
    let w = Length::Fixed(layout::CELL_W);
    let h = Length::Fixed(layout::content_height(slot));
    match b {
        Some(b) => container(b).center_x(w).center_y(h).into(),
        None => widget::space::horizontal().width(w).height(h).into(),
    }
}

fn tile_style(t: &cosmic::Theme) -> cosmic::iced::widget::container::Style {
    let c = t.cosmic();
    cosmic::iced::widget::container::Style {
        background: Some(cosmic::iced::Background::Color(
            c.background(false).component.base.into(),
        )),
        text_color: Some(c.background(false).component.on.into()),
        border: cosmic::iced::Border {
            radius: c.corner_radii.radius_m.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// One field as a tile: `label` on top, `value` under it, and up to two cells at the right edge.
pub fn field<'a>(
    slot: Slot,
    label: Element<'a, Message>,
    value: Element<'a, Message>,
    first: Option<Element<'a, Message>>,
    second: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let body = widget::column::with_capacity(2)
        .width(Length::Fill)
        .push(label)
        .push(value);
    container(
        row::with_capacity(3)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Start)
            .push(body)
            .push(cell(first, slot))
            .push(cell(second, slot)),
    )
    .padding([layout::TILE_PAD_V, layout::TILE_PAD_H])
    .width(Length::Fill)
    .class(theme::Container::custom(tile_style))
    .into()
}

/// The header of the card and of the form: the picture centered, and `below` under it, in a box as tall as
/// the form's header.
pub fn header<'a>(
    picture: Element<'a, Message>,
    below: Element<'a, Message>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    container(
        widget::column::with_capacity(2)
            .spacing(sp.space_xs)
            .align_x(Alignment::Center)
            .width(Length::Fill)
            .push(picture)
            .push(below),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::HEADER_H))
    .into()
}

/// The bar above the scrolling part: `title` at the left and `buttons` at the right.
pub fn pane<'a>(
    title: Option<String>,
    buttons: Vec<Element<'a, Message>>,
    body: Element<'a, Message>,
    scroll_id: widget::Id,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut bar = row::with_capacity(4)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center);
    // The title takes what the buttons leave, so a narrow window cuts the title and never a button.
    bar = bar.push(match title {
        Some(t) => Element::from(crate::view::one_line(text::title4(t)).width(Length::Fill)),
        None => widget::space::horizontal().width(Length::Fill).into(),
    });
    for b in buttons {
        bar = bar.push(b);
    }
    widget::column::with_capacity(2)
        .push(container(bar).padding([sp.space_xs, sp.space_s]))
        .push(
            widget::scrollable(container(body).padding([
                sp.space_xs,
                sp.space_m,
                sp.space_m,
                sp.space_m,
            ]))
            .id(scroll_id)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
