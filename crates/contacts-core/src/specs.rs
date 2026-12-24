//! How each kind of repeated field is written: its property, the value text, which lines can be rewritten in
//! place, and the small line builders the editor shares.

use crate::form::Item;
use crate::form::ListKind;
use crate::model::{Address, PartialDate, Related};
use crate::write::{RawLine, Version, encode_b64, escape};

/// What a value needs written besides its text.
pub(crate) struct Enc {
    pub text: String,
    pub set: Vec<(&'static str, String)>,
    pub remove: Vec<&'static str>,
}

impl Enc {
    pub(crate) fn text(t: String) -> Enc {
        Enc {
            text: t,
            set: Vec::new(),
            remove: Vec::new(),
        }
    }
}

/// The property name for a new line and the parameters it needs.
pub(crate) type NewProp = (&'static str, Vec<(&'static str, String)>);

pub(crate) struct Spec<'s, T> {
    pub kind: ListKind,
    /// The property name for a new line, and parameters it needs.
    pub new_prop: &'s dyn Fn(&Item<T>, Version) -> NewProp,
    /// Whether a line with this name can be rewritten in place; the flag says the label changes.
    pub in_place: &'s dyn Fn(&str, bool) -> bool,
    pub encode: &'s dyn Fn(&T, Version, Option<&RawLine>) -> Enc,
    /// A value with nothing in it is not written.
    pub blank: &'s dyn Fn(&T) -> bool,
}

pub(crate) fn unescape_value(rl: &RawLine) -> String {
    let p = RawLine::to_bytes(rl, b"\n", b"");
    crate::document::Prop::parse(&p)
        .map(|p| p.text())
        .unwrap_or_default()
}

pub(crate) fn apply_enc(rl: &mut RawLine, enc: &Enc, version: Version) {
    for r in &enc.remove {
        rl.remove_param(r);
    }
    for (k, v) in &enc.set {
        rl.set_param(k, v);
    }
    rl.set_text(&enc.text, version);
}

pub(crate) fn set_pref(rl: &mut RawLine, on: bool, version: Version) {
    rl.filter_types(|w| w == "pref", version);
    rl.remove_param("PREF");
    if on {
        if version == Version::V40 {
            rl.set_param("PREF", "1");
        } else {
            rl.add_types(&["PREF"], version);
        }
    }
}

pub(crate) fn photo_line(bytes: &[u8], mime: &str, version: Version) -> RawLine {
    let sub = mime.rsplit('/').next().unwrap_or(mime);
    let word = sub.to_ascii_uppercase();
    let b64 = encode_b64(bytes);
    let mut rl = RawLine::new(None, "PHOTO");
    match version {
        Version::V40 => {
            rl.value = format!("data:image/{};base64,{b64}", sub.to_ascii_lowercase()).into_bytes();
        }
        Version::V30 => {
            rl.tokens.push(b"ENCODING=b".to_vec());
            rl.tokens.push(format!("TYPE={word}").into_bytes());
            rl.value = b64.into_bytes();
        }
        Version::V21 => {
            rl.tokens.push(b"ENCODING=BASE64".to_vec());
            rl.tokens.push(word.into_bytes());
            rl.value = b64.into_bytes();
        }
    }
    rl
}

pub(crate) fn date_enc(d: &PartialDate, version: Version) -> Enc {
    let mut e = Enc::text(String::new());
    match (d.year, version) {
        (Some(y), Version::V40) => e.text = format!("{y:04}{:02}{:02}", d.month, d.day),
        (Some(_), _) => e.text = d.to_string(),
        (None, Version::V40) => e.text = format!("--{:02}{:02}", d.month, d.day),
        (None, _) => {
            e.text = format!("1604-{:02}-{:02}", d.month, d.day);
            e.set.push(("X-APPLE-OMIT-YEAR", "1604".into()));
        }
    }
    if e.set.is_empty() {
        e.remove.push("X-APPLE-OMIT-YEAR");
    }
    e
}

pub(crate) fn plain(t: &str, v: Version) -> Enc {
    Enc::text(escape(t.trim(), v))
}

