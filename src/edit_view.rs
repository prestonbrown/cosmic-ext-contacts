//! The edit form's widgets, built from a `Session`.

use contacts_core::{Address, Field, Form, Item, ListKind, PartialDate, Related, label_choices};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, container, icon, row, text};
use cosmic::{Element, theme};

use crate::app::{App, Message};
use crate::card::month_name;
use crate::decide::Notice;
use crate::edit_app::MenuId;
use crate::editor::{Add, DateOf, Op, Opt, Part, Session, Text};
use crate::fl;
use crate::form_row::{caption, field};
use crate::layout::{LABEL_H, Slot, TILE_GAP};

/// The widest the form grows.
const FORM_W: f32 = 620.0;

/// A label as the menu shows it: the first letter in capitals.
pub fn label_title(name: &str) -> String {
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

fn op(o: Op) -> Message {
    Message::Edit(crate::edit_app::EditMsg::Op(o))
}

fn input<'a>(
    placeholder: String,
    value: &'a str,
    on: impl Fn(String) -> Op + 'a,
) -> widget::TextInput<'a, Message> {
    widget::text_input(placeholder, value)
        .on_input(move |s| op(on(s)))
        .on_submit(|_| Message::Edit(crate::edit_app::EditMsg::Done))
        .width(Length::Fill)
}

fn remove_button<'a>(on: Message) -> Element<'a, Message> {
    button::icon(icon::from_name("edit-delete-symbolic").size(16))
        .tooltip(fl!("edit-remove"))
        .on_press(on)
        .into()
}

fn single<'a>(
    slot: Slot,
    label: String,
    value: &'a str,
    t: Text,
    remove: Option<Opt>,
    id: Option<widget::Id>,
) -> Element<'a, Message> {
    let mut i = input(label.clone(), value, move |s| Op::Text(t, s));
    if let Some(id) = id {
        i = i.id(id);
    }
    field(
        slot,
        caption(label),
        i.into(),
        None,
        remove.map(|o| remove_button(op(Op::RemoveOpt(o)))),
    )
}

/// The width of a list under a button of `width`: as wide as the button, and not narrower than 160.
fn width_of(width: Length) -> f32 {
    match width {
        Length::Fixed(w) => w.max(160.0),
        _ => 220.0,
    }
}

/// A button that opens a list to pick from. Both the button and the list are reachable with Tab.
fn choice<'a>(
    app: &App,
    id: MenuId,
    shown: String,
    options: Vec<String>,
    width: Length,
    small: bool,
    pick: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let open = app.ed.menu == Some(id);
    // A small menu takes the place of a tile's label: no taller than the caption it stands for.
    let toggle = button::custom(
        row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .push(if small {
                Element::from(text::caption(shown))
            } else {
                text::body(shown).width(Length::Fill).into()
            })
            .push(icon::from_name("pan-down-symbolic").size(if small { 12 } else { 16 })),
    )
    .padding(if small {
        [0, 0]
    } else {
        [sp.space_xxs, sp.space_xs]
    })
    .width(width)
    .class(if small {
        theme::Button::Text
    } else {
        theme::Button::Standard
    })
    .on_press(Message::Edit(crate::edit_app::EditMsg::Menu(
        (!open).then_some(id),
    )));
    let mut p = widget::popover(toggle)
        .position(widget::popover::Position::Bottom)
        .on_close(Message::Edit(crate::edit_app::EditMsg::Menu(None)));
    if open {
        let mut list = column::with_capacity(options.len());
        for (i, o) in options.into_iter().enumerate() {
            list =
                list.push(widget::menu::menu_button(vec![text::body(o).into()]).on_press(pick(i)));
        }
        p = p.popup(
            container(widget::scrollable(list))
                .padding(sp.space_xxs)
                .width(Length::Fixed(width_of(width)))
                .max_height(280.0)
                .class(theme::Container::Dialog(true)),
        );
    }
    p.into()
}

