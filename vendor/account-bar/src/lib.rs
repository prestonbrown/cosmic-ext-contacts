//! How an online account that is not working is shown: a bar filled with the theme's warning color, and a
//! mark in the same color. The words come from the app.
//!
//! [`slots`] gives such a part a fixed place, so that the view below it keeps its state.

pub mod slots;

use cosmic::iced::{Alignment, Background, Border, Color, Length};
use cosmic::widget::{self, button, column, container, icon, row, text};
use cosmic::{Element, Theme, theme};

/// What a bar says and offers.
pub struct Bar<Message> {
    /// What is wrong. The first thing read.
    pub message: String,
    /// What happens next, in smaller type.
    pub hint: Option<String>,
    /// The button that does something about it: label and message.
    pub action: Option<(String, Message)>,
    /// The button that hides the bar.
    pub close: Option<(String, Message)>,
}

impl<Message: Clone + 'static> Bar<Message> {
    /// The bar across the full width. A narrow one has its buttons under the text.
    pub fn view<'a>(self, narrow: bool) -> Element<'a, Message> {
        let sp = theme::spacing();
        let mut words = column::with_capacity(2)
            .spacing(sp.space_xxxs)
            .width(Length::Fill)
            .push(text::heading(self.message));
        if let Some(hint) = self.hint {
            words = words.push(text::body(hint));
        }
        let mut buttons = row::with_capacity(2).spacing(sp.space_xs);
        let any = self.action.is_some() || self.close.is_some();
        if let Some((label, message)) = self.action {
            buttons = buttons.push(filled(label, message));
        }
        if let Some((label, message)) = self.close {
            buttons = buttons.push(outlined(label, message));
        }
        let head = row::with_capacity(3)
            .spacing(sp.space_s)
            .align_y(Alignment::Center)
            .push(icon::from_name("dialog-warning-symbolic").size(24));
        let content: Element<'a, Message> = if narrow && any {
            column::with_capacity(2)
                .spacing(sp.space_xs)
                .push(head.push(words))
                .push(buttons)
                .into()
        } else if any {
            head.push(words).push(buttons).into()
        } else {
            head.push(words).into()
        };
        widget::container(content)
            .padding([sp.space_xs, sp.space_s])
            .width(Length::Fill)
            .class(theme::Container::custom(fill))
            .into()
    }
}

/// The warning mark beside the name of what is not working.
pub fn mark<'a, Message: 'a>(size: u16) -> Element<'a, Message> {
    mark_with("dialog-warning-symbolic", size)
}

/// The same color for another icon, for a mark that also says what kind of fault it is.
pub fn mark_with<'a, Message: 'a>(name: &str, size: u16) -> Element<'a, Message> {
    widget::icon::icon(icon::from_name(name.to_string()).size(size).into())
        .size(size)
        .class(theme::Svg::custom(|t| cosmic::iced::widget::svg::Style {
            color: Some(t.cosmic().warning_color().into()),
        }))
        .into()
}

fn fill(t: &Theme) -> container::Style {
    let c = t.cosmic();
    container::Style {
        icon_color: Some(c.warning.on.into()),
        text_color: Some(c.warning.on.into()),
        background: Some(Background::Color(c.warning_color().into())),
        border: Border {
            radius: c.corner_radii.radius_s.into(),
            ..Border::default()
        },
        ..container::Style::default()
    }
}

/// The main button: the bar's colors the other way round.
fn filled<'a, Message: Clone + 'static>(label: String, message: Message) -> Element<'a, Message> {
    colored(label, message, |t, state| {
        let c = t.cosmic();
        let mut back: Color = c.warning.on.into();
        back.a = match state {
            State::Idle => 1.0,
            State::Hovered => 0.85,
            State::Pressed => 0.7,
        };
        (Some(back), c.warning_color().into())
    })
}

/// The second button: an outline in the bar's text color.
fn outlined<'a, Message: Clone + 'static>(label: String, message: Message) -> Element<'a, Message> {
    colored(label, message, |t, state| {
        let c = t.cosmic();
        let back = match state {
            State::Idle => None,
            State::Hovered => Some(c.warning.hover.into()),
            State::Pressed => Some(c.warning.pressed.into()),
        };
        (back, c.warning.on.into())
    })
}

#[derive(Clone, Copy)]
enum State {
    Idle,
    Hovered,
    Pressed,
}

/// Background and text of a button on the bar, by its state.
type Colors = fn(&Theme, State) -> (Option<Color>, Color);

fn colored<'a, Message: Clone + 'static>(
    label: String,
    message: Message,
    colors: Colors,
) -> Element<'a, Message> {
    button::text(label)
        .class(theme::Button::Custom {
            active: Box::new(move |focused, t| style(t, colors, State::Idle, focused)),
            disabled: Box::new(move |t| style(t, colors, State::Idle, false)),
            hovered: Box::new(move |focused, t| style(t, colors, State::Hovered, focused)),
            pressed: Box::new(move |focused, t| style(t, colors, State::Pressed, focused)),
        })
        .on_press(message)
        .into()
}

fn style(t: &Theme, colors: Colors, state: State, focused: bool) -> widget::button::Style {
    let c = t.cosmic();
    let (back, fore) = colors(t, state);
    let on: Color = c.warning.on.into();
    let mut s = widget::button::Style::new();
    s.background = back.map(Background::Color);
    s.text_color = Some(fore);
    s.icon_color = Some(fore);
    s.border_radius = c.corner_radii.radius_xl.into();
    s.border_width = 1.0;
    s.border_color = on;
    if focused {
        s.outline_width = 2.0;
        s.outline_color = on;
    }
    s
}
