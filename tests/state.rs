//! The window's state logic with hand-written contacts. No widgets, no EDS.

use std::time::Duration;

use contacts_core::{ContactId, Heading, SortOrder};
use cosmic_ext_contacts::layout::{Layout, Pane, Zone};
use cosmic_ext_contacts::list::{Line, ROW_H};
use cosmic_ext_contacts::settings::{Config, SortBy};
use cosmic_ext_contacts::state::{ListView, Nav, Service, State};
use eds::{Book, CardBatch, Event, Status, Unavailable};
use eds_calendar::health::{Account, State as Health};
use eds_calendar::sign_in::Lists;

fn book(uid: &str, name: &str, writable: bool, status: Status) -> Book {
    Book {
        uid: uid.into(),
        name: name.into(),
        account: String::new(),
        account_uid: format!("acct-{uid}"),
        writable,
        status,
    }
}

fn card(uid: &str, given: &str, family: &str, extra: &str) -> String {
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{given} {family}\r\nN:{family};{given};;;\r\n{extra}END:VCARD\r\n"
    )
}

fn cards(book: &str, added: Vec<String>) -> Event {
    Event::Cards(CardBatch {
        book: book.into(),
        added,
        ..CardBatch::default()
    })
}

fn id(book: &str, uid: &str) -> ContactId {
    ContactId::new(book, uid)
}

fn names(s: &State) -> Vec<String> {
    s.lines()
        .items()
        .iter()
        .map(|l| match l {
            Line::Heading(h) => format!("#{}", h.0),
            Line::Contact(i) => s.directory().get(i).unwrap().contact().display_name.clone(),
        })
        .collect()
}

/// Two books: "Personal" (p) with Ann, Bea, Boris; "Work" (w) with Carl. Loaded, EDS available.
fn loaded() -> State {
    let mut s = State::new(Config::default(), 1080.0);
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        Event::BookFound(book("w", "Work", false, Status::Ready)),
        cards(
            "p",
            vec![
                card("a", "Ann", "Placeholder", "CATEGORIES:Book club\r\n"),
                card("b", "Bea", "Example", "CATEGORIES:Book club,Chess\r\n"),
                card("c", "Boris", "Sample", ""),
            ],
        ),
        cards("w", vec![card("d", "Carl", "Mock", "ORG:Example Co\r\n")]),
        Event::FirstLoadFinished { book: "p".into() },
        Event::FirstLoadFinished { book: "w".into() },
    ]);
    s
}

#[test]
fn contacts_arrive_sorted_under_letter_headings() {
    let s = loaded();
    assert_eq!(
        names(&s),
        [
            "#A",
            "Ann Placeholder",
            "#B",
            "Bea Example",
            "Boris Sample",
            "#C",
            "Carl Mock"
        ]
    );
    assert_eq!(s.all_count(), 4);
    assert_eq!(s.book_count("p"), 3);
    assert_eq!(s.book_count("w"), 1);
    assert_eq!(
        s.groups(),
        [("Book club".to_string(), 2), ("Chess".to_string(), 1)]
    );
    assert_eq!(s.list_view(), ListView::Rows);
}

#[test]
fn headings_for_other_scripts_sort_after_latin() {
    let mut s = loaded();
    s.apply_events([cards(
        "p",
        vec![
            card("e", "Иван", "Петров", ""),
            card("f", "小明", "王", ""),
            card("g", "Zoe", "Test", ""),
        ],
    )]);
    let heads: Vec<Heading> = s.lines().headings();
    let pos = |h: Heading| heads.iter().position(|x| *x == h).unwrap();
    assert!(pos(Heading('C')) < pos(Heading('Z')));
    assert!(pos(Heading('Z')) < pos(Heading('И')));
    assert!(heads.contains(&Heading::CJK));
}

#[test]
fn a_book_scope_shows_only_its_contacts() {
    let mut s = loaded();
    s.set_nav(Nav::Book("w".into()));
    assert_eq!(names(&s), ["#C", "Carl Mock"]);
    s.set_nav(Nav::Group("book club".into()));
    assert_eq!(names(&s), ["#A", "Ann Placeholder", "#B", "Bea Example"]);
    s.set_nav(Nav::All);
    assert_eq!(s.lines().contact_count(), 4);
}

#[test]
fn search_covers_the_chosen_scope_and_has_no_headings() {
    let mut s = loaded();
    s.set_nav(Nav::Book("p".into()));
    s.set_query("example");
    // Carl works at "Example Co" but is in the other book.
    assert_eq!(names(&s), ["Bea Example"]);
    s.search_everywhere();
    assert_eq!(names(&s), ["Bea Example", "Carl Mock"]);
}

