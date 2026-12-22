//! Reading a vCard file a person chose: splitting it into cards and making each safe to hand to EDS. The file is
//! untrusted: its size and card count are capped, and a card cannot point the app at a file on this computer.

use std::collections::HashSet;
use std::sync::Arc;

use contacts_core::{Card, Contact, NameSource, NoPhotos, Prop};

use crate::share::card_text_as;

/// The largest file read, and the most cards taken from one.
pub const MAX_FILE: usize = 64 << 20;
pub const MAX_CARDS: usize = 10_000;
/// A card larger than this is not imported.
pub const MAX_CARD: usize = 6 << 20;
/// A longer UID is replaced.
const MAX_UID: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportError {
    TooBig,
    TooManyCards,
    NoCards,
}

/// One card of the file, ready to save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    pub uid: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub cards: Vec<Incoming>,
    /// Cards that were cut off, too large or held nothing to show.
    pub unreadable: usize,
}

/// The file as UTF-8. UTF-16 is known by its byte order mark; other text that is not UTF-8 is read as
/// Windows-1252, which gives every byte a letter.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = rest.chunks_exact(2).map(|c| unit([c[0], c[1]]));
        char::decode_utf16(units)
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    let text: String = match bytes {
        [0xff, 0xfe, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => utf16(rest, u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
            match std::str::from_utf8(bytes) {
                Ok(s) => s.to_string(),
                Err(_) => encoding_rs::WINDOWS_1252
                    .decode_without_bom_handling(bytes)
                    .0
                    .into_owned(),
            }
        }
    };
    text.replace('\0', "")
}

/// The text of each `BEGIN:VCARD` to its `END:VCARD`, and how many never ended. A card inside another stays part
/// of it.
fn split(text: &str) -> (Vec<String>, usize) {
    let mut cards = Vec::new();
    let mut card = String::new();
    let mut depth = 0usize;
    let mut cut = 0;
    // Old Mac exports end lines with a lone CR.
    let eol = if text.contains('\n') { '\n' } else { '\r' };
    for line in text.split_inclusive(eol) {
        let word = line.trim_end_matches(['\r', '\n', ' ', '\t']);
        let begins = word.eq_ignore_ascii_case("BEGIN:VCARD");
        if begins {
            depth += 1;
        }
        if depth == 0 {
            continue;
        }
        if card.len() <= MAX_CARD {
            card.push_str(line);
        }
        if word.eq_ignore_ascii_case("END:VCARD") {
            depth -= 1;
            if depth == 0 {
                if card.len() > MAX_CARD {
                    cut += 1;
                } else {
                    cards.push(std::mem::take(&mut card));
                }
                card.clear();
            }
        }
    }
    if depth > 0 {
        cut += 1;
    }
    (cards, cut)
}

/// A picture, logo, sound or key given as a file on this computer.
fn names_a_local_file(logical: &[u8]) -> bool {
    let Some(p) = Prop::parse(logical) else {
        return false;
    };
    if !["PHOTO", "LOGO", "SOUND", "KEY"].iter().any(|n| p.is(n)) {
        return false;
    }
    let value = String::from_utf8_lossy(p.value).trim().to_ascii_lowercase();
    value.starts_with("file:") || value.starts_with('/')
}

fn has_something(c: &Contact) -> bool {
    !(c.name_source == NameSource::Unnamed
        && c.organization.name.trim().is_empty()
        && c.phones.is_empty()
        && c.emails.is_empty()
        && c.addresses.is_empty())
}

/// Removes EDS bookkeeping and links to local files, and gives the card `uid`, a version and CRLF line ends.
fn sanitize(card: &Card, uid: &str) -> String {
    let kept = card_text_as(card, &NoPhotos, Some(uid));
    let doc = Card::from_bytes(&kept);
    let doc = doc.document();
    let mut has_uid = false;
    let mut has_version = false;
    let mut body = Vec::with_capacity(kept.len());
    let mut begin = Vec::new();
    for i in 0..doc.len() {
        let (Some(line), Some(logical)) = (doc.line(i), doc.logical(i)) else {
            continue;
        };
        if names_a_local_file(&logical) {
            continue;
        }
        if let Some(p) = Prop::parse(&logical) {
            has_uid |= p.is("UID");
            has_version |= p.is("VERSION");
            if begin.is_empty() && p.is("BEGIN") {
                begin.extend_from_slice(line);
                continue;
            }
        }
        body.extend_from_slice(line);
    }
    if !has_version {
        begin.extend_from_slice(b"VERSION:3.0\r\n");
    }
    if !has_uid {
        begin.extend_from_slice(format!("UID:{uid}\r\n").as_bytes());
    }
    begin.extend_from_slice(&body);
    String::from_utf8_lossy(&begin).into_owned()
}

