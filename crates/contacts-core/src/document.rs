//! The vCard as it was read: every line kept in order, byte for byte.
//!
//! A line here is one property with all the physical lines it spans (folds, quoted-printable soft breaks and line
//! endings included). The card owns one buffer and each line is a range of it, so replacing one line moves bytes
//! but never rewrites another line.

use std::borrow::Cow;

use crate::codec;

/// Where a line sits in the card's buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    start: u32,
    end: u32,
}

/// All the lines of one card text. Writing `bytes()` out gives the text that was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Document {
    raw: Vec<u8>,
    lines: Vec<Span>,
}

/// One parameter of a property. `value` keeps quotes; a vCard 2.1 bare word such as `WORK` reads as `TYPE=WORK`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Param<'a> {
    pub name: &'a [u8],
    pub value: &'a [u8],
}

/// A line split into its parts, borrowing from the unfolded text of that line.
#[derive(Clone, Debug)]
pub struct Prop<'a> {
    pub group: Option<&'a [u8]>,
    pub name: &'a [u8],
    pub params: Vec<Param<'a>>,
    /// The value as written: unfolded, not decoded, not unescaped.
    pub value: &'a [u8],
}

pub(crate) fn eol_len(body_and_eol: &[u8]) -> usize {
    if body_and_eol.ends_with(b"\r\n") {
        2
    } else if body_and_eol.ends_with(b"\n") || body_and_eol.ends_with(b"\r") {
        1
    } else {
        0
    }
}

/// The first colon outside double quotes.
pub(crate) fn colon(line: &[u8]) -> Option<usize> {
    let mut quoted = false;
    for (i, &b) in line.iter().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            b':' if !quoted => return Some(i),
            _ => {}
        }
    }
    None
}

