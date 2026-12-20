//! Whether a card holds an edit, judged by meaning where EDS is known to rewrite and exactly everywhere else.
//!
//! A phone number may come back with other punctuation, a photo as a link to a file, and `X-EVOLUTION-*` lines may
//! come and go: those do not matter. A value that is not there does, and so does a value that cannot be told from
//! the old one (`Sameness::Unknown`): it counts as missing, so the draft stays.

use crate::Card;
use crate::form::{
    Form, Item, ListKind, address_key, date_key, email_key, phone_key, related_key, url_key,
};
use crate::form::{PhotoEdit, photo_edit};
use crate::merge::{Field, Part, normalized};
use crate::photo::{NoPhotos, PhotoReader, Picture};
use crate::sameness::Sameness;

/// The fields of `edited` (changed from `original`) that `current` does not hold. Empty means the edit is there.
/// For a repeated entry, `Field::Entry::base` is the line of the entry in `edited`.
/// Pictures behind `file:` links count as unknown (`Field::PhotoUnknown`); see `edit_missing_with`.
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
pub fn edit_missing(original: &Card, edited: &Card, current: &Card) -> Vec<Field> {
    edit_missing_with(original, edited, current, &NoPhotos)
}

/// Like `edit_missing`, reading the picture behind a `file:` link of `current` through `reader`. A picture change is
/// held when the bytes behind `current`'s picture are the edited ones. `Field::PhotoUnknown` stands for a picture
/// that cannot be read: it is neither held nor lost, and the app should say it cannot confirm the photo. `original`
/// and `edited` are the cards of the edit; `current` must be a card read back after the save.
pub fn edit_missing_with(
    original: &Card,
    edited: &Card,
    current: &Card,
    reader: &dyn PhotoReader,
) -> Vec<Field> {
    let (o, e, c) = (
        normalized(Form::from_card_impl(original)),
        normalized(Form::from_card_impl(edited)),
        normalized(Form::from_card_impl(current)),
    );
    let mut missing = Vec::new();
    chk(
        &mut missing,
        Field::Prefix,
        &o.name.prefix,
        &e.name.prefix,
        &c.name.prefix,
    );
    chk(
        &mut missing,
        Field::Given,
        &o.name.given,
        &e.name.given,
        &c.name.given,
    );
    chk(
        &mut missing,
        Field::Additional,
        &o.name.additional,
        &e.name.additional,
        &c.name.additional,
    );
    chk(
        &mut missing,
        Field::Family,
        &o.name.family,
        &e.name.family,
        &c.name.family,
    );
    chk(
        &mut missing,
        Field::Suffix,
        &o.name.suffix,
        &e.name.suffix,
        &c.name.suffix,
    );
    chk(
        &mut missing,
        Field::Organization,
        &o.organization.name,
        &e.organization.name,
        &c.organization.name,
    );
    chk(
        &mut missing,
        Field::Units,
        &o.organization.units,
        &e.organization.units,
        &c.organization.units,
    );
    chk(&mut missing, Field::Title, &o.title, &e.title, &c.title);
    chk(&mut missing, Field::Role, &o.role, &e.role, &c.role);
    chk(&mut missing, Field::Notes, &o.notes, &e.notes, &c.notes);
    chk(
        &mut missing,
        Field::Birthday,
        &o.birthday,
        &e.birthday,
        &c.birthday,
    );
    for (field, ol, el, cl) in [
        (Field::Nicknames, &o.nicknames, &e.nicknames, &c.nicknames),
        (
            Field::Categories,
            &o.categories,
            &e.categories,
            &c.categories,
        ),
    ] {
        let lost_add = el.iter().any(|s| !ol.contains(s) && !cl.contains(s));
        let lost_remove = ol.iter().any(|s| !el.contains(s) && cl.contains(s));
        if lost_add || lost_remove {
            missing.push(field);
        }
    }
    missing.extend(photo_missing(original, edited, current, reader));
    list_missing(
        &mut missing,
        ListKind::Phones,
        &o.phones,
        &e.phones,
        &c.phones,
        &phone_key,
    );
    list_missing(
        &mut missing,
        ListKind::Emails,
        &o.emails,
        &e.emails,
        &c.emails,
        &email_key,
    );
    list_missing(
        &mut missing,
        ListKind::Addresses,
        &o.addresses,
        &e.addresses,
        &c.addresses,
        &address_key,
    );
    list_missing(
        &mut missing,
        ListKind::Urls,
        &o.urls,
        &e.urls,
        &c.urls,
        &url_key,
    );
    list_missing(
        &mut missing,
        ListKind::Dates,
        &o.dates,
        &e.dates,
        &c.dates,
        &date_key,
    );
    list_missing(
        &mut missing,
        ListKind::Related,
        &o.related,
        &e.related,
        &c.related,
        &related_key,
    );
    missing
}

