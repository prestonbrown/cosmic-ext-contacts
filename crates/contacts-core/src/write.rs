//! Writing vCard lines: escaping, quoted-printable, folding and the pieces of a line that edits change.

use crate::codec;
use crate::document::{
    Document, colon, eol_len, has_word, is_android_custom, split_unquoted, unquote,
};

/// The vCard version of a card; it decides escaping and how non-ASCII text is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Version {
    V21,
    V30,
    V40,
}

impl Version {
    pub fn of(doc: &Document) -> Version {
        let mut v = Version::V30;
        let mut seen = false;
        doc.for_each_prop(|_, p| {
            if !seen && p.is("VERSION") {
                seen = true;
                v = match p.value.trim_ascii() {
                    b"2.1" => Version::V21,
                    b"4.0" => Version::V40,
                    _ => Version::V30,
                };
            }
        });
        v
    }
}

/// The line ending the card uses, CRLF when it cannot tell.
pub(crate) fn card_eol(doc: &Document) -> &'static [u8] {
    for i in 0..doc.len() {
        let line = doc.line(i).unwrap_or_default();
        match eol_len(line) {
            2 => return b"\r\n",
            1 if line.ends_with(b"\n") => return b"\n",
            1 => return b"\r",
            _ => {}
        }
    }
    b"\r\n"
}

/// Text escapes: backslash, semicolon, comma and newline. A 2.1 card has no newline escape; the newline stays and
/// the line becomes quoted-printable.
pub(crate) fn escape(s: &str, version: Version) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' if version != Version::V21 => out.push_str("\\n"),
            '\n' => out.push('\n'),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Quoted-printable of the bytes with no line breaks. A space at the end is encoded.
pub(crate) fn qp_encode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(bytes.len() * 2);
    for (i, &b) in bytes.iter().enumerate() {
        let last = i + 1 == bytes.len();
        match b {
            b' ' if !last => out.push(' '),
            b'=' | b' ' | 0..=0x1f | 0x7f..=0xff => out.push_str(&format!("={b:02X}")),
            _ => out.push(b as char),
        }
    }
    out
}

/// Text with a physical-line limit of 75 octets, continuation lines starting with one space. A cut never falls
/// inside a UTF-8 character.
pub(crate) fn fold(line: &[u8], eol: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len() + line.len() / 70 * 3 + 2);
    let (mut pos, mut limit) = (0usize, 75usize);
    while line.len() - pos > limit {
        // A UTF-8 character is at most 4 octets, so a cut moves back at most 3; a run of continuation bytes that
        // is not UTF-8 is cut at the limit.
        let mut cut = limit;
        let mut back = 0;
        while back < 4 && (line[pos + cut - back] & 0xC0) == 0x80 {
            back += 1;
        }
        if back < 4 {
            cut -= back;
        }
        out.extend_from_slice(&line[pos..pos + cut]);
        out.extend_from_slice(eol);
        out.push(b' ');
        pos += cut;
        limit = 74;
    }
    out.extend_from_slice(&line[pos..]);
    out
}

/// Quoted-printable with soft line breaks: no physical line longer than 75 characters, never inside an `=XX`.
fn qp_wrap(head: &[u8], value: &[u8], eol: &[u8]) -> Vec<u8> {
    let mut out = head.to_vec();
    let mut col = head.len();
    let mut i = 0;
    while i < value.len() {
        let n = if value[i] == b'=' {
            3.min(value.len() - i)
        } else {
            1
        };
        if col + n > 74 {
            if out.last() == Some(&b' ') {
                out.pop();
                out.extend_from_slice(b"=20");
            }
            out.push(b'=');
            out.extend_from_slice(eol);
            col = 0;
        }
        out.extend_from_slice(&value[i..i + n]);
        col += n;
        i += n;
    }
    out
}

/// A property line as its pieces: `tokens[0]` is `group.NAME`, the rest are parameters as written (a bare 2.1 word
/// stays bare). `value` is as it goes on the wire, before folding.
#[derive(Clone, Debug)]
pub(crate) struct RawLine {
    pub tokens: Vec<Vec<u8>>,
    pub value: Vec<u8>,
}

fn token_name(t: &[u8]) -> &[u8] {
    match t.iter().position(|&b| b == b'=') {
        Some(e) => &t[..e],
        None => t,
    }
}

fn token_value(t: &[u8]) -> &[u8] {
    match t.iter().position(|&b| b == b'=') {
        Some(e) => &t[e + 1..],
        None => t,
    }
}

fn is_encoding_word(w: &[u8]) -> bool {
    [&b"QUOTED-PRINTABLE"[..], b"BASE64", b"B", b"8BIT", b"7BIT"]
        .iter()
        .any(|e| w.eq_ignore_ascii_case(e))
}

