//! Undo data: the edit that reverts a saved edit, kept as a merge so it cannot overwrite a later change.

use crate::Card;
use crate::form::{
    Form, Item, PhotoEdit, address_key, date_key, email_key, phone_key, related_key, url_key,
};
use crate::merge::{Merged, match_items, merge, photo_same};
use crate::model::Photo;

/// How to take back an edit made between two versions of a card.
#[derive(Clone, Debug)]
pub struct Undo {
    base: Card,
    mine: Form,
}

fn rebase<T>(after: &[Item<T>], before: Vec<Item<T>>, key: &dyn Fn(&T) -> String) -> Vec<Item<T>> {
    let a2b = match_items(after, &before, key);
    let mut origins: Vec<Option<usize>> = vec![None; before.len()];
    for (i, j) in a2b.iter().enumerate() {
        if let Some(j) = j {
            origins[*j] = after[i].origin;
        }
    }
    before
        .into_iter()
        .zip(origins)
        .map(|(mut item, o)| {
            item.origin = o;
            item
        })
        .collect()
}

impl Undo {
    /// `before` is the card the edit started from, `after` the card it saved.
    pub fn new(before: &Card, after: &Card) -> Undo {
        let a = Form::from_card(after);
        let mut f = Form::from_card(before);
        f.phones = rebase(&a.phones, f.phones, &phone_key);
        f.emails = rebase(&a.emails, f.emails, &email_key);
        f.addresses = rebase(&a.addresses, f.addresses, &address_key);
        f.urls = rebase(&a.urls, f.urls, &url_key);
        f.dates = rebase(&a.dates, f.dates, &date_key);
        f.related = rebase(&a.related, f.related, &related_key);
        f.photo = if photo_same(before, after) {
            PhotoEdit::Keep
        } else {
            match (&before.contact().photo, before.photo_bytes()) {
                (None, _) => PhotoEdit::Remove,
                (Some(Photo::Embedded { mime, .. }), Some(bytes)) => PhotoEdit::Replace {
                    bytes,
                    mime: mime.clone().unwrap_or_else(|| "image/jpeg".into()),
                },
                _ => PhotoEdit::Keep,
            }
        };
        Undo {
            base: after.clone(),
            mine: f,
        }
    }

    /// The revert as a merge against the card as it is now. Fields the edit did not touch are not in it.
    pub fn against(&self, current: &Card) -> Merged {
        merge(&self.base, &self.mine, current)
    }
}
