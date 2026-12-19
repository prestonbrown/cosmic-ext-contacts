//! What a click on a field opens. Pure: the result names a URI to hand to the desktop or text to copy, and the
//! app does the opening.

use contacts_core::Address;

/// Which app shows a map.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MapChoice {
    /// An installed `geo:` handler, else OpenStreetMap in the browser.
    #[default]
    Automatic,
    OpenStreetMap,
    /// The app that handles `geo:`; nothing is offered when there is none.
    GeoApp,
}

/// Which schemes an installed app handles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handlers {
    pub tel: bool,
    pub sms: bool,
    pub geo: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// Show another contact's card.
    Show(contacts_core::ContactId),
    /// Hand this URI to the desktop.
    Open(String),
    /// Put this text on the clipboard.
    Copy(String),
}

/// Percent-encodes everything but unreserved characters.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `mailto:` for an address; `None` when the text holds no `@` or has an invisible character.
pub fn mail(address: &str) -> Option<Launch> {
    let a = address.trim();
    if !a.contains('@') || has_invisible(a) {
        return None;
    }
    // Keep the characters mail clients expect in an address.
    let mut out = String::from("mailto:");
    for b in a.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'@'
            | b'+'
            | b'!'
            | b'\'' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    Some(Launch::Open(out))
}

/// Characters that may sit between the digits of a phone number.
fn is_phone_separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '-' | '.' | '(' | ')' | '\u{a0}' | '\u{2010}' | '\u{2011}' | '\u{2013}'
    )
}

/// A phone number read strictly: what to dial, and an extension kept apart from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    /// An optional leading `+`, then digits, `*` and `#`.
    pub number: String,
    pub ext: Option<String>,
}

/// Splits a trailing extension (`x12`, `ext. 12`, `;ext=12`, `#12`) from the number before it.
fn split_extension(t: &str) -> (&str, Option<&str>) {
    const MARKERS: [&str; 5] = [";ext=", "ext.", "ext", "x", "#"];
    for (i, _) in t.char_indices() {
        let tail = &t[i..];
        for m in MARKERS {
            let Some(head) = tail.get(..m.len()) else {
                continue;
            };
            if !head.eq_ignore_ascii_case(m) {
                continue;
            }
            let digits = tail[m.len()..].trim_start_matches([' ', '=', ':']);
            if (1..=8).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
                return (t[..i].trim_end(), Some(digits));
            }
        }
    }
    (t, None)
}

/// The keypad digit for a letter.
fn keypad(c: char) -> char {
    match c.to_ascii_uppercase() {
        'A'..='C' => '2',
        'D'..='F' => '3',
        'G'..='I' => '4',
        'J'..='L' => '5',
        'M'..='O' => '6',
        'P'..='S' => '7',
        'T'..='V' => '8',
        _ => '9',
    }
}

/// Reads text as one dialable number. `None` when anything else is in it: a second number, words, a stray sign, an
/// invisible character. Letters count only in a full vanity number (`1-800-FLOWERS`: digits first, then four or more
/// letters to the end, ten or eleven keys in all).
pub fn parse_phone(text: &str) -> Option<Phone> {
    let t = text.trim();
    if has_invisible(t) {
        return None;
    }
    let (main, ext) = split_extension(t);
    // `+44 (0)20`: the zero in parentheses is dialed only without the country code.
    let main = if main.starts_with('+') {
        main.replacen("(0)", "", 1)
    } else {
        main.to_string()
    };
    let mut number = String::new();
    let mut keys = 0;
    let mut letters = 0;
    let mut digits_before_letters = 0;
    for (i, c) in main.chars().enumerate() {
        match c {
            '+' if i == 0 => number.push('+'),
            '0'..='9' if letters == 0 => {
                number.push(c);
                keys += 1;
                digits_before_letters += 1;
            }
            '*' | '#' if letters == 0 => number.push(c),
            'a'..='z' | 'A'..='Z' => {
                number.push(keypad(c));
                keys += 1;
                letters += 1;
            }
            c if is_phone_separator(c) => {}
            _ => return None,
        }
    }
    if letters > 0 {
        let all_keys = (10..=11).contains(&keys);
        let eleven_ok = keys == 10 || number.trim_start_matches('+').starts_with('1');
        if letters < 4 || digits_before_letters < 3 || !all_keys || !eleven_ok {
            return None;
        }
    } else if keys == 0 || keys > 15 {
        return None;
    }
    Some(Phone {
        number,
        ext: ext.map(str::to_string),
    })
}