#[test]
fn a_search_without_hits_says_so_and_clearing_it_restores_the_list() {
    let mut s = loaded();
    s.set_nav(Nav::Book("w".into()));
    s.set_query("zzzz");
    assert_eq!(s.list_view(), ListView::NoMatches);
    assert_eq!(s.scope_name().as_deref(), Some("Work"));
    s.search_everywhere();
    assert_eq!(s.list_view(), ListView::NoMatches);
    s.set_query("");
    assert_eq!(s.list_view(), ListView::Rows);
    assert_eq!(s.lines().contact_count(), 4);
}

#[test]
fn a_search_selects_its_best_hit_unless_the_selection_is_among_the_hits() {
    let mut s = loaded();
    s.set_query("bo");
    assert_eq!(s.selected(), Some(&id("p", "c")));
    s.select(id("p", "b"), false);
    s.set_query("b");
    assert_eq!(s.selected(), Some(&id("p", "b")));
    s.set_query("carl");
    assert_eq!(s.selected(), Some(&id("w", "d")));
}

#[test]
fn up_and_down_skip_headings_and_stop_at_the_ends() {
    let mut s = loaded();
    assert_eq!(s.selected(), None);
    s.step(1);
    assert_eq!(s.selected(), Some(&id("p", "a")));
    s.step(1);
    assert_eq!(s.selected(), Some(&id("p", "b")));
    s.step(1);
    s.step(1);
    assert_eq!(s.selected(), Some(&id("w", "d")));
    s.step(1);
    assert_eq!(s.selected(), Some(&id("w", "d")));
    s.step(-1);
    assert_eq!(s.selected(), Some(&id("p", "c")));
}

#[test]
fn up_with_nothing_selected_starts_at_the_last_contact() {
    let mut s = loaded();
    s.step(-1);
    assert_eq!(s.selected(), Some(&id("w", "d")));
}

#[test]
fn home_and_end_select_the_ends_and_scroll_there() {
    let mut s = loaded();
    s.view_h = 100.0;
    let end = s.select_edge(true);
    assert_eq!(s.selected(), Some(&id("w", "d")));
    assert_eq!(end, Some(s.lines().max_offset(100.0)));
    let top = s.select_edge(false);
    assert_eq!(s.selected(), Some(&id("p", "a")));
    assert_eq!(top, Some(0.0));
}

#[test]
fn moving_the_selection_scrolls_it_into_view() {
    let mut s = State::new(Config::default(), 1080.0);
    let many: Vec<String> = (0..60)
        .map(|i| card(&format!("u{i:02}"), "Ann", &format!("Name{i:02}"), ""))
        .collect();
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        cards("p", many),
        Event::FirstLoadFinished { book: "p".into() },
    ]);
    s.view_h = 5.0 * ROW_H;
    let mut scrolled = false;
    for _ in 0..8 {
        scrolled |= s.step(1).is_some();
    }
    assert!(scrolled);
    let sel = s.selected().unwrap().clone();
    let i = s.lines().position(&sel).unwrap();
    let vis = s.lines().visible(s.offset, s.view_h);
    assert!(vis.contains(&i), "line {i} not in {vis:?}");
}

fn long_list() -> State {
    let mut s = State::new(Config::default(), 1080.0);
    let many: Vec<String> = (0..200)
        .map(|i| card(&format!("u{i:03}"), "Mmm", &format!("Name{i:03}"), ""))
        .collect();
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        cards("p", many),
        Event::FirstLoadFinished { book: "p".into() },
    ]);
    s.view_h = 600.0;
    s
}

#[test]
fn a_contact_arriving_above_the_view_keeps_the_rows_on_screen_in_place() {
    let mut s = long_list();
    s.scrolled(5000.0, 600.0);
    let before = s.lines().anchor(s.offset, s.view_h).unwrap();
    let before_inside = before.inside;
    let out = s.apply_events([cards("p", vec![card("new", "Aaa", "Aaaa", "")])]);
    // "Aaa Aaaa" sorts before every "Mmm": one heading and one row, 32 + 56 px, land above the view.
    assert_eq!(out.scroll, Some(5000.0 + 32.0 + ROW_H));
    let after = s.lines().anchor(s.offset, s.view_h).unwrap();
    assert_eq!(after.line, before.line);
    assert_eq!(after.inside, before_inside);
}

#[test]
fn a_contact_arriving_below_the_view_does_not_move_it() {
    let mut s = long_list();
    s.scrolled(1000.0, 600.0);
    let out = s.apply_events([cards("p", vec![card("new", "Zzz", "Zzzz", "")])]);
    assert_eq!(out.scroll, None);
    assert_eq!(s.offset, 1000.0);
}

