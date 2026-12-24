//! The widgets: header, sidebar, list, card and settings, built from `App`'s state.

use std::collections::HashMap;
use std::sync::LazyLock;

use contacts_core::{ContactId, Heading, Kind};
use cosmic::iced::advanced::text::{Ellipsize, EllipsizeHeightLimit};
use cosmic::iced::core::text::Wrapping;
use cosmic::iced::{Alignment, Length};
use cosmic::widget::menu::{Item, ItemHeight, ItemWidth, KeyBind};
use cosmic::widget::{self, button, column, container, icon, mouse_area, row, text};
use cosmic::{Element, theme};
use eds::{Status, Unavailable};
use eds_calendar::sign_in::Lists;

use crate::actions::Launch;
use crate::app::{App, CARD_PHOTO, MenuAction, Message, ROW_PHOTO};
use crate::card::{ActionKind, Field, FieldKind};
use crate::edit_app::EditMsg;
use crate::fl;
use crate::form_row::{caption, field, notes_text, top_text};
use crate::layout::{
    self, DIVIDER_W, Divider, Layout, Pane, SEPARATOR_H, STRIP_W, Slot, StripSlot, TILE_GAP, Zone,
};
use crate::list::{HEAD_H, Line, ROW_H};
use crate::names::{self, Subtitle};
use crate::settings::NameOrder;
use crate::state::{ListView, Nav};

static MENU_ID: LazyLock<widget::Id> = LazyLock::new(|| widget::Id::new("contacts-menu"));

/// Menu width in pixels: the longest entry and its shortcut ("Previous contact", "Ctrl + Shift + E") fit on one line.
const MENU_WIDTH: u16 = 320;

// ---- header

pub fn header_start(app: &App) -> Vec<Element<'_, Message>> {
    let st = &app.state;
    let mut v: Vec<Element<'_, Message>> = Vec::new();
    v.push(
        widget::nav_bar_toggle()
            .active(st.sidebar_open)
            .on_toggle(Message::ToggleSidebar)
            .into(),
    );
    if st.layout == Layout::Narrow && st.pane == Pane::Card {
        v.push(
            button::icon(icon::from_name("go-previous-symbolic"))
                .on_press(Message::Back)
                .tooltip(fl!("back"))
                .into(),
        );
    }
    // Copy and Export share the saved card, so they need a selected contact.
    let has_card = st.selected_entry().is_some();
    let share = |label: String, action: MenuAction| {
        if has_card {
            Item::Button(label, None, action)
        } else {
            Item::ButtonDisabled(label, None, action)
        }
    };
    let file = vec![
        Item::Button(fl!("menu-new"), None, MenuAction::NewContact),
        Item::Button(fl!("menu-unsaved"), None, MenuAction::Unsaved),
        Item::Button(fl!("menu-import"), None, MenuAction::Import),
        share(fl!("menu-export"), MenuAction::Export),
        Item::Button(fl!("menu-accounts"), None, MenuAction::Accounts),
        Item::Divider,
        Item::Button(fl!("menu-close"), None, MenuAction::CloseWindow),
        Item::Button(fl!("menu-quit"), None, MenuAction::Quit),
    ];
    let edit = vec![
        Item::Button(fl!("menu-edit"), None, MenuAction::Edit),
        Item::Button(fl!("menu-save"), None, MenuAction::Save),
        Item::Button(fl!("menu-delete"), None, MenuAction::Delete),
        share(fl!("menu-copy-vcard"), MenuAction::CopyVcard),
        Item::Divider,
        Item::Button(fl!("menu-undo"), None, MenuAction::Undo),
        Item::Button(fl!("menu-redo"), None, MenuAction::Redo),
    ];
    let view = vec![
        Item::Button(fl!("menu-find"), None, MenuAction::Find),
        Item::Divider,
        Item::Button(fl!("menu-sidebar"), None, MenuAction::ToggleSidebar),
        Item::Button(fl!("menu-next-pane"), None, MenuAction::NextPane),
        Item::Divider,
        Item::Button(fl!("menu-previous-contact"), None, MenuAction::Previous),
        Item::Button(fl!("menu-next-contact"), None, MenuAction::Next),
        Item::Button(fl!("menu-first-contact"), None, MenuAction::First),
        Item::Button(fl!("menu-last-contact"), None, MenuAction::Last),
        Item::Divider,
        Item::Button(fl!("menu-settings"), None, MenuAction::Settings),
        Item::Button(fl!("menu-shortcuts"), None, MenuAction::Shortcuts),
        Item::Divider,
        Item::Button(fl!("menu-about"), None, MenuAction::About),
    ];
    // Each entry takes its own height, as in libcosmic's context menus, so a divider is a line, not an entry-high bar.
    v.push(
        widget::responsive_menu_bar()
            .item_height(ItemHeight::Dynamic(40))
            .item_width(ItemWidth::Uniform(MENU_WIDTH))
            .into_element(
                app.core_ref(),
                app.keybinds_ref(),
                MENU_ID.clone(),
                Message::Surface,
                vec![
                    (fl!("menu-file"), file),
                    (fl!("menu-edit-title"), edit),
                    (fl!("menu-view"), view),
                ],
            ),
    );
    v
}

/// The search field. In the narrow layout the header has no room for it, so it heads the list instead.
fn search_field(app: &App, width: Length) -> Element<'_, Message> {
    let input = widget::search_input(fl!("search-placeholder"), app.state.query.as_str())
        .id(app.search_id.clone())
        .on_input(Message::Search)
        .width(width);
    if app.state.query.is_empty() {
        input.into()
    } else {
        input.on_clear(Message::SearchClear).into()
    }
}

/// The New button at the right of the header.
pub fn header_end(app: &App) -> Vec<Element<'_, Message>> {
    let on = (app.ed.session.is_none()).then_some(Message::Edit(EditMsg::New));
    vec![
        button::standard(fl!("new-contact"))
            .leading_icon(icon::from_name("list-add-symbolic").size(16))
            .on_press_maybe(on)
            .into(),
    ]
}

