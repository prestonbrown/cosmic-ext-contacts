//! One edit of one card, from the card as it was when editing began to the save check and undo.
//!
//! An `Edit` holds the original card, its picture (digest, and bytes when they fit) read when editing began, and the
//! form the person changes. Everything that needs the original goes through it, so a form cannot be applied to a
//! newer card by mistake, and a form cannot be read back from a draft's card without its origins and picture change.

use std::collections::HashSet;

use crate::Card;
use crate::apply::{apply, blank_card};
use crate::compare::edit_missing_with;
use crate::draft::{Draft, DraftState};
use crate::form::{Form, PhotoEdit, photo_edit};
use crate::merge::{Field, Merged, merge_choosing_with};
use crate::model::Photo;
use crate::photo::{PhotoReader, Picture, Pictures, bytes_of, sniff_mime};
use crate::undo::{PictureBack, Undo};

/// The largest picture whose bytes an edit keeps. A bigger one is compared by its digest only, so undoing a change
/// to it reports `Field::PhotoUnknown` instead of bringing the old picture back. Typical contact pictures are
/// far smaller.
pub const MAX_PICTURE_BYTES: usize = 4 << 20;

/// The original's picture bytes and image type.
type PictureData = (Vec<u8>, String);

#[derive(Clone, Debug)]
pub struct Edit {
    original: Card,
    picture: Picture,
    picture_data: Option<PictureData>,
    /// What the person changes. Entries keep the `origin` they were read with; entries added have none.
    pub form: Form,
}

fn picture_data(card: &Card, reader: &dyn PhotoReader) -> Option<PictureData> {
    let bytes = bytes_of(card, reader).filter(|b| b.len() <= MAX_PICTURE_BYTES)?;
    let mime = match &card.contact().photo {
        Some(Photo::Embedded { mime: Some(m), .. }) => m.clone(),
        _ => sniff_mime(&bytes).to_string(),
    };
    Some((bytes, mime))
}

impl Edit {
    /// Starts editing `card`. `reader` reads the picture behind a `file:` link now, while the file holds the
    /// picture the card shows; a save may replace it.
    pub fn begin(card: &Card, reader: &dyn PhotoReader) -> Edit {
        Edit {
            original: card.clone(),
            picture: Picture::of(card, reader),
            picture_data: picture_data(card, reader),
            form: Form::from_card_impl(card),
        }
    }

    /// Starts a new contact: an empty form over a card with nothing in it but a fresh UID.
    pub fn create() -> Edit {
        let card = blank_card();
        Edit {
            form: Form::from_card_impl(&card),
            original: card,
            picture: Picture::Absent,
            picture_data: None,
        }
    }

    /// Reopens the edit a draft holds. The form behaves exactly like the live one did: its entries merge against
    /// the original by the same lines, and the picture change is carried.
    pub fn reopen(draft: &Draft) -> Edit {
        let original = Card::from_bytes(&draft.original);
        let edited = Card::from_bytes(&draft.edited);
        let mut form = Form::from_card_impl(&edited);
        if !form.set_origins(&draft.origins) {
            form = Form::from_draft_cards(&original, &edited);
        }
        form.photo = photo_edit(&original, &edited);
        let picture_data = draft
            .picture_data
            .clone()
            .or_else(|| picture_data(&original, &crate::photo::NoPhotos));
        Edit {
            original,
            picture: draft.picture.clone(),
            picture_data,
            form,
        }
    }

    /// The card as editing began.
    pub fn original(&self) -> &Card {
        &self.original
    }

    /// The card this edit saves: the form written into the original.
    pub fn card(&self) -> Card {
        apply(&self.original, &self.form)
    }

    /// The edit combined with the card as it is now. `reader` reads the picture behind a `file:` link of `theirs`.
    /// Every clash holds Mine; see `merge_choosing`.
    pub fn merge(&self, theirs: &Card, reader: &dyn PhotoReader) -> Merged {
        self.merge_choosing(theirs, reader, &HashSet::new())
    }

    /// `merge`, taking Theirs for the fields in `use_theirs`.
    pub fn merge_choosing(
        &self,
        theirs: &Card,
        reader: &dyn PhotoReader,
        use_theirs: &HashSet<Field>,
    ) -> Merged {
        merge_choosing_with(
            &self.original,
            &self.form,
            theirs,
            use_theirs,
            &Pictures {
                reader,
                base: Some(&self.picture),
            },
        )
    }

    /// What this edit changed that `current`, a card read back after the save, does not hold. Empty means saved.
    /// `Field::PhotoUnknown` stands for a picture that cannot be read: neither held nor lost.
    pub fn missing(&self, current: &Card, reader: &dyn PhotoReader) -> Vec<Field> {
        edit_missing_with(&self.original, &self.card(), current, reader)
    }

    /// `missing` for an edit that was saved through `merge`: `theirs` was the card then, `merged` the result.
    pub fn missing_after_merge(
        &self,
        theirs: &Card,
        merged: &Merged,
        current: &Card,
        reader: &dyn PhotoReader,
    ) -> Vec<Field> {
        edit_missing_with(theirs, &merged.apply(theirs), current, reader)
    }

    /// The draft of this edit for the card `contact_uid` of book `book_uid`.
    pub fn draft(&self, book_uid: &str, contact_uid: &str, state: DraftState) -> Draft {
        let edited = self.card();
        let read = Form::rebased(&self.form, Form::from_card_impl(&edited));
        let kept_in_card = matches!(self.original.contact().photo, Some(Photo::Embedded { .. }));
        Draft {
            book_uid: book_uid.to_string(),
            contact_uid: contact_uid.to_string(),
            state,
            original: self.original.bytes().to_vec(),
            picture: self.picture.clone(),
            picture_data: self.picture_data.clone().filter(|_| !kept_in_card),
            edited: edited.bytes().to_vec(),
            origins: read.origins(),
        }
    }

    /// How to take this edit back after it was saved. `saved` is the card as read back after the save; `reader`
    /// reads the picture behind a `file:` link of `saved` now, while the file still holds it.
    ///
    /// The old picture comes back from the bytes kept when editing began. When the edit changed the picture and
    /// those bytes are not known (no reader could read them, or the picture is over `MAX_PICTURE_BYTES`), the revert
    /// has a `Field::PhotoUnknown` clash instead of silently leaving the new picture.
    pub fn undo(&self, saved: &Card, reader: &dyn PhotoReader) -> Undo {
        let after = match &self.form.photo {
            PhotoEdit::Keep => self.picture.clone(),
            PhotoEdit::Remove => Picture::Absent,
            PhotoEdit::Replace { bytes, .. } => Picture::of_bytes(bytes),
        };
        let back = if after == self.picture {
            PictureBack::Unchanged
        } else if self.picture == Picture::Absent {
            PictureBack::Absent
        } else {
            match &self.picture_data {
                Some((bytes, mime)) => PictureBack::Data {
                    bytes: bytes.clone(),
                    mime: mime.clone(),
                },
                None => PictureBack::Lost,
            }
        };
        Undo::build(&self.original, saved, reader, back)
    }
}
