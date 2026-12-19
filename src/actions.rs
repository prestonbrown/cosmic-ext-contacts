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

/// `mailto:` for an address; `None` when the text holds no `@` or has a control character.
pub fn mail(address: &str) -> Option<Launch> {
    let a = address.trim();
    if !a.contains('@') || a.chars().any(char::is_control) {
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

/// The dialable part of a phone number: digits, `+`, `*` and `#`.
pub fn dial(number: &str) -> String {
    number
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#'))
        .collect()
}

pub fn call(number: &str, handlers: Handlers) -> Option<Launch> {
    let n = dial(number);
    (handlers.tel && !n.is_empty()).then(|| Launch::Open(format!("tel:{n}")))
}

pub fn message(number: &str, handlers: Handlers) -> Option<Launch> {
    let n = dial(number);
    (handlers.sms && !n.is_empty()).then(|| Launch::Open(format!("sms:{n}")))
}

/// A web link. Only `http` and `https` open; a bare host is taken as `https`.
pub fn web(url: &str) -> Option<Launch> {
    let u = url.trim();
    if u.is_empty() || u.chars().any(|c| c.is_control() || c == ' ') {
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
    if line.trim().is_empty() {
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
