//! All the cards of all books, kept sorted and searchable. Plain data, no threads.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::Card;
use crate::collate::{Heading, NameClass, collation, fold};
use crate::model::{Contact, Kind, NameSource};
pub use crate::search::MatchField;
use crate::search::{Index, Query};

/// A contact is named by its address book and its UID there. A UID alone can repeat across books.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContactId {
    pub book: String,
    pub uid: String,
}

impl ContactId {
    pub fn new(book: &str, uid: &str) -> ContactId {
        ContactId {
            book: book.to_string(),
            uid: uid.to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortOrder {
    /// Given name first.
    #[default]
    First,
    /// Family name first.
    Last,
}

impl SortOrder {
    fn slot(self) -> usize {
        match self {
            SortOrder::First => 0,
            SortOrder::Last => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    All,
    Book(&'a str),
    /// A category name, compared without case or accents.
    Group(&'a str),
}

/// Added, changed and removed cards from one book, as the vCard text EDS sends.
#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub put: Vec<(ContactId, String)>,
    pub remove: Vec<ContactId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    /// Cards whose reading panicked; they are left out and the old version, if any, stays.
    pub skipped: usize,
}

pub struct Entry {
    id: ContactId,
    card: Card,
    keys: [Box<str>; 2],
    /// The display name folded: what `Directory::only_named` looks up.
    name_key: Box<str>,
    headings: [Heading; 2],
    index: Index,
}

impl Entry {
    pub fn id(&self) -> &ContactId {
        &self.id
    }
    pub fn card(&self) -> &Card {
        &self.card
    }
    pub fn contact(&self) -> &Contact {
        self.card.contact()
    }
}

#[derive(Clone, Copy)]
pub enum Row<'a> {
    Heading(Heading),
    Contact(&'a Entry),
}

pub struct Hit<'a> {
    pub entry: &'a Entry,
    pub score: u32,
    pub field: MatchField,
}

#[derive(Default)]
pub struct Directory {
    slots: Vec<Option<Entry>>,
    free: Vec<usize>,
    by_id: HashMap<ContactId, usize>,
    order: [BTreeMap<Box<str>, usize>; 2],
    /// Slots by folded display name.
    by_name: HashMap<Box<str>, Vec<usize>>,
    sort: SortOrder,
}

/// The texts a card sorts by: first-name order and last-name order, each as primary and secondary text.
struct SortTexts {
    first: (String, String),
    last: (String, String),
    class: NameClass,
}

fn split_display(text: &str) -> (String, String) {
    if let Some((family, given)) = text.split_once(',') {
        return (given.trim().to_string(), family.trim().to_string());
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.len() {
        0 => (String::new(), String::new()),
        1 => (words[0].to_string(), String::new()),
        n => (words[..n - 1].join(" "), words[n - 1].to_string()),
    }
}

fn sort_texts(c: &Contact) -> SortTexts {
    let (mut given, mut family) = (
        [&c.name.given, &c.name.additional]
            .iter()
            .filter(|s| !s.is_empty())
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        c.name.family.clone(),
    );
    let mut class = NameClass::Real;
    if c.kind == Kind::Company {
        given = c.display_name.clone();
        family.clear();
    } else if given.is_empty() && family.is_empty() {
        match c.name_source {
            NameSource::Name => (given, family) = split_display(&c.display_name),
            NameSource::Company => given = c.display_name.clone(),
            NameSource::Nickname => given = c.display_name.clone(),
            NameSource::Unnamed => {
                given = c.display_name.clone();
                class = NameClass::Empty;
            }
            _ => {
                given = c.display_name.clone();
                class = NameClass::Stand;
            }
        }
    }
    let first = if given.is_empty() {
        (family.clone(), String::new())
    } else {
        (given.clone(), family.clone())
    };
    let last = if family.is_empty() {
        (given, String::new())
    } else {
        (family, given)
    };
    SortTexts { first, last, class }
}

fn sort_key(texts: &(String, String), class: NameClass, id: &ContactId) -> (Box<str>, Heading) {
    let (primary, heading) = collation(&texts.0, class);
    let (secondary, _) = collation(&texts.1, NameClass::Real);
    let mut key = primary;
    key.push('\u{1f}');
    key.push_str(secondary.get(1..).unwrap_or(""));
    key.push('\u{0}');
    key.push_str(&id.uid);
    key.push('\u{0}');
    key.push_str(&id.book);
    (key.into_boxed_str(), heading)
}

impl Directory {
    pub fn new() -> Directory {
        Directory::default()
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn sort_order(&self) -> SortOrder {
        self.sort
    }

    /// Both orders are kept up to date, so switching costs nothing.
    pub fn set_sort_order(&mut self, order: SortOrder) {
        self.sort = order;
    }

    pub fn get(&self, id: &ContactId) -> Option<&Entry> {
        self.by_id.get(id).and_then(|&s| self.slots[s].as_ref())
    }

    /// Adds or replaces one card. Only this card's place in the order changes.
    pub fn put(&mut self, id: ContactId, card: Card) -> bool {
        let texts = sort_texts(card.contact());
        let (k0, h0) = sort_key(&texts.first, texts.class, &id);
        let (k1, h1) = sort_key(&texts.last, texts.class, &id);
        let entry = Entry {
            name_key: fold(&card.contact().display_name).into_boxed_str(),
            index: Index::build(card.contact()),
            card,
            keys: [k0.clone(), k1.clone()],
            headings: [h0, h1],
            id: id.clone(),
        };
        match self.by_id.get(&id).copied() {
            Some(slot) => {
                if let Some(old) = self.slots[slot].take() {
                    for o in 0..2 {
                        self.order[o].remove(&old.keys[o]);
                    }
                    self.unname(&old.name_key, slot);
                }
                self.order[0].insert(k0, slot);
                self.order[1].insert(k1, slot);
                self.by_name
                    .entry(entry.name_key.clone())
                    .or_default()
                    .push(slot);
                self.slots[slot] = Some(entry);
                false
            }
            None => {
                let slot = match self.free.pop() {
                    Some(s) => s,
                    None => {
                        self.slots.push(None);
                        self.slots.len() - 1
                    }
                };
                self.order[0].insert(k0, slot);
                self.order[1].insert(k1, slot);
                self.by_name
                    .entry(entry.name_key.clone())
                    .or_default()
                    .push(slot);
                self.slots[slot] = Some(entry);
                self.by_id.insert(id, slot);
                true
            }
        }
    }

    pub fn remove(&mut self, id: &ContactId) -> bool {
        let Some(slot) = self.by_id.remove(id) else {
            return false;
        };
        if let Some(old) = self.slots[slot].take() {
            for o in 0..2 {
                self.order[o].remove(&old.keys[o]);
            }
            self.unname(&old.name_key, slot);
        }
        self.free.push(slot);
        true
    }

    fn unname(&mut self, key: &str, slot: usize) {
        if let Some(slots) = self.by_name.get_mut(key) {
            slots.retain(|&s| s != slot);
            if slots.is_empty() {
                self.by_name.remove(key);
            }
        }
    }

    /// The one contact whose display name is `name`, compared without case or accents; none when no contact or
    /// several have it.
    pub fn only_named(&self, name: &str) -> Option<&Entry> {
        match self.by_name.get(fold(name.trim()).as_str())?.as_slice() {
            [slot] => self.slots[*slot].as_ref(),
            _ => None,
        }
    }

    /// Drops every card of a book.
    pub fn remove_book(&mut self, book: &str) -> usize {
        let ids: Vec<ContactId> = self
            .by_id
            .keys()
            .filter(|i| i.book == book)
            .cloned()
            .collect();
        for id in &ids {
            self.remove(id);
        }
        ids.len()
    }

    pub fn apply(&mut self, batch: Batch) -> Applied {
        self.apply_with(batch, Card::parse)
    }

    /// `apply` with the reader named. A card whose reading panics is counted in `skipped` and the batch goes on;
    /// the panic happens before the directory changes, so it stays consistent.
    fn apply_with(&mut self, batch: Batch, parse: impl Fn(&str) -> Card) -> Applied {
        let mut done = Applied::default();
        for (id, text) in batch.put {
            let put = catch_unwind(AssertUnwindSafe(|| self.put(id, parse(&text))));
            match put {
                Ok(true) => done.added += 1,
                Ok(false) => done.changed += 1,
                Err(_) => done.skipped += 1,
            }
        }
        for id in batch.remove {
            if self.remove(&id) {
                done.removed += 1;
            }
        }
        done
    }

    fn in_scope(entry: &Entry, scope: Scope<'_>, group: Option<&str>) -> bool {
        match scope {
            Scope::All => true,
            Scope::Book(b) => entry.id.book == b,
            Scope::Group(_) => {
                group.is_some_and(|g| entry.contact().categories.iter().any(|c| fold(c) == g))
            }
        }
    }

    /// The sorted rows of a scope with a heading before each new letter.
    pub fn rows(&self, scope: Scope<'_>) -> Vec<Row<'_>> {
        let o = self.sort.slot();
        let group = match scope {
            Scope::Group(g) => Some(fold(g)),
            _ => None,
        };
        let mut rows = Vec::with_capacity(self.len() + 32);
        let mut last: Option<Heading> = None;
        for &slot in self.order[o].values() {
            let Some(e) = self.slots[slot].as_ref() else {
                continue;
            };
            if !Self::in_scope(e, scope, group.as_deref()) {
                continue;
            }
            if last != Some(e.headings[o]) {
                last = Some(e.headings[o]);
                rows.push(Row::Heading(e.headings[o]));
            }
            rows.push(Row::Contact(e));
        }
        rows
    }

    /// Ranked hits for a query, best first; equal scores keep the list order. Empty for a blank query.
    pub fn search(&self, query: &str, scope: Scope<'_>) -> Vec<Hit<'_>> {
        let Some(q) = Query::new(query) else {
            return Vec::new();
        };
        let group = match scope {
            Scope::Group(g) => Some(fold(g)),
            _ => None,
        };
        let o = self.sort.slot();
        let mut hits = Vec::new();
        for e in self.slots.iter().flatten() {
            if !Self::in_scope(e, scope, group.as_deref()) {
                continue;
            }
            if let Some((score, field)) = q.score(&e.index) {
                hits.push(Hit {
                    entry: e,
                    score,
                    field,
                });
            }
        }
        hits.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| a.entry.keys[o].cmp(&b.entry.keys[o]))
        });
        hits
    }

    /// Category names with their card counts, sorted by name; one spelling per folded name.
    pub fn groups(&self) -> Vec<(String, usize)> {
        let mut map: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for e in self.slots.iter().flatten() {
            for c in &e.contact().categories {
                map.entry(fold(c)).or_insert_with(|| (c.clone(), 0)).1 += 1;
            }
        }
        map.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(id: &str, text: &str) -> (ContactId, String) {
        (
            ContactId::new("b", id),
            format!("BEGIN:VCARD\r\nFN:{text}\r\nEND:VCARD\r\n"),
        )
    }

    #[test]
    fn only_named_finds_a_unique_folded_display_name() {
        let mut d = Directory::new();
        d.apply(Batch {
            put: vec![
                put("a", "Jos\u{e9} Test"),
                put("b", "Ann Test"),
                put("c", "ann test"),
                put("d", "Cy Test"),
            ],
            remove: vec![],
        });
        fn found(d: &Directory, n: &str) -> Option<String> {
            d.only_named(n).map(|e| e.id().uid.clone())
        }
        assert_eq!(found(&d, "  JOSE test "), Some("a".into()));
        assert_eq!(found(&d, "Ann Test"), None, "two contacts have it");
        assert_eq!(found(&d, "Nobody"), None);
        assert_eq!(found(&d, ""), None);
        // Removing one of two makes the other unique; renaming and removing leave no stale names.
        d.remove(&ContactId::new("b", "c"));
        assert_eq!(found(&d, "Ann Test"), Some("b".into()));
        d.apply(Batch {
            put: vec![put("d", "Dee Test")],
            remove: vec![ContactId::new("b", "a")],
        });
        assert_eq!(found(&d, "Cy Test"), None);
        assert_eq!(found(&d, "Dee Test"), Some("d".into()));
        assert_eq!(found(&d, "Jose Test"), None);
    }

    #[test]
    fn a_card_whose_reading_panics_is_skipped_and_counted() {
        let mut d = Directory::new();
        d.apply(Batch {
            put: vec![put("old", "Old Name")],
            remove: vec![],
        });
        let done = d.apply_with(
            Batch {
                put: vec![
                    put("a", "Ann Test"),
                    put("old", "BOOM"),
                    put("boom", "BOOM"),
                    put("c", "Cy Test"),
                ],
                remove: vec![],
            },
            |text| {
                assert!(!text.contains("BOOM"), "reader failed");
                Card::parse(text)
            },
        );
        assert_eq!((done.added, done.changed, done.skipped), (2, 0, 2));
        assert_eq!(d.len(), 3);
        assert!(d.get(&ContactId::new("b", "boom")).is_none());
        assert_eq!(
            d.get(&ContactId::new("b", "old"))
                .unwrap()
                .contact()
                .display_name,
            "Old Name"
        );
    }
}