/// The label of one entry: a small menu where a tile has its caption.
fn label_menu<'a>(
    app: &App,
    s: &Session,
    kind: ListKind,
    i: usize,
    label: &contacts_core::Label,
) -> Element<'a, Message> {
    let mut names: Vec<String> = s.menu_labels(kind).iter().map(|n| label_title(n)).collect();
    names.push(fl!("edit-custom"));
    let shown = if label.custom {
        fl!("edit-custom")
    } else if label.name.is_empty() {
        fl!("edit-no-label")
    } else {
        label_title(&label.name)
    };
    let menu = choice(
        app,
        MenuId::Label(kind, i),
        shown,
        names,
        Length::Shrink,
        true,
        move |p| op(Op::Label(kind, i, p)),
    );
    container(menu)
        .height(Length::Fixed(LABEL_H))
        .align_y(Alignment::Center)
        .into()
}

/// The value of an entry. A custom label is typed in a box before it, on the line of the value.
fn with_custom<'a>(
    label: &'a contacts_core::Label,
    kind: ListKind,
    i: usize,
    value: Element<'a, Message>,
) -> Element<'a, Message> {
    if !label.custom {
        return value;
    }
    let sp = theme::spacing();
    row::with_capacity(2)
        .spacing(sp.space_xs)
        .push(
            input(fl!("edit-custom-label"), &label.name, move |s| {
                Op::CustomLabel(kind, i, s)
            })
            .width(Length::FillPortion(2)),
        )
        .push(container(value).width(Length::FillPortion(3)))
        .into()
}

fn preferred_button<'a>(kind: ListKind, i: usize, on: bool) -> Element<'a, Message> {
    let name = if on {
        "starred-symbolic"
    } else {
        "non-starred-symbolic"
    };
    button::icon(icon::from_name(name).size(16))
        .tooltip(fl!("edit-preferred"))
        .on_press(op(Op::Preferred(kind, i)))
        .into()
}

fn entry_row<'a>(
    slot: Slot,
    app: &App,
    s: &Session,
    kind: ListKind,
    i: usize,
    item: &'a Item<String>,
    placeholder: String,
) -> Element<'a, Message> {
    field(
        slot,
        label_menu(app, s, kind, i, &item.label),
        with_custom(
            &item.label,
            kind,
            i,
            input(placeholder, &item.value, move |v| Op::Value(kind, i, v)).into(),
        ),
        Some(preferred_button(kind, i, item.preferred)),
        Some(remove_button(op(Op::Remove(kind, i)))),
    )
}

fn address_row<'a>(
    slot: Slot,
    app: &App,
    s: &Session,
    i: usize,
    item: &'a Item<Address>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let a = &item.value;
    let line = |ph: String, v: &'a str, p: Part| input(ph, v, move |x| Op::Addr(i, p, x));
    let street = with_custom(
        &item.label,
        ListKind::Addresses,
        i,
        line(fl!("edit-street"), &a.street, Part::Street).into(),
    );
    let mut col = column::with_capacity(6)
        .spacing(crate::layout::LINE_GAP)
        .push(street)
        .push(line(fl!("edit-street-2"), &a.extended, Part::Extended));
    if !a.po_box.is_empty() {
        col = col.push(line(fl!("edit-po-box"), &a.po_box, Part::PoBox));
    }
    col = col
        .push(line(fl!("edit-city"), &a.locality, Part::City))
        .push(
            row::with_capacity(2)
                .spacing(sp.space_xs)
                .push(line(fl!("edit-region"), &a.region, Part::Region))
                .push(line(fl!("edit-postal"), &a.postal_code, Part::Postal)),
        );
    col = col.push(line(fl!("edit-country"), &a.country, Part::Country));
    field(
        slot,
        label_menu(app, s, ListKind::Addresses, i, &item.label),
        col.into(),
        Some(preferred_button(ListKind::Addresses, i, item.preferred)),
        Some(remove_button(op(Op::Remove(ListKind::Addresses, i)))),
    )
}

/// Month menu, day menu and a year box for one date.
fn date_controls<'a>(
    app: &App,
    d: &PartialDate,
    year: &'a str,
    of: DateOf,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let months: Vec<String> = (1..=12).map(month_name).collect();
    let days: Vec<String> = (1..=crate::editor::days_in(d.month))
        .map(|x| x.to_string())
        .collect();
    let bad = !year.is_empty() && crate::editor::parse_year(year).is_none();
    let mut y = widget::text_input(fl!("edit-year"), year)
        .on_input(move |t| op(Op::Year(of, t)))
        .width(Length::Fill);
    if bad {
        y = y.error(fl!("edit-year-bad"));
    }
    row::with_capacity(3)
        .width(Length::Fill)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(choice(
            app,
            MenuId::Month(of),
            month_name(d.month),
            months,
            Length::Fixed(96.0),
            false,
            move |m| op(Op::Month(of, m)),
        ))
        .push(choice(
            app,
            MenuId::Day(of),
            d.day.to_string(),
            days,
            Length::Fixed(52.0),
            false,
            move |x| op(Op::Day(of, x)),
        ))
        .push(y)
        .into()
}

