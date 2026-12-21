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

fn is_file_link(l: &str) -> bool {
    l.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("file:"))
}

/// The bytes of a card's picture: embedded data, or the file behind a `file:` link read through `reader`.
pub(crate) fn bytes_of(card: &Card, reader: &dyn PhotoReader) -> Option<Vec<u8>> {
    match card.contact().photo.as_ref()? {
        Photo::Embedded { .. } => card.photo_bytes(),
        Photo::Location(l) if is_file_link(l.trim()) => reader.read(l.trim()),
        Photo::Location(_) => None,
    }
}

/// The image type of a picture, from its first bytes; JPEG when they say nothing.
pub(crate) fn sniff_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() > 11 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        "image/jpeg"
    }
}

/// A property line that holds `bytes` inline, ending in CRLF and folded at 75 columns: a `data:` URI for vCard 4.0,
/// `ENCODING=b` for older versions. `name` is `PHOTO` or `LOGO`.
pub fn inline_picture_line(name: &str, bytes: &[u8], v4: bool) -> Vec<u8> {
    let mime = sniff_mime(bytes);
    let data = crate::codec::base64_encode(bytes);
    let head = if v4 {
        format!("{name}:data:{mime};base64,")
    } else {
        let kind = mime.trim_start_matches("image/").to_ascii_uppercase();
        format!("{name};ENCODING=b;TYPE={kind}:")
    };
    let text = format!("{head}{data}");
    let mut out = Vec::with_capacity(text.len() + text.len() / 74 * 3 + 2);
    let (mut col, mut first) = (0, true);
    for c in text.bytes() {
        if col == if first { 75 } else { 74 } {
            out.extend_from_slice(b"\r\n ");
            col = 0;
            first = false;
        }
        out.push(c);
        col += 1;
    }
    out.extend_from_slice(b"\r\n");
    out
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
            Some(Photo::Location(l)) if !is_file_link(l.trim()) => {
                Picture::Link(l.trim().to_string())
            }
            Some(_) => bytes_of(card, reader).map_or(Picture::Unknown, |b| Picture::of_bytes(&b)),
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
    /// replaced since, so the link is never read for it. None means the base card's embedded data, or unknown when the
    /// base holds a link.
    pub base: Option<&'a Picture>,
}

impl Pictures<'_> {
    /// No reader and no stored digest: only embedded pictures can be compared.
    #[cfg_attr(not(feature = "raw"), allow(dead_code))]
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
