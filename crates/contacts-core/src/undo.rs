//! Undo data: the edit that reverts a saved edit, kept as a merge so it cannot overwrite a later change.

use crate::Card;
use crate::form::{Form, PhotoEdit};
use crate::merge::{Clash, Field, Merged, merge_with};
use crate::photo::{PhotoReader, Picture, Pictures};

/// How to take back an edit made between two versions of a card.
#[derive(Clone, Debug)]
pub struct Undo {
    base: Card,
    base_picture: Picture,
    mine: Form,
    /// The edit changed the picture and the old one cannot be written back: the revert says so as a clash.
    picture_lost: bool,
}

impl Undo {
    /// `before` is the card the edit started from, `after` the card it saved, read back after the save; `reader`
    /// reads the picture behind a `file:` link of `after` now, while the file still holds it. A picture comes back
    /// only when `before` held its data, which is what `Edit::undo` adds.
    pub(crate) fn build(
        before: &Card,
        after: &Card,
        reader: &dyn PhotoReader,
        picture: PictureBack,
    ) -> Undo {
        let mut mine = Form::rebased(
            &Form::from_card_impl(after),
            Form::from_card_impl(before).with_lines(before),
        );
        let picture_lost = match picture {
            PictureBack::Unchanged => {
                mine.photo = PhotoEdit::Keep;
                false
            }
            PictureBack::Absent => {
                mine.photo = PhotoEdit::Remove;
                false
            }
            PictureBack::Data { bytes, mime } => {
                mine.photo = PhotoEdit::Replace { bytes, mime };
                false
            }
            PictureBack::Lost => {
                mine.photo = PhotoEdit::Keep;
                true
            }
        };
        Undo {
            base: after.clone(),
            base_picture: Picture::of(after, reader),
            mine,
            picture_lost,
        }
    }

    /// The revert as a merge against the card as it is now, reading the picture behind a `file:` link of `current`
    /// through `reader`. Fields the edit did not touch are not in it. When the edit changed the picture and the old
    /// one is not known, the merge has a `Field::PhotoUnknown` clash.
    pub fn against(&self, current: &Card, reader: &dyn PhotoReader) -> Merged {
        let mut m = merge_with(
            &self.base,
            &self.mine,
            current,
            &Pictures {
                reader,
                base: Some(&self.base_picture),
            },
        );
        if self.picture_lost {
            m.clashes.push(Clash {
                field: Field::PhotoUnknown,
                mine: "old picture".into(),
                theirs: "cannot be restored".into(),
            });
        }
        m
    }
}

/// What undo does with the picture.
pub(crate) enum PictureBack {
    Unchanged,
    Absent,
    Data { bytes: Vec<u8>, mime: String },
    Lost,
}

#[cfg(feature = "raw")]
impl Undo {
    /// An undo that restores a picture only when `before` holds its data and leaves a linked picture alone, for
    /// tests of the other fields; `Edit::undo` knows the old picture's bytes.
    pub fn new(before: &Card, after: &Card) -> Undo {
        Undo::with_reader(before, after, &crate::photo::NoPhotos)
    }

    pub fn with_reader(before: &Card, after: &Card, reader: &dyn PhotoReader) -> Undo {
        let back = match crate::form::photo_edit(after, before) {
            PhotoEdit::Keep => PictureBack::Unchanged,
            PhotoEdit::Remove => PictureBack::Absent,
            PhotoEdit::Replace { bytes, mime } => PictureBack::Data { bytes, mime },
        };
        Undo::build(before, after, reader, back)
    }
}
