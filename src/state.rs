//! Everything the window shows, as plain data: books, contacts, scope, search, selection, the list and its scroll
//! position, and the layout. No widgets and no threads; `app.rs` draws it and feeds it events.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Duration;

use contacts_core::{Batch, Card, ContactId, Directory, Entry, Heading, Row, Scope, SortOrder};
use eds::{Book, Event, Status, Unavailable};
use eds_calendar::health::{Account, State as Health};
use eds_calendar::sign_in::{Lists, Notice, SignIns};

use crate::layout::{Layout, Pane, Zone};
use crate::list::{Line, Lines, TypeAhead};
use crate::names;
use crate::settings::Config;

/// What the sidebar has selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nav {
    All,
    Book(String),
    Group(String),
}

impl Nav {
    fn scope(&self) -> Scope<'_> {
        match self {
            Nav::All => Scope::All,
            Nav::Book(b) => Scope::Book(b),
            Nav::Group(g) => Scope::Group(g),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Service {
    Starting,
    Available,
    Unavailable(Unavailable),
}

#[derive(Clone, Debug)]
pub struct BookInfo {
    pub book: Book,
    /// The book's first load has finished.
    pub loaded: bool,
    /// The status as the EDS worker reported it; `book.status` also weighs what is known of the account.
    reported: Status,
}

/// What the list pane shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListView {
    Rows,
    /// Nothing yet, and the contacts are still arriving.
    Loading,
    /// EDS is not available and there is nothing cached.
    Unavailable(Unavailable),
    /// No contact anywhere.
    NoContacts,
    /// A book or group with no contact in it.
    EmptyScope,
    /// A search with no hit.
    NoMatches,
    /// Nothing to show, and a book in the scope could not be opened.
    BookFailed,
}

/// What a change did, for the caller to carry out.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    /// A new scroll offset for the list.
    pub scroll: Option<f32>,
    /// Cards that were added, changed or removed; their cached photos are stale.
    pub touched: Vec<ContactId>,
}

pub struct State {
    dir: Directory,
    books: HashMap<String, BookInfo>,
    /// The accounts as `eds_calendar::health` last reported them; None until it has.
    health: Option<Vec<Account>>,
    sign_ins: SignIns,
    pub service: Service,
    pub nav: Nav,
    pub query: String,
    selected: Option<ContactId>,
    /// The card that was shown has been removed.
    pub card_gone: bool,
    lines: Lines,
    pub offset: f32,
    /// The list moved to show a selection and the view has not been told yet.
    scroll_owed: bool,
    pub view_h: f32,
    pub width: f32,
    pub layout: Layout,
    pub pane: Pane,
    pub zone: Zone,
    /// The sidebar overlay (medium, narrow) or the sidebar itself (wide) is open.
    pub sidebar_open: bool,
    pub config: Config,
    typed: TypeAhead,
    /// Contacts a delete is waiting on: not listed, not selectable.
    hidden: HashSet<ContactId>,
    pending_show: Option<ContactId>,
    /// The pending contact is on its way (it was just saved), so a loaded book does not make it missing.
    pending_saved: bool,
    all_count: usize,
    book_counts: HashMap<String, usize>,
    groups: Vec<(String, usize)>,
}

impl State {
    pub fn new(config: Config, width: f32) -> State {
        let mut dir = Directory::new();
        dir.set_sort_order(config.sort.into());
        let layout = Layout::for_width(width);
        State {
            dir,
            books: HashMap::new(),
            health: None,
            sign_ins: SignIns::default(),
            service: Service::Starting,
            nav: Nav::All,
            query: String::new(),
            selected: None,
            card_gone: false,
            lines: Lines::default(),
            offset: 0.0,
            scroll_owed: false,
            view_h: 600.0,
            width,
            layout,
            pane: Pane::List,
            zone: Zone::List,
            sidebar_open: layout == Layout::Wide,
            config,
            typed: TypeAhead::default(),
            hidden: HashSet::new(),
            pending_show: None,
            pending_saved: false,
            all_count: 0,
            book_counts: HashMap::new(),
            groups: Vec::new(),
        }
    }

    // ---- reading

    pub fn directory(&self) -> &Directory {
        &self.dir
    }

    pub fn lines(&self) -> &Lines {
        &self.lines
    }

    pub fn selected(&self) -> Option<&ContactId> {
        self.selected.as_ref()
    }

