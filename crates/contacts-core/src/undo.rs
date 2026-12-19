//! Undo data: the edit that reverts a saved edit, kept as a merge so it cannot overwrite a later change.

use crate::Card;
use crate::form::Form;
use crate::merge::{Merged, merge};

/// How to take back an edit made between two versions of a card.
#[derive(Clone, Debug)]
pub struct Undo {
    base: Card,
    mine: Form,
}

impl Undo {
    /// `before` is the card the edit started from, `after` the card it saved. A picture comes back only when
    /// `before` held its data.
    pub fn new(before: &Card, after: &Card) -> Undo {
        Undo {
            base: after.clone(),
            mine: Form::from_draft(after, before),
        }
    }

    /// The revert as a merge against the card as it is now. Fields the edit did not touch are not in it.
    pub fn against(&self, current: &Card) -> Merged {
        merge(&self.base, &self.mine, current)
    }
}
