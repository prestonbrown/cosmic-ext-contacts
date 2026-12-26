//! The vCard document, the contact model read from it, search and sorting. No UI and no D-Bus.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

mod apply;
mod codec;
mod collate;
mod compare;
mod directory;
mod document;
mod draft;
mod edit;
mod form;
mod intake;
mod merge;
mod model;
mod photo;
mod plan;
mod repair;
mod sameness;
mod search;
mod specs;
mod undo;
mod write;

pub use collate::{Heading, fold};
pub use directory::{
    Applied, Batch, ContactId, Directory, Entry, Hit, MatchField, Row, Scope, SortOrder,
};
pub use document::{Document, Param, Prop};
pub use draft::{Draft, DraftError, DraftState, Drafts, Listing, Problem};
pub use edit::{Edit, MAX_PICTURE_BYTES};
pub use form::{Form, Item, ListKind, PhotoEdit, label_choices};
pub use intake::card_for_eds;
pub use merge::{Clash, Field, Merged, Part};
pub use model::*;
pub use photo::{NoPhotos, PhotoReader, Picture, inline_picture_line};
pub use repair::repair;
pub use undo::Undo;

/// The functions that write, merge and check with a form and cards given separately, for tests. The app uses `Edit`,
/// which keeps the original card, its picture and the form together so a form cannot meet the wrong card.
#[cfg(feature = "raw")]
pub mod raw {
    pub use crate::apply::{apply, new_card};
    pub use crate::compare::{edit_missing, edit_missing_with, edit_present, edit_present_with};
    pub use crate::merge::{merge, merge_choosing, merge_choosing_with, merge_with};
    pub use crate::photo::Pictures;
}

/// One vCard: the document with every line kept, and the contact read from it.
#[derive(Clone, Debug)]
pub struct Card {
    doc: Document,
    contact: Contact,
}

impl Card {
    /// Reads one card. Never fails: a line that does not read stays in the document and is left out of the contact.
    pub fn parse(text: &str) -> Card {
        Card::from_bytes(text.as_bytes())
    }

    pub fn from_bytes(bytes: &[u8]) -> Card {
        let doc = Document::parse(bytes);
        let contact = model::read(&doc);
        Card { doc, contact }
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn contact(&self) -> &Contact {
        &self.contact
    }

    /// The exact bytes that were read.
    pub fn bytes(&self) -> &[u8] {
        self.doc.bytes()
    }

    /// The decoded image of an embedded photo; nothing is kept in memory between calls.
    pub fn photo_bytes(&self) -> Option<Vec<u8>> {
        model::photo_bytes(&self.doc, self.contact.photo.as_ref()?)
    }
}