#[test]
fn at_the_top_a_new_first_contact_does_not_scroll_the_list() {
    let mut s = long_list();
    let out = s.apply_events([cards("p", vec![card("new", "Aaa", "Aaaa", "")])]);
    assert_eq!(out.scroll, None);
    assert_eq!(s.offset, 0.0);
}

#[test]
fn removing_rows_above_the_view_moves_the_offset_up_by_their_height() {
    let mut s = long_list();
    s.scrolled(5000.0, 600.0);
    let out = s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        removed: vec!["u000".into(), "u001".into()],
        ..CardBatch::default()
    })]);
    assert_eq!(out.scroll, Some(5000.0 - 2.0 * ROW_H));
}

#[test]
fn a_changed_card_updates_the_card_on_screen() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    assert_eq!(s.selected_entry().unwrap().contact().organization.name, "");
    let out = s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        changed: vec![card("a", "Ann", "Placeholder", "ORG:Sample Software\r\n")],
        ..CardBatch::default()
    })]);
    assert_eq!(s.selected(), Some(&id("p", "a")));
    assert_eq!(
        s.selected_entry().unwrap().contact().organization.name,
        "Sample Software"
    );
    assert_eq!(out.touched, vec![id("p", "a")]);
    assert!(!s.card_gone);
}

#[test]
fn a_changed_name_moves_the_row_and_keeps_the_selection() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        changed: vec![card("a", "Zed", "Placeholder", "")],
        ..CardBatch::default()
    })]);
    assert_eq!(s.selected(), Some(&id("p", "a")));
    assert_eq!(names(&s).last().unwrap(), "Zed Placeholder");
}

#[test]
fn a_removed_card_that_was_shown_leaves_a_note() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        removed: vec!["a".into()],
        ..CardBatch::default()
    })]);
    assert_eq!(s.selected(), None);
    assert!(s.card_gone);
    s.select(id("p", "b"), true);
    assert!(!s.card_gone);
}

#[test]
fn an_address_book_that_vanishes_takes_its_contacts_and_its_scope_with_it() {
    let mut s = loaded();
    s.set_nav(Nav::Book("w".into()));
    s.select(id("w", "d"), true);
    let out = s.apply_events([Event::BookGone { uid: "w".into() }]);
    assert_eq!(s.nav, Nav::All);
    assert_eq!(s.all_count(), 3);
    assert_eq!(s.selected(), None);
    assert!(s.card_gone);
    assert!(s.book("w").is_none());
    assert_eq!(out.touched, vec![id("w", "d")]);
    assert_eq!(s.lines().contact_count(), 3);
}

#[test]
fn a_group_whose_last_member_leaves_is_dropped_from_the_scope() {
    let mut s = loaded();
    s.set_nav(Nav::Group("Chess".into()));
    assert_eq!(s.lines().contact_count(), 1);
    s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        changed: vec![card("b", "Bea", "Example", "")],
        ..CardBatch::default()
    })]);
    assert_eq!(s.nav, Nav::All);
}

#[test]
fn the_list_view_follows_the_loading_stages() {
    let mut s = State::new(Config::default(), 1080.0);
    assert_eq!(s.list_view(), ListView::Loading);
    s.apply_events([Event::Available]);
    assert_eq!(s.list_view(), ListView::Loading);
    s.apply_events([Event::BookFound(book(
        "p",
        "Personal",
        true,
        Status::Loading,
    ))]);
    assert_eq!(s.list_view(), ListView::Loading);
    s.apply_events([Event::FirstLoadFinished { book: "p".into() }]);
    assert_eq!(s.list_view(), ListView::NoContacts);
    s.apply_events([cards("p", vec![card("a", "Ann", "Placeholder", "")])]);
    assert_eq!(s.list_view(), ListView::Rows);
}

#[test]
fn rows_show_while_the_first_book_is_still_loading() {
    let mut s = State::new(Config::default(), 1080.0);
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Loading)),
        cards("p", vec![card("a", "Ann", "Placeholder", "")]),
    ]);
    assert!(s.loading());
    assert_eq!(s.list_view(), ListView::Rows);
}

#[test]
fn an_empty_book_is_not_the_same_as_no_contacts() {
    let mut s = loaded();
    s.apply_events([
        Event::BookFound(book("e", "Empty", true, Status::Ready)),
        Event::FirstLoadFinished { book: "e".into() },
    ]);
    s.set_nav(Nav::Book("e".into()));
    assert_eq!(s.list_view(), ListView::EmptyScope);
}

#[test]
fn a_missing_service_with_nothing_cached_says_why() {
    let mut s = State::new(Config::default(), 1080.0);
    s.apply_events([Event::Unavailable(Unavailable::NotInstalled)]);
    assert_eq!(
        s.list_view(),
        ListView::Unavailable(Unavailable::NotInstalled)
    );
    assert_eq!(s.service_banner(), None);
}