/// The question over the window: discard a changed form, or place the square on a picture.
pub fn dialog(app: &App) -> Option<Element<'_, Message>> {
    if app.accounts_missing() {
        return Some(accounts_dialog());
    }
    if let Some(d) = app.import_dialog() {
        return Some(d);
    }
    let s = app.ed.session.as_ref()?;
    if let Some(p) = &s.picture {
        return Some(crate::picture_ui::crop_dialog(p));
    }
    if !s.asking {
        return None;
    }
    Some(
        widget::dialog()
            .title(fl!("discard-title"))
            .body(fl!("discard-body"))
            .primary_action(
                button::suggested(fl!("discard-keep-editing"))
                    .on_press(Message::Edit(EditMsg::KeepEditing)),
            )
            .secondary_action(
                button::standard(fl!("discard-keep-draft"))
                    .on_press(Message::Edit(EditMsg::CloseKeepingDraft)),
            )
            .tertiary_action(
                button::destructive(fl!("discard-discard"))
                    .on_press(Message::Edit(EditMsg::Discard)),
            )
            .into(),
    )
}

/// The accounts tool is not installed: says so and offers the command that installs it.
fn accounts_dialog() -> Element<'static, Message> {
    let command = eds::ACCOUNTS_INSTALL_COMMAND;
    widget::dialog()
        .title(fl!("accounts-missing-title"))
        .body(fl!("accounts-missing-body"))
        .control(text::monotext(command))
        .primary_action(
            button::suggested(fl!("copy"))
                .on_press(Message::Launch(Launch::Copy(command.to_string()))),
        )
        .secondary_action(button::standard(fl!("close")).on_press(Message::CloseAccountsDialog))
        .into()
}

pub fn header_center(app: &App) -> Vec<Element<'_, Message>> {
    let width = match app.state.layout {
        Layout::Wide => 320.0,
        Layout::Medium => 260.0,
        Layout::Narrow => return Vec::new(),
    };
    vec![search_field(app, Length::Fixed(width))]
}

/// Text on one line, cut with an ellipsis at the end of its width.
pub(crate) fn one_line<'a>(t: widget::Text<'a, cosmic::Theme>) -> widget::Text<'a, cosmic::Theme> {
    t.wrapping(Wrapping::None)
        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
}

// ---- layout of the panes

pub fn content(app: &App) -> Element<'_, Message> {
    let st = &app.state;
    let rows_shown = st.list_view() == ListView::Rows;
    let editing = app.ed.session.is_some();
    let (sidebar_w, list_w) = app.pane_widths();
    let base: Element<'_, Message> = match st.layout {
        Layout::Wide => {
            let mut r = row::with_capacity(5).height(Length::Fill);
            if st.sidebar_open {
                r = r
                    .push(framed(
                        app,
                        Zone::Sidebar,
                        Length::Shrink,
                        sidebar(app, sidebar_w),
                    ))
                    .push(divider(app, Divider::Sidebar));
            }
            if rows_shown {
                r.push(framed(
                    app,
                    Zone::List,
                    Length::Fixed(list_w),
                    list_pane(app, Length::Fill),
                ))
                .push(divider(app, Divider::List))
                .push(framed(app, Zone::Card, Length::Fill, card_pane(app)))
                .into()
            } else if editing {
                r.push(framed(app, Zone::Card, Length::Fill, card_pane(app)))
                    .into()
            } else {
                r.push(message_pane(app)).into()
            }
        }
        Layout::Medium if !rows_shown && editing => {
            framed(app, Zone::Card, Length::Fill, card_pane(app))
        }
        Layout::Medium if !rows_shown => message_pane(app),
        Layout::Medium => row::with_capacity(3)
            .height(Length::Fill)
            .push(framed(
                app,
                Zone::List,
                Length::Fixed(list_w),
                list_pane(app, Length::Fill),
            ))
            .push(divider(app, Divider::List))
            .push(framed(app, Zone::Card, Length::Fill, card_pane(app)))
            .into(),
        Layout::Narrow => match st.pane {
            Pane::List => framed(app, Zone::List, Length::Fill, list_pane(app, Length::Fill)),
            Pane::Card => framed(app, Zone::Card, Length::Fill, card_pane(app)),
        },
    };
    if st.layout != Layout::Wide && st.sidebar_open {
        let scrim = mouse_area(
            widget::space::horizontal()
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .on_press(Message::ToggleSidebar);
        let overlay = row::with_capacity(2).push(overlay_sidebar(app)).push(scrim);
        return cosmic::iced::widget::stack([under_bars(app, base), overlay.into()]).into();
    }
    under_bars(app, base)
}

/// What the sign-in button leads to.
pub(crate) fn next_steps(held: bool, google: bool) -> String {
    if !held {
        fl!("password-next")
    } else if google {
        format!("{} {}", fl!("sign-in-next"), fl!("sign-in-google"))
    } else {
        fl!("sign-in-next")
    }
}

/// The panes, with a bar across all of them for each signed-out account. With nothing but signed-out books
/// in scope, the empty state says so instead.
fn under_bars<'a>(app: &'a App, panes: Element<'a, Message>) -> Element<'a, Message> {
    let st = &app.state;
    let narrow = st.layout == Layout::Narrow;
    let bars = st.sign_in_bars();
    if bars.is_empty() || st.list_view() == ListView::EmptyScope {
        return panes;
    }
    let sp = theme::spacing();
    let mut col = column::with_capacity(bars.len()).spacing(sp.space_xxs);
    for n in bars {
        let stale = match n.what {
            Lists::Missing => fl!("account-contacts-missing"),
            Lists::Saved | Lists::None => fl!("account-contacts-saved"),
        };
        let held = st.held(&n.uid);
        let what = if held {
            fl!("account-signed-out", name = n.name.as_str())
        } else {
            fl!("account-password", name = n.name.as_str())
        };
        col = col.push(
            account_bar::Bar {
                message: format!("{what} {stale}"),
                hint: Some(next_steps(held, st.is_google(&n.uid))),
                action: held.then(|| (fl!("sign-in"), Message::OpenAccounts)),
                close: Some((fl!("close"), Message::CloseSignIn(n.uid))),
            }
            .view(narrow),
        );
    }
    column::with_capacity(2)
        .spacing(sp.space_xxs)
        .push(container(col).padding([sp.space_xxs, sp.space_xs]))
        .push(panes)
        .into()
}