fn related_row<'a>(
    slot: Slot,
    app: &App,
    s: &Session,
    i: usize,
    item: &'a Item<Related>,
) -> Element<'a, Message> {
    field(
        slot,
        label_menu(app, s, ListKind::Related, i, &item.label),
        with_custom(
            &item.label,
            ListKind::Related,
            i,
            input(fl!("edit-related-name"), &item.value.name, move |v| {
                Op::Value(ListKind::Related, i, v)
            })
            .into(),
        ),
        None,
        Some(remove_button(op(Op::Remove(ListKind::Related, i)))),
    )
}

fn date_row<'a>(
    slot: Slot,
    app: &App,
    s: &'a Session,
    i: usize,
    item: &'a Item<PartialDate>,
) -> Element<'a, Message> {
    let year = s.date_years.get(i).map_or("", String::as_str);
    field(
        slot,
        label_menu(app, s, ListKind::Dates, i, &item.label),
        with_custom(
            &item.label,
            ListKind::Dates,
            i,
            date_controls(app, &item.value, year, DateOf::Entry(i)),
        ),
        None,
        Some(remove_button(op(Op::Remove(ListKind::Dates, i)))),
    )
}

fn add_label(a: Add) -> String {
    match a {
        Add::Phone => fl!("add-phone"),
        Add::Email => fl!("add-email"),
        Add::Address => fl!("add-address"),
        Add::Url => fl!("add-url"),
        Add::Date => fl!("add-date"),
        Add::Related => fl!("add-related"),
        Add::Opt(Opt::Nickname) => fl!("add-nickname"),
        Add::Opt(Opt::Company) => fl!("add-company"),
        Add::Opt(Opt::Title) => fl!("add-title"),
        Add::Opt(Opt::Role) => fl!("add-role"),
        Add::Opt(Opt::Birthday) => fl!("add-birthday"),
        Add::Opt(Opt::Notes) => fl!("add-notes"),
        Add::Opt(Opt::Categories) => fl!("add-categories"),
    }
}

/// What "Add field" still offers.
fn addable(s: &Session) -> Vec<Add> {
    let mut v = vec![
        Add::Phone,
        Add::Email,
        Add::Address,
        Add::Url,
        Add::Date,
        Add::Related,
    ];
    for o in [
        Opt::Birthday,
        Opt::Nickname,
        Opt::Company,
        Opt::Title,
        Opt::Role,
        Opt::Notes,
        Opt::Categories,
    ] {
        if !s.is_shown(o) {
            v.push(Add::Opt(o));
        }
    }
    v
}

fn add_menu<'a>(app: &'a App, s: &Session) -> Element<'a, Message> {
    let items = addable(s);
    let names: Vec<String> = items.iter().map(|a| add_label(*a)).collect();
    let sp = theme::spacing();
    let open = app.ed.menu == Some(MenuId::Add);
    let toggle = button::standard(fl!("edit-add-field"))
        .leading_icon(icon::from_name("list-add-symbolic").size(16))
        .on_press(Message::Edit(crate::edit_app::EditMsg::Menu(
            (!open).then_some(MenuId::Add),
        )));
    let mut p = widget::popover(toggle)
        .position(widget::popover::Position::Bottom)
        .on_close(Message::Edit(crate::edit_app::EditMsg::Menu(None)));
    if open {
        let mut menu = column::with_capacity(items.len());
        for (a, n) in items.into_iter().zip(names) {
            menu = menu.push(
                widget::menu::menu_button(vec![text::body(n).into()]).on_press(op(Op::Add(a))),
            );
        }
        p = p.popup(
            container(menu)
                .padding(sp.space_xxs)
                .width(Length::Fixed(220.0))
                .class(theme::Container::Dialog(true)),
        );
    }
    p.into()
}

