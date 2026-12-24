//! One open edit: the form from `contacts-core`, what the window adds to it (which optional fields show, text that
//! is not valid yet), and the changes a person makes. No widgets and no I/O.

use std::collections::HashSet;
use std::time::Instant;

use contacts_core::{
    Address, Card, Clash, Draft, Edit, Field, Item, Kind, Label, ListKind, NameParts, PartialDate,
    PhotoEdit, PhotoReader, Related, label_choices,
};
use cosmic::iced::widget::text_editor;

use crate::decide::{DraftTimer, MergeResult, Notice};

/// A single text field of the form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Text {
    Prefix,
    Given,
    Additional,
    Family,
    Suffix,
    Nickname,
    Company,
    Department,
    Title,
    Role,
    Categories,
}

/// A part of an address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    PoBox,
    Extended,
    Street,
    City,
    Region,
    Postal,
    Country,
}

/// Which date a change is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DateOf {
    Birthday,
    Entry(usize),
}

/// A field that is shown only when it has a value or was added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Opt {
    Nickname,
    Company,
    Title,
    Role,
    Birthday,
    Notes,
    Categories,
}

/// What "Add field" offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Add {
    Phone,
    Email,
    Address,
    Url,
    Date,
    Related,
    Opt(Opt),
}

#[derive(Clone, Debug)]
pub enum Op {
    Text(Text, String),
    Value(ListKind, usize, String),
    Addr(usize, Part, String),
    Label(ListKind, usize, usize),
    CustomLabel(ListKind, usize, String),
    Preferred(ListKind, usize),
    Remove(ListKind, usize),
    Add(Add),
    RemoveOpt(Opt),
    Company(bool),
    Month(DateOf, usize),
    Day(DateOf, usize),
    Year(DateOf, String),
    Notes(text_editor::Action),
    Photo(PhotoEdit),
}

/// What a date's year box holds, which may not be a year yet.
type YearText = String;

/// The groups box text: names separated by ", ", a comma inside a name written `\,`.
fn join_groups(groups: &[String]) -> String {
    groups
        .iter()
        .map(|g| g.replace('\\', "\\\\").replace(',', "\\,"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The group names of the groups box text; `\,` is a comma inside a name and `\\` a backslash.
fn split_groups(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(n @ (',' | '\\')) => cur.push(n),
                Some(n) => {
                    cur.push('\\');
                    cur.push(n);
                }
                None => cur.push('\\'),
            },
            ',' => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|g| g.trim().to_string())
        .filter(|g| !g.is_empty())
        .collect()
}

pub struct Session {
    pub book: String,
    pub uid: String,
    pub is_new: bool,
    pub edit: Edit,
    /// The card text as EDS delivered it; empty for a new contact.
    pub original_text: String,
    pub company: bool,
    pub shown: HashSet<Opt>,
    pub notes: text_editor::Content,
    pub categories: String,
    pub birthday_year: YearText,
    pub date_years: Vec<YearText>,
    /// Names set aside while the contact is a company.
    stash: NameParts,
    /// Known labels a card holds that the menus do not list, per list.
    pub extra: [Vec<String>; 6],
    pub timer: DraftTimer,
    /// What the last save said, shown as a banner above the form.
    pub notice: Option<Notice>,
    pub saving: bool,
    /// The newer card clashes were found against, and the clashes.
    pub newer: Option<Card>,
    pub clashes: Vec<Clash>,
    pub theirs: HashSet<Field>,
    pub merges: u8,
    /// Asking whether to discard a changed form.
    /// The short code of the last failed save.
    pub reason: String,
    /// The edit as it was before it was merged with a newer card, for choosing Theirs.
    pub premerge: Option<Edit>,
    /// The save in flight is of an edit merged with a newer card.
    pub combined: bool,
    /// Save as a new card even though the form began on an existing one.
    pub force_new: bool,
    /// The newer card a replaced edit can be merged with.
    pub newer_text: Option<String>,
    /// The number of the save in flight.
    pub job: u64,
    /// The picture being chosen or cropped.
    pub picture: Option<crate::picture::Pending>,
    /// The number of the picture being cut and encoded; a result that carries another number is dropped.
    pub encoding: Option<u64>,
    /// What the new picture looks like, once one was chosen.
    pub photo_preview: Option<cosmic::widget::image::Handle>,
    /// The copy last sent to another book.
    copy: Option<Copied>,
}

/// A card sent to another book as a copy of the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copied {
    pub book: String,
    pub uid: String,
    pub text: String,
}

/// The optional fields a form holds a value for.
fn shown_of(f: &contacts_core::Form) -> HashSet<Opt> {
    let mut shown = HashSet::new();
    let mut add = |o: Opt, on: bool| {
        if on {
            shown.insert(o);
        }
    };
    add(Opt::Nickname, !f.nicknames.is_empty());
    add(
        Opt::Company,
        !f.organization.name.is_empty() || !f.organization.units.is_empty(),
    );
    add(Opt::Title, !f.title.is_empty());
    add(Opt::Role, !f.role.is_empty());
    add(Opt::Birthday, f.birthday.is_some());
    add(Opt::Notes, !f.notes.is_empty());
    add(Opt::Categories, !f.categories.is_empty());
    shown
}