/// The line between two panes. Dragging it sets the width of the pane before it; a double click restores the
/// default. It is drawn in the theme's divider color, stronger while hovered or dragged.
fn divider(app: &App, which: Divider) -> Element<'_, Message> {
    let active =
        app.divider_hover == Some(which) || app.divider_drag.is_some_and(|d| d.which == which);
    let line = container(widget::space::horizontal())
        .width(Length::Fixed(if active { 2.0 } else { 1.0 }))
        .height(Length::Fill)
        .class(theme::Container::custom(move |t| {
            let c = t.cosmic();
            let color = if active {
                let mut on: cosmic::iced::Color = c.on_bg_color().into();
                on.a = 0.5;
                on
            } else {
                c.bg_divider().into()
            };
            cosmic::iced::widget::container::Style {
                background: Some(color.into()),
                ..Default::default()
            }
        }));
    mouse_area(
        container(line)
            .width(Length::Fixed(DIVIDER_W))
            .height(Length::Fill)
            .align_x(Alignment::Center),
    )
    .on_press(Message::DividerPress(which))
    .on_double_press(Message::DividerReset(which))
    .on_enter(Message::DividerHover(Some(which)))
    .on_exit(Message::DividerHover(None))
    .interaction(cosmic::iced::mouse::Interaction::ResizingHorizontally)
    .into()
}

/// A pane with room for the focus mark: a ring in the accent color while the pane is the active one and the last
/// input came from the keyboard. The room is kept when there is no ring, so nothing shifts.
fn framed<'a>(
    app: &App,
    zone: Zone,
    width: Length,
    pane: Element<'a, Message>,
) -> Element<'a, Message> {
    let marked = app.marked_zone() == Some(zone);
    container(pane)
        .padding(FOCUS_RING)
        .width(width)
        .height(Length::Fill)
        .class(theme::Container::custom(move |t| {
            let c = t.cosmic();
            cosmic::iced::widget::container::Style {
                border: cosmic::iced::Border {
                    radius: c.corner_radii.radius_s.into(),
                    // Nothing is drawn while the pane is not marked; only its room stays.
                    width: if marked { FOCUS_RING } else { 0.0 },
                    color: c.accent.base.into(),
                },
                ..Default::default()
            }
        }))
        .into()
}

/// Width of the focus ring.
const FOCUS_RING: f32 = 2.0;

fn overlay_sidebar(app: &App) -> Element<'_, Message> {
    container(framed(
        app,
        Zone::Sidebar,
        Length::Shrink,
        sidebar(app, layout::SIDEBAR_W),
    ))
    .class(theme::Container::Dialog(true))
    .height(Length::Fill)
    .into()
}

// ---- sidebar

enum Trailing {
    Count(usize),
    Lock,
    Warning(&'static str),
}

fn sidebar_item<'a>(
    icon_name: &'static str,
    label: String,
    trailing: Trailing,
    selected: bool,
    nav: Nav,
    book_menu: Option<&'a HashMap<KeyBind, MenuAction>>,
) -> Element<'a, Message> {
    let sp = theme::spacing();
    let mut r = row::with_capacity(4)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(icon::from_name(icon_name).size(16))
        .push(one_line(text::body(label)).width(Length::Fill));
    r = match trailing {
        Trailing::Count(n) => r.push(text::caption(n.to_string())),
        Trailing::Lock => r.push(icon::from_name("changes-prevent-symbolic").size(14)),
        Trailing::Warning(name) => r.push(account_bar::mark_with(name, 16)),
    };
    let item = button::custom(r)
        .padding([sp.space_xs, sp.space_xs])
        .width(Length::Fill)
        .class(theme::Button::ListItem([8.0; 4]))
        .selected(selected)
        .on_press(Message::Nav(nav));
    match book_menu {
        Some(keybinds) => widget::context_menu(
            item,
            Some(widget::menu::items(
                keybinds,
                vec![Item::Button(
                    fl!("menu-accounts"),
                    None,
                    MenuAction::Accounts,
                )],
            )),
        )
        .on_surface_action(Message::Surface)
        .into(),
        None => item.into(),
    }
}

fn sidebar(app: &App, width: f32) -> Element<'_, Message> {
    let st = &app.state;
    let sp = theme::spacing();
    let mut col = column::with_capacity(8).spacing(sp.space_xxxs);
    col = col.push(sidebar_item(
        "system-users-symbolic",
        fl!("nav-all"),
        Trailing::Count(st.all_count()),
        st.nav == Nav::All,
        Nav::All,
        None,
    ));
    let books = st.books();
    if !books.is_empty() {
        col = col.push(section_heading(fl!("nav-books")));
    }
    for b in books {
        let link = st.sign_in_link(&b.book.uid);
        let trailing = match b.book.status {
            Status::NeedsSignIn => Trailing::Warning("dialog-warning-symbolic"),
            Status::Error => Trailing::Warning("dialog-error-symbolic"),
            Status::Offline => Trailing::Warning("network-offline-symbolic"),
            _ if !b.book.writable => Trailing::Lock,
            _ => Trailing::Count(st.book_count(&b.book.uid)),
        };
        let icon_name = if b.book.account.is_empty() {
            "computer-symbolic"
        } else {
            "folder-remote-symbolic"
        };
        let nav = Nav::Book(b.book.uid.clone());
        col = col.push(sidebar_item(
            icon_name,
            b.book.name.clone(),
            trailing,
            st.nav == nav,
            nav,
            Some(app.keybinds_ref()),
        ));
        if link {
            col =
                col.push(
                    container(button::link(fl!("sign-in")).on_press(Message::OpenAccounts))
                        .padding([0, sp.space_xs, sp.space_xxs, sp.space_l]),
                );
        }
    }
    if !st.groups().is_empty() {
        col = col.push(section_heading(fl!("nav-groups")));
    }
    for (g, n) in st.groups() {
        let nav = Nav::Group(g.clone());
        col = col.push(sidebar_item(
            "folder-symbolic",
            g.clone(),
            Trailing::Count(*n),
            st.nav == nav,
            nav,
            None,
        ));
    }
    let unsaved = app.ed.unsaved();
    if unsaved > 0 {
        col = col.push(section_heading(fl!("nav-unsaved")));
        col = col.push(
            button::custom(
                row::with_capacity(3)
                    .spacing(sp.space_xs)
                    .align_y(Alignment::Center)
                    .push(icon::from_name("document-edit-symbolic").size(16))
                    .push(text::body(fl!("nav-unsaved-changes")).width(Length::Fill))
                    .push(text::caption(unsaved.to_string())),
            )
            .padding([sp.space_xxs, sp.space_xs])
            .width(Length::Fill)
            .class(theme::Button::ListItem([8.0; 4]))
            .on_press(Message::Edit(EditMsg::Reopen(None))),
        );
    }
    let accounts = button::custom(
        row::with_capacity(2)
            .spacing(sp.space_xs)
            .align_y(Alignment::Center)
            .push(icon::from_name("avatar-default-symbolic").size(16))
            .push(one_line(text::body(fl!("menu-accounts"))).width(Length::Fill)),
    )
    .padding([sp.space_xs, sp.space_xs])
    .width(Length::Fill)
    .class(theme::Button::ListItem([8.0; 4]))
    .on_press(Message::OpenAccounts);
    let body = column::with_capacity(3)
        .push(widget::scrollable(col.padding([0, sp.space_xxs, 0, 0])).height(Length::Fill))
        .push(widget::divider::horizontal::default())
        .push(container(accounts).padding([sp.space_xxs, sp.space_xxs, 0, 0]));
    container(body)
        .width(Length::Fixed(width))
        .height(Length::Fill)
        .padding([sp.space_xxs, 0, sp.space_xxs, sp.space_xxs])
        .into()
}