fn dial_text(n: &str) -> String {
    n.replace('#', "%23")
}

/// `tel:` for a number; an extension goes after `;ext=`.
pub fn call(number: &str, handlers: Handlers) -> Option<Launch> {
    let p = parse_phone(number).filter(|_| handlers.tel)?;
    let ext = p.ext.map(|e| format!(";ext={e}")).unwrap_or_default();
    Some(Launch::Open(format!("tel:{}{ext}", dial_text(&p.number))))
}

/// `sms:` for a number. A number with an extension reaches a desk, not a phone, so it gets none.
pub fn message(number: &str, handlers: Handlers) -> Option<Launch> {
    let p = parse_phone(number).filter(|p| handlers.sms && p.ext.is_none())?;
    Some(Launch::Open(format!("sms:{}", dial_text(&p.number))))
}

/// Whether the text holds a control character or an invisible formatting character, among them the ones that
/// reorder the text around them.
pub fn has_invisible(text: &str) -> bool {
    text.chars().any(is_invisible)
}

fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// The text as a person can read it: every invisible character written as `<U+202E>`.
pub fn escape_invisible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_invisible(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// A name without the characters that override the direction of the text around it (overrides, embeddings and
/// isolates). Marks and joiners stay, so right-to-left names read as written.
pub fn strip_direction_overrides(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .collect()
}

/// A web link; `None` for an invisible character. Only `http` and `https` open; a bare host is taken as `https`.
pub fn web(url: &str) -> Option<Launch> {
    let u = url.trim();
    if u.is_empty() || has_invisible(u) || u.contains(' ') {
        return None;
    }
    let lower = u.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Some(Launch::Open(u.to_string()));
    }
    // Another scheme (`javascript:`, `file:`, `tel:`) does not open from here.
    if let Some(colon) = u.find(':') {
        let scheme = &u[..colon];
        if !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b))
        {
            let rest = &u[colon + 1..];
            // `example.test:8080` is a host and port, not a scheme.
            let port =
                scheme.contains('.') && rest.bytes().next().is_some_and(|b| b.is_ascii_digit());
            if !port {
                return None;
            }
        }
    }
    Some(Launch::Open(format!("https://{u}")))
}

/// A map for an address, as the setting chooses. `None` when there is no address text or no way to show it.
pub fn map(address: &Address, choice: MapChoice, handlers: Handlers) -> Option<Launch> {
    let line = address.one_line();
    if line.trim().is_empty() || has_invisible(&line) {
        return None;
    }
    let q = encode(&line);
    let geo = || Launch::Open(format!("geo:0,0?q={q}"));
    let osm = || Launch::Open(format!("https://www.openstreetmap.org/search?query={q}"));
    match choice {
        MapChoice::Automatic => Some(if handlers.geo { geo() } else { osm() }),
        MapChoice::OpenStreetMap => Some(osm()),
        MapChoice::GeoApp => handlers.geo.then(geo),
    }
}