/// True when `current` holds everything `edited` changed from `original`.
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
pub fn edit_present(original: &Card, edited: &Card, current: &Card) -> bool {
    edit_missing(original, edited, current).is_empty()
}

/// `edit_present` with a photo reader.
#[cfg_attr(not(feature = "raw"), allow(dead_code))]
pub fn edit_present_with(
    original: &Card,
    edited: &Card,
    current: &Card,
    reader: &dyn PhotoReader,
) -> bool {
    edit_missing_with(original, edited, current, reader).is_empty()
}

fn chk<T: PartialEq>(missing: &mut Vec<Field>, f: Field, o: &T, e: &T, c: &T) {
    if o != e && e != c {
        missing.push(f);
    }
}

/// The picture field when `current` does not hold the picture change from `original` to `edited`.
fn photo_missing(
    original: &Card,
    edited: &Card,
    current: &Card,
    reader: &dyn PhotoReader,
) -> Option<Field> {
    let wanted = match photo_edit(original, edited) {
        PhotoEdit::Keep => return None,
        PhotoEdit::Remove => Picture::Absent,
        PhotoEdit::Replace { bytes, .. } => Picture::of_bytes(&bytes),
    };
    match wanted.cmp(&Picture::of(current, reader)) {
        Sameness::Same => None,
        Sameness::Different => Some(Field::Photo),
        Sameness::Unknown => Some(Field::PhotoUnknown),
    }
}

fn list_missing<T: Clone + PartialEq>(
    out: &mut Vec<Field>,
    list: ListKind,
    o: &[Item<T>],
    e: &[Item<T>],
    c: &[Item<T>],
    key: &dyn Fn(&T) -> String,
) {
    let exact = |a: &Item<T>, b: &Item<T>| {
        a.value == b.value && a.label == b.label && a.preferred == b.preferred
    };
    let loose = |a: &Item<T>, b: &Item<T>| key(&a.value) == key(&b.value) && a.label == b.label;
    let loose_pref = |a: &Item<T>, b: &Item<T>| loose(a, b) && a.preferred == b.preferred;
    let diff = |x: &[Item<T>], y: &[Item<T>]| -> Vec<Item<T>> {
        let mut rest: Vec<&Item<T>> = y.iter().collect();
        x.iter()
            .filter(|i| match rest.iter().position(|r| exact(i, r)) {
                Some(p) => {
                    rest.remove(p);
                    false
                }
                None => true,
            })
            .cloned()
            .collect()
    };
    let adds = diff(e, o);
    let removes = diff(o, e);
    let mut cur: Vec<&Item<T>> = c.iter().collect();
    // Entries the edit left alone use up their own copies first, so a duplicate counts as a second entry.
    for k in diff(e, &adds) {
        if let Some(p) = cur.iter().position(|x| exact(&k, x)) {
            cur.remove(p);
        }
    }
    let mut pending: Vec<&Item<T>> = Vec::new();
    for a in &adds {
        match cur.iter().position(|x| exact(a, x)) {
            Some(p) => {
                cur.remove(p);
            }
            None => pending.push(a),
        }
    }
    let mut report = |i: &Item<T>| {
        out.push(Field::Entry {
            list,
            base: i.origin.unwrap_or(usize::MAX),
            part: Part::Whole,
        });
    };
    for a in pending {
        // A loose match is accepted only when the edit changed more than punctuation; otherwise the card cannot
        // show whether the edit or the old value is what it holds.
        let formatting_only = removes.iter().any(|r| loose_pref(r, a));
        match cur.iter().position(|x| loose_pref(a, x)) {
            Some(p) if !formatting_only => {
                cur.remove(p);
            }
            _ => report(a),
        }
    }
    for r in &removes {
        if cur.iter().any(|x| key(&r.value) == key(&x.value)) {
            report(r);
        }
    }
}