fn section_heading<'a>(label: String) -> Element<'a, Message> {
    let sp = theme::spacing();
    container(text::caption_heading(label))
        .padding([sp.space_s, sp.space_xs, sp.space_xxs, sp.space_xs])
        .into()
}

// ---- list

/// The service banners that sit above the list.
fn banners(app: &App) -> Vec<Element<'_, Message>> {
    let st = &app.state;
    let mut out = Vec::new();
    if !st.failed_books().is_empty() && st.list_view() != ListView::BookFailed {
        out.push(banner(
            fl!("book-failed", books = failed_names(st)),
            Some((fl!("try-again"), Message::Retry)),
        ));
    }
    if let Some(u) = st.service_banner() {
        out.push(banner(
            unavailable_text(u),
            Some((fl!("try-again"), Message::Retry)),
        ));
    }
    out
}

/// What fills the list when there are no rows to show; `None` when there are rows.
fn message(app: &App) -> Option<Element<'static, Message>> {
    let st = &app.state;
    Some(match st.list_view() {
        ListView::Rows => return None,
        ListView::Loading => {
            let label = if app.loading_label() {
                fl!("loading")
            } else {
                String::new()
            };
            placeholder("system-users-symbolic", label, String::new(), None)
        }
        ListView::Unavailable(u) => placeholder(
            "dialog-warning-symbolic",
            fl!("unavailable-title"),
            unavailable_text(u),
            Some((fl!("try-again"), Message::Retry)),
        ),
        ListView::NoContacts => {
            let mut actions = Vec::new();
            if app.accounts_installed() {
                actions.push((fl!("online-accounts"), Message::OpenAccounts));
            }
            if !app.writable_books().1.is_empty() {
                actions.push((fl!("menu-new"), Message::Menu(MenuAction::NewContact)));
                actions.push((fl!("menu-import"), Message::Menu(MenuAction::Import)));
            }
            placeholder(
                "system-users-symbolic",
                fl!("empty-title"),
                fl!("empty-body"),
                actions,
            )
        }
        ListView::EmptyScope if !st.sign_in_books().is_empty() => placeholder(
            "dialog-warning-symbolic",
            fl!("empty-sign-in"),
            fl!("empty-sign-in-body"),
            Some((fl!("sign-in"), Message::OpenAccounts)).filter(|_| app.accounts_installed()),
        ),
        ListView::EmptyScope => placeholder(
            "system-users-symbolic",
            fl!("empty-scope"),
            String::new(),
            // A new contact lands here only when this is a book that takes one.
            match &st.nav {
                Nav::Book(uid) if app.writable_books().1.contains(uid) => {
                    Some((fl!("menu-new"), Message::Menu(MenuAction::NewContact)))
                }
                _ => None,
            },
        ),
        ListView::BookFailed => placeholder(
            "dialog-error-symbolic",
            fl!("book-failed", books = failed_names(st)),
            fl!("book-failed-body"),
            Some((fl!("try-again"), Message::Retry)),
        ),
        ListView::NoMatches => match st.scope_name() {
            Some(scope) => placeholder(
                "system-search-symbolic",
                fl!("no-matches-in", scope = scope),
                String::new(),
                Some((fl!("search-all"), Message::SearchEverywhere)),
            ),
            None => placeholder(
                "system-search-symbolic",
                fl!("no-matches"),
                String::new(),
                None,
            ),
        },
    })
}

fn list_pane(app: &App, width: Length) -> Element<'_, Message> {
    let st = &app.state;
    let sp = theme::spacing();
    let mut col = column::with_capacity(5)
        .spacing(sp.space_xxs)
        .width(width)
        .height(Length::Fill);
    if st.layout == Layout::Narrow {
        col = col.push(search_field(app, Length::Fill));
    }
    for b in banners(app) {
        col = col.push(b);
    }
    col.push(message(app).unwrap_or_else(|| rows(app))).into()
}

fn failed_names(st: &crate::state::State) -> String {
    st.failed_books()
        .iter()
        .map(|b| b.book.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// With no rows to list, one message is centered over the list and card panes together.
fn message_pane(app: &App) -> Element<'_, Message> {
    let sp = theme::spacing();
    let mut col = column::with_capacity(3)
        .spacing(sp.space_xxs)
        .width(Length::Fill)
        .height(Length::Fill);
    for b in banners(app) {
        col = col.push(b);
    }
    col.push(message(app).expect("there is a message when there are no rows"))
        .into()
}

fn unavailable_text(u: Unavailable) -> String {
    match u {
        Unavailable::NotInstalled => fl!("unavailable-not-installed"),
        Unavailable::NoBus => fl!("unavailable-no-bus"),
        Unavailable::NotResponding => fl!("unavailable-not-responding"),
        Unavailable::ServiceLost => fl!("unavailable-lost"),
    }
}

fn banner(message: String, action: Option<(String, Message)>) -> Element<'static, Message> {
    banner_with(message, action, None)
}

