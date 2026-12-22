//! Text from outside, written the way EDS reads it right: a card may mix character sets, may be folded inside a
//! letter, may break quoted-printable lines, which EDS stores with the break in the text, and may carry Android's own
//! form of a label, which EDS drops.

use std::borrow::Cow;

use crate::codec::decode_bytes;
use crate::document::{Document, Prop, android_custom_label, eol_len, has_word, is_android_custom};
use crate::write::{RawLine, Version, card_eol, escape};

/// The card with every line in UTF-8. A line that is not UTF-8 is read in the character set it names, else as
/// Windows-1252. A converted line no longer names a character set, because a reader that trusts the name would
/// convert it again. Quoted-printable values are ASCII and keep theirs, but each becomes one physical line. An Android
/// `X-Custom(...)` label becomes an `X-ABLabel` line. Other lines keep their bytes.
pub fn card_for_eds(card: &[u8]) -> Cow<'_, [u8]> {
    if card.is_ascii() && !has_word(card, b"QUOTED-PRINTABLE") && !has_word(card, b"X-CUSTOM(") {
        return Cow::Borrowed(card);
    }
    let doc = Document::parse(card);
    let eol = card_eol(&doc);
    let version = Version::of(&doc);
    let mut labels = 0;
    let mut out = Vec::with_capacity(card.len() + card.len() / 8);
    for i in 0..doc.len() {
        let (Some(line), Some(logical)) = (doc.line(i), doc.logical(i)) else {
            continue;
        };
        let tail = &line[line.len() - eol_len(line)..];
        let label = Prop::parse(&logical)
            .and_then(|p| p.params.iter().find_map(android_custom_label))
            .filter(|l| !l.is_empty());
        if let Some(label) = label
            && let Some(mut rl) = RawLine::parse(&logical)
        {
            rl.tokens.retain(|t| !is_android_custom(t));
            to_utf8(&mut rl);
            labels += 1;
            let group = format!("android{labels}");
            rl.set_group(&group);
            out.extend_from_slice(&one_line(&rl, eol, tail));
            let mut name = RawLine::new(Some(&group), "X-ABLabel");
            name.value = escape(&label.replace(['\r', '\n'], " "), version).into_bytes();
            out.extend_from_slice(&name.to_bytes(eol, eol));
            continue;
        }
        let quoted = Prop::parse(&logical).is_some_and(|p| p.is_quoted_printable());
        if line.is_ascii() {
            if quoted {
                out.extend_from_slice(&logical);
                out.extend_from_slice(tail);
            } else {
                out.extend_from_slice(line);
            }
            continue;
        }
        let valid = std::str::from_utf8(line).is_ok();
        match RawLine::parse(&logical) {
            Some(rl) if valid && !quoted && !rl.has_param("CHARSET") => out.extend_from_slice(line),
            Some(mut rl) => {
                to_utf8(&mut rl);
                out.extend_from_slice(&one_line(&rl, eol, tail));
            }
            None => out.extend_from_slice(decode_bytes(line, None).as_bytes()),
        }
    }
    Cow::Owned(out)
}

/// The line's bytes. A quoted-printable one is not broken.
fn one_line(rl: &RawLine, eol: &[u8], tail: &[u8]) -> Vec<u8> {
    if rl.is_quoted_printable() {
        [&rl.tokens.join(&b';')[..], b":", &rl.value, tail].concat()
    } else {
        rl.to_bytes(eol, tail)
    }
}

fn to_utf8(rl: &mut RawLine) {
    if rl.value.is_ascii() && rl.tokens.iter().all(|t| t.is_ascii()) {
        return;
    }
    let charset = rl.param("CHARSET").map(<[u8]>::to_vec);
    rl.value = decode_bytes(&rl.value, charset.as_deref()).into_bytes();
    for t in &mut rl.tokens {
        *t = decode_bytes(t, charset.as_deref()).into_bytes();
    }
    if !rl.is_quoted_printable() {
        rl.remove_param("CHARSET");
    }
}