fn kind_slot(k: ListKind) -> usize {
    match k {
        ListKind::Phones => 0,
        ListKind::Emails => 1,
        ListKind::Addresses => 2,
        ListKind::Urls => 3,
        ListKind::Dates => 4,
        ListKind::Related => 5,
    }
}

fn year_text(d: &PartialDate) -> YearText {
    d.year.map(|y| y.to_string()).unwrap_or_default()
}

impl Session {
    fn new(book: &str, uid: &str, is_new: bool, edit: Edit, original_text: String) -> Session {
        let f = &edit.form;
        let shown = shown_of(f);
        let company = !is_new && crate::card::is_company(&f.name, &f.organization);
        let mut s = Session {
            book: book.to_string(),
            uid: uid.to_string(),
            is_new,
            company,
            shown,
            notes: text_editor::Content::with_text(&f.notes),
            categories: join_groups(&f.categories),
            birthday_year: f.birthday.as_ref().map(year_text).unwrap_or_default(),
            date_years: f.dates.iter().map(|d| year_text(&d.value)).collect(),
            stash: NameParts::default(),
            extra: Default::default(),
            timer: DraftTimer::default(),
            notice: None,
            saving: false,
            newer: None,
            clashes: Vec::new(),
            theirs: HashSet::new(),
            merges: 0,
            reason: String::new(),
            premerge: None,
            combined: false,
            force_new: false,
            newer_text: None,
            job: 0,
            picture: None,
            encoding: None,
            photo_preview: None,
            copy: None,
            edit,
            original_text,
        };
        s.collect_extra_labels();
        s
    }

    /// Edits the card `card`, which EDS delivered as `text`. `reader` reads the picture behind a `file:` link.
    pub fn begin(book: &str, card: &Card, text: &str, reader: &dyn PhotoReader) -> Session {
        let edit = Edit::begin(card, reader);
        Session::new(book, &card.contact().uid, false, edit, text.to_string())
    }

    /// The card that copies this form to another book, `ready` when there is a choice. The answer to a first try can
    /// be unclear although the card arrived, so while the form is unchanged another try sends the same card to the
    /// same book, where it finds the first one instead of adding a second. `text` writes the form with a UID.
    pub fn copy_for(
        &mut self,
        ready: Option<String>,
        text: impl Fn(&Card, &str) -> String,
    ) -> Option<Copied> {
        let card = contacts_core::repair(&self.edit.card());
        if let Some(c) = &self.copy
            && text(&card, &c.uid) == c.text
        {
            return Some(c.clone());
        }
        let book = ready?;
        let uid = Edit::create().original().contact().uid.clone();
        let text = text(&card, &uid);
        self.copy = Some(Copied { book, uid, text });
        self.copy.clone()
    }

    /// A new contact for `book`.
    pub fn create(book: &str) -> Session {
        let edit = Edit::create();
        let uid = edit.original().contact().uid.clone();
        let mut s = Session::new(book, &uid, true, edit, String::new());
        s.seed_new();
        s
    }

    /// A new contact shows an empty phone and email; one left empty is not saved.
    fn seed_new(&mut self) {
        if self.edit.form.phones.is_empty() {
            self.add(Add::Phone);
        }
        if self.edit.form.emails.is_empty() {
            self.add(Add::Email);
        }
    }

    /// The edit a draft holds. A new contact's draft has an original with nothing but a UID.
    pub fn reopen(draft: &Draft) -> Session {
        let edit = Edit::reopen(draft);
        let original = String::from_utf8_lossy(edit.original().bytes()).into_owned();
        let is_new = original.lines().filter(|l| !l.trim().is_empty()).all(|l| {
            ["BEGIN:", "VERSION:", "UID:", "END:"]
                .iter()
                .any(|p| l.starts_with(p))
        });
        let mut s = Session::new(
            &draft.book_uid,
            &draft.contact_uid,
            is_new,
            edit,
            if is_new { String::new() } else { original },
        );
        if is_new {
            s.seed_new();
        }
        s.timer.changed(Instant::now());
        s
    }

    /// Chooses the book a new contact is saved in. Returns the book it was in, when that changed.
    pub fn set_book(&mut self, book: &str, now: Instant) -> Option<String> {
        if !self.is_new || self.book == book {
            return None;
        }
        self.timer.changed(now);
        Some(std::mem::replace(&mut self.book, book.to_string()))
    }

    /// Merges the form with `newer_text`, the card as it is now, and puts the form on it. Clashes stay in
    /// `clashes` with Mine in the form; `premerge` keeps the edit as it was.
    pub fn merge_with(&mut self, newer_text: String, reader: &dyn PhotoReader) -> MergeResult {
        let newer = Card::parse(&newer_text);
        let merged = self.edit.merge(&newer, reader);
        let result = if merged.is_clean() {
            MergeResult::Clean
        } else {
            MergeResult::Clashes
        };
        self.merges += 1;
        self.premerge = Some(self.edit.clone());
        self.newer = Some(newer.clone());
        self.original_text = newer_text;
        self.newer_text = None;
        self.clashes = merged.clashes.clone();
        self.theirs.clear();
        self.rebase(&newer, merged.form, reader);
        self.combined = true;
        result
    }