#[test]
fn a_service_that_goes_away_keeps_the_cards_and_shows_a_banner() {
    let mut s = loaded();
    s.apply_events([Event::Unavailable(Unavailable::ServiceLost)]);
    assert_eq!(s.list_view(), ListView::Rows);
    assert_eq!(s.service_banner(), Some(Unavailable::ServiceLost));
    s.apply_events([Event::Available]);
    assert_eq!(s.service, Service::Available);
    assert_eq!(s.service_banner(), None);
}

#[test]
fn a_book_that_needs_sign_in_is_named_in_the_scopes_that_include_it() {
    let mut s = loaded();
    s.apply_events([Event::BookChanged(book(
        "w",
        "Work",
        false,
        Status::NeedsSignIn,
    ))]);
    assert_eq!(s.sign_in_books().len(), 1);
    // The cards it cached still show.
    assert_eq!(s.lines().contact_count(), 4);
    s.set_nav(Nav::Book("p".into()));
    assert!(s.sign_in_books().is_empty());
    s.set_nav(Nav::Book("w".into()));
    assert_eq!(s.sign_in_books().len(), 1);
}

#[test]
fn a_book_changing_status_keeps_its_loaded_flag() {
    let mut s = loaded();
    s.apply_events([Event::BookChanged(book(
        "w",
        "Work",
        false,
        Status::Offline,
    ))]);
    assert!(s.book("w").unwrap().loaded);
    assert!(!s.loading());
}

#[test]
fn sidebar_books_are_sorted_by_name() {
    let mut s = loaded();
    s.apply_events([Event::BookFound(book("z", "archive", true, Status::Ready))]);
    let order: Vec<&str> = s.books().iter().map(|b| b.book.name.as_str()).collect();
    assert_eq!(order, ["archive", "Personal", "Work"]);
    assert_eq!(
        s.nav_items(),
        vec![
            Nav::All,
            Nav::Book("z".into()),
            Nav::Book("p".into()),
            Nav::Book("w".into()),
            Nav::Group("Book club".into()),
            Nav::Group("Chess".into()),
        ]
    );
}

#[test]
fn the_sort_setting_orders_the_list() {
    let cfg = Config {
        sort: SortBy::Last,
        ..Config::default()
    };
    let mut s = State::new(cfg, 1080.0);
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        cards(
            "p",
            vec![
                card("a", "Ann", "Zimmer", ""),
                card("b", "Zoe", "Adams", ""),
            ],
        ),
        Event::FirstLoadFinished { book: "p".into() },
    ]);
    assert_eq!(s.sort_order(), SortOrder::Last);
    assert_eq!(names(&s), ["#A", "Zoe Adams", "#Z", "Ann Zimmer"]);
}

#[test]
fn typing_jumps_to_the_first_name_that_starts_with_the_letters() {
    let mut s = loaded();
    let ms = Duration::from_millis;
    s.type_char("b", ms(0));
    assert_eq!(s.selected(), Some(&id("p", "b")));
    s.type_char("o", ms(200));
    assert_eq!(s.selected(), Some(&id("p", "c")));
    // After a pause a new word starts.
    s.type_char("c", ms(2000));
    assert_eq!(s.selected(), Some(&id("w", "d")));
    // A word that matches nothing leaves the selection.
    s.type_char("q", ms(4000));
    assert_eq!(s.selected(), Some(&id("w", "d")));
}

#[test]
fn typing_ignores_accents_and_other_scripts() {
    let mut s = loaded();
    s.apply_events([cards(
        "p",
        vec![
            card("e", "Éva", "Beispiel", ""),
            card("f", "Иван", "Петров", ""),
        ],
    )]);
    s.type_char("e", Duration::ZERO);
    assert_eq!(s.selected(), Some(&id("p", "e")));
    s.type_char("и", Duration::from_secs(5));
    assert_eq!(s.selected(), Some(&id("p", "f")));
}

#[test]
fn a_letter_click_scrolls_the_heading_to_the_top() {
    let mut s = long_list();
    s.apply_events([cards("p", vec![card("z", "Zed", "Zimmer", "")])]);
    let y = s.jump_to_heading(Heading('Z')).unwrap();
    // The list is 32 + 200 * 56 px of M, then Z; the view is 600 high, so the end is the limit.
    assert_eq!(y, s.lines().max_offset(600.0));
    let y = s.jump_to_heading(Heading('M')).unwrap();
    assert_eq!(y, 0.0);
    assert_eq!(s.jump_to_heading(Heading('Q')), None);
}