    pub fn selected_entry(&self) -> Option<&Entry> {
        self.dir.get(self.selected.as_ref()?)
    }

    pub fn book(&self, uid: &str) -> Option<&BookInfo> {
        self.books.get(uid)
    }

    /// Books by name, then UID.
    pub fn books(&self) -> Vec<&BookInfo> {
        let mut v: Vec<&BookInfo> = self.books.values().collect();
        v.sort_by(|a, b| {
            contacts_core::fold(&a.book.name)
                .cmp(&contacts_core::fold(&b.book.name))
                .then_with(|| a.book.uid.cmp(&b.book.uid))
        });
        v
    }

    pub fn groups(&self) -> &[(String, usize)] {
        &self.groups
    }

    pub fn all_count(&self) -> usize {
        self.all_count
    }

    pub fn book_count(&self, uid: &str) -> usize {
        self.book_counts.get(uid).copied().unwrap_or(0)
    }

    /// Every sidebar entry in the order it is drawn.
    pub fn nav_items(&self) -> Vec<Nav> {
        let mut v = vec![Nav::All];
        v.extend(
            self.books()
                .into_iter()
                .map(|b| Nav::Book(b.book.uid.clone())),
        );
        v.extend(self.groups.iter().map(|(g, _)| Nav::Group(g.clone())));
        v
    }

    /// The scope's name for messages: a book's name, a group's name, or `None` for everything.
    pub fn scope_name(&self) -> Option<String> {
        match &self.nav {
            Nav::All => None,
            Nav::Book(b) => self.books.get(b).map(|i| i.book.name.clone()),
            Nav::Group(g) => Some(g.clone()),
        }
    }

    /// Contacts are still arriving for the current scope. A book that failed to open is not loading.
    pub fn loading(&self) -> bool {
        let opening = |b: &BookInfo| !b.loaded && b.book.status != Status::Error;
        match self.service {
            Service::Starting => true,
            Service::Unavailable(_) => false,
            Service::Available => match &self.nav {
                Nav::Book(uid) => self.books.get(uid).is_some_and(opening),
                _ => self.books.is_empty() || self.books.values().any(opening),
            },
        }
    }

    /// Books in the current scope that could not be opened.
    pub fn failed_books(&self) -> Vec<&BookInfo> {
        self.books()
            .into_iter()
            .filter(|b| b.book.status == Status::Error)
            .filter(|b| match &self.nav {
                Nav::Book(uid) => *uid == b.book.uid,
                _ => true,
            })
            .collect()
    }

    pub fn list_view(&self) -> ListView {
        if !self.lines.is_empty() {
            return ListView::Rows;
        }
        if !self.query.trim().is_empty() && self.all_count > 0 {
            return ListView::NoMatches;
        }
        if let Service::Unavailable(u) = self.service
            && self.all_count == 0
        {
            return ListView::Unavailable(u);
        }
        if self.loading() {
            return ListView::Loading;
        }
        if !self.failed_books().is_empty() {
            return ListView::BookFailed;
        }
        if self.all_count == 0 {
            ListView::NoContacts
        } else {
            ListView::EmptyScope
        }
    }

    /// The reason the service is down while cards are still shown.
    pub fn service_banner(&self) -> Option<Unavailable> {
        match self.service {
            Service::Unavailable(u) if self.all_count > 0 => Some(u),
            _ => None,
        }
    }

    /// Books that need a sign-in and fall in the current scope.
    pub fn sign_in_books(&self) -> Vec<&BookInfo> {
        self.books()
            .into_iter()
            .filter(|b| b.book.status == Status::NeedsSignIn)
            .filter(|b| match &self.nav {
                Nav::Book(uid) => *uid == b.book.uid,
                _ => true,
            })
            .collect()
    }

    /// Takes a report on the accounts. True when one works that did not, so the books are worth reading
    /// again.
    pub fn set_accounts(&mut self, list: Vec<Account>) -> bool {
        self.health = Some(list);
        self.weigh_accounts()
    }