    /// Puts the form on `newer`, the card as it is now, with `form` as merged with it, and shows what the merged form
    /// holds: the notes, categories and years boxes are rebuilt from it.
    pub fn rebase(&mut self, newer: &Card, form: contacts_core::Form, reader: &dyn PhotoReader) {
        let mut e = Edit::begin(newer, reader);
        e.form = form;
        self.edit = e;
        let f = &self.edit.form;
        self.shown.extend(shown_of(f));
        self.notes = text_editor::Content::with_text(&f.notes);
        self.categories = join_groups(&f.categories);
        self.birthday_year = f.birthday.as_ref().map(year_text).unwrap_or_default();
        self.date_years = f.dates.iter().map(|d| year_text(&d.value)).collect();
        self.collect_extra_labels();
    }

    fn collect_extra_labels(&mut self) {
        let f = &self.edit.form;
        let mut found: [Vec<String>; 6] = Default::default();
        let mut note = |k: ListKind, l: &Label| {
            let slot = &mut found[kind_slot(k)];
            if !l.custom
                && !l.name.is_empty()
                && !label_choices(k).contains(&l.name.as_str())
                && !slot.contains(&l.name)
            {
                slot.push(l.name.clone());
            }
        };
        for i in &f.phones {
            note(ListKind::Phones, &i.label);
        }
        for i in &f.emails {
            note(ListKind::Emails, &i.label);
        }
        for i in &f.addresses {
            note(ListKind::Addresses, &i.label);
        }
        for i in &f.urls {
            note(ListKind::Urls, &i.label);
        }
        for i in &f.dates {
            note(ListKind::Dates, &i.label);
        }
        for i in &f.related {
            note(ListKind::Related, &i.label);
        }
        self.extra = found;
    }

    /// Whether the form differs from the card it began with.
    pub fn changed(&self) -> bool {
        self.edit.card().bytes() != self.edit.original().bytes()
    }

    /// The kind the card will have.
    pub fn kind(&self) -> Kind {
        if self.company {
            Kind::Company
        } else {
            Kind::Person
        }
    }

    pub fn is_shown(&self, o: Opt) -> bool {
        self.shown.contains(&o)
    }

    /// The labels a menu for `kind` lists: the built-in ones, then odd ones the card holds, then Custom last.
    pub fn menu_labels(&self, kind: ListKind) -> Vec<String> {
        label_choices(kind)
            .iter()
            .map(|s| s.to_string())
            .chain(self.extra[kind_slot(kind)].iter().cloned())
            .collect()
    }

    /// The menu position of a label: its place in the list, or the Custom entry.
    pub fn label_index(&self, kind: ListKind, l: &Label) -> usize {
        let names = self.menu_labels(kind);
        if l.custom {
            return names.len();
        }
        names
            .iter()
            .position(|n| *n == l.name)
            .unwrap_or(names.len())
    }

    /// Something in the form cannot be saved as it is: a year with too few digits.
    /// Whether a date was started and not finished: it has a month, a day or a year, but not month and day.
    pub fn half_date(&self) -> bool {
        let half = |d: &PartialDate, year: &str| {
            !d.is_complete() && (d.month != 0 || d.day != 0 || !year.is_empty())
        };
        let f = &self.edit.form;
        f.birthday
            .as_ref()
            .is_some_and(|d| half(d, &self.birthday_year))
            || f.dates
                .iter()
                .zip(&self.date_years)
                .any(|(d, y)| half(&d.value, y))
    }

    /// What keeps the form from being saved: a year that is not four digits, or a date with a part missing.
    pub fn problem(&self) -> bool {
        let bad = |t: &str| !t.is_empty() && parse_year(t).is_none();
        (self.is_shown(Opt::Birthday) && bad(&self.birthday_year))
            || self.date_years.iter().any(|y| bad(y))
            || self.half_date()
    }

    pub fn apply(&mut self, op: Op, now: Instant) {
        self.apply_inner(op);
        self.notice = self.notice.take().filter(|n| matches!(n, Notice::Clash));
        self.timer.changed(now);
    }

