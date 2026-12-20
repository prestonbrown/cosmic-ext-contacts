//! What a card's picture is, judged by its bytes. A `file:` link says nothing: CardDAV keeps one link while the file
//! behind it changes, and a local book hands out a new link for the same picture. The caller reads the bytes behind a
//! link; the core compares SHA-256 digests. A picture it cannot read is `Unknown`, never "present".

use sha2::{Digest, Sha256};

use crate::Card;
use crate::model::Photo;
use crate::sameness::Sameness;

/// Gives the bytes behind a photo link, or None when they cannot be read.
pub trait PhotoReader {
    fn read(&self, link: &str) -> Option<Vec<u8>>;
}

impl<F: Fn(&str) -> Option<Vec<u8>>> PhotoReader for F {
    fn read(&self, link: &str) -> Option<Vec<u8>> {
        self(link)
    }
}

/// A reader that never finds anything: every `file:` link is unknown.
pub struct NoPhotos;

impl PhotoReader for NoPhotos {
    fn read(&self, _link: &str) -> Option<Vec<u8>> {
        None
    }
}

/// The picture of a card, reduced to what can be compared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    /// No picture.
    Absent,
    /// A picture with this SHA-256.
    Bytes([u8; 32]),
    /// A link to somewhere other than a file, compared by its text.
    Link(String),
    /// A picture whose bytes could not be read.
    Unknown,
}

impl Picture {
    pub fn of_bytes(bytes: &[u8]) -> Picture {
        Picture::Bytes(Sha256::digest(bytes).into())
    }

    /// The picture of `card`; a `file:` link is read through `reader`.
    pub fn of(card: &Card, reader: &dyn PhotoReader) -> Picture {
        match &card.contact().photo {
            None => Picture::Absent,
            Some(Photo::Embedded { .. }) => card
                .photo_bytes()
                .map_or(Picture::Unknown, |b| Picture::of_bytes(&b)),
            Some(Photo::Location(l)) => {
                let l = l.trim();
                if l.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("file:")) {
                    reader
                        .read(l)
                        .map_or(Picture::Unknown, |b| Picture::of_bytes(&b))
                } else {
                    Picture::Link(l.to_string())
                }
            }
        }
    }

    pub(crate) fn cmp(&self, other: &Picture) -> Sameness {
        match (self, other) {
            (Picture::Absent, Picture::Unknown) | (Picture::Unknown, Picture::Absent) => {
                Sameness::Different
            }
            (Picture::Unknown, _) | (_, Picture::Unknown) => Sameness::Unknown,
            (a, b) if a == b => Sameness::Same,
            (Picture::Bytes(_), Picture::Link(_)) | (Picture::Link(_), Picture::Bytes(_)) => {
                Sameness::Unknown
            }
            _ => Sameness::Different,
        }
    }
}

/// Where the pictures behind links come from, and what the base card's picture was.
#[derive(Clone, Copy)]
pub struct Pictures<'a> {
    pub reader: &'a dyn PhotoReader,
    /// The base card's picture as it was read when the edit began. The file behind the base's link may have been
    /// replaced since, so a stored digest beats reading the link again. None reads it through `reader`.
    pub base: Option<&'a Picture>,
}

impl Pictures<'_> {
    /// No reader and no stored digest: only embedded pictures can be compared.
    pub fn none() -> Pictures<'static> {
        Pictures {
            reader: &NoPhotos,
            base: None,
        }
    }

    pub(crate) fn base_of(&self, base: &Card) -> Picture {
        self.base
            .cloned()
            .unwrap_or_else(|| Picture::of(base, &NoPhotos))
    }
}