pub(crate) fn phone_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Phones,
        new_prop: &|_, _| ("TEL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "TEL",
        encode: &|v, ver, old| {
            let uri = old
                .is_some_and(|o| o.value.len() >= 4 && o.value[..4].eq_ignore_ascii_case(b"tel:"));
            if !uri {
                return plain(v, ver);
            }
            // A `;` in the number would read back as the start of a URI parameter, and a backslash or line break is
            // not a URI character at all, so such a value is written as plain text.
            let t = v.trim().replace(' ', "-");
            let number = t.split_once("-x").map_or(&t[..], |(n, _)| n);
            if number.contains(';') || t.chars().any(|c| c == '\\' || c.is_control()) {
                let mut enc = plain(v, ver);
                enc.remove.push("VALUE");
                return enc;
            }
            Enc::text(match t.split_once("-x") {
                Some((n, ext)) => format!("tel:{n};ext={ext}"),
                None => format!("tel:{t}"),
            })
        },
    }
}

pub(crate) fn email_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Emails,
        new_prop: &|_, _| ("EMAIL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "EMAIL",
        encode: &|v, ver, _| plain(v, ver),
    }
}

pub(crate) fn url_spec<'s>() -> Spec<'s, String> {
    Spec {
        kind: ListKind::Urls,
        new_prop: &|_, _| ("URL", vec![]),
        blank: &|v| v.trim().is_empty(),
        in_place: &|n, _| n == "URL",
        encode: &|v, ver, _| plain(v, ver),
    }
}

pub(crate) fn address_spec<'s>() -> Spec<'s, Address> {
    Spec {
        kind: ListKind::Addresses,
        new_prop: &|_, _| ("ADR", vec![]),
        blank: &|a| a.is_empty(),
        in_place: &|n, _| n == "ADR",
        encode: &|a, v, _| {
            let parts = [
                &a.po_box,
                &a.extended,
                &a.street,
                &a.locality,
                &a.region,
                &a.postal_code,
                &a.country,
            ];
            Enc {
                // A 4.0 `LABEL` parameter holds the old address text.
                remove: vec!["LABEL"],
                ..Enc::text(
                    parts
                        .iter()
                        .map(|p| escape(p.trim(), v))
                        .collect::<Vec<_>>()
                        .join(";"),
                )
            }
        },
    }
}

pub(crate) fn date_spec<'s>() -> Spec<'s, PartialDate> {
    Spec {
        kind: ListKind::Dates,
        new_prop: &|e, v| {
            if v == Version::V40 && e.label.name == "anniversary" && !e.label.custom {
                ("ANNIVERSARY", vec![])
            } else {
                ("X-ABDATE", vec![])
            }
        },
        blank: &|d| !d.is_complete(),
        in_place: &|n, label_changed| match n {
            "X-ABDATE" => true,
            "ANNIVERSARY" | "X-EVOLUTION-ANNIVERSARY" => !label_changed,
            _ => false,
        },
        encode: &|d, v, _| date_enc(d, v),
    }
}

pub(crate) fn related_spec<'s>() -> Spec<'s, Related> {
    Spec {
        kind: ListKind::Related,
        new_prop: &|e, _| match e.value.reference {
            Some(_) => ("RELATED", vec![("VALUE", "uri".to_string())]),
            None => ("X-ABRELATEDNAMES", vec![]),
        },
        blank: &|r| r.name.trim().is_empty() && r.reference.is_none(),
        in_place: &|n, label_changed| match n {
            "X-ABRELATEDNAMES" | "RELATED" => true,
            "X-EVOLUTION-SPOUSE" | "X-EVOLUTION-MANAGER" | "X-EVOLUTION-ASSISTANT" => {
                !label_changed
            }
            _ => false,
        },
        encode: &|r, v, _| match &r.reference {
            Some(u) => Enc {
                set: vec![("VALUE", "uri".to_string())],
                ..Enc::text(escape(u.trim(), v))
            },
            None => Enc {
                remove: vec!["VALUE"],
                ..plain(&r.name, v)
            },
        },
    }
}