    fn apply_inner(&mut self, op: Op) {
        match op {
            Op::Text(t, v) => self.set_text(t, v),
            Op::Value(k, i, v) => self.set_value(k, i, v),
            Op::Addr(i, part, v) => {
                if let Some(a) = self.edit.form.addresses.get_mut(i) {
                    let slot = match part {
                        Part::PoBox => &mut a.value.po_box,
                        Part::Extended => &mut a.value.extended,
                        Part::Street => &mut a.value.street,
                        Part::City => &mut a.value.locality,
                        Part::Region => &mut a.value.region,
                        Part::Postal => &mut a.value.postal_code,
                        Part::Country => &mut a.value.country,
                    };
                    *slot = v;
                }
            }
            Op::Label(k, i, pos) => {
                let names = self.menu_labels(k);
                let label = match names.get(pos) {
                    Some(n) => Label::known(n),
                    None => {
                        let current = self.label_of(k, i).map(|l| l.name).unwrap_or_default();
                        Label::custom(&current)
                    }
                };
                self.set_label(k, i, label);
            }
            Op::CustomLabel(k, i, v) => self.set_label(k, i, Label::custom(&v)),
            Op::Preferred(k, i) => self.toggle_preferred(k, i),
            Op::Remove(k, i) => self.remove(k, i),
            Op::Add(a) => self.add(a),
            Op::RemoveOpt(o) => self.remove_opt(o),
            Op::Company(on) => self.set_company(on),
            Op::Month(d, m) => {
                self.with_date(d, |x| {
                    x.month = (m as u8 + 1).clamp(1, 12);
                    x.day = x.day.min(days_in(x.month));
                });
            }
            Op::Day(d, day) => {
                self.with_date(d, |x| x.day = (day as u8 + 1).clamp(1, days_in(x.month)));
            }
            Op::Year(d, t) => {
                let t: String = t.chars().filter(char::is_ascii_digit).take(4).collect();
                let year = parse_year(&t);
                match d {
                    DateOf::Birthday => self.birthday_year = t,
                    DateOf::Entry(i) => {
                        if let Some(y) = self.date_years.get_mut(i) {
                            *y = t;
                        }
                    }
                }
                self.with_date(d, |x| x.year = year);
            }
            Op::Notes(action) => {
                let edits = action.is_edit();
                self.notes.perform(action);
                if edits {
                    let t = self.notes.text();
                    self.edit.form.notes = t.strip_suffix('\n').unwrap_or(&t).to_string();
                }
            }
            Op::Photo(p) => self.edit.form.photo = p,
        }
    }

    fn set_text(&mut self, t: Text, v: String) {
        let f = &mut self.edit.form;
        match t {
            Text::Prefix => f.name.prefix = v,
            Text::Given => f.name.given = v,
            Text::Additional => f.name.additional = v,
            Text::Family => f.name.family = v,
            Text::Suffix => f.name.suffix = v,
            Text::Company => f.organization.name = v,
            Text::Title => f.title = v,
            Text::Role => f.role = v,
            Text::Nickname => set_first(&mut f.nicknames, v),
            Text::Department => set_first(&mut f.organization.units, v),
            Text::Categories => {
                f.categories = split_groups(&v);
                self.categories = v;
            }
        }
    }

    fn set_value(&mut self, k: ListKind, i: usize, v: String) {
        let f = &mut self.edit.form;
        match k {
            ListKind::Phones => set_in(&mut f.phones, i, |x| x.value = v),
            ListKind::Emails => set_in(&mut f.emails, i, |x| x.value = v),
            ListKind::Urls => set_in(&mut f.urls, i, |x| x.value = v),
            ListKind::Related => set_in(&mut f.related, i, |x| x.value.name = v),
            ListKind::Addresses | ListKind::Dates => {}
        }
    }

    fn label_of(&self, k: ListKind, i: usize) -> Option<Label> {
        let f = &self.edit.form;
        match k {
            ListKind::Phones => f.phones.get(i).map(|x| x.label.clone()),
            ListKind::Emails => f.emails.get(i).map(|x| x.label.clone()),
            ListKind::Addresses => f.addresses.get(i).map(|x| x.label.clone()),
            ListKind::Urls => f.urls.get(i).map(|x| x.label.clone()),
            ListKind::Dates => f.dates.get(i).map(|x| x.label.clone()),
            ListKind::Related => f.related.get(i).map(|x| x.label.clone()),
        }
    }

    fn set_label(&mut self, k: ListKind, i: usize, l: Label) {
        let f = &mut self.edit.form;
        match k {
            ListKind::Phones => set_in(&mut f.phones, i, |x| x.label = l),
            ListKind::Emails => set_in(&mut f.emails, i, |x| x.label = l),
            ListKind::Addresses => set_in(&mut f.addresses, i, |x| x.label = l),
            ListKind::Urls => set_in(&mut f.urls, i, |x| x.label = l),
            ListKind::Dates => set_in(&mut f.dates, i, |x| x.label = l),
            ListKind::Related => set_in(&mut f.related, i, |x| x.label = l),
        }
    }

    fn toggle_preferred(&mut self, k: ListKind, i: usize) {
        let f = &mut self.edit.form;
        match k {
            ListKind::Phones => set_in(&mut f.phones, i, |x| x.preferred = !x.preferred),
            ListKind::Emails => set_in(&mut f.emails, i, |x| x.preferred = !x.preferred),
            ListKind::Addresses => set_in(&mut f.addresses, i, |x| x.preferred = !x.preferred),
            ListKind::Urls => set_in(&mut f.urls, i, |x| x.preferred = !x.preferred),
            ListKind::Dates | ListKind::Related => {}
        }
    }

