//! Byte-level decoding for vCard values: quoted-printable, character sets, base64 and text escapes.

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Undoes `=XX` escapes. A stray `=` stays as it is.
pub fn quoted_printable(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        if v[i] == b'='
            && let (Some(h), Some(l)) = (
                v.get(i + 1).and_then(|&b| hex(b)),
                v.get(i + 2).and_then(|&b| hex(b)),
            )
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(v[i]);
        i += 1;
    }
    out
}

/// Windows-1252 for 0x80..=0x9F; every other byte maps to the code point of the same number.
const CP1252: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2C6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2DC}', '\u{2122}', '\u{161}', '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

fn single_byte(v: &[u8]) -> String {
    v.iter()
        .map(|&b| match b {
            0x80..=0x9F => CP1252[(b - 0x80) as usize],
            _ => char::from(b),
        })
        .collect()
}

/// Bytes to text. Valid UTF-8 is taken as UTF-8 whatever the label says, because exports mislabel it. Anything else
/// is read in the character set the label names, and when the label is missing, unknown or does not fit the bytes, as
/// Windows-1252, which maps every byte to a character so that none is lost.
pub fn decode_bytes(v: &[u8], charset: Option<&[u8]>) -> String {
    if let Ok(s) = std::str::from_utf8(v) {
        return s.to_string();
    }
    charset
        .and_then(encoding_rs::Encoding::for_label)
        .and_then(|e| e.decode_without_bom_handling_and_without_replacement(v))
        .map_or_else(
            || {
                v.utf8_chunks()
                    .map(|c| format!("{}{}", c.valid(), single_byte(c.invalid())))
                    .collect()
            },
            |s| s.into_owned(),
        )
}

pub fn decode_text(v: &[u8], qp: bool, charset: Option<&[u8]>) -> String {
    if qp {
        decode_bytes(&quoted_printable(v), charset)
    } else {
        decode_bytes(v, charset)
    }
}

/// Undoes `\n`, `\N`, `\,`, `\;`, `\\` and any other `\x`. A trailing backslash stays.
pub fn unescape(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

/// Splits at `sep` where a backslash does not precede it. The parts keep their escapes.
pub fn split_unescaped_bytes(v: &[u8], sep: u8) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let (mut start, mut escaped) = (0, false);
    for (i, &b) in v.iter().enumerate() {
        if escaped {
            escaped = false;
        } else if b == b'\\' {
            escaped = true;
        } else if b == sep {
            out.push(&v[start..i]);
            start = i + 1;
        }
    }
    out.push(&v[start..]);
    out
}

/// Base64 with whitespace ignored and padding optional. None on any other character.
pub fn base64(v: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(v.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &b in v {
        let d = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(d);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with padding and no line breaks.
pub fn base64_encode(v: &[u8]) -> String {
    let mut out = String::with_capacity(v.len().div_ceil(3) * 4);
    for chunk in v.chunks(3) {
        let n = chunk.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..=chunk.len() {
            out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
        for _ in chunk.len()..3 {
            out.push('=');
        }
    }
    out
}
