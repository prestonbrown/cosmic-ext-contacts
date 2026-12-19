//! The editable form of a card: what a person changes, with no lines or bytes in it.
//!
//! A form is made from a card, changed by the interface, and given back to `apply` (write it into a card),
//! `merge` (combine it with a newer card) or `edit_missing` (check whether a card holds it). Repeated entries carry
//! the document line they were read from (`origin`), which is how an edit finds its line; new entries have none.

use crate::Card;
use crate::merge::match_items;
use crate::model::Photo;
use crate::model::{
    Address, Contact, Label, Labeled, NameParts, Organization, PartialDate, Related,
};

/// One repeated field: a phone, an email, an address, a link, a date or a related person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item<T> {
    /// The document line this entry was read from; None for an entry added in the form.
    pub origin: Option<usize>,
    pub value: T,
    pub label: Label,
    pub preferred: bool,
}

impl<T> Item<T> {
    pub fn new(value: T, label: Label) -> Item<T> {
        Item {
            origin: None,
            value,
            label,
            preferred: false,
        }
    }
}

/// What to do with the photo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PhotoEdit {
    #[default]
    Keep,
    Remove,
    /// New image data and its type, such as `image/jpeg`.
    Replace {
        bytes: Vec<u8>,
        mime: String,
    },
}

/// The repeated fields of a form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ListKind {
    Phones,
    Emails,
    Addresses,
    Urls,
    Dates,
    Related,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    pub name: NameParts,
    pub nicknames: Vec<String>,
    pub organization: Organization,
    pub title: String,
    pub role: String,
    pub phones: Vec<Item<String>>,
    pub emails: Vec<Item<String>>,
    pub addresses: Vec<Item<Address>>,
    pub urls: Vec<Item<String>>,
    pub birthday: Option<PartialDate>,
    pub dates: Vec<Item<PartialDate>>,
    pub related: Vec<Item<Related>>,
    pub notes: String,
    pub categories: Vec<String>,
    pub photo: PhotoEdit,
}

fn entries<T: Clone>(list: &[Labeled<T>], lines: &[usize]) -> Vec<Item<T>> {
    list.iter()
        .enumerate()
        .map(|(i, l)| Item {
            origin: lines.get(i).copied(),
            value: l.value.clone(),
            label: l.label.clone(),
            preferred: l.preferred,
        })
        .collect()
}

impl Form {
    pub fn from_card(card: &Card) -> Form {
        Form::from_contact(card.contact())
    }

    pub(crate) fn from_contact(c: &Contact) -> Form {
        Form {
            name: c.name.clone(),
            nicknames: c.nicknames.clone(),
            organization: c.organization.clone(),
            title: c.title.clone(),
            role: c.role.clone(),
            phones: entries(&c.phones, &c.lines.phones),
            emails: entries(&c.emails, &c.lines.emails),
            addresses: entries(&c.addresses, &c.lines.addresses),
            urls: entries(&c.urls, &c.lines.urls),
            birthday: c.birthday,
            dates: entries(&c.dates, &c.lines.dates),
            related: entries(&c.related, &c.lines.related),
            notes: c.notes.clone(),
            categories: c.categories.clone(),
            photo: PhotoEdit::Keep,
        }
    }
}

const PHONE_LABELS: [&str; 10] = [
    "mobile", "home", "work", "main", "home fax", "work fax", "fax", "pager", "iphone", "other",
];
const PLACE_LABELS: [&str; 3] = ["home", "work", "other"];
const DATE_LABELS: [&str; 2] = ["anniversary", "other"];
const RELATED_LABELS: [&str; 14] = [
    "spouse",
    "partner",
    "child",
    "parent",
    "mother",
    "father",
    "brother",
    "sister",
    "friend",
    "manager",
    "assistant",
    "relative",
    "domestic partner",
    "other",
];

/// The built-in labels a form offers for a field, besides Custom. Each is a `Label::known` name.
pub fn label_choices(kind: ListKind) -> &'static [&'static str] {
    match kind {
        ListKind::Phones => &PHONE_LABELS,
        ListKind::Emails | ListKind::Addresses | ListKind::Urls => &PLACE_LABELS,
        ListKind::Dates => &DATE_LABELS,
        ListKind::Related => &RELATED_LABELS,
    }
}

/// The TYPE words that write a built-in label on a line, or None when the label has no TYPE form and goes in an
/// `itemN.X-ABLabel` line instead.
pub(crate) fn type_words(kind: ListKind, label: &str) -> Option<&'static [&'static str]> {
    match kind {
        ListKind::Phones => Some(match label {
            "mobile" => &["CELL"],
            "home" => &["HOME"],
            "work" => &["WORK"],
            "main" => &["MAIN"],
            "home fax" => &["HOME", "FAX"],
            "work fax" => &["WORK", "FAX"],
            "fax" => &["FAX"],
            "pager" => &["PAGER"],
            "iphone" => &["IPHONE"],
            "other" => &["OTHER"],
            _ => return None,
        }),
        ListKind::Emails | ListKind::Addresses | ListKind::Urls => Some(match label {
            "home" => &["HOME"],
            "work" => &["WORK"],
            "other" => &["OTHER"],
            _ => return None,
        }),
        ListKind::Dates | ListKind::Related => None,
    }
}

/// Apple's spelling of a built-in label: `_$!<HomeFax>!$_`.
pub(crate) fn apple_builtin(label: &str) -> String {
    let words: String = label
        .split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect();
    format!("_$!<{words}>!$_")
}