impl RawLine {
    pub fn parse(logical: &[u8]) -> Option<RawLine> {
        let c = colon(logical)?;
        let tokens: Vec<Vec<u8>> = split_unquoted(&logical[..c], b';')
            .into_iter()
            .map(<[u8]>::to_vec)
            .collect();
        if tokens[0].is_empty() {
            return None;
        }
        Some(RawLine {
            tokens,
            value: logical[c + 1..].to_vec(),
        })
    }

    pub fn new(group: Option<&str>, name: &str) -> RawLine {
        let first = match group {
            Some(g) => format!("{g}.{name}"),
            None => name.to_string(),
        };
        RawLine {
            tokens: vec![first.into_bytes()],
            value: Vec::new(),
        }
    }

    pub fn group(&self) -> Option<&[u8]> {
        let full = &self.tokens[0];
        full.iter().rposition(|&b| b == b'.').map(|d| &full[..d])
    }

    pub fn set_group(&mut self, group: &str) {
        let name = self.name().to_vec();
        let mut t = group.as_bytes().to_vec();
        t.push(b'.');
        t.extend_from_slice(&name);
        self.tokens[0] = t;
    }

    pub fn name(&self) -> &[u8] {
        let full = &self.tokens[0];
        match full.iter().rposition(|&b| b == b'.') {
            Some(d) => &full[d + 1..],
            None => full,
        }
    }

    /// Whether the line declares quoted-printable. A label parameter such as `X-Custom(...,ENCODING=QUOTED-PRINTABLE,
    /// ...)` is text about the label, not the line.
    pub fn is_quoted_printable(&self) -> bool {
        self.tokens[1..].iter().any(|t| {
            !is_android_custom(t)
                && (has_word(token_value(t), b"QUOTED-PRINTABLE")
                    || has_word(token_name(t), b"QUOTED-PRINTABLE"))
        })
    }

    fn charset_is_utf8(&self) -> bool {
        self.tokens[1..].iter().any(|t| {
            token_name(t).eq_ignore_ascii_case(b"CHARSET")
                && token_value(t).eq_ignore_ascii_case(b"UTF-8")
        })
    }

    /// Removes every parameter named `name` (and bare words equal to it).
    pub fn remove_param(&mut self, name: &str) {
        let n = name.as_bytes();
        let mut first = true;
        self.tokens.retain(|t| {
            let keep = first || !token_name(t).eq_ignore_ascii_case(n);
            first = false;
            keep
        });
    }

    pub fn set_param(&mut self, name: &str, value: &str) {
        self.remove_param(name);
        self.tokens.push(format!("{name}={value}").into_bytes());
    }

    /// The value of the first parameter named `name`, quotes removed.
    pub fn param(&self, name: &str) -> Option<&[u8]> {
        self.tokens[1..]
            .iter()
            .find(|t| token_name(t).eq_ignore_ascii_case(name.as_bytes()))
            .map(|t| unquote(token_value(t)))
    }

    pub fn has_param(&self, name: &str) -> bool {
        self.tokens[1..]
            .iter()
            .any(|t| token_name(t).eq_ignore_ascii_case(name.as_bytes()))
    }

