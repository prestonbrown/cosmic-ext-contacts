//! Whether a card holds an edit, judged by meaning: reordered parameters, other escaping, a photo turned into a
//! link and `X-EVOLUTION-*` lines coming and going do not matter; a value that is not there does.

use crate::Card;
use crate::fold;
use crate::form::{
    Form, Item, ListKind, address_key, date_key, email_key, phone_key, related_key, url_key,
};
use crate::merge::{Field, Part, normalized, photo_same};
use crate::model::Photo;

/// The fields of `edited` (changed from `original`) that `current` does not hold. Empty means the edit is there.
/// For a repeated entry, `Field::Entry::base` is the line of the entry in `edited`.
pub fn edit_missing(original: &Card, edited: &Card, current: &Card) -> Vec<Field> {
    let (o, e, c) = (
        normalized(Form::from_card(original)),
        normalized(Form::from_card(edited)),
        normalized(Form::from_card(current)),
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
        let has = |l: &[String], s: &String| l.iter().any(|x| fold(x) == fold(s));
        let lost_add = el.iter().any(|s| !has(ol, s) && !has(cl, s));
        let lost_remove = ol.iter().any(|s| !has(el, s) && has(cl, s));
        if lost_add || lost_remove {
            missing.push(field);
        }
    }
    if !photo_held(original, edited, current) {
        missing.push(Field::Photo);
    }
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
pub fn edit_present(original: &Card, edited: &Card, current: &Card) -> bool {
    edit_missing(original, edited, current).is_empty()
}

fn chk<T: PartialEq>(missing: &mut Vec<Field>, f: Field, o: &T, e: &T, c: &T) {
    if o != e && e != c {
        missing.push(f);
    }
}

fn photo_held(original: &Card, edited: &Card, current: &Card) -> bool {
    if photo_same(original, edited) {
        return true;
    }
    match (&edited.contact().photo, &current.contact().photo) {
        (None, None) => true,
        (None, Some(_)) | (Some(_), None) => false,
        (Some(Photo::Embedded { .. }), Some(Photo::Embedded { .. })) => {
            edited.photo_bytes() == current.photo_bytes()
        }
        (Some(_), Some(_)) => true,
    }
}

fn list_missing<T>(
    out: &mut Vec<Field>,
    list: ListKind,
    o: &[Item<T>],
    e: &[Item<T>],
    c: &[Item<T>],
    key: &dyn Fn(&T) -> String,
) {
    let keys = |l: &[Item<T>]| -> Vec<(String, String)> {
        l.iter()
            .map(|i| (key(&i.value), i.label.name.to_lowercase()))
            .collect()
    };
    let (ok, ek, ck) = (keys(o), keys(e), keys(c));
    let count = |l: &[(String, String)], k: &(String, String)| l.iter().filter(|x| *x == k).count();
    let mut seen: Vec<&(String, String)> = Vec::new();
    for k in ok.iter().chain(ek.iter()) {
        if seen.contains(&k) {
            continue;
        }
        seen.push(k);
        if count(&ok, k) != count(&ek, k) && count(&ck, k) != count(&ek, k) {
            let line = e
                .iter()
                .zip(&ek)
                .find(|(_, x)| *x == k)
                .and_then(|(i, _)| i.origin)
                .unwrap_or(usize::MAX);
            out.push(Field::Entry {
                list,
                base: line,
                part: Part::Whole,
            });
        }
    }
}