/// Loose keys for pairing entries of two copies of a card: reordered, re-escaped or reformatted values get the same
/// key. A key says nothing about whether a value was edited; that is `Sameness`.
#[allow(clippy::ptr_arg)] // Used as `Fn(&String)` for a list of strings.
pub(crate) fn phone_key(v: &String) -> String {
    // Punctuation and spaces do not tell numbers apart; digits, letters and dialing characters do.
    let k: String = v
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '+' | '*' | '#' | ',' | ';'))
        .flat_map(char::to_lowercase)
        .collect();
    if k.is_empty() {
        v.trim().to_lowercase()
    } else {
        k
    }
}

#[allow(clippy::ptr_arg)] // Used as `Fn(&String)` for a list of strings.
pub(crate) fn email_key(v: &String) -> String {
    v.trim().to_lowercase()
}

#[allow(clippy::ptr_arg)] // Used as `Fn(&String)` for a list of strings.
pub(crate) fn url_key(v: &String) -> String {
    let t = v.trim().replace("\\:", ":");
    match t.find("://") {
        Some(i) => format!("{}{}", t[..i].to_lowercase(), &t[i..]),
        None => t,
    }
}

pub(crate) fn address_key(a: &Address) -> String {
    a.parts_for_key()
}

pub(crate) fn date_key(d: &PartialDate) -> String {
    d.to_string()
}

pub(crate) fn related_key(r: &Related) -> String {
    match &r.reference {
        Some(u) => u.trim().to_lowercase(),
        None => r.name.trim().to_string(),
    }
}

/// Gives the entries of an edited card the origins of the original's entries they came from. A strict match
/// (same key and label) settles most; `apply` writes edits in place, so what is left over is paired by order: first
/// within a label, then across labels, each only when both sides have the same number left, because anything else
/// could be a deletion and an addition as well as an edit.
fn rebase<T>(onto: &[Item<T>], mut list: Vec<Item<T>>, key: &dyn Fn(&T) -> String) -> Vec<Item<T>> {
    let o2l = match_items(onto, &list, key);
    let mut origins: Vec<Option<usize>> = vec![None; list.len()];
    let mut taken = vec![false; list.len()];
    for (i, j) in o2l.iter().enumerate() {
        if let Some(j) = j {
            origins[*j] = onto[i].origin;
            taken[*j] = true;
        }
    }
    let mut left_o: Vec<usize> = (0..onto.len()).filter(|i| o2l[*i].is_none()).collect();
    let mut left_l: Vec<usize> = (0..list.len()).filter(|j| !taken[*j]).collect();
    let mut labels: Vec<Label> = Vec::new();
    for i in &left_o {
        if !labels.contains(&onto[*i].label) {
            labels.push(onto[*i].label.clone());
        }
    }
    for lab in &labels {
        let os: Vec<usize> = left_o
            .iter()
            .copied()
            .filter(|i| onto[*i].label == *lab)
            .collect();
        let ls: Vec<usize> = left_l
            .iter()
            .copied()
            .filter(|j| list[*j].label == *lab)
            .collect();
        if os.len() == ls.len() {
            for (i, j) in os.iter().zip(&ls) {
                origins[*j] = onto[*i].origin;
            }
            left_o.retain(|x| !os.contains(x));
            left_l.retain(|x| !ls.contains(x));
        }
    }
    if left_o.len() == left_l.len() {
        for (i, j) in left_o.iter().zip(&left_l) {
            origins[*j] = onto[*i].origin;
        }
    }
    for (item, o) in list.iter_mut().zip(origins) {
        item.origin = o;
    }
    list
}

/// What turns `original`'s picture into `edited`'s. Embedded data in `edited` is a change unless `original` holds
/// the same data; a link in `edited` is never one, because only data can be written.
pub(crate) fn photo_edit(original: &Card, edited: &Card) -> PhotoEdit {
    match &edited.contact().photo {
        None if original.contact().photo.is_none() => PhotoEdit::Keep,
        None => PhotoEdit::Remove,
        Some(Photo::Embedded { mime, .. }) => match edited.photo_bytes() {
            None => PhotoEdit::Keep,
            Some(bytes) => {
                let unchanged = matches!(original.contact().photo, Some(Photo::Embedded { .. }))
                    && original.photo_bytes().as_deref() == Some(bytes.as_slice());
                if unchanged {
                    PhotoEdit::Keep
                } else {
                    PhotoEdit::Replace {
                        bytes,
                        mime: mime.clone().unwrap_or_else(|| "image/jpeg".into()),
                    }
                }
            }
        },
        Some(Photo::Location(_)) => PhotoEdit::Keep,
    }
}

impl Form {
    /// Reopens an edit from its two cards, as a draft holds them: the form that turns `original` into `edited`. Its
    /// entries carry `original`'s line numbers, so it merges against `original` exactly like the live form did. This
    /// is the only way to rebuild a form from a draft; `Form::from_card(edited)` carries the wrong line numbers and
    /// no photo change.
    pub fn from_draft(original: &Card, edited: &Card) -> Form {
        let o = Form::from_card(original);
        let mut f = Form::from_card(edited);
        f.phones = rebase(&o.phones, f.phones, &phone_key);
        f.emails = rebase(&o.emails, f.emails, &email_key);
        f.addresses = rebase(&o.addresses, f.addresses, &address_key);
        f.urls = rebase(&o.urls, f.urls, &url_key);
        f.dates = rebase(&o.dates, f.dates, &date_key);
        f.related = rebase(&o.related, f.related, &related_key);
        f.photo = photo_edit(original, edited);
        f
    }
}