#[test]
fn the_width_picks_the_panes_and_the_sidebar() {
    let mut s = loaded();
    assert_eq!(s.layout, Layout::Wide);
    assert!(s.sidebar_open);
    s.resize(800.0);
    assert_eq!(s.layout, Layout::Medium);
    assert!(!s.sidebar_open);
    s.toggle_sidebar();
    assert!(s.sidebar_open);
    s.resize(400.0);
    assert_eq!(s.layout, Layout::Narrow);
    assert!(!s.sidebar_open);
    s.resize(1200.0);
    assert!(s.sidebar_open);
}

#[test]
fn small_resizes_inside_a_layout_leave_the_sidebar_as_the_user_set_it() {
    let mut s = loaded();
    s.resize(800.0);
    s.toggle_sidebar();
    s.resize(790.0);
    assert!(s.sidebar_open);
}

#[test]
fn a_narrow_window_shows_the_card_after_a_click_and_goes_back_with_escape() {
    let mut s = loaded();
    s.resize(400.0);
    assert_eq!(s.pane, Pane::List);
    s.select(id("p", "a"), true);
    assert_eq!(s.pane, Pane::Card);
    assert!(s.escape().is_some());
    assert_eq!(s.pane, Pane::List);
    assert_eq!(s.selected(), Some(&id("p", "a")));
    assert!(s.escape().is_none());
}

#[test]
fn a_wide_window_keeps_both_panes_on_a_click() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    assert_eq!(s.pane, Pane::List);
}

#[test]
fn escape_clears_the_search_before_anything_else() {
    let mut s = loaded();
    s.resize(400.0);
    s.select(id("p", "a"), true);
    s.set_query("bea");
    s.toggle_sidebar();
    assert!(s.escape().is_some());
    assert_eq!(s.query, "");
    assert_eq!(s.pane, Pane::Card);
    assert!(s.escape().is_some());
    assert_eq!(s.pane, Pane::List);
    assert!(s.sidebar_open);
    assert!(s.escape().is_some());
    assert!(!s.sidebar_open);
    assert!(s.escape().is_none());
}

#[test]
fn choosing_a_sidebar_entry_closes_the_overlay_and_returns_to_the_list() {
    let mut s = loaded();
    s.resize(400.0);
    s.select(id("p", "a"), true);
    s.toggle_sidebar();
    s.set_nav(Nav::Book("w".into()));
    assert!(!s.sidebar_open);
    assert_eq!(s.pane, Pane::List);
    assert_eq!(s.selected(), None);
}

#[test]
fn the_selection_survives_a_scope_change_that_still_contains_it() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    s.set_nav(Nav::Book("p".into()));
    assert_eq!(s.selected(), Some(&id("p", "a")));
}

#[test]
fn f6_moves_the_arrow_keys_between_the_panes() {
    let mut s = loaded();
    assert_eq!(s.zone, Zone::List);
    s.next_pane();
    assert_eq!(s.zone, Zone::Card);
    s.next_pane();
    assert_eq!(s.zone, Zone::Sidebar);
    s.next_pane();
    assert_eq!(s.zone, Zone::List);
    s.resize(800.0);
    s.next_pane();
    s.next_pane();
    assert_eq!(s.zone, Zone::List);
}

#[test]
fn f6_on_a_narrow_window_swaps_list_and_card_only_with_a_selection() {
    let mut s = loaded();
    s.resize(400.0);
    s.next_pane();
    assert_eq!(s.pane, Pane::List);
    s.select(id("p", "a"), false);
    s.next_pane();
    assert_eq!(s.pane, Pane::Card);
    s.next_pane();
    assert_eq!(s.pane, Pane::List);
}

#[test]
fn up_and_down_in_the_sidebar_move_between_scopes() {
    let mut s = loaded();
    s.step_nav(1);
    assert_eq!(s.nav, Nav::Book("p".into()));
    s.step_nav(1);
    assert_eq!(s.nav, Nav::Book("w".into()));
    s.step_nav(1);
    assert_eq!(s.nav, Nav::Group("Book club".into()));
    s.step_nav(-3);
    s.step_nav(-1);
    assert_eq!(s.nav, Nav::All);
}

#[test]
fn show_waits_for_the_contact_and_then_selects_it_in_all_contacts() {
    let mut s = State::new(Config::default(), 1080.0);
    s.show(id("p", "c"));
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Loading)),
    ]);
    assert_eq!(s.selected(), None);
    s.apply_events([cards(
        "p",
        vec![
            card("a", "Ann", "Placeholder", ""),
            card("c", "Boris", "Sample", ""),
        ],
    )]);
    assert_eq!(s.selected(), Some(&id("p", "c")));
    assert_eq!(s.nav, Nav::All);
    assert_eq!(s.query, "");
    assert!(s.lines().contains(&id("p", "c")));
}