/// Reads a vCard file. `new_uid` names a card that has no usable UID of its own, or repeats one of the file's.
pub fn parse(bytes: &[u8], mut new_uid: impl FnMut() -> String) -> Result<Parsed, ImportError> {
    if bytes.len() > MAX_FILE {
        return Err(ImportError::TooBig);
    }
    let (texts, cut) = split(&decode(bytes));
    if texts.len() > MAX_CARDS {
        return Err(ImportError::TooManyCards);
    }
    let mut out = Parsed {
        cards: Vec::with_capacity(texts.len()),
        unreadable: cut,
    };
    let mut seen = HashSet::new();
    for text in texts {
        let card = Card::parse(&text);
        if !has_something(card.contact()) {
            out.unreadable += 1;
            continue;
        }
        let own = card.contact().uid.trim();
        let usable = !own.is_empty() && own.len() <= MAX_UID && !own.chars().any(char::is_control);
        let uid = if usable && !seen.contains(own) {
            own.to_string()
        } else {
            new_uid()
        };
        seen.insert(uid.clone());
        out.cards.push(Incoming {
            text: sanitize(&card, &uid),
            uid,
        });
    }
    if out.cards.is_empty() && out.unreadable == 0 {
        return Err(ImportError::NoCards);
    }
    Ok(out)
}

/// The card to write over `existing`: the file's card, with the lines EDS keeps about the stored one (its ETag
/// among them), without which a server refuses the change.
pub fn replacement(existing: &Card, incoming: &Incoming) -> String {
    let doc = existing.document();
    let mut bookkeeping = String::new();
    for i in 0..doc.len() {
        let (Some(line), Some(logical)) = (doc.line(i), doc.logical(i)) else {
            continue;
        };
        let kept_by_eds = Prop::parse(&logical).is_some_and(|p| {
            p.name
                .to_ascii_uppercase()
                .starts_with(b"X-EVOLUTION-WEBDAV-")
        });
        if kept_by_eds {
            bookkeeping.push_str(String::from_utf8_lossy(line).trim_end_matches(['\r', '\n']));
            bookkeeping.push_str("\r\n");
        }
    }
    let mut text = incoming.text.clone();
    let end = text
        .to_ascii_uppercase()
        .rfind("END:VCARD")
        .unwrap_or(text.len());
    text.insert_str(end, &bookkeeping);
    text
}

fn digits(s: &str) -> String {
    s.chars().filter(char::is_ascii_digit).collect()
}

/// Whether the stored card holds what was written: the name, company, phone numbers, addresses of email and notes.
fn holds(intended: &Contact, stored: &Contact) -> bool {
    let phones = |c: &Contact| {
        let mut v: Vec<String> = c.phones.iter().map(|p| digits(&p.value)).collect();
        v.sort();
        v
    };
    let emails = |c: &Contact| {
        let mut v: Vec<String> = c.emails.iter().map(|e| e.value.to_lowercase()).collect();
        v.sort();
        v
    };
    intended.display_name == stored.display_name
        && intended.organization.name == stored.organization.name
        && intended.notes.trim() == stored.notes.trim()
        && phones(intended) == phones(stored)
        && emails(intended) == emails(stored)
        && intended.addresses.len() == stored.addresses.len()
}

