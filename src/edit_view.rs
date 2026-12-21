//! The edit form's widgets, built from a `Session`.

use contacts_core::{Address, Field, Item, ListKind, PartialDate, Related, label_choices};
use cosmic::iced::{Alignment, Length};
use cosmic::widget::{self, button, column, container, icon, row, text};
use cosmic::{Element, theme};

use crate::app::{App, Message};
use crate::card::month_name;
use crate::decide::Notice;
use crate::edit_app::MenuId;
use crate::editor::{Add, DateOf, Op, Opt, Part, Session, Text};
use crate::fl;
use crate::form_row::{caption, field, label_w, set_narrow};
use crate::layout::{FIELD_GAP, Slot};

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
        Slot::Line,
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
    pick: impl Fn(usize) -> Message,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let open = app.ed.menu == Some(id);
    let toggle = button::custom(
        row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .push(text::body(shown).width(Length::Fill))
            .push(icon::from_name("pan-down-symbolic").size(16)),
    )
    .padding([sp.space_xxs, sp.space_xs])
    .width(width)
    .class(theme::Button::Standard)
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

/// The label of one entry: a menu in the label column. A custom label is typed in a box with the menu's arrow
/// beside it, in the same room.
fn label_menu<'a>(
    app: &App,
    s: &Session,
    kind: ListKind,
    i: usize,
    label: &'a contacts_core::Label,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut names: Vec<String> = s.menu_labels(kind).iter().map(|n| label_title(n)).collect();
    names.push(fl!("edit-custom"));
    let pick = move |p| op(Op::Label(kind, i, p));
    let id = MenuId::Label(kind, i);
    if label.custom {
        let arrow = narrow_arrow();
        return row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center)
            .width(Length::Fixed(label_w()))
            .push(input(fl!("edit-custom-label"), &label.name, move |s| {
                Op::CustomLabel(kind, i, s)
            }))
            .push(choice(
                app,
                id,
                String::new(),
                names,
                Length::Fixed(arrow),
                pick,
            ))
            .into();
    }
    let shown = if label.name.is_empty() {
        fl!("edit-no-label")
    } else {
        label_title(&label.name)
    };
    choice(app, id, shown, names, Length::Fixed(label_w()), pick)
}

/// The width of the menu arrow beside a custom label.
fn narrow_arrow() -> f32 {
    36.0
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
    app: &App,
    s: &Session,
    kind: ListKind,
    i: usize,
    item: &'a Item<String>,
    placeholder: String,
) -> Element<'a, Message> {
    field(
        Slot::Line,
        label_menu(app, s, kind, i, &item.label),
        input(placeholder, &item.value, move |v| Op::Value(kind, i, v)).into(),
        Some(preferred_button(kind, i, item.preferred)),
        Some(remove_button(op(Op::Remove(kind, i)))),
    )
}

fn address_row<'a>(
    app: &App,
    s: &Session,
    i: usize,
    item: &'a Item<Address>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let a = &item.value;
    let line = |ph: String, v: &'a str, p: Part| input(ph, v, move |x| Op::Addr(i, p, x));
    let mut col = column::with_capacity(6)
        .spacing(crate::layout::LINE_GAP)
        .push(line(fl!("edit-street"), &a.street, Part::Street))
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
        Slot::Address {
            po_box: !a.po_box.is_empty(),
        },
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
            move |m| op(Op::Month(of, m)),
        ))
        .push(choice(
            app,
            MenuId::Day(of),
            d.day.to_string(),
            days,
            Length::Fixed(52.0),
            move |x| op(Op::Day(of, x)),
        ))
        .push(y)
        .into()
}

fn related_row<'a>(
    app: &App,
    s: &Session,
    i: usize,
    item: &'a Item<Related>,
) -> Element<'a, Message> {
    field(
        Slot::Line,
        label_menu(app, s, ListKind::Related, i, &item.label),
        input(fl!("edit-related-name"), &item.value.name, move |v| {
            Op::Value(ListKind::Related, i, v)
        })
        .into(),
        None,
        Some(remove_button(op(Op::Remove(ListKind::Related, i)))),
    )
}