/// A banner with up to two buttons.
pub(crate) fn banner_with(
    message: String,
    action: Option<(String, Message)>,
    second: Option<(String, Message)>,
) -> Element<'static, Message> {
    let sp = theme::spacing();
    let mut body = column::with_capacity(2)
        .spacing(sp.space_xs)
        .width(Length::Fill)
        .push(text::body(message));
    let mut buttons = row::with_capacity(2).spacing(sp.space_xs);
    let mut any = false;
    for (label, msg) in action.into_iter().chain(second) {
        buttons = buttons.push(button::standard(label).on_press(msg));
        any = true;
    }
    if any {
        body = body.push(buttons);
    }
    let r = row::with_capacity(2)
        .spacing(sp.space_xs)
        .push(icon::from_name("dialog-warning-symbolic").size(20))
        .push(body);
    container(r)
        .padding(sp.space_xs)
        .width(Length::Fill)
        .class(theme::Container::custom(|t| {
            let c = t.cosmic();
            let mut tint: cosmic::iced::Color = c.warning.base.into();
            tint.a = 0.25;
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(tint)),
                border: cosmic::iced::Border {
                    radius: c.corner_radii.radius_s.into(),
                    width: 1.0,
                    color: c.warning.base.into(),
                },
                ..Default::default()
            }
        }))
        .into()
}

fn placeholder(
    icon_name: &'static str,
    title: String,
    body: String,
    actions: impl IntoIterator<Item = (String, Message)>,
) -> Element<'static, Message> {
    let sp = theme::spacing();
    let mut col = column::with_capacity(6)
        .spacing(sp.space_s)
        .align_x(Alignment::Center)
        .max_width(280)
        .push(icon::from_name(icon_name).size(48));
    if !title.is_empty() {
        col = col.push(text::title4(title).align_x(Alignment::Center));
    }
    if !body.is_empty() {
        col = col.push(text::body(body).align_x(Alignment::Center));
    }
    for (label, msg) in actions {
        col = col.push(button::standard(label).on_press(msg));
    }
    container(col)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .padding(sp.space_s)
        .into()
}

fn rows(app: &App) -> Element<'_, Message> {
    let st = &app.state;
    let sp = theme::spacing();
    let lines = st.lines();
    let range = lines.built(st.offset, st.view_h);
    let selected_line = st.selected().and_then(|id| lines.position(id));
    let strip = st.query.trim().is_empty() && !lines.is_empty();
    let space = |h: f32| -> Element<'_, Message> { widget::space::vertical().height(h).into() };
    let mut col = column::with_capacity(range.len() + 2).push(space(lines.top(range.start)));
    for i in range.clone() {
        col = col.push(match &lines.items()[i] {
            Line::Heading(h) => heading(*h),
            Line::Contact(id) => contact_row(app, id, lines.separator_after(i, selected_line)),
        });
    }
    col = col.push(space(lines.total() - lines.top(range.end)));
    // The scrollbar sits in the right padding; the strip, when shown, takes the room left of it.
    let right = f32::from(sp.space_s) + if strip { STRIP_W } else { 0.0 };
    let list = widget::scrollable(
        container(col)
            .width(Length::Fill)
            .padding([0.0, right, 0.0, 0.0]),
    )
    .id(app.scroll_id.clone())
    .on_scroll(Message::Scrolled)
    .width(Length::Fill)
    .height(Length::Fill);
    if lines.is_empty() {
        return list.into();
    }
    let top = lines.pinned_heading(st.offset, st.view_h).map(|h| {
        container(
            container(heading(h))
                .width(Length::Fill)
                .class(theme::Container::custom(|t| {
                    cosmic::iced::widget::container::Style {
                        background: Some(cosmic::iced::Background::Color(
                            t.cosmic().bg_color().into(),
                        )),
                        ..Default::default()
                    }
                })),
        )
        .padding([0.0, f32::from(sp.space_s), 0.0, 0.0])
        .width(Length::Fill)
    });
    let mut layers: Vec<Element<'_, Message>> = vec![list.into()];
    layers.extend(top.map(Element::from));
    if strip {
        layers.push(
            container(letter_strip(app))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .padding([0.0, f32::from(sp.space_s), 0.0, 0.0])
                .into(),
        );
    }
    cosmic::iced::widget::stack(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Secondary text: the theme's mid-neutral.
fn muted(t: &cosmic::Theme) -> cosmic::iced::widget::text::Style {
    cosmic::iced::widget::text::Style {
        color: Some(t.cosmic().palette.neutral_8.into()),
        ..Default::default()
    }
}

/// The look of a list row's button: the theme's list item, with an accent tint when selected.
fn row_button(selected: bool) -> theme::Button {
    use cosmic::widget::button::{Catalog, Style};
    let base = || theme::Button::ListItem([8.0; 4]);
    let tint = move |t: &cosmic::Theme, mut s: Style| {
        if selected {
            // The accent over the list, as strong as the theme's own translucent overlays.
            let mut c: cosmic::iced::Color = t.cosmic().accent.base.into();
            c.a = t.cosmic().small_widget_divider().alpha;
            s.background = Some(cosmic::iced::Background::Color(c));
        }
        s
    };
    theme::Button::Custom {
        active: Box::new(move |f, t| tint(t, t.active(f, false, &base()))),
        disabled: Box::new(move |t| t.disabled(&base())),
        hovered: Box::new(move |f, t| tint(t, t.hovered(f, false, &base()))),
        pressed: Box::new(move |f, t| tint(t, t.pressed(f, false, &base()))),
    }
}

fn heading<'a>(h: Heading) -> Element<'a, Message> {
    let sp = theme::spacing();
    container(text::caption_heading(h.0.to_string()).class(theme::Text::Custom(muted)))
        .padding([0, sp.space_xs, 0, sp.space_xs])
        .height(Length::Fixed(HEAD_H))
        .align_y(Alignment::End)
        .width(Length::Fill)
        .into()
}

fn letter_strip(app: &App) -> Element<'_, Message> {
    let present = app.state.lines().headings();
    let entries = names::strip_entries(&present);
    let mut col = column::with_capacity(entries.len())
        .align_x(Alignment::Center)
        .width(Length::Fixed(STRIP_W))
        .height(Length::Fill);
    for slot in layout::strip_slots(entries.len(), app.state.view_h) {
        let (label, target) = match slot {
            StripSlot::Letter(i) => (
                entries[i].0.to_string(),
                names::jump_target(&entries, &present, i),
            ),
            StripSlot::Dot => ("\u{b7}".to_string(), None),
        };
        let cell = container(text::caption(label))
            .width(Length::Fill)
            .height(Length::FillPortion(1))
            .center(Length::Fill);
        col = col.push(match target {
            Some(h) => mouse_area(cell).on_press(Message::Letter(h)).into(),
            None => Element::from(cell),
        });
    }
    col.into()
}