fn clash_name(f: &Field) -> String {
    use contacts_core::Part as P;
    match f {
        Field::Prefix => fl!("edit-prefix"),
        Field::Given => fl!("edit-first"),
        Field::Additional => fl!("edit-middle"),
        Field::Family => fl!("edit-last"),
        Field::Suffix => fl!("edit-suffix"),
        Field::Nicknames => fl!("add-nickname"),
        Field::Organization | Field::Units => fl!("add-company"),
        Field::Title => fl!("add-title"),
        Field::Role => fl!("add-role"),
        Field::Birthday => fl!("add-birthday"),
        Field::Notes => fl!("add-notes"),
        Field::Categories => fl!("add-categories"),
        Field::Photo | Field::PhotoUnknown => fl!("edit-photo"),
        Field::Entry { list, part, .. } => {
            let what = match list {
                ListKind::Phones => fl!("add-phone"),
                ListKind::Emails => fl!("add-email"),
                ListKind::Addresses => fl!("add-address"),
                ListKind::Urls => fl!("add-url"),
                ListKind::Dates => fl!("add-date"),
                ListKind::Related => fl!("add-related"),
            };
            match part {
                P::Label => fl!("clash-label", what = what),
                P::Preferred => fl!("clash-preferred", what = what),
                _ => what,
            }
        }
    }
}

fn clash_panel<'a>(app: &'a App, s: &'a Session) -> Option<Element<'a, Message>> {
    if s.clashes.is_empty() {
        return None;
    }
    let sp = theme::spacing();
    let mut col = column::with_capacity(s.clashes.len() + 1)
        .spacing(sp.space_xs)
        .push(text::body(fl!("clash-intro")));
    for (n, c) in s.clashes.iter().enumerate() {
        let theirs = s.theirs.contains(&c.field);
        let pick = |label: String, value: &'a str, is_theirs: bool| {
            let chosen = theirs == is_theirs;
            let f = c.field.clone();
            let b = button::custom(column::with_capacity(2).push(text::caption(label)).push(
                text::body(if value.is_empty() {
                    fl!("clash-empty")
                } else {
                    value.to_string()
                }),
            ))
            .class(if chosen {
                theme::Button::Suggested
            } else {
                theme::Button::Standard
            })
            .padding(sp.space_xs)
            .width(Length::Fill)
            .on_press(Message::Edit(crate::edit_app::EditMsg::Clash(f, is_theirs)));
            if n == 0 && !is_theirs {
                b.id(app.clash_id())
            } else {
                b
            }
        };
        col = col.push(
            column::with_capacity(2)
                .spacing(sp.space_xxs)
                .push(text::heading(clash_name(&c.field)))
                .push(
                    row::with_capacity(2)
                        .spacing(sp.space_xs)
                        .push(pick(fl!("clash-mine"), &c.mine, false))
                        .push(pick(fl!("clash-theirs"), &c.theirs, true)),
                ),
        );
    }
    Some(
        container(col)
            .padding(sp.space_xs)
            .width(Length::Fill)
            .class(theme::Container::Card)
            .into(),
    )
}

/// The banner for what the last save said, with its buttons.
fn notice_banner<'a>(app: &App, s: &Session, name: &str) -> Option<Element<'a, Message>> {
    use crate::edit_app::EditMsg as E;
    let n = s.notice.as_ref()?;
    let book = app.book_name(&s.book);
    let again = (fl!("edit-try-again"), Message::Edit(E::TryAgain));
    let (msg, action, second) = match n {
        Notice::Refused { local_copy_removed } => (
            if *local_copy_removed {
                fl!("notice-refused-new", book = book)
            } else {
                fl!("notice-refused", book = book)
            },
            Some(again),
            Some((fl!("edit-copy-elsewhere"), Message::Edit(E::CopyElsewhere))),
        ),
        Notice::Replaced => (
            fl!("notice-replaced", name = name.to_string()),
            Some((fl!("edit-review"), Message::Edit(E::Review))),
            None,
        ),
        Notice::DeletedElsewhere => (
            fl!("notice-deleted", book = book),
            Some((fl!("edit-save-as-new"), Message::Edit(E::SaveAsNew))),
            Some((fl!("edit-discard"), Message::Edit(E::Discard))),
        ),
        Notice::NotSaved if eds::is_permission_denied(&s.reason) => (
            fl!("notice-denied", book = book),
            Some((fl!("edit-copy-elsewhere"), Message::Edit(E::CopyElsewhere))),
            None,
        ),
        // A server can refuse a write in ways EDS does not call "denied", so a copy elsewhere is offered too.
        Notice::NotSaved => (
            fl!("notice-not-saved", book = book),
            Some(again),
            Some((fl!("edit-copy-elsewhere"), Message::Edit(E::CopyElsewhere))),
        ),
        Notice::Unconfirmed => (
            fl!("notice-unconfirmed"),
            Some((fl!("edit-check-again"), Message::Edit(E::CheckAgain))),
            None,
        ),
        Notice::DraftOnly => (
            fl!("notice-draft-only"),
            Some(again),
            Some((fl!("edit-copy-elsewhere"), Message::Edit(E::CopyElsewhere))),
        ),
        Notice::Interrupted => (
            fl!("notice-interrupted"),
            Some((fl!("edit-check-again"), Message::Edit(E::CheckAgain))),
            None,
        ),
        Notice::Clash => (fl!("notice-clash"), None, None),
        _ => return None,
    };
    Some(crate::view::banner_with(msg, action, second))
}

