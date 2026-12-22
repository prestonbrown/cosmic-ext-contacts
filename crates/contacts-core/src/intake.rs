//! Text from outside, written the way EDS reads it right: a card may mix character sets, may be folded inside a
//! letter, and may break quoted-printable lines, which EDS stores with the break in the text.

use std::borrow::Cow;

use crate::codec::decode_bytes;
use crate::document::{Document, Prop, eol_len, has_word};
use crate::write::{RawLine, card_eol};

/// The card's bytes with every line in UTF-8. A line that is not UTF-8 is read in the character set it names, else as
/// Windows-1252. A converted line no longer names a character set, because a reader that trusts the name would
/// convert it again. Quoted-printable values are ASCII and keep theirs, but each becomes one physical line. Other
/// lines keep their bytes.
pub fn card_for_eds(card: &[u8]) -> Cow<'_, [u8]> {
    if card.is_ascii() && !has_word(card, b"QUOTED-PRINTABLE") {
        return Cow::Borrowed(card);
    }
    let doc = Document::parse(card);
    let eol = card_eol(&doc);
    let mut out = Vec::with_capacity(card.len() + card.len() / 8);
    for i in 0..doc.len() {
        let (Some(line), Some(logical)) = (doc.line(i), doc.logical(i)) else {
            continue;
        };
        let tail = &line[line.len() - eol_len(line)..];
        if line.is_ascii() {
            if Prop::parse(&logical).is_some_and(|p| p.is_quoted_printable()) {
                out.extend_from_slice(&logical);
                out.extend_from_slice(tail);
            } else {
                out.extend_from_slice(line);
            }
            continue;
        }
        let valid = std::str::from_utf8(line).is_ok();
        match RawLine::parse(&logical) {
            Some(rl) if valid && (rl.is_quoted_printable() || !rl.has_param("CHARSET")) => {
                out.extend_from_slice(line)
            }
            Some(mut rl) => {
                let charset = rl.param("CHARSET").map(<[u8]>::to_vec);
                rl.value = decode_bytes(&rl.value, charset.as_deref()).into_bytes();
                for t in &mut rl.tokens {
                    *t = decode_bytes(t, charset.as_deref()).into_bytes();
                }
                if !rl.is_quoted_printable() {
                    rl.remove_param("CHARSET");
                }
                out.extend_from_slice(&rl.to_bytes(eol, tail));
            }
            None => out.extend_from_slice(decode_bytes(line, None).as_bytes()),
        }
    }
    Cow::Owned(out)
}