pub(crate) fn avatar<'a>(
    app: &App,
    id: &ContactId,
    initials: &str,
    kind: Kind,
    size: f32,
    big: bool,
) -> Element<'a, Message> {
    let handle = if big {
        app.big_photo(id)
    } else {
        app.photo(id)
    };
    if let Some(h) = handle {
        return widget::image(h.clone())
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .into();
    }
    let inner: Element<'a, Message> = match kind {
        Kind::MailingList | Kind::AppleGroup => icon::from_name("system-users-symbolic")
            .size((size * 0.5) as u16)
            .into(),
        _ if initials.is_empty() => icon::from_name("avatar-default-symbolic")
            .size((size * 0.5) as u16)
            .into(),
        _ => text(initials.to_string()).size(size * 0.36).into(),
    };
    container(inner)
        .center(Length::Fixed(size))
        .class(theme::Container::custom(move |t| {
            let c = t.cosmic();
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(c.palette.neutral_3.into())),
                text_color: Some(c.palette.neutral_9.into()),
                icon_color: Some(c.palette.neutral_9.into()),
                border: cosmic::iced::Border {
                    radius: (size / 2.0).into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

/// Body text is 1.5 lines high in libcosmic's text presets; the size is the app's default text size.
const BODY_LINE_RATIO: f32 = 1.5;

/// The name line of a row, with the byte range `bold` drawn bold.
fn name_title<'a>(
    name: &str,
    bold: Option<std::ops::Range<usize>>,
    weak: bool,
) -> Element<'a, Message> {
    let Some(r) = bold else {
        let t = one_line(text::body(name.to_string())).width(Length::Fill);
        return if weak {
            t.class(theme::Text::Default).into()
        } else {
            t.into()
        };
    };
    let part = |s: &str,
                bold: bool|
     -> cosmic::iced::widget::text::Span<'a, Message, cosmic::iced::Font> {
        let sp = cosmic::iced::widget::span(s.to_string());
        if bold {
            sp.font(cosmic::font::bold())
        } else {
            sp
        }
    };
    let spans = vec![
        part(&name[..r.start], false),
        part(&name[r.clone()], true),
        part(&name[r.end..], false),
    ];
    cosmic::iced::widget::rich_text(spans)
        .line_height(cosmic::iced::widget::text::LineHeight::Relative(
            BODY_LINE_RATIO,
        ))
        .font(cosmic::font::default())
        .wrapping(Wrapping::None)
        .ellipsize(Ellipsize::End(EllipsizeHeightLimit::Lines(1)))
        .width(Length::Fill)
        .into()
}

fn contact_row<'a>(app: &'a App, id: &ContactId, separator: bool) -> Element<'a, Message> {
    let st = &app.state;
    let sp = theme::spacing();
    let Some(e) = st.directory().get(id) else {
        return widget::space::vertical().height(ROW_H).into();
    };
    let c = e.contact();
    let name = names::display_name(c, st.config.name_order);
    let sub = match names::subtitle(c) {
        Subtitle::Company(s) => s,
        Subtitle::MailingList => fl!("subtitle-list"),
        Subtitle::Group => fl!("subtitle-group"),
        Subtitle::None => String::new(),
    };
    let weak = matches!(
        c.name_source,
        contacts_core::NameSource::Unnamed
            | contacts_core::NameSource::Phone
            | contacts_core::NameSource::Email
    );
    let selected = st.selected() == Some(id);
    let title = name_title(
        &name,
        names::row_bold(c, st.config.name_order, selected),
        weak,
    );
    let body = row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(avatar(
            app,
            id,
            &names::contact_initials(c),
            c.kind,
            ROW_PHOTO,
            false,
        ))
        .push(
            column::with_capacity(2)
                .width(Length::Fill)
                .push(title)
                .push_maybe((!sub.is_empty()).then(|| {
                    one_line(text::caption(sub).class(theme::Text::Custom(muted)))
                        .width(Length::Fill)
                })),
        );
    let marker = app.draft_state(id).map(|s| {
        let (name, tip) = match s {
            contacts_core::DraftState::WaitingToSync => {
                ("emblem-synchronizing-symbolic", fl!("waiting-to-sync"))
            }
            _ => ("document-edit-symbolic", fl!("draft-marker")),
        };
        widget::tooltip(
            icon::from_name(name).size(16),
            text::caption(tip),
            widget::tooltip::Position::Left,
        )
    });
    let body = row::with_capacity(2)
        .spacing(sp.space_xs)
        .align_y(Alignment::Center)
        .push(body.width(Length::Fill))
        .push_maybe(marker);
    let button = button::custom(container(body).height(Length::Fill).center_y(Length::Fill))
        .padding([0, sp.space_xs])
        .width(Length::Fill)
        .height(Length::Fixed(ROW_H - SEPARATOR_H))
        .class(row_button(selected))
        .selected(selected)
        .on_press(Message::Select(id.clone()));
    // The line under a row starts at the name, under the picture's right edge.
    let line: Element<'a, Message> = if separator {
        container(widget::space::vertical().height(SEPARATOR_H))
            .width(Length::Fill)
            .class(theme::Container::custom(|t| {
                cosmic::iced::widget::container::Style {
                    background: Some(cosmic::iced::Background::Color(
                        t.cosmic().bg_divider().into(),
                    )),
                    ..Default::default()
                }
            }))
            .into()
    } else {
        widget::space::vertical().height(SEPARATOR_H).into()
    };
    let inset = f32::from(sp.space_xs) * 2.0 + ROW_PHOTO;
    column::with_capacity(2)
        .push(button)
        .push(
            row::with_capacity(2)
                .push(widget::space::horizontal().width(inset))
                .push(container(line).width(Length::Fill).padding([
                    0.0,
                    f32::from(sp.space_xs),
                    0.0,
                    0.0,
                ])),
        )
        .into()
}