#[test]
fn show_for_a_contact_already_loaded_opens_its_card_on_a_narrow_window() {
    let mut s = loaded();
    s.resize(400.0);
    s.set_nav(Nav::Book("w".into()));
    s.set_query("carl");
    s.show(id("p", "b"));
    assert_eq!(s.selected(), Some(&id("p", "b")));
    assert_eq!(s.nav, Nav::All);
    assert_eq!(s.query, "");
    assert_eq!(s.pane, Pane::Card);
}

#[test]
fn show_for_a_contact_that_does_not_exist_is_dropped_once_its_book_has_loaded() {
    let mut s = State::new(Config::default(), 1080.0);
    s.show(id("p", "nobody"));
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        cards("p", vec![card("a", "Ann", "Placeholder", "")]),
        Event::FirstLoadFinished { book: "p".into() },
    ]);
    assert_eq!(s.selected(), None);
    // A card with that UID arriving later does not pull the window to it.
    s.apply_events([cards("p", vec![card("nobody", "No", "Body", "")])]);
    assert_eq!(s.selected(), None);
}

#[test]
fn show_scrolls_the_contact_into_the_upper_part_of_the_view() {
    let mut s = long_list();
    s.show(id("p", "u150"));
    let i = s.lines().position(&id("p", "u150")).unwrap();
    let top = s.lines().top(i);
    assert!(
        s.offset <= top && top < s.offset + s.view_h,
        "offset {} top {top}",
        s.offset
    );
}

#[test]
fn mailing_lists_and_groups_stay_in_the_list_as_their_own_kind() {
    use contacts_core::Kind;
    let mut s = loaded();
    s.apply_events([cards(
        "p",
        vec![
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:l\r\nFN:Book club list\r\nX-EVOLUTION-LIST:TRUE\r\nEND:VCARD\r\n".into(),
            "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:g\r\nFN:Chess friends\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nEND:VCARD\r\n".into(),
        ],
    )]);
    let k = |u: &str| s.directory().get(&id("p", u)).unwrap().contact().kind;
    assert_eq!(k("l"), Kind::MailingList);
    assert_eq!(k("g"), Kind::AppleGroup);
    assert_eq!(k("a"), Kind::Person);
}

#[test]
fn show_for_a_missing_contact_in_a_loaded_book_says_so_and_drops_the_request() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    s.show(id("p", "nobody"));
    assert_eq!(s.selected(), None);
    assert!(s.card_gone);
    // A card with that UID arriving later does not pull the window to it.
    s.apply_events([cards("p", vec![card("nobody", "No", "Body", "")])]);
    assert_eq!(s.selected(), None);
}

#[test]
fn show_for_a_book_that_is_not_there_waits_and_gives_up_on_request() {
    let mut s = loaded();
    s.select(id("p", "a"), true);
    s.show(id("zz", "x"));
    assert_eq!(s.selected(), Some(&id("p", "a")));
    assert!(!s.card_gone);
    s.give_up_show();
    assert_eq!(s.selected(), None);
    assert!(s.card_gone);
    s.apply_events([
        Event::BookFound(book("zz", "Late", true, Status::Ready)),
        cards("zz", vec![card("x", "Late", "Comer", "")]),
    ]);
    assert_eq!(s.selected(), None);
}

#[test]
fn giving_up_does_nothing_when_the_contact_was_shown() {
    let mut s = loaded();
    s.show(id("p", "b"));
    s.give_up_show();
    assert_eq!(s.selected(), Some(&id("p", "b")));
    assert!(!s.card_gone);
}

#[test]
fn a_waiting_show_is_dropped_when_the_user_selects_searches_or_changes_scope() {
    let pending = |act: &dyn Fn(&mut State)| {
        let mut s = State::new(Config::default(), 1080.0);
        s.show(id("p", "c"));
        s.apply_events([
            Event::Available,
            Event::BookFound(book("p", "Personal", true, Status::Loading)),
            cards("p", vec![card("a", "Ann", "Placeholder", "")]),
        ]);
        act(&mut s);
        s.apply_events([cards("p", vec![card("c", "Boris", "Sample", "")])]);
        s
    };
    let s = pending(&|s| {
        s.select(id("p", "a"), false);
    });
    assert_eq!(s.selected(), Some(&id("p", "a")));
    let s = pending(&|s| {
        s.set_query("an");
    });
    assert_eq!(s.query, "an");
    assert_eq!(s.selected(), Some(&id("p", "a")));
    let s = pending(&|s| {
        s.set_nav(Nav::Book("p".into()));
    });
    assert_eq!(s.nav, Nav::Book("p".into()));
    assert_eq!(s.selected(), None);
}