/// One tile of the form after its header. `plan` lists them in the order `form` lays them out, and `form` builds
/// each from this list, so the order and the slots have one source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tile {
    Nickname,
    Company,
    Title,
    Role,
    Phone(usize),
    Email(usize),
    Address(usize),
    Url(usize),
    Chat(usize),
    Birthday,
    Date(usize),
    Related(usize),
    Categories,
    Notes,
}

impl Tile {
    fn slot(self, s: &Session) -> Slot {
        match self {
            Tile::Address(i) => Slot::Address {
                po_box: !s.edit.form.addresses[i].value.po_box.is_empty(),
            },
            Tile::Notes => Slot::Notes,
            _ => Slot::Line,
        }
    }
}

/// The tiles of the form after the header, top to bottom.
pub fn plan(s: &Session) -> Vec<Tile> {
    let f = &s.edit.form;
    let mut out = Vec::new();
    let when = |on: bool, t: Tile, out: &mut Vec<Tile>| {
        if on {
            out.push(t);
        }
    };
    when(s.is_shown(Opt::Nickname), Tile::Nickname, &mut out);
    when(
        s.is_shown(Opt::Company) && !s.company,
        Tile::Company,
        &mut out,
    );
    when(s.is_shown(Opt::Title), Tile::Title, &mut out);
    when(s.is_shown(Opt::Role), Tile::Role, &mut out);
    out.extend((0..f.phones.len()).map(Tile::Phone));
    out.extend((0..f.emails.len()).map(Tile::Email));
    out.extend((0..f.addresses.len()).map(Tile::Address));
    out.extend((0..f.urls.len()).map(Tile::Url));
    out.extend((0..crate::card::chat_rows(s.edit.original().contact()).len()).map(Tile::Chat));
    when(
        s.is_shown(Opt::Birthday) && f.birthday.is_some(),
        Tile::Birthday,
        &mut out,
    );
    out.extend((0..f.dates.len()).map(Tile::Date));
    out.extend((0..f.related.len()).map(Tile::Related));
    when(s.is_shown(Opt::Categories), Tile::Categories, &mut out);
    when(s.is_shown(Opt::Notes), Tile::Notes, &mut out);
    out
}

/// The slots of the tiles after the header, top to bottom, as `form` lays them out.
pub fn slots(s: &Session) -> Vec<Slot> {
    plan(s).into_iter().map(|t| t.slot(s)).collect()
}

/// A button that picks Person or Company.
fn kind_button<'a>(s: &Session, label: String, company: bool) -> Element<'a, Message> {
    let sp = theme::spacing();
    let on = s.company == company;
    button::custom(text::body(label))
        .padding([sp.space_xxs, sp.space_s])
        .class(if on {
            theme::Button::Suggested
        } else {
            theme::Button::Standard
        })
        .on_press(op(Op::Company(company)))
        .into()
}