// ---- card

fn card_pane(app: &App) -> Element<'_, Message> {
    let st = &app.state;
    let sp = theme::spacing();
    if let Some(s) = &app.ed.session {
        return crate::edit_view::form(app, s);
    }
    let Some(view) = app.card() else {
        if !matches!(st.list_view(), ListView::Rows) {
            return widget::space::horizontal().width(Length::Fill).into();
        }
        let msg = if st.card_gone {
            fl!("card-gone")
        } else {
            fl!("card-none")
        };
        return container(text::body(msg)).center(Length::Fill).into();
    };
    let id = st.selected().cloned().expect("a card has a selection");
    let mut col = column::with_capacity(12)
        .spacing(TILE_GAP)
        .width(Length::Fill)
        .max_width(620);

    let key = crate::edit_app::key_of(&id);
    match app.draft_state(&id) {
        Some(contacts_core::DraftState::WaitingToSync) => {
            col = col.push(
                row::with_capacity(2)
                    .spacing(sp.space_xxs)
                    .align_y(Alignment::Center)
                    .push(icon::from_name("emblem-synchronizing-symbolic").size(16))
                    .push(text::body(fl!("waiting-to-sync"))),
            );
        }
        Some(contacts_core::DraftState::Replaced) => {
            col = col.push(banner_with(
                fl!("notice-replaced", name = view.name.clone()),
                Some((
                    fl!("edit-review"),
                    Message::Edit(EditMsg::Reopen(Some(key.clone()))),
                )),
                Some((
                    fl!("edit-discard"),
                    Message::Edit(EditMsg::DiscardDraft(key.clone())),
                )),
            ));
        }
        Some(_) => {
            col = col.push(banner_with(
                fl!("draft-banner"),
                Some((
                    fl!("draft-continue"),
                    Message::Edit(EditMsg::Reopen(Some(key.clone()))),
                )),
                Some((
                    fl!("edit-discard"),
                    Message::Edit(EditMsg::DiscardDraft(key.clone())),
                )),
            ));
        }
        None => {}
    }
    let mut buttons: Vec<Element<'_, Message>> = Vec::new();
    if !view.read_only && !matches!(view.kind, Kind::MailingList | Kind::AppleGroup) {
        buttons.push(
            button::standard(fl!("edit-button"))
                .leading_icon(icon::from_name("document-edit-symbolic").size(16))
                .on_press(Message::Edit(EditMsg::Begin))
                .into(),
        );
        buttons.push(
            button::standard(fl!("delete-button"))
                .leading_icon(icon::from_name("edit-delete-symbolic").size(16))
                .on_press(Message::Edit(EditMsg::Delete))
                .into(),
        );
    }
    let mut head = column::with_capacity(3)
        .spacing(sp.space_xxxs)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .push(text::title3(view.name.clone()).align_x(Alignment::Center));
    if !view.department.is_empty() {
        head = head.push(text::body(view.department.clone()));
    }
    match view.kind {
        Kind::MailingList => head = head.push(text::caption(fl!("subtitle-list"))),
        Kind::AppleGroup => head = head.push(text::caption(fl!("subtitle-group"))),
        _ => {}
    }
    let photo = avatar(app, &id, &view.initials, view.kind, CARD_PHOTO, true);

    let mut actions = row::with_capacity(view.actions.len()).spacing(sp.space_s);
    for (kind, launch) in &view.actions {
        let (label, icon_name) = match kind {
            ActionKind::Mail => (fl!("action-mail"), "mail-send-symbolic"),
            ActionKind::Call => (fl!("action-call"), "call-start-symbolic"),
            ActionKind::Message => (fl!("action-message"), "mail-message-new-symbolic"),
            ActionKind::Map => (fl!("action-map"), "mark-location-symbolic"),
            ActionKind::Web => (fl!("action-web"), "web-browser-symbolic"),
        };
        actions = actions.push(round_button(icon_name, label, launch.clone()));
    }
    // The name and the round buttons are centered in the room under the picture that the form's name inputs take.
    let room = crate::layout::HEADER_H - CARD_PHOTO - sp.space_xs as f32;
    col = col.push(crate::form_row::header(
        photo,
        container(
            column::with_capacity(2)
                .spacing(sp.space_s)
                .align_x(Alignment::Center)
                .width(Length::Fill)
                .push(head)
                .push_maybe((!view.actions.is_empty()).then_some(actions)),
        )
        .width(Length::Fill)
        .center_y(Length::Fixed(room))
        .into(),
    ));

    for (i, f) in view.work.iter().chain(view.fields.iter()).enumerate() {
        col = col.push(field_row(app, i, f));
    }
    if !view.groups.is_empty() {
        col = col.push(field(
            Slot::Line,
            caption(fl!("add-categories")),
            top_text(text::body(view.groups.join(", "))),
            None,
            None,
        ));
    }
    if !view.notes.is_empty() {
        col = col.push(field(
            Slot::Notes,
            caption(fl!("add-notes")),
            notes_text(widget::selectable_text(view.notes.clone())),
            None,
            None,
        ));
    }
    if !view.members.is_empty() {
        let mut list = widget::list_column();
        for m in &view.members {
            let label = if m.name.is_empty() {
                m.email.clone()
            } else {
                m.name.clone()
            };
            let r = column::with_capacity(2).push(text::body(label)).push_maybe(
                (!m.name.is_empty() && !m.email.is_empty()).then(|| text::caption(m.email.clone())),
            );
            let b: Element<'_, Message> = match &m.open {
                Some(id) => button::custom(r)
                    .class(theme::Button::Text)
                    .on_press(Message::Show(id.clone()))
                    .into(),
                None => r.into(),
            };
            list = list.add(b);
        }
        col = col.push(section(fl!("section-members"), list.into()));
    }
    if let Some(book) = &view.book_name {
        let mut r = row::with_capacity(2)
            .spacing(sp.space_xxs)
            .align_y(Alignment::Center);
        if view.read_only {
            r = r.push(icon::from_name("changes-prevent-symbolic").size(14));
        }
        r = r.push(text::caption(fl!("saved-in", book = book.clone())));
        col = col.push(r);
    }
    crate::form_row::pane(None, buttons, col.into(), app.card_scroll_id.clone())
}