    fn remove(&mut self, k: ListKind, i: usize) {
        let f = &mut self.edit.form;
        match k {
            ListKind::Phones => drop_at(&mut f.phones, i),
            ListKind::Emails => drop_at(&mut f.emails, i),
            ListKind::Addresses => drop_at(&mut f.addresses, i),
            ListKind::Urls => drop_at(&mut f.urls, i),
            ListKind::Dates => {
                drop_at(&mut f.dates, i);
                if i < self.date_years.len() {
                    self.date_years.remove(i);
                }
            }
            ListKind::Related => drop_at(&mut f.related, i),
        }
    }

    fn add(&mut self, a: Add) {
        let first = |k: ListKind| Label::known(label_choices(k)[0]);
        let f = &mut self.edit.form;
        match a {
            Add::Phone => f
                .phones
                .push(Item::new(String::new(), first(ListKind::Phones))),
            Add::Email => f
                .emails
                .push(Item::new(String::new(), first(ListKind::Emails))),
            Add::Url => f.urls.push(Item::new(String::new(), first(ListKind::Urls))),
            Add::Address => f
                .addresses
                .push(Item::new(Address::default(), first(ListKind::Addresses))),
            Add::Related => f
                .related
                .push(Item::new(Related::default(), first(ListKind::Related))),
            Add::Date => {
                f.dates.push(Item::new(UNSET, first(ListKind::Dates)));
                self.date_years.push(String::new());
            }
            Add::Opt(o) => {
                self.shown.insert(o);
                if o == Opt::Birthday && f.birthday.is_none() {
                    f.birthday = Some(UNSET);
                    self.birthday_year.clear();
                }
            }
        }
    }

    fn remove_opt(&mut self, o: Opt) {
        let f = &mut self.edit.form;
        match o {
            Opt::Nickname => {
                if !f.nicknames.is_empty() {
                    f.nicknames.remove(0);
                }
            }
            Opt::Company => {
                f.organization.name.clear();
                f.organization.units.clear();
            }
            Opt::Title => f.title.clear(),
            Opt::Role => f.role.clear(),
            Opt::Birthday => {
                f.birthday = None;
                self.birthday_year.clear();
            }
            Opt::Notes => {
                f.notes.clear();
                self.notes = text_editor::Content::new();
            }
            Opt::Categories => {
                f.categories.clear();
                self.categories.clear();
            }
        }
        self.shown.remove(&o);
    }

    fn set_company(&mut self, on: bool) {
        if on == self.company {
            return;
        }
        let f = &mut self.edit.form;
        if on {
            self.stash = std::mem::take(&mut f.name);
            self.shown.insert(Opt::Company);
        } else {
            f.name = std::mem::take(&mut self.stash);
        }
        self.company = on;
    }

    fn with_date(&mut self, d: DateOf, f: impl FnOnce(&mut PartialDate)) {
        let form = &mut self.edit.form;
        match d {
            DateOf::Birthday => {
                if let Some(x) = form.birthday.as_mut() {
                    f(x);
                }
            }
            DateOf::Entry(i) => {
                if let Some(x) = form.dates.get_mut(i) {
                    f(&mut x.value);
                }
            }
        }
    }
}

/// A new date field: no month and no day until the person picks them, and nothing to save until both are there.
const UNSET: PartialDate = PartialDate {
    year: None,
    month: 0,
    day: 0,
};

fn set_first(list: &mut Vec<String>, v: String) {
    if v.is_empty() {
        if !list.is_empty() {
            list.remove(0);
        }
    } else if let Some(first) = list.first_mut() {
        *first = v;
    } else {
        list.push(v);
    }
}

fn set_in<T>(list: &mut [Item<T>], i: usize, f: impl FnOnce(&mut Item<T>)) {
    if let Some(x) = list.get_mut(i) {
        f(x);
    }
}

fn drop_at<T>(list: &mut Vec<T>, i: usize) {
    if i < list.len() {
        list.remove(i);
    }
}

/// Four digits make a year; nothing makes none.
pub fn parse_year(t: &str) -> Option<u16> {
    (t.len() == 4)
        .then(|| t.parse::<u16>().ok())
        .flatten()
        .filter(|y| *y >= 1)
}

