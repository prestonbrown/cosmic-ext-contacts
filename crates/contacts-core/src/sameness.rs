//! One rule for "is this the same value": same, different, or unknown.
//!
//! EDS rewrites cards on the way to a server, so a value can come back in another form. Where two values are equal
//! only after loosening (a key that ignores punctuation)
//! the answer is Unknown. Unknown never means "the edit is there" and never means "nobody edited it": callers
//! treat it as a difference that needs a person, or as a missing edit. Loose keys only pair entries; whether
//! something was edited is decided by exact equality.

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