    /// Drops every TYPE word for which `drop` is true, whether written as `TYPE=a,b` or as bare 2.1 words. Returns
    /// whether the line used bare words.
    pub fn filter_types(&mut self, drop: impl Fn(&str) -> bool, version: Version) -> bool {
        let mut bare = false;
        let mut out = vec![self.tokens[0].clone()];
        for t in &self.tokens[1..] {
            let has_eq = t.contains(&b'=');
            let is_type = token_name(t).eq_ignore_ascii_case(b"TYPE");
            if (has_eq && !is_type) || (!has_eq && (is_encoding_word(t) || t.contains(&b'('))) {
                out.push(t.clone());
                continue;
            }
            bare |= !has_eq;
            if !has_eq {
                let word = String::from_utf8_lossy(t).trim_matches('"').to_lowercase();
                if !drop(&word) {
                    out.push(t.clone());
                }
                continue;
            }
            let all: Vec<&[u8]> = split_unquoted(token_value(t), b',')
                .into_iter()
                .flat_map(|piece| unquote(piece).split(|&b| b == b','))
                .map(unquote)
                .collect();
            let kept: Vec<&[u8]> = all
                .iter()
                .copied()
                .filter(|w| !drop(&String::from_utf8_lossy(w).to_lowercase()))
                .collect();
            let had_quotes = token_value(t).contains(&b'"');
            let needs = |w: &[u8]| w.iter().any(|b| matches!(b, b':' | b';'));
            let must = kept.iter().any(|w| needs(w));
            // A token that loses nothing stays as written, unless it is a quoted list in a card whose readers
            // (EDS) do not split one.
            if kept.len() == all.len() && (must || !(had_quotes && version != Version::V40)) {
                out.push(t.clone());
                continue;
            }
            if !kept.is_empty() {
                let mut tok = t[..=t.iter().position(|&b| b == b'=').unwrap_or(0)].to_vec();
                let joined = if must {
                    kept.iter()
                        .map(|w| {
                            if needs(w) {
                                [b"\"", *w, b"\""].concat()
                            } else {
                                w.to_vec()
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(&b',')
                } else {
                    kept.join(&b',')
                };
                if !must && kept.len() > 1 && had_quotes && version == Version::V40 {
                    tok.push(b'"');
                    tok.extend_from_slice(&joined);
                    tok.push(b'"');
                } else {
                    tok.extend_from_slice(&joined);
                }
                out.push(tok);
            }
        }
        self.tokens = out;
        bare
    }

    /// Adds TYPE words in the style the line uses: bare words in 2.1, `TYPE=A,B` elsewhere.
    pub fn add_types(&mut self, words: &[&str], version: Version) {
        if words.is_empty() {
            return;
        }
        if version == Version::V21 {
            for w in words {
                self.tokens.push(w.as_bytes().to_vec());
            }
        } else {
            let existing = self.tokens[1..].iter().position(|t| {
                token_name(t).eq_ignore_ascii_case(b"TYPE")
                    && t.contains(&b'=')
                    && !t.iter().any(|b| matches!(b, b':' | b';'))
            });
            match existing {
                Some(i) => {
                    let t = &mut self.tokens[i + 1];
                    let quoted = t.last() == Some(&b'"') && t.len() > 1 && t[t.len() - 2] != b'=';
                    if quoted {
                        t.pop();
                    }
                    for w in words {
                        t.push(b',');
                        t.extend_from_slice(w.as_bytes());
                    }
                    // Only a 4.0 card may hold a quoted list; EDS does not split one in 3.0.
                    if quoted && version == Version::V40 {
                        t.push(b'"');
                    } else if quoted {
                        let eq = t.iter().position(|&b| b == b'"').unwrap_or(0);
                        t.remove(eq);
                    }
                }
                None => self
                    .tokens
                    .push(format!("TYPE={}", words.join(",")).into_bytes()),
            }
        }
    }

    /// Sets the text of the value (already escaped) and the parameters that go with it: quoted-printable for
    /// non-ASCII or multi-line text in 2.1 and for lines that already use it; no stale character set.
    pub fn set_text(&mut self, escaped: &str, version: Version) {
        let ascii = escaped.is_ascii();
        let multiline = escaped.contains('\n');
        let qp = self.is_quoted_printable() || (version == Version::V21 && (!ascii || multiline));
        if qp {
            if !self.is_quoted_printable() {
                self.tokens.push(b"ENCODING=QUOTED-PRINTABLE".to_vec());
            }
            if !ascii || self.has_param("CHARSET") {
                if version != Version::V21 {
                    self.remove_param("CHARSET");
                } else if !self.charset_is_utf8() {
                    self.set_param("CHARSET", "UTF-8");
                }
            }
            self.value = qp_encode(escaped).into_bytes();
        } else {
            if !ascii && version != Version::V21 {
                self.remove_param("CHARSET");
            }
            self.value = escaped.as_bytes().to_vec();
        }
    }

    /// The line as bytes: parameters joined, then folded (or soft-wrapped for quoted-printable). `eol` ends the
    /// physical lines inside, `tail` ends the whole line.
    pub fn to_bytes(&self, eol: &[u8], tail: &[u8]) -> Vec<u8> {
        let mut head = self.tokens.join(&b';');
        head.push(b':');
        let mut out = if self.is_quoted_printable() {
            qp_wrap(&head, &self.value, eol)
        } else {
            head.extend_from_slice(&self.value);
            fold(&head, eol)
        };
        out.extend_from_slice(tail);
        out
    }
}

/// A new UID: 128 random bits written as a version 4 UUID.
pub(crate) fn new_uid() -> String {
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b));
    if ok.is_err() {
        use std::hash::{BuildHasher, Hasher};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        for chunk in b.chunks_mut(8) {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(now);
            chunk.copy_from_slice(&h.finish().to_le_bytes()[..chunk.len()]);
        }
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    )
}

pub(crate) fn encode_b64(bytes: &[u8]) -> String {
    codec::base64_encode(bytes)
}