    /// Marks the books of signed-out accounts, and only those. EDS has every book wait for credentials for a
    /// moment while it connects, so for an account in the report only the report counts. A book whose account
    /// is not in it, such as one added by itself, is taken at the worker's word.
    fn weigh_accounts(&mut self) -> bool {
        let Some(health) = &self.health else {
            return false;
        };
        let mut all = health.clone();
        let mut own: BTreeMap<&str, Account> = BTreeMap::new();
        for info in self.books.values_mut() {
            let book = &mut info.book;
            let state = match health.iter().find(|a| a.uid == book.account_uid) {
                Some(a) => {
                    book.status = match info.reported {
                        _ if a.state == Health::NeedsSignIn => Status::NeedsSignIn,
                        // Not known to be anything yet: no mark, and nothing is copied to it.
                        Status::NeedsSignIn => Status::Loading,
                        other => other,
                    };
                    continue;
                }
                None => match info.reported {
                    Status::NeedsSignIn => Health::NeedsSignIn,
                    Status::Ready => Health::Fine,
                    _ => Health::Unreachable,
                },
            };
            book.status = info.reported;
            let name = if book.account.is_empty() {
                &book.name
            } else {
                &book.account
            };
            let account = own.entry(&book.account_uid).or_insert_with(|| Account {
                uid: book.account_uid.clone(),
                name: name.clone(),
                provider: String::new(),
                state: state.clone(),
            });
            if state == Health::NeedsSignIn {
                account.state = state;
            }
        }
        all.extend(own.into_values());
        self.sign_ins.set(all)
    }

    /// How the books of an account stand, over the books `of` picks; None when it has none of them.
    fn lists_of(&self, account: &str, of: impl Fn(&str) -> bool) -> Option<Lists> {
        let counts = self
            .books
            .values()
            .filter(|b| b.book.account_uid == account && of(&b.book.uid))
            .map(|b| self.book_count(&b.book.uid));
        Some(Lists::of(counts)).filter(|l| *l != Lists::None)
    }

    /// The signed-out accounts with a bar over the list: those with a book in the current scope.
    pub fn sign_in_bars(&self) -> Vec<Notice<Lists>> {
        self.sign_ins.bars(|account| {
            self.lists_of(account, |book| match &self.nav {
                Nav::Book(uid) => uid == book,
                _ => true,
            })
        })
    }

    pub fn close_sign_in(&mut self, account: &str) {
        self.sign_ins.close(account);
    }

    /// Whether the account is a Google one.
    pub fn is_google(&self, account: &str) -> bool {
        self.sign_ins.is_google(account)
    }

    /// Whether Online Accounts holds the account.
    pub fn held(&self, account: &str) -> bool {
        self.sign_ins.held(account)
    }

    /// Whether Online Accounts holds the account of this book.
    pub fn book_held(&self, book: &str) -> bool {
        self.books
            .get(book)
            .is_some_and(|b| self.held(&b.book.account_uid))
    }

    /// Whether the account of this book is a Google one.
    pub fn book_is_google(&self, book: &str) -> bool {
        self.books
            .get(book)
            .is_some_and(|b| self.is_google(&b.book.account_uid))
    }

    /// Whether the sidebar offers "Sign in…" under this book: once per signed-out account, under the first
    /// of its books, after the account's bar was closed.
    pub fn sign_in_link(&self, book: &str) -> bool {
        let Some(info) = self.books.get(book) else {
            return false;
        };
        let account = &info.book.account_uid;
        let bars = self.sign_ins.bars(|a| self.lists_of(a, |_| true));
        self.sign_ins.link(account, &bars)
            && self
                .books()
                .iter()
                .find(|b| b.book.account_uid == *account)
                .is_some_and(|b| b.book.uid == book)
    }

    /// Whether a bar over the list already offers "Sign in…" for the account of `book`. A narrow window has
    /// the form in place of the list.
    pub fn bar_offers_sign_in(&self, book: &str) -> bool {
        self.layout != Layout::Narrow
            && self.books.get(book).is_some_and(|b| {
                self.sign_in_bars()
                    .iter()
                    .any(|n| n.uid == b.book.account_uid)
            })
    }

    /// What to call the account of `book` when it is signed out.
    pub fn signed_out_account(&self, book: &str) -> Option<String> {
        let account = &self.books.get(book)?.book.account_uid;
        self.sign_ins
            .signed_out(|a| (a == account).then_some(()))
            .pop()
            .map(|n| n.name)
    }

    pub fn sort_order(&self) -> SortOrder {
        self.dir.sort_order()
    }

