//! Text folding for search and a small collation for sorting and letter headings.
//!
//! Folding: compatibility decomposition, combining marks 0300 to 036F dropped, lower case, and a few letters that
//! do not decompose (ß, ø, æ, œ, đ, ð, ł, ı, þ, ħ) spelled as plain Latin.
//!
//! Collation, in four buckets that sort in this order:
//! 1. Latin letters, by the folded text.
//! 2. Other alphabets (Cyrillic, Greek, Hebrew, Arabic, Hangul, ...), by code point of the folded text. Hangul
//!    syllables fold to their jamo, which gives dictionary order and headings by initial consonant.
//! 3. Han characters and kana, by code point. Not by reading: no pinyin or kana order.
//! 4. Names that start with a digit or a symbol, and cards with no real name.
//!
//! Inside a name, runs of punctuation and spaces count as one space and digit runs compare by value.

use unicode_normalization::UnicodeNormalization;

/// A letter heading in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Heading(pub char);

impl Heading {
    /// Digits, symbols and cards with no real name.
    pub const SYMBOLS: Heading = Heading('#');
    /// Han characters and kana share one heading.
    pub const CJK: Heading = Heading('\u{6587}');
}

pub(crate) fn push_folded_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for d in std::iter::once(c).nfkd() {
        if ('\u{300}'..='\u{36F}').contains(&d) {
            continue;
        }
        for l in d.to_lowercase() {
            match l {
                '\u{DF}' => out.push_str("ss"),
                '\u{E6}' => out.push_str("ae"),
                '\u{153}' => out.push_str("oe"),
                '\u{F8}' => out.push('o'),
                '\u{111}' | '\u{F0}' => out.push('d'),
                '\u{142}' => out.push('l'),
                '\u{131}' => out.push('i'),
                '\u{FE}' => out.push_str("th"),
                '\u{127}' => out.push('h'),
                _ => out.push(l),
            }
        }
    }
}

/// Lower case with accents removed, everything else kept.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        push_folded_char(c, &mut out);
    }
    out
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3134F}'
        | '\u{FF66}'..='\u{FF9F}')
}

fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, '\u{C0}'..='\u{24F}' | '\u{250}'..='\u{2AF}' | '\u{1E00}'..='\u{1EFF}' | '\u{2C60}'..='\u{2C7F}' | '\u{A720}'..='\u{A7FF}')
}

/// What a name sorts under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameClass {
    /// A real name, company or nickname.
    Real,
    /// An email address, a phone number or a placeholder standing in for a name.
    Stand,
    /// Nothing on the card names it. Sorts after everything.
    Empty,
}

/// A sort key and the heading for one name text. Keys compare as plain strings.
pub fn collation(text: &str, class: NameClass) -> (String, Heading) {
    let folded = fold(text);
    let mut key = String::with_capacity(folded.len() + 4);
    let mut heading = None;
    let mut bucket = 4u8;
    let mut chars = folded.chars().peekable();
    let mut pending_space = false;
    let mut first = true;
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            let mut run = String::from(c);
            while let Some(&d) = chars.peek() {
                if !d.is_ascii_digit() {
                    break;
                }
                run.push(d);
                chars.next();
            }
            if first {
                bucket = 4;
                heading = Some(Heading::SYMBOLS);
            } else if pending_space {
                key.push(' ');
            }
            pending_space = false;
            let trimmed = run.trim_start_matches('0');
            let trimmed = if trimmed.is_empty() { "0" } else { trimmed };
            key.push('\u{1}');
            key.push(char::from_u32(0x40 + trimmed.len().min(0x3F) as u32).unwrap_or('~'));
            key.push_str(trimmed);
            first = false;
            continue;
        }
        if !c.is_alphanumeric() {
            pending_space = true;
            continue;
        }
        if first {
            let (b, h) = classify(c);
            bucket = b;
            heading = Some(h);
        } else if pending_space {
            key.push(' ');
        }
        pending_space = false;
        first = false;
        key.push(c);
    }
    if class != NameClass::Real || heading.is_none() {
        bucket = if class == NameClass::Empty { 5 } else { 4 };
        heading = Some(Heading::SYMBOLS);
    }
    let mut full = String::with_capacity(key.len() + 1);
    full.push(char::from(b'0' + bucket));
    full.push_str(&key);
    (full, heading.unwrap_or(Heading::SYMBOLS))
}

fn classify(c: char) -> (u8, Heading) {
    if is_latin(c) {
        let up = c.to_uppercase().next().unwrap_or(c);
        (1, Heading(up))
    } else if is_cjk(c) {
        (3, Heading::CJK)
    } else if c.is_alphabetic() {
        (2, Heading(initial_letter(c)))
    } else {
        (4, Heading::SYMBOLS)
    }
}

/// The heading letter of a non-Latin alphabetic character. A leading Hangul jamo shows as its compatibility
/// consonant with the doubled ones merged into the plain ones.
fn initial_letter(c: char) -> char {
    const INITIALS: [char; 19] = [
        '\u{3131}', '\u{3131}', '\u{3134}', '\u{3137}', '\u{3137}', '\u{3139}', '\u{3141}',
        '\u{3142}', '\u{3142}', '\u{3145}', '\u{3145}', '\u{3147}', '\u{3148}', '\u{3148}',
        '\u{314A}', '\u{314B}', '\u{314C}', '\u{314D}', '\u{314E}',
    ];
    if ('\u{1100}'..='\u{1112}').contains(&c) {
        return INITIALS[c as usize - 0x1100];
    }
    c.to_uppercase().next().unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schwa_names_sort_with_the_latin_names() {
        let (k, h) = collation("\u{18F}liyev", NameClass::Real);
        assert!(k.starts_with('1'), "{k:?}");
        assert_eq!(h, Heading('\u{18F}'));
        let (cyr, _) = collation("\u{418}\u{432}\u{430}\u{43d}", NameClass::Real);
        assert!(k < cyr);
    }
}