fn section<'a>(title: String, body: Element<'a, Message>) -> Element<'a, Message> {
    let sp = theme::spacing();
    column::with_capacity(2)
        .spacing(sp.space_xxs)
        .push(text::caption_heading(title))
        .push(body)
        .into()
}

fn default_label(kind: FieldKind) -> String {
    match kind {
        FieldKind::Phone => fl!("label-phone"),
        FieldKind::Email => fl!("label-email"),
        FieldKind::Address => fl!("label-address"),
        FieldKind::Url => fl!("label-website"),
        FieldKind::Messaging => fl!("label-chat"),
        FieldKind::Social => fl!("label-profile"),
        FieldKind::Date => fl!("label-date"),
        FieldKind::Related => fl!("label-related"),
        FieldKind::Nickname => fl!("add-nickname"),
        FieldKind::Company => fl!("add-company"),
        FieldKind::Title => fl!("add-title"),
        FieldKind::Role => fl!("add-role"),
    }
}

/// The label of a card row, written as the form's label menu writes it.
pub(crate) fn label_of(f: &Field) -> String {
    crate::edit_view::label_title(&if f.label.is_empty() {
        default_label(f.kind)
    } else {
        f.label.clone()
    })
}

/// A round icon button with a tooltip.
fn round_button<'a>(
    icon_name: &str,
    label: String,
    launch: crate::actions::Launch,
) -> Element<'a, Message> {
    button::icon(icon::from_name(icon_name.to_string()).size(20))
        .padding(10)
        .class(theme::Button::Standard)
        .tooltip(label)
        .on_press(Message::Launch(launch))
        .into()
}

/// The icon and tooltip of the button at the right edge of a tile whose value opens something.
fn action_of(f: &Field) -> Option<(&'static str, String)> {
    if matches!(f.click, None | Some(crate::actions::Launch::Copy(_))) {
        return None;
    }
    match f.kind {
        FieldKind::Phone => Some(("call-start-symbolic", fl!("action-call"))),
        FieldKind::Email => Some(("mail-send-symbolic", fl!("action-mail"))),
        FieldKind::Address => Some(("mark-location-symbolic", fl!("action-map"))),
        FieldKind::Url | FieldKind::Social => Some(("web-browser-symbolic", fl!("action-web"))),
        _ => None,
    }
}

fn field_row<'a>(app: &App, i: usize, f: &Field) -> Element<'a, Message> {
    let text_of = |s: String| text::body(s).wrapping(Wrapping::WordOrGlyph);
    let value: Element<'a, Message> = match &f.click {
        Some(l) if !matches!(l, crate::actions::Launch::Copy(_)) || f.kind != FieldKind::Date => {
            button::custom(text_of(f.text.clone()))
                .padding(0)
                .class(theme::Button::Link)
                .on_press(Message::Launch(l.clone()))
                .into()
        }
        _ => text_of(f.text.clone()).into(),
    };
    let shown = app.hovered() == Some(i);
    let copy = f.copyable.then(|| -> Element<'a, Message> {
        button::icon(icon::from_name("edit-copy-symbolic").size(16))
            .tooltip(fl!("copy"))
            .on_press(Message::Launch(crate::actions::copy(&f.raw)))
            .class(copy_class(shown))
            .into()
    });
    let action = action_of(f)
        .zip(f.click.clone())
        .map(|((name, label), l)| round_button(name, label, l));
    mouse_area(field(
        f.slot,
        caption(label_of(f)),
        top_text(value),
        copy,
        action,
    ))
    .on_enter(Message::Hover(Some(i)))
    .on_exit(Message::Hover(None))
    .into()
}

/// The copy button shows while its row is hovered or the button has keyboard focus.
fn copy_class(shown: bool) -> theme::Button {
    use cosmic::widget::button::Catalog;
    theme::Button::Custom {
        active: Box::new(move |focused, t| {
            let mut s = t.active(focused, false, &theme::Button::Icon);
            if !shown && !focused {
                // The icon takes the color of the card behind it; a transparent color falls back to black.
                s.icon_color = Some(t.cosmic().background(false).component.base.into());
                s.background = None;
            }
            s
        }),
        disabled: Box::new(|t| t.disabled(&theme::Button::Icon)),
        hovered: Box::new(|focused, t| t.hovered(focused, false, &theme::Button::Icon)),
        pressed: Box::new(|focused, t| t.pressed(focused, false, &theme::Button::Icon)),
    }
}

// ---- settings

pub fn settings(app: &App) -> Element<'_, Message> {
    let (sort, names, map) = app.choices();
    let cfg = &app.state.config;
    let sort_at = match cfg.sort {
        crate::settings::SortBy::First => 0,
        crate::settings::SortBy::Last => 1,
    };
    let names_at = match cfg.name_order {
        NameOrder::FirstLast => 0,
        NameOrder::LastFirst => 1,
    };
    let map_at = match cfg.map {
        crate::actions::MapChoice::Automatic => 0,
        crate::actions::MapChoice::OpenStreetMap => 1,
        crate::actions::MapChoice::GeoApp => 2,
    };
    widget::settings::view_column(vec![
        widget::settings::section()
            .title(fl!("settings-sorting"))
            .add(widget::settings::item(
                fl!("settings-sort"),
                widget::dropdown(sort, Some(sort_at), Message::SetSort),
            ))
            .add(widget::settings::item(
                fl!("settings-names"),
                widget::dropdown(names, Some(names_at), Message::SetNames),
            ))
            .into(),
        widget::settings::section()
            .title(fl!("settings-new-contacts"))
            .add(widget::settings::item(
                fl!("settings-default-book"),
                widget::dropdown(
                    app.writable_books().0,
                    app.writable_books()
                        .1
                        .iter()
                        .position(|u| *u == cfg.default_book)
                        .or_else(|| {
                            app.writable_books()
                                .1
                                .iter()
                                .position(|u| u == crate::decide::LOCAL_BOOK)
                        }),
                    Message::SetDefaultBook,
                ),
            ))
            .into(),
        widget::settings::section()
            .title(fl!("settings-maps"))
            .add(widget::settings::item(
                fl!("settings-map"),
                widget::dropdown(map, Some(map_at), Message::SetMap),
            ))
            .into(),
    ])
    .into()
}