    /// One line of counts and flags, no names: what the end-to-end script reads.
    pub fn summary(&self) -> String {
        let view = match self.list_view() {
            ListView::Rows => "rows",
            ListView::Loading => "loading",
            ListView::Unavailable(_) => "unavailable",
            ListView::NoContacts => "empty",
            ListView::EmptyScope => "empty-scope",
            ListView::NoMatches => "no-matches",
            ListView::BookFailed => "book-failed",
        };
        let nav = match self.nav {
            Nav::All => "all",
            Nav::Book(_) => "book",
            Nav::Group(_) => "group",
        };
        format!(
            "view={view} rows={} contacts={} books={} selected={} gone={} nav={nav} query_len={} layout={:?} pane={:?} sidebar={} sign_in={} failed={}",
            self.lines.contact_count(),
            self.all_count,
            self.books.len(),
            self.selected.is_some(),
            self.card_gone,
            self.query.chars().count(),
            self.layout,
            self.pane,
            self.sidebar_open,
            self.sign_in_books().len(),
            self.failed_books().len(),
        )
    }

    // ---- events from EDS

    pub fn apply_events(&mut self, events: impl IntoIterator<Item = Event>) -> Outcome {
        let mut touched = Vec::new();
        for ev in events {
            match ev {
                Event::Available => self.service = Service::Available,
                Event::Unavailable(u) => self.service = Service::Unavailable(u),
                Event::BookFound(b) | Event::BookChanged(b) => {
                    let loaded = self.books.get(&b.uid).is_some_and(|i| i.loaded);
                    let reported = b.status;
                    let info = BookInfo {
                        book: b,
                        loaded,
                        reported,
                    };
                    self.books.insert(info.book.uid.clone(), info);
                }
                Event::BookGone { uid } => {
                    self.books.remove(&uid);
                    for row in self.dir.rows(Scope::Book(&uid)) {
                        if let Row::Contact(e) = row {
                            touched.push(e.id().clone());
                        }
                    }
                    self.dir.remove_book(&uid);
                    if self.nav == Nav::Book(uid) {
                        self.nav = Nav::All;
                    }
                }
                Event::Cards(b) => {
                    let mut batch = Batch::default();
                    for text in b.added.into_iter().chain(b.changed) {
                        let Some(uid) = eds::card_uid(&text) else {
                            continue;
                        };
                        let id = ContactId::new(&b.book, &uid);
                        touched.push(id.clone());
                        batch.put.push((id, text));
                    }
                    for uid in b.removed {
                        let id = ContactId::new(&b.book, &uid);
                        touched.push(id.clone());
                        batch.remove.push(id);
                    }
                    let done = self.dir.apply(batch);
                    if done.skipped > 0 {
                        eprintln!("{} cards skipped: {}", crate::clock(), done.skipped);
                    }
                }
                Event::FirstLoadFinished { book } => {
                    if let Some(i) = self.books.get_mut(&book) {
                        i.loaded = true;
                    }
                }
            }
        }
        self.recount();
        self.weigh_accounts();
        if let Some(sel) = self.selected.clone()
            && self.dir.get(&sel).is_none()
        {
            self.selected = None;
            self.card_gone = true;
            if self.layout == Layout::Narrow {
                self.pane = Pane::List;
            }
        }
        if let Nav::Group(g) = &self.nav
            && !self
                .groups
                .iter()
                .any(|(n, _)| contacts_core::fold(n) == contacts_core::fold(g))
        {
            self.nav = Nav::All;
        }
        let shown = self.try_show();
        let scroll = if shown {
            self.rebuild_at_top_of_target()
        } else {
            self.rebuild()
        };
        if let Some(p) = self.pending_show.clone()
            && !self.pending_saved
            && self.books.get(&p.book).is_some_and(|b| b.loaded)
        {
            self.contact_missing();
        }
        Outcome { scroll, touched }
    }

    fn recount(&mut self) {
        self.all_count = 0;
        self.book_counts.clear();
        for row in self.dir.rows(Scope::All) {
            if let Row::Contact(e) = row {
                self.all_count += 1;
                *self.book_counts.entry(e.id().book.clone()).or_default() += 1;
            }
        }
        self.groups = self.dir.groups();
    }