#[test]
fn a_book_that_cannot_open_is_not_loading_and_is_named() {
    let mut s = State::new(Config::default(), 1080.0);
    s.apply_events([
        Event::Available,
        Event::BookFound(book("e", "Empty", true, Status::Ready)),
        Event::FirstLoadFinished { book: "e".into() },
        Event::BookFound(book("x", "Broken", true, Status::Error)),
    ]);
    assert!(!s.loading());
    assert_eq!(s.list_view(), ListView::BookFailed);
    let failed: Vec<&str> = s
        .failed_books()
        .iter()
        .map(|b| b.book.name.as_str())
        .collect();
    assert_eq!(failed, ["Broken"]);
    // Another book still opening keeps the list on Loading.
    s.apply_events([Event::BookFound(book("l", "Slow", true, Status::Loading))]);
    assert_eq!(s.list_view(), ListView::Loading);
}

#[test]
fn a_failed_book_is_named_only_where_its_scope_reaches() {
    let mut s = loaded();
    s.apply_events([
        Event::BookFound(book("e", "Empty", true, Status::Ready)),
        Event::FirstLoadFinished { book: "e".into() },
        Event::BookFound(book("x", "Broken", true, Status::Error)),
    ]);
    assert_eq!(s.list_view(), ListView::Rows);
    assert_eq!(s.failed_books().len(), 1);
    s.set_nav(Nav::Book("p".into()));
    assert!(s.failed_books().is_empty());
    s.set_nav(Nav::Book("e".into()));
    assert_eq!(s.list_view(), ListView::EmptyScope);
    s.set_nav(Nav::Book("x".into()));
    assert_eq!(s.list_view(), ListView::BookFailed);
}

#[test]
fn a_book_that_has_not_finished_opening_is_loading_not_empty() {
    let mut s = loaded();
    s.apply_events([Event::BookFound(book("l", "Locked", true, Status::Loading))]);
    s.set_nav(Nav::Book("l".into()));
    assert_eq!(s.list_view(), ListView::Loading);
    s.apply_events([Event::FirstLoadFinished { book: "l".into() }]);
    assert_eq!(s.list_view(), ListView::EmptyScope);
}

#[test]
fn a_narrow_window_acts_on_the_card_whenever_it_is_shown() {
    let mut s = loaded();
    s.resize(400.0);
    assert_eq!(s.active_zone(), Zone::List);
    s.select(id("p", "a"), true);
    assert_eq!(s.pane, Pane::Card);
    assert_eq!(s.zone, Zone::List);
    assert_eq!(s.active_zone(), Zone::Card);
    s.escape();
    assert_eq!(s.active_zone(), Zone::List);
    let mut w = loaded();
    w.next_pane();
    assert_eq!(w.active_zone(), Zone::Card);
}

#[test]
fn a_removed_card_is_reported_as_touched_so_its_picture_is_dropped() {
    let mut s = loaded();
    let out = s.apply_events([Event::Cards(CardBatch {
        book: "p".into(),
        removed: vec!["a".into()],
        ..CardBatch::default()
    })]);
    assert_eq!(out.touched, vec![id("p", "a")]);
}

#[test]
fn a_hidden_contact_leaves_the_list_and_its_empty_heading_goes_with_it() {
    let mut s = loaded();
    s.select(id("p", "a"), false);
    assert_eq!(
        names(&s),
        [
            "#A",
            "Ann Placeholder",
            "#B",
            "Bea Example",
            "Boris Sample",
            "#C",
            "Carl Mock"
        ]
    );
    s.hide(id("p", "a"));
    assert_eq!(
        names(&s),
        ["#B", "Bea Example", "Boris Sample", "#C", "Carl Mock"]
    );
    assert!(s.is_hidden(&id("p", "a")));
    assert!(s.selected_entry().is_none());
    s.unhide(&id("p", "a"));
    assert_eq!(
        names(&s),
        [
            "#A",
            "Ann Placeholder",
            "#B",
            "Bea Example",
            "Boris Sample",
            "#C",
            "Carl Mock"
        ]
    );
    assert!(!s.is_hidden(&id("p", "a")));
}

#[test]
fn hiding_one_of_two_contacts_under_a_heading_keeps_the_heading() {
    let mut s = loaded();
    s.hide(id("p", "b"));
    assert_eq!(
        names(&s),
        [
            "#A",
            "Ann Placeholder",
            "#B",
            "Boris Sample",
            "#C",
            "Carl Mock"
        ]
    );
}