pub fn copy(text: &str) -> Launch {
    Launch::Copy(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Handlers = Handlers {
        tel: true,
        sms: true,
        geo: true,
    };
    const NONE: Handlers = Handlers {
        tel: false,
        sms: false,
        geo: false,
    };

    fn open(s: &str) -> Option<Launch> {
        Some(Launch::Open(s.to_string()))
    }

    #[test]
    fn mail_opens_a_mailto_link_and_keeps_plus_addressing() {
        assert_eq!(mail("ann@example.test"), open("mailto:ann@example.test"));
        assert_eq!(
            mail(" ann+news@example.test "),
            open("mailto:ann+news@example.test")
        );
        assert_eq!(mail("a b@example.test"), open("mailto:a%20b@example.test"));
    }

    #[test]
    fn mail_refuses_text_that_is_not_an_address() {
        assert_eq!(mail("no at sign"), None);
        assert_eq!(mail("a@b\nBcc: x@y"), None);
    }

    #[test]
    fn call_and_message_need_a_handler_and_strip_formatting() {
        assert_eq!(call("+1 (555) 010-0123", ALL), open("tel:+15550100123"));
        assert_eq!(message("555 0100", ALL), open("sms:5550100"));
        assert_eq!(call("555 0100", NONE), None);
        assert_eq!(message("555 0100", Handlers { sms: false, ..ALL }), None);
        assert_eq!(call("n/a", ALL), None);
    }

    #[test]
    fn a_number_is_read_strictly() {
        let cases: &[(&str, Option<&str>)] = &[
            ("555.0100", Some("tel:5550100")),
            ("(555) 010\u{a0}0100", Some("tel:5550100100")),
            ("555 0100 x12", Some("tel:5550100;ext=12")),
            ("555 0100 X12", Some("tel:5550100;ext=12")),
            ("555 0100 ext. 12", Some("tel:5550100;ext=12")),
            ("555 0100 ext 12", Some("tel:5550100;ext=12")),
            ("555-0100;ext=12", Some("tel:5550100;ext=12")),
            ("555-0100 #12", Some("tel:5550100;ext=12")),
            ("*123#", Some("tel:*123%23")),
            ("+44 (0)20 7946 0000", Some("tel:+442079460000")),
            ("(0)20 7946 0000", Some("tel:02079460000")),
            ("911", Some("tel:911")),
            ("555 0100 / 555 0200", None),
            ("555 0100, 555 0200", None),
            ("555 0100 or 555 0200", None),
            ("555 0100 ask for Bob", None),
            ("555+0100", None),
            ("5550100\u{202e}", None),
            ("12345678901234567", None),
            ("", None),
            ("x12", None),
            ("1-800-FLOWERS", Some("tel:18003569377")),
            ("+1 800 flowers", Some("tel:+18003569377")),
            ("800-GO-FEDEX", Some("tel:8004633339")),
            ("555-CATS", None),
            ("12-ABCDEFGH", None),
            ("8001234-ABC", None),
            ("22-8001234567", Some("tel:228001234567")),
            ("call me", None),
            ("555 0100 home", None),
            ("1-800-FLOWERS-NOW", None),
        ];
        for (text, want) in cases {
            assert_eq!(
                call(text, ALL),
                want.map(|w| Launch::Open(w.into())),
                "{text}"
            );
        }
    }

    #[test]
    fn a_number_with_an_extension_gets_no_message() {
        assert_eq!(message("555 0100 x12", ALL), None);
        assert_eq!(message("1-800-FLOWERS", ALL), open("sms:18003569377"));
    }

    #[test]
    fn invisible_characters_are_written_out() {
        assert_eq!(
            escape_invisible("https://evil.test/\u{202e}tset.knab"),
            "https://evil.test/<U+202E>tset.knab"
        );
        assert_eq!(
            escape_invisible("a\u{200b}b\u{feff}c\u{7}"),
            "a<U+200B>b<U+FEFF>c<U+0007>"
        );
        assert_eq!(escape_invisible("Москва \u{5d0}"), "Москва \u{5d0}");
        assert!(has_invisible("a\u{2066}b"));
        assert!(!has_invisible("plain text"));
    }

    #[test]
    fn values_with_invisible_characters_open_nothing() {
        assert_eq!(web("https://evil.test/\u{202e}tset.knab//:sptth"), None);
        assert_eq!(mail("ann@\u{202e}tset.elpmaxe\u{202c}.evil.test"), None);
        assert_eq!(mail("ann@exa\u{200b}mple.test"), None);
        assert_eq!(call("555\u{200d}0100", ALL), None);
        let a = Address {
            street: "1 Main St\u{202e}".into(),
            ..Address::default()
        };
        assert_eq!(map(&a, MapChoice::OpenStreetMap, ALL), None);
    }

    #[test]
    fn names_lose_only_overrides_embeddings_and_isolates() {
        assert_eq!(
            strip_direction_overrides("A\u{202e}nn\u{2066}x\u{2069}\u{202c}"),
            "Annx"
        );
        let hebrew = "\u{5d3}\u{5e0}\u{5d9}\u{200f}\u{5dc}";
        assert_eq!(strip_direction_overrides(hebrew), hebrew);
        assert_eq!(
            strip_direction_overrides("\u{200d}\u{61c}"),
            "\u{200d}\u{61c}"
        );
    }

    #[test]
    fn mail_encodes_what_would_add_a_header_or_a_body() {
        assert_eq!(mail("a?cc=x@y.test"), open("mailto:a%3Fcc%3Dx@y.test"));
        assert_eq!(mail("a&b@y.test"), open("mailto:a%26b@y.test"));
        assert_eq!(mail("100%@y.test"), open("mailto:100%25@y.test"));
        assert_eq!(mail("a,b@y.test"), open("mailto:a%2Cb@y.test"));
        assert_eq!(mail("a;b@y.test"), open("mailto:a%3Bb@y.test"));
        assert_eq!(mail("a#b@y.test"), open("mailto:a%23b@y.test"));
        assert_eq!(mail("o'a+t!@y.test"), open("mailto:o'a+t!@y.test"));
    }

    #[test]
    fn web_opens_http_and_https_and_adds_https_to_a_bare_host() {
        assert_eq!(
            web("https://example.test/a?b=1"),
            open("https://example.test/a?b=1")
        );
        assert_eq!(web("HTTP://Example.test"), open("HTTP://Example.test"));
        assert_eq!(web("example.test/page"), open("https://example.test/page"));
        assert_eq!(
            web("example.test:8080/x"),
            open("https://example.test:8080/x")
        );
    }

    #[test]
    fn web_refuses_other_schemes_and_odd_text() {
        assert_eq!(web("javascript:alert(1)"), None);
        assert_eq!(web("file:///etc/passwd"), None);
        assert_eq!(web("tel:5550100"), None);
        assert_eq!(web(""), None);
        assert_eq!(web("exa mple.test"), None);
        assert_eq!(web("https://example.test/\nx"), None);
        assert_eq!(web("https://example.test/\u{7f}"), None);
    }

    fn home() -> Address {
        Address {
            street: "1 Main St".into(),
            locality: "Sampletown".into(),
            ..Address::default()
        }
    }

    #[test]
    fn map_follows_the_setting() {
        let a = home();
        let osm = open("https://www.openstreetmap.org/search?query=1%20Main%20St%2C%20Sampletown");
        let geo = open("geo:0,0?q=1%20Main%20St%2C%20Sampletown");
        assert_eq!(map(&a, MapChoice::Automatic, ALL), geo);
        assert_eq!(map(&a, MapChoice::Automatic, NONE), osm);
        assert_eq!(map(&a, MapChoice::OpenStreetMap, ALL), osm);
        assert_eq!(map(&a, MapChoice::GeoApp, ALL), geo);
        assert_eq!(map(&a, MapChoice::GeoApp, NONE), None);
    }

    #[test]
    fn map_needs_an_address() {
        assert_eq!(map(&Address::default(), MapChoice::Automatic, ALL), None);
    }

    #[test]
    fn non_latin_text_is_encoded_as_utf8() {
        assert_eq!(encode("Москва"), "%D0%9C%D0%BE%D1%81%D0%BA%D0%B2%D0%B0");
    }

    #[test]
    fn copy_keeps_the_text_as_shown() {
        assert_eq!(copy("+1 555 0100"), Launch::Copy("+1 555 0100".into()));
    }
}