/// The matcher EDS asks "is the card I wrote there?" with.
pub fn matcher() -> eds::Matcher {
    Arc::new(|intended, stored| {
        holds(
            Card::parse(intended).contact(),
            Card::parse(stored).contact(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &[u8]) -> Parsed {
        let mut n = 0;
        parse(text, || {
            n += 1;
            format!("new-{n}")
        })
        .unwrap()
    }

    fn card(lines: &str) -> String {
        format!("BEGIN:VCARD\r\n{lines}END:VCARD\r\n")
    }

    #[test]
    fn each_card_of_a_file_is_taken_and_text_between_them_is_not() {
        let file = format!(
            "junk\n{}\nmore junk\n{}",
            card("VERSION:3.0\r\nUID:a\r\nFN:Ann Placeholder\r\n"),
            "begin:vcard\nversion:3.0\nuid:b\nfn:Boris Sample\nend:vcard\n"
        );
        let got = read(file.as_bytes());
        assert_eq!(got.unreadable, 0);
        assert_eq!(
            got.cards[0],
            Incoming {
                uid: "a".into(),
                text: card("VERSION:3.0\r\nUID:a\r\nFN:Ann Placeholder\r\n"),
            }
        );
        assert_eq!(got.cards[1].uid, "b");
        assert_eq!(got.cards.len(), 2);
    }

    #[test]
    fn a_card_without_a_uid_or_version_gets_them_and_a_repeated_uid_is_replaced() {
        let file = format!(
            "{}{}{}",
            card("FN:Ann\r\n"),
            card("UID:same\r\nFN:Boris\r\n"),
            card("UID:same\r\nFN:Carl\r\n")
        );
        let got = read(file.as_bytes());
        let uids: Vec<&str> = got.cards.iter().map(|c| c.uid.as_str()).collect();
        assert_eq!(uids, ["new-1", "same", "new-2"]);
        assert_eq!(
            got.cards[0].text,
            card("VERSION:3.0\r\nUID:new-1\r\nFN:Ann\r\n")
        );
        assert!(got.cards[2].text.contains("UID:new-2\r\n"));
        assert!(!got.cards[2].text.contains("UID:same"));
    }

    #[test]
    fn links_to_local_files_and_server_bookkeeping_are_dropped() {
        let file = card(
            "VERSION:3.0\r\nUID:a\r\nFN:Ann\r\nPHOTO;VALUE=uri:file:///etc/hostname\r\n\
             LOGO;VALUE=URL:FILE:/etc/hosts\r\nSOUND:/etc/motd\r\nKEY;VALUE=uri:fi\r\n le:///etc/passwd\r\n\
             PHOTO;VALUE=uri:https://example.test/a.png\r\nX-EVOLUTION-WEBDAV-ETAG:theirs\r\n",
        );
        let got = read(file.as_bytes());
        assert_eq!(
            got.cards[0].text,
            card(
                "VERSION:3.0\r\nUID:a\r\nFN:Ann\r\nPHOTO;VALUE=uri:https://example.test/a.png\r\n"
            )
        );
    }

    #[test]
    fn cut_off_and_empty_cards_are_counted_and_not_imported() {
        let file = format!(
            "{}{}BEGIN:VCARD\r\nFN:Cut\r\n",
            card("VERSION:3.0\r\nNOTE:nothing else\r\n"),
            card("FN:Ann\r\n")
        );
        let got = read(file.as_bytes());
        assert_eq!(got.cards.len(), 1);
        assert_eq!(got.unreadable, 2);
    }

    #[test]
    fn a_nested_card_stays_inside_its_card() {
        let file = card("FN:Ann\r\nAGENT:\r\nBEGIN:VCARD\r\nFN:Agent\r\nEND:VCARD\r\nTEL:1\r\n");
        let got = read(file.as_bytes());
        assert_eq!(got.cards.len(), 1);
        assert!(got.cards[0].text.contains("TEL:1\r\n"));
    }

    #[test]
    fn a_file_with_no_card_or_too_many_is_refused() {
        let none = || String::new();
        assert_eq!(parse(b"name,phone\n", none), Err(ImportError::NoCards));
        let many = card("FN:A\r\n").repeat(MAX_CARDS + 1);
        assert_eq!(parse(many.as_bytes(), none), Err(ImportError::TooManyCards));
        let big = vec![b' '; MAX_FILE + 1];
        assert_eq!(parse(&big, none), Err(ImportError::TooBig));
    }

    #[test]
    fn latin_and_utf16_files_keep_their_letters() {
        let latin = b"BEGIN:VCARD\r\nFN:Ren\xe9e\r\nEND:VCARD\r\n";
        assert!(read(latin).cards[0].text.contains("FN:Ren\u{e9}e\r\n"));
        let mut wide = vec![0xff, 0xfe];
        for u in card("FN:Zo\u{eb}\r\n").encode_utf16() {
            wide.extend_from_slice(&u.to_le_bytes());
        }
        assert!(read(&wide).cards[0].text.contains("FN:Zo\u{eb}\r\n"));
    }

    #[test]
    fn a_replacement_carries_the_stored_cards_etag() {
        let existing = Card::parse(&card(
            "UID:a\r\nFN:Old\r\nTEL:1\r\nX-EVOLUTION-WEBDAV-ETAG:\"7\"\r\n",
        ));
        let incoming = Incoming {
            uid: "a".into(),
            text: card("UID:a\r\nFN:New\r\n"),
        };
        assert_eq!(
            replacement(&existing, &incoming),
            card("UID:a\r\nFN:New\r\nX-EVOLUTION-WEBDAV-ETAG:\"7\"\r\n")
        );
    }

    #[test]
    fn the_stored_card_matches_only_when_it_holds_what_was_written() {
        let m = matcher();
        let sent = card("FN:Ann\r\nTEL:+1 (555) 010\r\nEMAIL:A@example.test\r\n");
        let reformatted = card("FN:Ann\r\nTEL:+1555010\r\nEMAIL:a@example.test\r\nREV:x\r\n");
        assert!(m(&sent, &reformatted));
        assert!(!m(&sent, &card("FN:Ann\r\nEMAIL:a@example.test\r\n")));
        assert!(!m(
            &sent,
            &card("FN:Old\r\nTEL:+1555010\r\nEMAIL:a@example.test\r\n")
        ));
    }
}