    /// Rebuilds the lines for the scope and query. Keeps the line at the top of the view where it is; at the very
    /// top the view stays at the top. Returns a new scroll offset when the view must move.
    pub fn rebuild(&mut self) -> Option<f32> {
        let anchor = if self.offset > 0.0 {
            self.lines.anchor(self.offset, self.view_h)
        } else {
            None
        };
        self.lines = self.build_lines();
        let wanted = match anchor.and_then(|a| self.lines.restore(&a)) {
            Some(y) => y,
            None => self.offset,
        };
        let clamped = wanted.clamp(0.0, self.lines.max_offset(self.view_h));
        if (clamped - self.offset).abs() > f32::EPSILON {
            self.offset = clamped;
            Some(clamped)
        } else {
            None
        }
    }

    fn build_lines(&self) -> Lines {
        let q = self.query.trim();
        let mut items: Vec<Line> = if q.is_empty() {
            self.dir
                .rows(self.nav.scope())
                .into_iter()
                .filter(|r| match r {
                    Row::Contact(e) => !self.hidden.contains(e.id()),
                    Row::Heading(_) => true,
                })
                .map(|r| match r {
                    Row::Heading(h) => Line::Heading(h),
                    Row::Contact(e) => Line::Contact(e.id().clone()),
                })
                .collect()
        } else {
            self.dir
                .search(q, self.nav.scope())
                .into_iter()
                .filter(|h| !self.hidden.contains(h.entry.id()))
                .map(|h| Line::Contact(h.entry.id().clone()))
                .collect()
        };
        if !self.hidden.is_empty() {
            drop_empty_headings(&mut items);
        }
        Lines::new(items)
    }

    /// Hides a contact a delete is waiting on, and clears the selection if it was selected.
    pub fn hide(&mut self, id: ContactId) -> Option<f32> {
        if self.selected.as_ref() == Some(&id) {
            self.selected = None;
        }
        self.hidden.insert(id);
        self.rebuild()
    }

    /// Lists a contact again, after an undone or refused delete.
    pub fn unhide(&mut self, id: &ContactId) -> Option<f32> {
        self.hidden.remove(id);
        self.rebuild()
    }

    pub fn is_hidden(&self, id: &ContactId) -> bool {
        self.hidden.contains(id)
    }

    // ---- the user's moves

    fn reset_view(&mut self) -> Option<f32> {
        self.lines = self.build_lines();
        let moved = self.offset != 0.0;
        self.offset = 0.0;
        moved.then_some(0.0)
    }

    /// Sets the search text. A new search starts at the top and selects its best hit unless the selected contact
    /// is among the hits.
    pub fn set_query(&mut self, q: &str) -> Outcome {
        self.pending_show = None;
        self.query = q.to_string();
        self.typed.clear();
        let mut scroll = self.reset_view();
        if !self.query.trim().is_empty() {
            let keep = self
                .selected
                .as_ref()
                .is_some_and(|s| self.lines.contains(s));
            if !keep {
                self.selected = self.lines.first_contact().and_then(|i| self.contact_at(i));
                self.card_gone = false;
            }
            if let Some(s) = self.selected.clone()
                && let Some(i) = self.lines.position(&s)
            {
                scroll = self.reveal(i).or(scroll);
            }
        }
        Outcome {
            scroll,
            touched: Vec::new(),
        }
    }

    /// Switches the sidebar entry. The search text stays and now covers the new scope.
    pub fn set_nav(&mut self, nav: Nav) -> Option<f32> {
        self.pending_show = None;
        self.nav = nav;
        self.typed.clear();
        if self.layout != Layout::Wide {
            self.sidebar_open = false;
        }
        self.pane = Pane::List;
        let scroll = self.reset_view();
        if self
            .selected
            .as_ref()
            .is_some_and(|s| !self.lines.contains(s))
        {
            self.selected = None;
            self.card_gone = false;
        }
        scroll
    }

    /// Changes the sort order. The list starts again at the top, with the selected contact kept in view.
    pub fn set_sort(&mut self, order: SortOrder) -> Option<f32> {
        self.dir.set_sort_order(order);
        let top = self.reset_view();
        if let Some(sel) = self.selected.clone()
            && let Some(i) = self.lines.position(&sel)
        {
            return self.reveal(i).or(top);
        }
        top
    }

    /// Searches everything: the button under "No matches in …".
    pub fn search_everywhere(&mut self) -> Option<f32> {
        self.set_nav(Nav::All)
    }

    fn contact_at(&self, line: usize) -> Option<ContactId> {
        match self.lines.items().get(line)? {
            Line::Contact(id) => Some(id.clone()),
            Line::Heading(_) => None,
        }
    }

