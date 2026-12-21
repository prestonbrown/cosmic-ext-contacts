//! The row that every field of the card and of the edit form is built from: a label column, the value, and a
//! gutter of two cells for buttons. The card leaves the gutter empty (but for the copy button) so the form's
//! buttons take no room from the values.

use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, container, row, text};
use cosmic::{Element, theme};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::app::Message;
use crate::layout::{self, ROW_H, Slot};

/// Whether the pane is drawn for the narrow layout. Set once per drawing of the card or the form, before any
/// widget is built.
static NARROW: AtomicBool = AtomicBool::new(false);

pub fn set_narrow(on: bool) {
    NARROW.store(on, Ordering::Relaxed);
}

pub fn narrow() -> bool {
    NARROW.load(Ordering::Relaxed)
}

pub fn label_w() -> f32 {
    layout::label_w(narrow())
}

pub fn cell_w() -> f32 {
    layout::cell_w(narrow())
}

/// The space above a line of text so that it sits at the middle of the first input line of its field.
const TEXT_TOP: f32 = 7.0;
/// The same for the notes, whose box has a border and padding of its own.
const NOTES_TOP: f32 = 12.0;

/// A caption in the label column. It starts where the text of a label menu starts.
pub fn caption<'a>(label: String) -> Element<'a, Message> {
    let sp = theme::spacing();
    container(text::body(label))
        .padding([0, sp.space_xs])
        .width(Length::Fixed(label_w()))
        .into()
}

/// A text value of a multi-line slot, at the height of the first line.
pub fn top_text<'a>(value: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(value)
        .padding(cosmic::iced::Padding::ZERO.top(TEXT_TOP))
        .into()
}

/// The text of the notes, at the height of the first line of the notes box.
pub fn notes_text<'a>(value: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(value)
        .padding(cosmic::iced::Padding::ZERO.top(NOTES_TOP))
        .into()
}

/// A cell of the gutter, `slot` tall, holding `b` on its first line.
fn cell<'a>(b: Option<Element<'a, Message>>, slot: Slot) -> Element<'a, Message> {
    let w = Length::Fixed(cell_w());
    let first_line: Element<'a, Message> = match b {
        Some(b) => container(b)
            .center_x(w)
            .center_y(Length::Fixed(ROW_H))
            .into(),
        None => widget::space::horizontal().width(w).into(),
    };
    container(first_line)
        .width(w)
        .height(Length::Fixed(layout::slot_height(slot)))
        .into()
}

/// One field: `label` in the label column, `value` filling the rest, and up to two gutter cells.
pub fn field<'a>(
    slot: Slot,
    label: Element<'a, Message>,
    value: Element<'a, Message>,
    first: Option<Element<'a, Message>>,
    second: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let line = matches!(slot, Slot::Line);
    let label: Element<'a, Message> = if line {
        label
    } else {
        container(label)
            .height(ROW_H)
            .align_y(Alignment::Center)
            .into()
    };
    row::with_capacity(4)
        .spacing(sp.space_xs)
        .align_y(if line {
            Alignment::Center
        } else {
            Alignment::Start
        })
        .push(label)
        .push(container(value).width(Length::Fill))
        .push(cell(first, slot))
        .push(cell(second, slot))
        .into()
}

/// The header of the card and of the form: the picture column, and `right` beside it.
pub fn header<'a>(
    picture: Element<'a, Message>,
    right: Element<'a, Message>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    row::with_capacity(2)
        .spacing(sp.space_s)
        .push(
            container(picture)
                .width(Length::Fixed(layout::PHOTO_COL_W))
                .height(Length::Fixed(layout::HEADER_H)),
        )
        .push(container(right).width(Length::Fill))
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
    if let Some(t) = title {
        bar = bar.push(text::title4(t));
    }
    bar = bar.push(widget::space::horizontal().width(Length::Fill));
    for b in buttons {
        bar = bar.push(b);
    }
    widget::column::with_capacity(2)
        .push(container(bar).padding([sp.space_xs, sp.space_m]))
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