/// The name inputs under the picture, and the Person and Company buttons under them.
fn names_under_picture<'a>(s: &'a Session, id: widget::Id) -> Element<'a, Message> {
    let sp = theme::spacing();
    let f = &s.edit.form;
    let kind = row::with_capacity(2)
        .spacing(sp.space_xs)
        .push(kind_button(s, fl!("edit-person"), false))
        .push(kind_button(s, fl!("edit-company"), true));
    let mut col = column::with_capacity(3)
        .spacing(sp.space_xs)
        .width(Length::Fill);
    if s.company {
        col = col
            .push(
                input(fl!("edit-company-name"), &f.organization.name, |v| {
                    Op::Text(Text::Company, v)
                })
                .id(id),
            )
            .push(input(
                fl!("edit-department"),
                f.organization.units.first().map_or("", String::as_str),
                |v| Op::Text(Text::Department, v),
            ));
    } else {
        let text_in = |ph: String, v: &'a str, t: Text| input(ph, v, move |x| Op::Text(t, x));
        col = col
            .push(
                row::with_capacity(2)
                    .spacing(sp.space_xs)
                    .push(text_in(fl!("edit-first"), &f.name.given, Text::Given).id(id))
                    .push(text_in(
                        fl!("edit-middle"),
                        &f.name.additional,
                        Text::Additional,
                    )),
            )
            .push(
                row::with_capacity(2)
                    .spacing(sp.space_xs)
                    .push(text_in(fl!("edit-last"), &f.name.family, Text::Family))
                    .push(
                        text_in(fl!("edit-suffix"), &f.name.suffix, Text::Suffix)
                            .width(Length::Fixed(96.0)),
                    ),
            );
    }
    let mut last = row::with_capacity(3)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center);
    if !s.company {
        last = last.push(
            input(fl!("edit-prefix"), &f.name.prefix, |v| {
                Op::Text(Text::Prefix, v)
            })
            .width(Length::Fixed(96.0)),
        );
    }
    container(col.push(last.push(kind)))
        .width(Length::Fill)
        .max_width(crate::layout::NAME_INPUTS_W)
        .into()
}

/// The company and department tile.
fn company_tile<'a>(slot: Slot, f: &'a Form) -> Element<'a, Message> {
    let sp = theme::spacing();
    let unit = f.organization.units.first().map_or("", String::as_str);
    field(
        slot,
        caption(fl!("add-company")),
        row::with_capacity(2)
            .width(Length::Fill)
            .spacing(sp.space_xs)
            .push(
                input(fl!("add-company"), &f.organization.name, |v| {
                    Op::Text(Text::Company, v)
                })
                .width(Length::FillPortion(1)),
            )
            .push(
                input(fl!("edit-department"), unit, |v| {
                    Op::Text(Text::Department, v)
                })
                .width(Length::FillPortion(1)),
            )
            .into(),
        None,
        Some(remove_button(op(Op::RemoveOpt(Opt::Company)))),
    )
}