    fn reveal(&mut self, line: usize) -> Option<f32> {
        let y = self.lines.reveal(line, self.offset, self.view_h)?;
        self.offset = y;
        self.scroll_owed = true;
        Some(y)
    }

    /// Selects a contact and brings its row into view. `open` shows the card on a narrow window.
    pub fn select(&mut self, id: ContactId, open: bool) -> Option<f32> {
        self.pending_show = None;
        self.selected = Some(id.clone());
        self.card_gone = false;
        if open && self.layout == Layout::Narrow {
            self.pane = Pane::Card;
        }
        self.lines.position(&id).and_then(|i| self.reveal(i))
    }

    /// Up or Down in the list: one contact further, or the first (Down) or last (Up) when none is selected.
    pub fn step(&mut self, dir: i32) -> Option<f32> {
        let from = self.selected.as_ref().and_then(|s| self.lines.position(s));
        let to = self.lines.step_contact(from, dir)?;
        let id = self.contact_at(to)?;
        self.select(id, false)
    }

    pub fn select_edge(&mut self, last: bool) -> Option<f32> {
        let to = if last {
            self.lines.last_contact()
        } else {
            self.lines.first_contact()
        }?;
        let id = self.contact_at(to)?;
        let scroll = self.select(id, false);
        // Home and End also bring the very top and bottom of the list into view.
        let y = if last {
            self.lines.max_offset(self.view_h)
        } else {
            0.0
        };
        if scroll.is_some() || (self.offset - y).abs() > f32::EPSILON {
            self.offset = y;
            return Some(y);
        }
        scroll
    }

    /// A character typed with the list focused: selects the first contact whose name starts with what was typed.
    pub fn type_char(&mut self, c: &str, now: Duration) -> Option<f32> {
        let typed = contacts_core::fold(self.typed.push(c, now));
        if typed.trim().is_empty() {
            return None;
        }
        let sort = self.dir.sort_order();
        let hit = self.lines.items().iter().find_map(|l| match l {
            Line::Contact(id) => {
                let e = self.dir.get(id)?;
                names::jump_key(e.contact(), sort)
                    .starts_with(&typed)
                    .then(|| id.clone())
            }
            Line::Heading(_) => None,
        })?;
        self.select(hit, false)
    }

    /// A click on a letter of the strip: scrolls so the heading is at the top.
    pub fn jump_to_heading(&mut self, h: Heading) -> Option<f32> {
        let i = self.lines.heading_position(h)?;
        let y = self.lines.top(i).min(self.lines.max_offset(self.view_h));
        self.offset = y;
        Some(y)
    }

    /// Where the view must scroll to because a selection moved the list and nobody has sent that yet. Whoever
    /// selects may send the position `select` returns; this catches every selection that did not.
    pub fn take_owed_scroll(&mut self) -> Option<f32> {
        std::mem::take(&mut self.scroll_owed).then_some(self.offset)
    }

    /// The list scrolled by the user.
    pub fn scrolled(&mut self, offset: f32, view_h: f32) {
        self.scroll_owed = false;
        self.offset = offset;
        self.view_h = view_h;
    }

