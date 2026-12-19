//! Undo data: the edit that reverts a saved edit, kept as a merge so it cannot overwrite a later change.

use crate::Card;
use crate::form::Form;
use crate::merge::{Merged, merge_with};
use crate::photo::{NoPhotos, PhotoReader, Picture, Pictures};

/// How to take back an edit made between two versions of a card.
#[derive(Clone, Debug)]
pub struct Undo {
    base: Card,
    base_picture: Picture,
    mine: Form,
}

impl Undo {
    /// `before` is the card the edit started from, `after` the card it saved. A picture comes back only when
    /// `before` held its data. Pictures behind links are unknown; see `Undo::with_reader`.
    pub fn new(before: &Card, after: &Card) -> Undo {
        Undo::with_reader(before, after, &NoPhotos)
    }

    /// Like `new`, reading the picture behind a `file:` link of `after` now, while the file still holds it.
    /// `after` should be the card as read back after the save.
    pub fn with_reader(before: &Card, after: &Card, reader: &dyn PhotoReader) -> Undo {
        Undo {
            base: after.clone(),
            base_picture: Picture::of(after, reader),
            mine: Form::from_draft(after, before),
        }
    }

    /// The revert as a merge against the card as it is now. Fields the edit did not touch are not in it.
    pub fn against(&self, current: &Card) -> Merged {
        self.against_with(current, &NoPhotos)
    }

    /// `against`, reading the picture behind a `file:` link of `current` through `reader`.
    pub fn against_with(&self, current: &Card, reader: &dyn PhotoReader) -> Merged {
        merge_with(
            &self.base,
            &self.mine,
            current,
            &Pictures {
                reader,
                base: Some(&self.base_picture),
            },
        )
    }
}