pub(crate) fn has_word(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Whether the head of a line (everything before its first colon) declares quoted-printable.
fn is_quoted_printable(first_physical: &[u8]) -> bool {
    match colon(first_physical) {
        Some(c) => has_word(&first_physical[..c], b"QUOTED-PRINTABLE"),
        None => false,
    }
}

impl Document {
    /// Splits the text into lines. Never fails: a line that is not a property is kept as it is.
    pub fn parse(text: &[u8]) -> Document {
        let mut doc = Document {
            raw: text.to_vec(),
            lines: Vec::new(),
        };
        // Old Mac exports end lines with a lone CR.
        let eol_byte = if text.contains(&b'\n') { b'\n' } else { b'\r' };
        let mut pos = 0usize;
        let mut soft_break = false;
        let mut current_is_qp = false;
        while pos < text.len() {
            let end = match text[pos..].iter().position(|&b| b == eol_byte) {
                Some(i) => pos + i + 1,
                None => text.len(),
            };
            let physical = &text[pos..end];
            let body = &physical[..physical.len() - eol_len(physical)];
            let continues = soft_break || matches!(body.first(), Some(b' ' | b'\t'));
            match doc.lines.last_mut() {
                Some(last) if continues => last.end = end as u32,
                _ => {
                    doc.lines.push(Span {
                        start: pos as u32,
                        end: end as u32,
                    });
                    current_is_qp = is_quoted_printable(body);
                }
            }
            soft_break = current_is_qp && body.ends_with(b"=");
            pos = end;
        }
        doc
    }

    /// The exact bytes that were read.
    pub fn bytes(&self) -> &[u8] {
        &self.raw
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// The bytes of line `i`, folds and line ending included.
    pub fn line(&self, i: usize) -> Option<&[u8]> {
        let s = self.lines.get(i)?;
        Some(&self.raw[s.start as usize..s.end as usize])
    }

    /// Swaps the bytes of one line. Every other line keeps its bytes.
    pub fn replace_line(&mut self, i: usize, bytes: &[u8]) -> bool {
        let Some(&Span { start, end }) = self.lines.get(i) else {
            return false;
        };
        self.raw
            .splice(start as usize..end as usize, bytes.iter().copied());
        let delta = bytes.len() as i64 - (end - start) as i64;
        self.lines[i].end = (end as i64 + delta) as u32;
        for s in &mut self.lines[i + 1..] {
            s.start = (s.start as i64 + delta) as u32;
            s.end = (s.end as i64 + delta) as u32;
        }
        true
    }

    /// Line `i` unfolded and without its line ending.
    pub fn logical(&self, i: usize) -> Option<Cow<'_, [u8]>> {
        self.line(i).map(unfold)
    }

    /// Calls `f` for every line that reads as a property.
    pub fn for_each_prop(&self, mut f: impl FnMut(usize, &Prop<'_>)) {
        for i in 0..self.lines.len() {
            if let Some(l) = self.logical(i)
                && let Some(p) = Prop::parse(&l)
            {
                f(i, &p);
            }
        }
    }
}

/// Joins the physical lines of one logical line. A fold may fall inside a multi-byte character, so this works on
/// bytes.
pub(crate) fn unfold(line: &[u8]) -> Cow<'_, [u8]> {
    let first_end = line.iter().position(|&b| b == b'\n' || b == b'\r');
    let Some(first_end) = first_end else {
        return Cow::Borrowed(line);
    };
    let body_end = |s: &[u8]| s.len() - eol_len(s);
    // One physical line: only its ending comes off.
    let first_len = if line[first_end] == b'\r' && line.get(first_end + 1) == Some(&b'\n') {
        first_end + 2
    } else {
        first_end + 1
    };
    if first_len >= line.len() {
        return Cow::Borrowed(&line[..body_end(line)]);
    }
    let qp = is_quoted_printable(&line[..first_end]);
    let eol_byte = if line.contains(&b'\n') { b'\n' } else { b'\r' };
    let mut out: Vec<u8> = Vec::with_capacity(line.len());
    for (n, physical) in line.split_inclusive(|&b| b == eol_byte).enumerate() {
        let body = &physical[..body_end(physical)];
        if n == 0 {
            out.extend_from_slice(body);
        } else if qp && out.last() == Some(&b'=') {
            out.pop();
            out.extend_from_slice(body);
        } else {
            out.extend_from_slice(body.get(1..).unwrap_or_default());
        }
    }
    Cow::Owned(out)
}

pub(crate) fn split_unquoted(head: &[u8], sep: u8) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, &b) in head.iter().enumerate() {
        match b {
            b'"' => quoted = !quoted,
            _ if b == sep && !quoted => {
                out.push(&head[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&head[start..]);
    out
}

impl<'a> Prop<'a> {
    /// Reads `[group.]NAME[;param]*:value`. None when the line has no colon or no name.
    pub fn parse(logical: &'a [u8]) -> Option<Prop<'a>> {
        let c = colon(logical)?;
        let (head, value) = (&logical[..c], &logical[c + 1..]);
        let mut pieces = split_unquoted(head, b';').into_iter();
        let full = pieces.next()?;
        if full.is_empty() {
            return None;
        }
        let (group, name) = match full.iter().rposition(|&b| b == b'.') {
            Some(d) => (Some(&full[..d]), &full[d + 1..]),
            None => (None, full),
        };
        let params = pieces
            .map(|p| match p.iter().position(|&b| b == b'=') {
                Some(e) if !is_android_custom(p) => Param {
                    name: &p[..e],
                    value: &p[e + 1..],
                },
                _ => Param {
                    name: if is_android_custom(p) { p } else { b"TYPE" },
                    value: if is_android_custom(p) { b"" } else { p },
                },
            })
            .collect();
        Some(Prop {
            group,
            name,
            params,
            value,
        })
    }

    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name.as_bytes())
    }

    /// The first parameter with this name, quotes removed.
    pub fn param(&self, name: &str) -> Option<&'a [u8]> {
        self.params
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case(name.as_bytes()))
            .map(|p| unquote(p.value))
    }

    /// Every TYPE token, lower case. `TYPE=a,b`, `TYPE=a;TYPE=b` and the 2.1 bare words all count.
    pub fn types(&self) -> Vec<String> {
        let mut out = Vec::new();
        for p in &self.params {
            if !p.name.eq_ignore_ascii_case(b"TYPE") {
                continue;
            }
            // `TYPE="a,b"`, `TYPE="a","b"` and `TYPE=a,b` all list the same words.
            let words = split_unquoted(p.value, b',')
                .into_iter()
                .flat_map(|piece| unquote(piece).split(|&b| b == b','));
            for t in words {
                let t = String::from_utf8_lossy(unquote(t)).trim().to_lowercase();
                let encoding = matches!(
                    t.as_str(),
                    "quoted-printable" | "base64" | "b" | "8bit" | "7bit"
                );
                if !t.is_empty() && !encoding {
                    out.push(t);
                }
            }
        }
        out
    }

    /// PREF in a TYPE list or as `PREF=n` (vCard 4.0).
    pub fn is_preferred(&self) -> bool {
        self.types().iter().any(|t| t == "pref") || self.param("PREF").is_some()
    }

    /// The text of the value: quoted-printable and character set undone, escapes left in place.
    pub fn decoded(&self) -> String {
        codec::decode_text(
            self.value,
            self.is_quoted_printable(),
            self.param("CHARSET"),
        )
    }

    pub fn is_quoted_printable(&self) -> bool {
        self.params.iter().any(|p| {
            has_word(p.value, b"QUOTED-PRINTABLE")
                || p.name.eq_ignore_ascii_case(b"QUOTED-PRINTABLE")
        })
    }

    /// A single text value with its escapes undone.
    pub fn text(&self) -> String {
        codec::unescape(&self.decoded())
    }

    /// The value cut at `sep` where no backslash precedes it, then each part decoded. Cutting comes first because
    /// quoted-printable can encode the separator inside a part (`=3B`), which must not split it.
    fn split(&self, sep: u8) -> Vec<String> {
        let (qp, charset) = (self.is_quoted_printable(), self.param("CHARSET"));
        codec::split_unescaped_bytes(self.value, sep)
            .into_iter()
            .map(|part| codec::decode_text(part, qp, charset))
            .collect()
    }

    /// A structured value (N, ADR, ORG): split at unescaped semicolons, each part unescaped.
    pub fn components(&self) -> Vec<String> {
        self.split(b';')
            .iter()
            .map(|c| codec::unescape(c))
            .collect()
    }

    /// A list value (CATEGORIES, NICKNAME): split at unescaped commas.
    pub fn list(&self) -> Vec<String> {
        self.split(b',')
            .iter()
            .map(|c| codec::unescape(c).trim().to_string())
            .filter(|c| !c.is_empty())
            .collect()
    }
}

/// Android writes a custom label as one parameter: `X-Custom(CHARSET=UTF-8,ENCODING=QUOTED-PRINTABLE,B=C3=BCro)`.
pub(crate) fn is_android_custom(p: &[u8]) -> bool {
    p.len() > 9 && p[..9].eq_ignore_ascii_case(b"X-Custom(") && p.ends_with(b")")
}

/// The label an Android `X-Custom(...)` parameter carries.
pub fn android_custom_label(p: &Param<'_>) -> Option<String> {
    if !is_android_custom(p.name) {
        return None;
    }
    let inner = &p.name[9..p.name.len() - 1];
    let qp = has_word(inner, b"QUOTED-PRINTABLE");
    let label = inner.rsplit(|&b| b == b',').next()?;
    Some(codec::decode_text(label, qp, None))
}

pub(crate) fn unquote(v: &[u8]) -> &[u8] {
    if v.len() >= 2 && v[0] == b'"' && v[v.len() - 1] == b'"' {
        &v[1..v.len() - 1]
    } else {
        v
    }
}