    pub fn resize(&mut self, width: f32) {
        let was = self.layout;
        self.width = width;
        self.layout = Layout::for_width(width);
        if self.layout != was {
            self.sidebar_open = self.layout == Layout::Wide;
            if self.layout != Layout::Narrow {
                self.pane = Pane::List;
            }
            if self.layout == Layout::Narrow && self.selected.is_none() {
                self.pane = Pane::List;
            }
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_open = !self.sidebar_open;
        if self.sidebar_open && self.layout != Layout::Wide {
            self.zone = Zone::Sidebar;
        }
    }

    /// The pane the arrow keys act on. A narrow window shows one pane, so the card is active whenever it is shown.
    pub fn active_zone(&self) -> Zone {
        if self.layout == Layout::Narrow && self.pane == Pane::Card {
            Zone::Card
        } else {
            self.zone
        }
    }

    /// F6: the next pane. A narrow window swaps list and card; wider ones move the arrow keys between the
    /// sidebar, list and card.
    pub fn next_pane(&mut self) {
        if self.layout == Layout::Narrow {
            self.pane = if self.pane == Pane::List && self.selected.is_some() {
                Pane::Card
            } else {
                Pane::List
            };
            self.zone = if self.pane == Pane::Card {
                Zone::Card
            } else {
                Zone::List
            };
            return;
        }
        let sidebar = self.layout == Layout::Wide || self.sidebar_open;
        self.zone = match (self.zone, sidebar) {
            (Zone::Sidebar, _) => Zone::List,
            (Zone::List, _) => Zone::Card,
            (Zone::Card, true) => Zone::Sidebar,
            (Zone::Card, false) => Zone::List,
        };
    }

    /// Escape: clears the search, else goes back from the card, else closes the sidebar overlay.
    /// Returns whether it did anything.
    pub fn escape(&mut self) -> Option<Outcome> {
        if !self.query.is_empty() {
            return Some(self.set_query(""));
        }
        if self.layout == Layout::Narrow && self.pane == Pane::Card {
            self.pane = Pane::List;
            self.zone = Zone::List;
            return Some(Outcome::default());
        }
        if self.layout != Layout::Wide && self.sidebar_open {
            self.sidebar_open = false;
            return Some(Outcome::default());
        }
        None
    }

    /// Up or Down with the sidebar focused: the neighbor entry.
    pub fn step_nav(&mut self, dir: i32) -> Option<f32> {
        let items = self.nav_items();
        let at = items.iter().position(|n| *n == self.nav).unwrap_or(0) as i32;
        let to = (at + dir).clamp(0, items.len() as i32 - 1) as usize;
        if to as i32 == at {
            return None;
        }
        let keep_open = self.sidebar_open;
        let s = self.set_nav(items[to].clone());
        self.sidebar_open = keep_open;
        s
    }

    /// Asks for a contact to be shown as soon as it is known (`show <book> <contact>` on the command line).
    pub fn show(&mut self, id: ContactId) -> Option<f32> {
        self.pending_saved = false;
        self.pending_show = Some(id);
        if self.try_show() {
            return self.rebuild_at_top_of_target();
        }
        if let Some(p) = self.pending_show.clone()
            && self.books.get(&p.book).is_some_and(|b| b.loaded)
        {
            self.contact_missing();
        }
        None
    }

    /// Selects a contact that was just saved, now or when its book delivers it. `give_up_show` ends the wait.
    pub fn await_show(&mut self, id: ContactId) {
        self.pending_show = Some(id);
        self.pending_saved = true;
        self.selected = None;
        self.card_gone = false;
        self.try_show();
    }

    /// Stops waiting for the contact of a `show` request, for a book that never appeared.
    pub fn give_up_show(&mut self) {
        if self.pending_show.is_some() {
            self.contact_missing();
        }
    }

    /// The requested contact does not exist: the card pane says so and the request is dropped.
    fn contact_missing(&mut self) {
        self.pending_show = None;
        self.selected = None;
        self.card_gone = true;
        if self.layout == Layout::Narrow {
            self.pane = Pane::Card;
        }
    }

    fn try_show(&mut self) -> bool {
        let Some(id) = self.pending_show.clone() else {
            return false;
        };
        if self.dir.get(&id).is_none() {
            return false;
        }
        self.pending_show = None;
        self.nav = Nav::All;
        self.query.clear();
        self.selected = Some(id);
        self.card_gone = false;
        if self.layout == Layout::Narrow {
            self.pane = Pane::Card;
        }
        true
    }

    fn rebuild_at_top_of_target(&mut self) -> Option<f32> {
        self.lines = self.build_lines();
        let target = self.selected.clone()?;
        let i = self.lines.position(&target)?;
        // Put the row in the upper third of the view.
        let y =
            (self.lines.top(i) - self.view_h / 3.0).clamp(0.0, self.lines.max_offset(self.view_h));
        self.offset = y;
        Some(y)
    }

    pub fn clear_selection_note(&mut self) {
        self.card_gone = false;
    }
}

/// The card of a contact, for code that holds an id.
/// Headings left with no contact under them after hiding.
fn drop_empty_headings(items: &mut Vec<Line>) {
    let mut keep = vec![true; items.len()];
    for (i, l) in items.iter().enumerate() {
        if matches!(l, Line::Heading(_)) && !matches!(items.get(i + 1), Some(Line::Contact(_))) {
            keep[i] = false;
        }
    }
    let mut k = keep.into_iter();
    items.retain(|_| k.next().unwrap_or(true));
}

pub fn card_of<'a>(state: &'a State, id: &ContactId) -> Option<&'a Card> {
    state.directory().get(id).map(|e| e.card())
}
