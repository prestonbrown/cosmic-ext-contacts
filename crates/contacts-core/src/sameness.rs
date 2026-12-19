//! One rule for "is this the same value": same, different, or unknown.
//!
//! EDS rewrites cards on the way to a server, so a value can come back in another form. Where two values are equal
//! only after loosening (a key that ignores punctuation, a photo that is a link in one card and data in the other)
//! the answer is Unknown. Unknown never means "the edit is there" and never means "nobody edited it": callers
//! treat it as a difference that needs a person, or as a missing edit. Loose keys only pair entries; whether
//! something was edited is decided by exact equality.

use crate::Card;
use crate::model::Photo;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sameness {
    Same,
    Different,
    Unknown,
}

/// Exactly equal is Same; equal only by `key` is Unknown; anything else is Different.
pub(crate) fn value_cmp<T: PartialEq>(a: &T, b: &T, key: &dyn Fn(&T) -> String) -> Sameness {
    if a == b {
        Sameness::Same
    } else if key(a) == key(b) {
        Sameness::Unknown
    } else {
        Sameness::Different
    }
}

fn is_file_link(l: &str) -> bool {
    l.trim()
        .get(..5)
        .is_some_and(|h| h.eq_ignore_ascii_case("file:"))
}

/// Compares the pictures of two cards. A `file:` link may stand for embedded data (EDS stores pictures in files),
/// so a link against data is Unknown; a web link against data is Different.
pub(crate) fn photo_cmp(a: &Card, b: &Card) -> Sameness {
    match (&a.contact().photo, &b.contact().photo) {
        (None, None) => Sameness::Same,
        (Some(Photo::Embedded { .. }), Some(Photo::Embedded { .. })) => {
            if a.photo_bytes() == b.photo_bytes() {
                Sameness::Same
            } else {
                Sameness::Different
            }
        }
        (Some(Photo::Location(x)), Some(Photo::Location(y))) => {
            if x.trim() == y.trim() {
                Sameness::Same
            } else {
                Sameness::Different
            }
        }
        (Some(Photo::Embedded { .. }), Some(Photo::Location(l)))
        | (Some(Photo::Location(l)), Some(Photo::Embedded { .. })) => {
            if is_file_link(l) {
                Sameness::Unknown
            } else {
                Sameness::Different
            }
        }
        _ => Sameness::Different,
    }
}