fn date_row<'a>(
    app: &App,
    s: &'a Session,
    i: usize,
    item: &'a Item<PartialDate>,
) -> Element<'a, Message> {
    let year = s.date_years.get(i).map_or("", String::as_str);
    field(
        Slot::Line,
        label_menu(app, s, ListKind::Dates, i, &item.label),
        date_controls(app, &item.value, year, DateOf::Entry(i)),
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
            None,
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
        Notice::NotSaved if s.reason == "permission-denied" => (
            fl!("notice-denied", book = book),
            Some((fl!("edit-copy-elsewhere"), Message::Edit(E::CopyElsewhere))),
            None,
        ),
        Notice::NotSaved => (fl!("notice-not-saved", book = book), Some(again), None),
        Notice::Unconfirmed => (
            fl!("notice-unconfirmed"),
            Some((fl!("edit-check-again"), Message::Edit(E::CheckAgain))),
            None,
        ),
        Notice::DraftOnly => (fl!("notice-draft-only"), Some(again), None),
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

/// The slots of the rows after the header, top to bottom, as `form` lays them out.
pub fn slots(s: &Session) -> Vec<Slot> {
    let f = &s.edit.form;
    let mut out = Vec::new();
    let line = |n: usize, out: &mut Vec<Slot>| out.extend(std::iter::repeat_n(Slot::Line, n));
    line(
        usize::from(s.is_shown(Opt::Nickname))
            + usize::from(s.is_shown(Opt::Company) && !s.company)
            + usize::from(s.is_shown(Opt::Title))
            + usize::from(s.is_shown(Opt::Role))
            + f.phones.len()
            + f.emails.len(),
        &mut out,
    );
    out.extend(f.addresses.iter().map(|a| Slot::Address {
        po_box: !a.value.po_box.is_empty(),
    }));
    line(
        f.urls.len()
            + crate::card::chat_rows(s.edit.original().contact()).len()
            + usize::from(s.is_shown(Opt::Birthday) && f.birthday.is_some())
            + f.dates.len()
            + f.related.len()
            + usize::from(s.is_shown(Opt::Categories)),
        &mut out,
    );
    if s.is_shown(Opt::Notes) {
        out.push(Slot::Notes);
    }
    out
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

/// The name inputs beside the picture of the wide form, and the Person and Company buttons under them.
fn names_beside_picture<'a>(s: &'a Session, id: widget::Id) -> Element<'a, Message> {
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
    col.push(last.push(kind)).into()
}

/// The name inputs of the narrow form, one to a row.
fn names_stacked<'a>(s: &'a Session, id: widget::Id) -> Element<'a, Message> {
    let sp = theme::spacing();
    let f = &s.edit.form;
    let mut names = column::with_capacity(6)
        .spacing(sp.space_xs)
        .width(Length::Fill);
    if s.company {
        names = names
            .push(single(
                fl!("edit-company-name"),
                &f.organization.name,
                Text::Company,
                None,
                Some(id),
            ))
            .push(single(
                fl!("edit-department"),
                f.organization.units.first().map_or("", String::as_str),
                Text::Department,
                None,
                None,
            ));
    } else {
        for (label, v, t, first) in [
            (fl!("edit-prefix"), &f.name.prefix, Text::Prefix, false),
            (fl!("edit-first"), &f.name.given, Text::Given, true),
            (
                fl!("edit-middle"),
                &f.name.additional,
                Text::Additional,
                false,
            ),
            (fl!("edit-last"), &f.name.family, Text::Family, false),
            (fl!("edit-suffix"), &f.name.suffix, Text::Suffix, false),
        ] {
            names = names.push(single(label, v, t, None, first.then(|| id.clone())));
        }
    }
    names.into()
}