#[test]
fn a_selection_that_moved_the_list_owes_the_view_a_scroll_until_it_is_sent() {
    let mut s = State::new(Config::default(), 1080.0);
    let mut all = vec![];
    for i in 0..200 {
        all.push(card(&format!("u{i:03}"), "Ann", &format!("Fam{i:03}"), ""));
    }
    s.apply_events([
        Event::Available,
        Event::BookFound(book("p", "Personal", true, Status::Ready)),
        cards("p", all),
        Event::FirstLoadFinished { book: "p".into() },
    ]);
    s.scrolled(0.0, 400.0);
    assert_eq!(s.take_owed_scroll(), None);
    // The returned position is dropped, as a caller that forgets it would.
    let _ = s.select(id("p", "u150"), true);
    assert!(s.offset > 1000.0);
    assert_eq!(s.take_owed_scroll(), Some(s.offset));
    assert_eq!(s.take_owed_scroll(), None);
    let _ = s.select(id("p", "u010"), true);
    s.scrolled(77.0, 400.0);
    assert_eq!(s.take_owed_scroll(), None);
}

#[test]
fn a_saved_contact_that_has_not_arrived_yet_is_waited_for_not_called_gone() {
    let mut s = loaded();
    s.await_show(id("p", "new"));
    assert!(!s.card_gone);
    // Other changes arriving first do not end the wait.
    s.apply_events([cards("p", vec![card("z", "Zed", "Sample", "")])]);
    assert!(!s.card_gone);
    s.apply_events([cards("p", vec![card("new", "New", "Person", "")])]);
    assert_eq!(s.selected(), Some(&id("p", "new")));
}

fn account(uid: &str, state: Health) -> Account {
    Account {
        uid: uid.into(),
        name: "river@example.test".into(),
        provider: "Google".into(),
        state,
    }
}

/// `loaded()` with books "p" and "w" in the one account "acct".
fn with_account(state: Health) -> State {
    let mut s = loaded();
    let in_account = |uid: &str, name: &str, status| {
        let mut b = book(uid, name, true, status);
        b.account_uid = "acct".into();
        b.account = "river@example.test".into();
        Event::BookChanged(b)
    };
    s.apply_events([
        in_account("p", "Personal", Status::Ready),
        in_account("w", "Work", Status::Ready),
    ]);
    s.set_accounts(vec![account("acct", state)]);
    s
}

fn statuses(s: &State) -> Vec<Status> {
    s.books().iter().map(|b| b.book.status).collect()
}

#[test]
fn a_signed_out_account_marks_its_books_and_has_one_bar() {
    let mut s = with_account(Health::NeedsSignIn);
    assert_eq!(statuses(&s), [Status::NeedsSignIn, Status::NeedsSignIn]);
    let bars = s.sign_in_bars();
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].name, "Google");
    assert_eq!(bars[0].what, Lists::Saved);
    assert_eq!(s.signed_out_account("w").as_deref(), Some("Google"));
    // What the worker says of the book meanwhile does not clear the mark.
    let mut b = book("p", "Personal", true, Status::Offline);
    b.account_uid = "acct".into();
    s.apply_events([Event::BookChanged(b)]);
    assert_eq!(statuses(&s), [Status::NeedsSignIn, Status::NeedsSignIn]);
    assert!(s.set_accounts(vec![account("acct", Health::Fine)]));
    assert_eq!(statuses(&s), [Status::Offline, Status::Ready]);
    assert!(s.sign_in_bars().is_empty());
    assert_eq!(s.signed_out_account("w"), None);
}

#[test]
fn the_sidebar_offers_sign_in_once_and_only_after_the_bar_is_closed() {
    let mut s = with_account(Health::NeedsSignIn);
    assert!(!s.sign_in_link("p") && !s.sign_in_link("w"));
    assert!(s.bar_offers_sign_in("w"));
    s.close_sign_in("acct");
    assert!(s.sign_in_bars().is_empty());
    assert!(s.sign_in_link("p"));
    assert!(!s.sign_in_link("w"));
    assert!(!s.bar_offers_sign_in("w"));
}

#[test]
fn a_book_that_waits_for_credentials_while_connecting_is_not_signed_out() {
    let mut s = with_account(Health::Fine);
    let mut b = book("w", "Work", true, Status::NeedsSignIn);
    b.account_uid = "acct".into();
    s.apply_events([Event::BookChanged(b)]);
    assert_eq!(statuses(&s), [Status::Ready, Status::Loading]);
    assert!(s.sign_in_bars().is_empty());
}

#[test]
fn a_book_of_no_reported_account_is_taken_at_the_workers_word() {
    let mut s = loaded();
    s.set_accounts(Vec::new());
    s.apply_events([Event::BookChanged(book(
        "w",
        "Work",
        false,
        Status::NeedsSignIn,
    ))]);
    let bars = s.sign_in_bars();
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].name, "Work");
}