pub fn days_in(month: u8) -> u8 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::NoPhotos;

    const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nTEL;TYPE=CELL:555 0100\r\nEMAIL;TYPE=WORK:ann@example.test\r\nNOTE:one\\ntwo\r\nEND:VCARD\r\n";

    fn session() -> Session {
        Session::begin("b", &Card::parse(CARD), CARD, &NoPhotos)
    }

    fn now() -> Instant {
        Instant::now()
    }

    #[test]
    fn an_untouched_form_is_not_changed_and_saves_the_same_bytes() {
        let s = session();
        assert!(!s.changed());
        assert_eq!(s.edit.card().bytes(), CARD.as_bytes());
    }

    #[test]
    fn typing_changes_only_that_field() {
        let mut s = session();
        s.apply(Op::Text(Text::Given, "Anna".into()), now());
        assert!(s.changed());
        let out = String::from_utf8(s.edit.card().bytes().to_vec()).unwrap();
        assert!(out.contains("TEL;TYPE=CELL:555 0100\r\n"), "{out}");
        assert!(
            out.contains("EMAIL;TYPE=WORK:ann@example.test\r\n"),
            "{out}"
        );
        assert!(out.contains("N:Placeholder;Anna;;;"), "{out}");
        assert!(s.timer.pending());
    }

    #[test]
    fn filled_in_fields_show_and_empty_ones_wait_for_add_field() {
        let mut s = session();
        assert!(s.is_shown(Opt::Notes));
        assert!(!s.is_shown(Opt::Birthday));
        assert!(!s.is_shown(Opt::Company));
        s.apply(Op::Add(Add::Opt(Opt::Birthday)), now());
        assert!(s.is_shown(Opt::Birthday));
        s.apply(Op::RemoveOpt(Opt::Birthday), now());
        assert!(!s.is_shown(Opt::Birthday));
        assert_eq!(s.edit.form.birthday, None);
    }

    fn saved(s: &Session) -> String {
        String::from_utf8(s.edit.card().bytes().to_vec()).unwrap()
    }

    #[test]
    fn a_date_is_saved_only_once_month_and_day_are_both_picked() {
        let mut s = session();
        s.apply(Op::Add(Add::Opt(Opt::Birthday)), now());
        s.apply(Op::Add(Add::Date), now());
        assert!(!s.changed() && !s.half_date() && !s.problem());
        assert_eq!(saved(&s), CARD);
        for d in [DateOf::Birthday, DateOf::Entry(0)] {
            let before = saved(&s);
            s.apply(Op::Month(d, 3), now());
            assert!(s.half_date() && s.problem(), "{d:?}: a month alone");
            assert_eq!(saved(&s), before, "{d:?}: a month alone is not saved");
            s.apply(Op::Day(d, 1), now());
            assert!(!s.problem());
        }
        let out = saved(&s);
        assert!(
            out.contains("BDAY;X-APPLE-OMIT-YEAR=1604:1604-04-02"),
            "{out}"
        );
        assert_eq!(out.matches("1604-04-02").count(), 2, "{out}");
    }

    #[test]
    fn a_day_or_a_year_alone_holds_the_save() {
        for op in [
            Op::Day(DateOf::Birthday, 4),
            Op::Year(DateOf::Birthday, "1980".into()),
        ] {
            let mut s = session();
            s.apply(Op::Add(Add::Opt(Opt::Birthday)), now());
            s.apply(op.clone(), now());
            assert!(s.problem(), "{op:?}");
            assert_eq!(saved(&s), CARD, "{op:?}");
        }
    }

    #[test]
    fn a_new_contact_shows_a_phone_and_an_email_and_saves_neither_empty() {
        let mut s = Session::create("b");
        assert_eq!(s.edit.form.phones.len(), 1);
        assert_eq!(s.edit.form.emails.len(), 1);
        assert!(!s.changed());
        s.apply(Op::Text(Text::Given, "Zed".into()), now());
        let out = saved(&s);
        assert!(!out.contains("TEL") && !out.contains("EMAIL"), "{out}");
        let again = Session::reopen(
            &s.edit
                .draft("b", &s.uid, contacts_core::DraftState::Editing),
        );
        assert_eq!(again.edit.form.phones.len(), 1, "the empty rows come back");
        assert_eq!(again.edit.form.emails.len(), 1);
        s.apply(
            Op::Value(ListKind::Emails, 0, "zed@example.test".into()),
            now(),
        );
        assert!(saved(&s).contains("zed@example.test"));
        assert!(!saved(&s).contains("TEL"));
    }

    #[test]
    fn a_label_menu_ends_with_custom_and_a_custom_text_sticks() {
        let mut s = session();
        let menu = s.menu_labels(ListKind::Phones);
        assert_eq!(menu[0], "mobile");
        assert_eq!(s.label_index(ListKind::Phones, &Label::known("work")), 2);
        s.apply(Op::Label(ListKind::Phones, 0, menu.len()), now());
        assert!(s.edit.form.phones[0].label.custom);
        s.apply(Op::CustomLabel(ListKind::Phones, 0, "boat".into()), now());
        assert_eq!(s.edit.form.phones[0].label, Label::custom("boat"));
        assert_eq!(
            s.label_index(ListKind::Phones, &s.edit.form.phones[0].label),
            menu.len()
        );
        s.apply(Op::Label(ListKind::Phones, 0, 1), now());
        assert_eq!(s.edit.form.phones[0].label, Label::known("home"));
    }

    #[test]
    fn a_birthday_without_a_year_and_a_year_of_four_digits() {
        let mut s = session();
        s.apply(Op::Add(Add::Opt(Opt::Birthday)), now());
        s.apply(Op::Month(DateOf::Birthday, 3), now());
        s.apply(Op::Day(DateOf::Birthday, 1), now());
        let b = s.edit.form.birthday.unwrap();
        assert_eq!((b.month, b.day, b.year), (4, 2, None));
        s.apply(Op::Year(DateOf::Birthday, "19x8".into()), now());
        assert_eq!(s.birthday_year, "198");
        assert!(s.problem(), "three digits is not a year yet");
        assert_eq!(s.edit.form.birthday.unwrap().year, None);
        s.apply(Op::Year(DateOf::Birthday, "1980".into()), now());
        assert!(!s.problem());
        assert_eq!(s.edit.form.birthday.unwrap().year, Some(1980));
        s.apply(Op::Year(DateOf::Birthday, String::new()), now());
        assert_eq!(s.edit.form.birthday.unwrap().year, None);
        assert!(!s.problem());
    }

    #[test]
    fn a_day_follows_the_month_it_is_in() {
        let mut s = session();
        s.apply(Op::Add(Add::Opt(Opt::Birthday)), now());
        s.apply(Op::Day(DateOf::Birthday, 30), now());
        assert_eq!(s.edit.form.birthday.unwrap().day, 31);
        s.apply(Op::Month(DateOf::Birthday, 3), now());
        assert_eq!(s.edit.form.birthday.unwrap().day, 30, "April has 30 days");
        s.apply(Op::Month(DateOf::Birthday, 1), now());
        assert_eq!(
            s.edit.form.birthday.unwrap().day,
            29,
            "February has at most 29"
        );
    }

    #[test]
    fn removing_a_dated_entry_keeps_the_years_in_step() {
        let mut s = session();
        s.apply(Op::Add(Add::Date), now());
        s.apply(Op::Add(Add::Date), now());
        s.apply(Op::Year(DateOf::Entry(1), "2001".into()), now());
        s.apply(Op::Remove(ListKind::Dates, 0), now());
        assert_eq!(s.date_years, vec!["2001".to_string()]);
        assert_eq!(s.edit.form.dates[0].value.year, Some(2001));
    }

    #[test]
    fn a_company_hides_the_names_and_a_person_gets_them_back() {
        let mut s = session();
        s.apply(Op::Company(true), now());
        assert_eq!(s.edit.form.name, NameParts::default());
        assert_eq!(s.kind(), Kind::Company);
        s.apply(Op::Company(false), now());
        assert_eq!(s.edit.form.name.given, "Ann");
        assert!(!s.changed());
    }

    #[test]
    fn nicknames_and_departments_edit_the_first_entry_only() {
        let mut s = session();
        s.apply(Op::Text(Text::Nickname, "Annie".into()), now());
        s.edit.form.nicknames.push("Ann-Ann".into());
        s.apply(Op::Text(Text::Nickname, "Ani".into()), now());
        assert_eq!(
            s.edit.form.nicknames,
            vec!["Ani".to_string(), "Ann-Ann".into()]
        );
        s.apply(Op::Text(Text::Nickname, String::new()), now());
        assert_eq!(s.edit.form.nicknames, vec!["Ann-Ann".to_string()]);
    }

    #[test]
    fn a_group_name_with_a_comma_survives_editing_the_box() {
        let mut s = session();
        s.apply(
            Op::Text(Text::Categories, "Smith\\, Family, chess".into()),
            now(),
        );
        assert_eq!(s.edit.form.categories, ["Smith, Family", "chess"]);
        assert_eq!(
            join_groups(&s.edit.form.categories),
            "Smith\\, Family, chess"
        );
        assert_eq!(split_groups("a\\\\, b"), ["a\\", "b"]);
    }

    #[test]
    fn categories_are_a_comma_list_and_keep_what_is_typed() {
        let mut s = session();
        s.apply(Op::Text(Text::Categories, "book club, ".into()), now());
        assert_eq!(s.edit.form.categories, vec!["book club".to_string()]);
        assert_eq!(s.categories, "book club, ");
    }

    #[test]
    fn new_contacts_have_a_uid_and_are_unchanged_until_something_is_typed() {
        let mut s = Session::create("b");
        assert!(s.is_new);
        assert!(!s.uid.is_empty());
        assert!(!s.changed());
        s.apply(Op::Text(Text::Given, "Zed".into()), now());
        assert!(s.changed());
    }

    #[test]
    fn a_draft_reopens_as_the_same_edit() {
        let mut s = session();
        s.apply(Op::Text(Text::Given, "Anna".into()), now());
        s.apply(Op::Add(Add::Phone), now());
        s.apply(Op::Value(ListKind::Phones, 1, "555 0199".into()), now());
        let d = s.edit.draft("b", "u1", contacts_core::DraftState::Editing);
        let r = Session::reopen(&d);
        assert!(!r.is_new);
        assert_eq!(r.edit.form.name.given, "Anna");
        assert_eq!(r.edit.form.phones.len(), 2);
        assert_eq!(r.edit.card().bytes(), s.edit.card().bytes());
        assert!(r.changed());
    }

    #[test]
    fn a_new_contacts_draft_reopens_as_new() {
        let mut s = Session::create("b");
        s.apply(Op::Text(Text::Given, "Zed".into()), now());
        let d = s
            .edit
            .draft("b", &s.uid, contacts_core::DraftState::Editing);
        let r = Session::reopen(&d);
        assert!(r.is_new);
        assert_eq!(r.uid, s.uid);
    }

    #[test]
    fn notes_edit_through_the_editor_and_untouched_notes_stay_as_they_were() {
        use cosmic::iced::widget::text_editor::{Action, Motion};
        let mut s = session();
        s.apply(Op::Notes(Action::Move(Motion::DocumentEnd)), now());
        assert!(!s.changed(), "moving the cursor is not an edit");
        s.apply(
            Op::Notes(Action::Edit(text_editor::Edit::Insert('!'))),
            now(),
        );
        assert_eq!(s.edit.form.notes, "one\ntwo!");
    }

    const THEIRS: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nTEL;TYPE=CELL:555 0100\r\nEMAIL;TYPE=WORK:ann@example.test\r\nNOTE:their note\r\nCATEGORIES:chess,work\r\nBDAY:1990-02-03\r\nX-ABDATE;TYPE=PREF:2001-05-06\r\nEND:VCARD\r\n";

    #[test]
    fn after_a_merge_the_boxes_show_the_merged_form() {
        use cosmic::iced::widget::text_editor::{Action, Edit as TEdit, Motion};
        let mut s = session();
        s.apply(Op::Text(Text::Given, "Anna".into()), Instant::now());
        let newer = Card::parse(THEIRS);
        let merged = s.edit.merge(&newer, &NoPhotos);
        assert!(merged.is_clean());
        s.rebase(&newer, merged.form, &NoPhotos);
        assert_eq!(s.notes.text().trim_end(), "their note");
        assert_eq!(s.categories, "chess, work");
        assert_eq!(s.birthday_year, "1990");
        assert_eq!(s.date_years, ["2001"]);
        assert!(s.is_shown(Opt::Categories) && s.is_shown(Opt::Birthday));
        // Typing in the notes keeps their text.
        s.apply(Op::Notes(Action::Move(Motion::DocumentEnd)), Instant::now());
        s.apply(Op::Notes(Action::Edit(TEdit::Insert('!'))), Instant::now());
        assert_eq!(s.edit.form.notes, "their note!");
        // A year typed into their new dated entry is kept.
        s.apply(Op::Year(DateOf::Entry(0), "2002".into()), Instant::now());
        assert_eq!(s.edit.form.dates[0].value.year, Some(2002));
        assert_eq!(s.date_years, ["2002"]);
        // A category added to their list does not drop theirs.
        s.apply(
            Op::Text(Text::Categories, format!("{}, book club", s.categories)),
            Instant::now(),
        );
        assert_eq!(s.edit.form.categories, ["chess", "work", "book club"]);
    }

    #[test]
    fn removing_the_nickname_removes_only_the_one_shown_and_the_company_all_of_its_line() {
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u2\r\nFN:Bo Sample\r\nN:Sample;Bo;;;\r\nNICKNAME:Bobby,Bee\r\nORG:Example Co;Sales;East\r\nEND:VCARD\r\n";
        let mut s = Session::begin("b", &Card::parse(text), text, &NoPhotos);
        s.apply(Op::RemoveOpt(Opt::Nickname), Instant::now());
        assert_eq!(s.edit.form.nicknames, ["Bee"]);
        s.apply(Op::RemoveOpt(Opt::Company), Instant::now());
        assert_eq!(s.edit.form.organization.name, "");
        assert!(s.edit.form.organization.units.is_empty());
        assert!(!s.edit.card().bytes().windows(4).any(|w| w == b"ORG:"));
    }

    #[test]
    fn choosing_another_book_for_a_new_contact_says_where_it_was() {
        let mut s = Session::create("one");
        let now = Instant::now();
        assert_eq!(s.set_book("one", now), None);
        assert!(!s.timer.pending());
        assert_eq!(s.set_book("two", now), Some("one".to_string()));
        assert_eq!(s.book, "two");
        assert!(s.timer.pending());
        let mut old = Session::begin("a", &Card::parse(CARD), CARD, &NoPhotos);
        assert_eq!(old.set_book("b", now), None);
        assert_eq!(old.book, "a");
    }

    #[test]
    fn a_second_try_at_a_copy_sends_the_same_card_unless_the_form_changed() {
        let mut s = session();
        let text = |c: &Card, uid: &str| {
            String::from_utf8_lossy(c.bytes()).replace("UID:u1", &format!("UID:{uid}"))
        };
        assert_eq!(s.copy_for(None, text), None);
        let first = s.copy_for(Some("two".into()), text).unwrap();
        assert_eq!(first.book, "two");
        assert_ne!(first.uid, "u1");
        // The first book is offline by now and another one is ready.
        assert_eq!(s.copy_for(Some("three".into()), text), Some(first.clone()));
        assert_eq!(s.copy_for(None, text), Some(first.clone()));
        s.apply(Op::Text(Text::Given, "Anna".into()), now());
        let changed = s.copy_for(Some("three".into()), text).unwrap();
        assert_eq!(changed.book, "three");
        assert_ne!(changed.uid, first.uid);
    }
}