/// The form of the open edit, in place of the card.
pub fn form<'a>(app: &'a App, s: &'a Session) -> Element<'a, Message> {
    let sp = theme::spacing();
    let f = &s.edit.form;
    let name = crate::names::display_name(
        s.edit.original().contact(),
        crate::settings::NameOrder::FirstLast,
    );
    let mut col = column::with_capacity(24)
        .spacing(TILE_GAP)
        .width(Length::Fill)
        .max_width(FORM_W);
    let signed_out = app.state.signed_out_account(&s.book).map(|account| {
        let held = app.state.book_held(&s.book);
        let offer = held && !app.state.bar_offers_sign_in(&s.book);
        let waits = fl!("account-edit-waits");
        account_bar::Bar {
            message: if held {
                fl!("account-signed-out", name = account.as_str())
            } else {
                fl!("account-password", name = account.as_str())
            },
            hint: Some(if offer || !held {
                let next = crate::view::next_steps(held, app.state.book_is_google(&s.book));
                format!("{waits} {next}")
            } else {
                waits
            }),
            action: offer.then(|| (fl!("sign-in"), Message::OpenAccounts)),
            close: None,
        }
        .view(app.state.layout == crate::layout::Layout::Narrow)
    });
    let above = [signed_out, notice_banner(app, s, &name)];
    if let Some(c) = clash_panel(app, s) {
        // The form waits while the clashes are settled.
        return framed_form(app, s, above, c);
    }

    if s.is_new {
        col = col.push(account_choice(app, s));
    }
    let id = app.first_field_id();
    col = col.push(crate::form_row::header(
        crate::picture_ui::editor(app, s),
        names_under_picture(s, id),
    ));

    let chats = crate::card::chat_rows(s.edit.original().contact());
    for t in plan(s) {
        let slot = t.slot(s);
        col = col.push(match t {
            Tile::Nickname => single(
                slot,
                fl!("add-nickname"),
                f.nicknames.first().map_or("", String::as_str),
                Text::Nickname,
                Some(Opt::Nickname),
                None,
            ),
            Tile::Company => company_tile(slot, f),
            Tile::Title => single(
                slot,
                fl!("add-title"),
                &f.title,
                Text::Title,
                Some(Opt::Title),
                None,
            ),
            Tile::Role => single(
                slot,
                fl!("add-role"),
                &f.role,
                Text::Role,
                Some(Opt::Role),
                None,
            ),
            Tile::Phone(i) => entry_row(
                slot,
                app,
                s,
                ListKind::Phones,
                i,
                &f.phones[i],
                fl!("add-phone"),
            ),
            Tile::Email(i) => entry_row(
                slot,
                app,
                s,
                ListKind::Emails,
                i,
                &f.emails[i],
                fl!("add-email"),
            ),
            Tile::Address(i) => address_row(slot, app, s, i, &f.addresses[i]),
            Tile::Url(i) => entry_row(slot, app, s, ListKind::Urls, i, &f.urls[i], fl!("add-url")),
            // Chat accounts and profiles cannot be edited; they stay where the card shows them.
            Tile::Chat(i) => {
                let c = &chats[i];
                field(
                    slot,
                    caption(crate::view::label_of(c)),
                    text::body(c.text.clone()).into(),
                    None,
                    None,
                )
            }
            Tile::Birthday => field(
                slot,
                caption(fl!("label-birthday")),
                date_controls(
                    app,
                    f.birthday.as_ref().expect("planned only with a birthday"),
                    &s.birthday_year,
                    DateOf::Birthday,
                ),
                None,
                Some(remove_button(op(Op::RemoveOpt(Opt::Birthday)))),
            ),
            Tile::Date(i) => date_row(slot, app, s, i, &f.dates[i]),
            Tile::Related(i) => related_row(slot, app, s, i, &f.related[i]),
            Tile::Categories => single(
                slot,
                fl!("add-categories"),
                &s.categories,
                Text::Categories,
                Some(Opt::Categories),
                None,
            ),
            Tile::Notes => field(
                slot,
                caption(fl!("add-notes")),
                cosmic::iced::widget::text_editor(&s.notes)
                    .on_action(|a| op(Op::Notes(a)))
                    .height(Length::Fixed(crate::layout::NOTES_H))
                    .padding(sp.space_xs)
                    .into(),
                None,
                Some(remove_button(op(Op::RemoveOpt(Opt::Notes)))),
            ),
        });
    }
    col = col.push(add_menu(app, s));

    framed_form(app, s, above, col.into())
}

/// The header with Cancel and Done above the scrolling form: `body` under the banners of `above`.
fn framed_form<'a>(
    app: &'a App,
    s: &'a Session,
    above: [Option<Element<'a, Message>>; 2],
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let busy = s.saving;
    let done = button::suggested(fl!("edit-done")).on_press_maybe(
        (!busy && !s.problem()).then_some(Message::Edit(crate::edit_app::EditMsg::Done)),
    );
    let cancel = button::standard(fl!("edit-cancel"))
        .on_press_maybe((!busy).then_some(Message::Edit(crate::edit_app::EditMsg::Cancel)));
    let title = if s.is_new {
        fl!("edit-title-new")
    } else {
        fl!("edit-title")
    };
    crate::form_row::pane(
        Some(title),
        vec![cancel.into(), done.into()],
        account_bar::slots::under(above, TILE_GAP, body)
            .max_width(FORM_W)
            .into(),
        app.card_scroll_id.clone(),
    )
}

fn account_choice<'a>(app: &'a App, s: &Session) -> Element<'a, Message> {
    let sp = theme::spacing();
    let (names, uids) = app.writable_books();
    let shown = uids
        .iter()
        .position(|u| *u == s.book)
        .map(|i| names[i].clone())
        .unwrap_or_default();
    row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(text::body(fl!("edit-save-in")).width(Length::Fixed(120.0)))
        .push(choice(
            app,
            MenuId::Book,
            shown,
            names,
            Length::Fixed(170.0),
            false,
            move |i| Message::Edit(crate::edit_app::EditMsg::NewBook(uids[i].clone())),
        ))
        .into()
}

/// The built-in labels, for tests of the menus.
pub fn menu_len(kind: ListKind) -> usize {
    label_choices(kind).len() + 1
}