/// The form of the open edit, in place of the card.
pub fn form<'a>(app: &'a App, s: &'a Session) -> Element<'a, Message> {
    let narrow = app.state.layout == crate::layout::Layout::Narrow;
    set_narrow(narrow);
    let sp = theme::spacing();
    let f = &s.edit.form;
    let name = crate::names::display_name(
        s.edit.original().contact(),
        crate::settings::NameOrder::FirstLast,
    );
    let mut col = column::with_capacity(24)
        .spacing(FIELD_GAP)
        .width(Length::Fill)
        .max_width(FORM_W);
    if let Some(b) = notice_banner(app, s, &name) {
        col = col.push(b);
    }
    if let Some(c) = clash_panel(app, s) {
        // The form waits while the clashes are settled.
        col = col.push(c);
        return framed_form(app, s, col);
    }

    if s.is_new {
        col = col.push(account_choice(app, s));
    }
    let id = app.first_field_id();
    if narrow {
        let kind = column::with_capacity(2)
            .spacing(sp.space_xs)
            .push(kind_button(s, fl!("edit-person"), false))
            .push(kind_button(s, fl!("edit-company"), true));
        col = col
            .push(
                row::with_capacity(2)
                    .spacing(sp.space_m)
                    .align_y(Alignment::Center)
                    .push(crate::picture_ui::editor(app, s))
                    .push(kind),
            )
            .push(names_stacked(s, id));
    } else {
        col = col.push(crate::form_row::header(
            crate::picture_ui::editor(app, s),
            names_beside_picture(s, id),
        ));
    }

    // Nickname, company and department, job title and role, filled-in ones first.
    if s.is_shown(Opt::Nickname) {
        col = col.push(single(
            fl!("add-nickname"),
            f.nicknames.first().map_or("", String::as_str),
            Text::Nickname,
            Some(Opt::Nickname),
            None,
        ));
    }
    if s.is_shown(Opt::Company) && !s.company {
        let unit = f.organization.units.first().map_or("", String::as_str);
        col = col.push(field(
            Slot::Line,
            caption(fl!("add-company")),
            row::with_capacity(2)
                .width(Length::Fill)
                .spacing(sp.space_xs)
                .push(
                    input(fl!("add-company"), &f.organization.name, |v| {
                        Op::Text(Text::Company, v)
                    })
                    .width(Length::FillPortion(3)),
                )
                .push(
                    input(fl!("edit-department"), unit, |v| {
                        Op::Text(Text::Department, v)
                    })
                    .width(Length::FillPortion(2)),
                )
                .into(),
            None,
            Some(remove_button(op(Op::RemoveOpt(Opt::Company)))),
        ));
    }
    if s.is_shown(Opt::Title) {
        col = col.push(single(
            fl!("add-title"),
            &f.title,
            Text::Title,
            Some(Opt::Title),
            None,
        ));
    }
    if s.is_shown(Opt::Role) {
        col = col.push(single(
            fl!("add-role"),
            &f.role,
            Text::Role,
            Some(Opt::Role),
            None,
        ));
    }

    for (i, it) in f.phones.iter().enumerate() {
        col = col.push(entry_row(app, s, ListKind::Phones, i, it, fl!("add-phone")));
    }
    for (i, it) in f.emails.iter().enumerate() {
        col = col.push(entry_row(app, s, ListKind::Emails, i, it, fl!("add-email")));
    }
    for (i, it) in f.addresses.iter().enumerate() {
        col = col.push(address_row(app, s, i, it));
    }
    for (i, it) in f.urls.iter().enumerate() {
        col = col.push(entry_row(app, s, ListKind::Urls, i, it, fl!("add-url")));
    }
    // Chat accounts and profiles cannot be edited; they stay where the card shows them.
    for c in crate::card::chat_rows(s.edit.original().contact()) {
        col = col.push(field(
            Slot::Line,
            caption(crate::view::label_of(&c)),
            text::body(c.text).into(),
            None,
            None,
        ));
    }
    if let (true, Some(b)) = (s.is_shown(Opt::Birthday), f.birthday.as_ref()) {
        col = col.push(field(
            Slot::Line,
            caption(fl!("label-birthday")),
            date_controls(app, b, &s.birthday_year, DateOf::Birthday),
            None,
            Some(remove_button(op(Op::RemoveOpt(Opt::Birthday)))),
        ));
    }
    for (i, it) in f.dates.iter().enumerate() {
        col = col.push(date_row(app, s, i, it));
    }
    for (i, it) in f.related.iter().enumerate() {
        col = col.push(related_row(app, s, i, it));
    }
    if s.is_shown(Opt::Categories) {
        col = col.push(single(
            fl!("add-categories"),
            &s.categories,
            Text::Categories,
            Some(Opt::Categories),
            None,
        ));
    }
    if s.is_shown(Opt::Notes) {
        col = col.push(field(
            Slot::Notes,
            caption(fl!("add-notes")),
            cosmic::iced::widget::text_editor(&s.notes)
                .on_action(|a| op(Op::Notes(a)))
                .height(Length::Fixed(crate::layout::NOTES_H))
                .padding(sp.space_xs)
                .into(),
            None,
            Some(remove_button(op(Op::RemoveOpt(Opt::Notes)))),
        ));
    }
    col = col.push(add_menu(app, s));

    framed_form(app, s, col)
}

/// The header with Cancel and Done above the scrolling form.
fn framed_form<'a>(
    app: &'a App,
    s: &'a Session,
    col: cosmic::widget::Column<'a, Message, cosmic::Theme>,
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
        col.into(),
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
        .push(caption(fl!("edit-save-in")))
        .push(choice(
            app,
            MenuId::Book,
            shown,
            names,
            Length::Fixed(170.0),
            move |i| Message::Edit(crate::edit_app::EditMsg::NewBook(uids[i].clone())),
        ))
        .into()
}

/// The built-in labels, for tests of the menus.
pub fn menu_len(kind: ListKind) -> usize {
    label_choices(kind).len() + 1
}
