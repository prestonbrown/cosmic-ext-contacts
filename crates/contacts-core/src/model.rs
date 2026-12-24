//! The read-only contact model, built from a document. Anything that does not read cleanly stays in the document
//! and is left out here.

use std::fmt;

use crate::codec;
use crate::collate::fold;
use crate::document::{Document, Prop, android_custom_label};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Person,
    Company,
    /// An Evolution contact list: a card whose addresses are its members.
    MailingList,
    /// An Apple-style group card.
    AppleGroup,
}

/// Where the display name came from, so a view can style the weak ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NameSource {
    #[default]
    Name,
    Company,
    Nickname,
    Email,
    Phone,
    /// Nothing on the card could name it; the display name is a placeholder.
    Unnamed,
}

pub const UNNAMED: &str = "Unnamed";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameParts {
    pub prefix: String,
    pub given: String,
    pub additional: String,
    pub family: String,
    pub suffix: String,
}

/// A label as shown: lower-case words for the known ones (`home`, `work`, `mobile`, `home fax`, `spouse`), the
/// user's own text for a custom one, empty for none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Label {
    pub name: String,
    pub custom: bool,
}

impl Label {
    pub fn known(name: &str) -> Label {
        Label {
            name: name.to_string(),
            custom: false,
        }
    }
    pub fn custom(name: &str) -> Label {
        Label {
            name: name.to_string(),
            custom: true,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Labeled<T> {
    pub value: T,
    pub label: Label,
    pub preferred: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub po_box: String,
    pub extended: String,
    pub street: String,
    pub locality: String,
    pub region: String,
    pub postal_code: String,
    pub country: String,
}

impl Address {
    pub fn is_empty(&self) -> bool {
        self.parts().iter().all(|p| p.is_empty())
    }
    pub(crate) fn parts_for_key(&self) -> String {
        self.parts()
            .iter()
            .map(|p| p.trim().replace("\r\n", "\n"))
            .collect::<Vec<_>>()
            .join("\u{1f}")
    }
    fn parts(&self) -> [&str; 7] {
        [
            &self.po_box,
            &self.extended,
            &self.street,
            &self.locality,
            &self.region,
            &self.postal_code,
            &self.country,
        ]
    }
    /// The non-empty parts joined with commas, newlines in the street turned into commas.
    pub fn one_line(&self) -> String {
        self.parts()
            .iter()
            .filter(|p| !p.is_empty())
            .map(|p| p.replace('\n', ", "))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A date that may lack its year (a birthday kept without one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartialDate {
    pub year: Option<u16>,
    pub month: u8,
    pub day: u8,
}

/// The year Apple writes when the user left the year out.
const APPLE_NO_YEAR: u16 = 1604;

impl PartialDate {
    /// Whether both month and day are there. A form holds 0 for one not picked yet; such a date is not written.
    pub fn is_complete(&self) -> bool {
        self.month != 0 && self.day != 0
    }

    /// Reads `19800402`, `1980-04-02`, `--0402`, `--04-02` and any of them followed by a time. The year is dropped
    /// when `omit_year` is set, when it is 1604 (Apple's marker) or 0.
    pub fn parse(text: &str, omit_year: bool) -> Option<PartialDate> {
        let t = text.trim();
        let t = t.split(['T', 't', ' ']).next()?;
        // Every slice below is by byte position, which only holds for ASCII.
        if !t.is_ascii() {
            return None;
        }
        let digits = |s: &str| -> Option<u32> {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok())?
        };
        let (year, month, day) = if let Some(rest) = t.strip_prefix("--") {
            let rest = rest.replace('-', "");
            if rest.len() != 4 {
                return None;
            }
            (None, digits(&rest[..2])?, digits(&rest[2..])?)
        } else {
            let compact = t.replace('-', "");
            if compact.len() != 8 {
                return None;
            }
            let y = digits(&compact[..4])?;
            (Some(y), digits(&compact[4..6])?, digits(&compact[6..])?)
        };
        let year = year
            .filter(|&y| y != 0 && y != u32::from(APPLE_NO_YEAR) && !omit_year)
            .map(|y| y as u16);
        if !(1..=12).contains(&month) || day < 1 || day > days_in_month(month, year) {
            return None;
        }
        Some(PartialDate {
            year,
            month: month as u8,
            day: day as u8,
        })
    }
}

/// The days in a month; February has 29 when the year is unknown or a leap year.
fn days_in_month(month: u32, year: Option<u16>) -> u32 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 => match year {
            Some(y) if !(y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)) => 28,
            _ => 29,
        },
        _ => 31,
    }
}

impl fmt::Display for PartialDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.year {
            Some(y) => write!(f, "{y:04}-{:02}-{:02}", self.month, self.day),
            None => write!(f, "--{:02}-{:02}", self.month, self.day),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Organization {
    pub name: String,
    pub units: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Related {
    /// The person's name; empty when the card only holds a reference.
    pub name: String,
    /// A `urn:uuid:` or other URI naming another card.
    pub reference: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Im {
    pub service: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Social {
    pub service: String,
    pub user: String,
    pub url: String,
}

/// A member of a mailing list or an Apple group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub email: String,
    /// The member's contact UID, when the card names it.
    pub uid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Photo {
    /// Image data on line `line` of the document. Decode it with `Card::photo_bytes`.
    Embedded { line: usize, mime: Option<String> },
    /// A web or file location.
    Location(String),
}

/// Which document line each part of the contact was read from, so an edit can find the lines it must change.
/// The `phones`, `emails`, ... lists run parallel to the contact's lists of the same name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub name: Option<usize>,
    pub full_name: Option<usize>,
    pub organization: Option<usize>,
    pub title: Option<usize>,
    pub role: Option<usize>,
    pub birthday: Option<usize>,
    pub nicknames: Vec<usize>,
    pub notes: Vec<usize>,
    pub categories: Vec<usize>,
    pub phones: Vec<usize>,
    pub emails: Vec<usize>,
    pub addresses: Vec<usize>,
    pub urls: Vec<usize>,
    pub dates: Vec<usize>,
    pub related: Vec<usize>,
    pub photos: Vec<usize>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contact {
    pub uid: String,
    pub kind: Kind,
    pub display_name: String,
    pub name_source: NameSource,
    pub name: NameParts,
    /// The card's FN text, trimmed.
    pub full_name: String,
    pub nicknames: Vec<String>,
    pub organization: Organization,
    pub title: String,
    pub role: String,
    pub phones: Vec<Labeled<String>>,
    pub emails: Vec<Labeled<String>>,
    pub addresses: Vec<Labeled<Address>>,
    pub urls: Vec<Labeled<String>>,
    pub birthday: Option<PartialDate>,
    pub dates: Vec<Labeled<PartialDate>>,
    pub related: Vec<Labeled<Related>>,
    pub messaging: Vec<Labeled<Im>>,
    pub social: Vec<Social>,
    pub notes: String,
    pub categories: Vec<String>,
    pub members: Vec<Member>,
    pub photo: Option<Photo>,
    pub revision: String,
    pub lines: Lines,
}

impl Contact {
    /// The preferred value, or the first.
    pub fn primary<T>(list: &[Labeled<T>]) -> Option<&Labeled<T>> {
        list.iter().find(|l| l.preferred).or(list.first())
    }
}

/// `_$!<Home>!$_` as Apple writes its built-in labels.
fn apple_label(text: &str) -> Option<String> {
    let inner = text.strip_prefix("_$!<")?.strip_suffix(">!$_")?;
    Some(match inner.to_lowercase().as_str() {
        "homefax" => "home fax".into(),
        "workfax" => "work fax".into(),
        "otherfax" => "other fax".into(),
        "homepage" => "home page".into(),
        "domesticpartner" => "domestic partner".into(),
        other => other.to_string(),
    })
}

fn label_from_text(text: &str) -> Label {
    let t = text.trim();
    match apple_label(t) {
        Some(n) => Label::known(&n),
        None if t.is_empty() => Label::default(),
        None => Label::custom(t),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Phone,
    Email,
    Other,
}

/// TYPE words that say nothing about which kind of entry a line is.
pub(crate) const NON_LABEL_TYPES: [&str; 12] = [
    "pref",
    "internet",
    "voice",
    "msg",
    "text",
    "textphone",
    "video",
    "pcs",
    "bbs",
    "modem",
    "car",
    "isdn",
];

/// The label a TYPE list implies. Words that say nothing about the kind of entry (`internet`, `voice`) are skipped.
fn label_from_types(types: &[String], field: Field) -> Label {
    let has = |w: &str| types.iter().any(|t| t == w);
    if field == Field::Phone {
        if has("fax") {
            return Label::known(if has("home") {
                "home fax"
            } else if has("work") {
                "work fax"
            } else {
                "fax"
            });
        }
        for (word, name) in [
            ("cell", "mobile"),
            ("iphone", "iphone"),
            ("pager", "pager"),
            ("main", "main"),
        ] {
            if has(word) {
                return Label::known(name);
            }
        }
    }
    for w in ["home", "work", "other"] {
        if has(w) {
            return Label::known(w);
        }
    }
    let skip = NON_LABEL_TYPES;
    match types.iter().find(|t| !skip.contains(&t.as_str())) {
        Some(t) if field != Field::Phone || t != "x-custom" => Label::custom(t),
        _ => Label::default(),
    }
}

/// Everything about one property needed to label it: its own parameters, Apple's `item1.X-ABLabel` in its group.
struct Labeler {
    /// Lower-cased group and the label text of its X-ABLabel.
    group_labels: Vec<(Vec<u8>, String)>,
}

impl Labeler {
    fn of(&self, p: &Prop<'_>, field: Field) -> Label {
        if let Some(g) = p.group {
            let g = g.to_ascii_lowercase();
            if let Some((_, text)) = self.group_labels.iter().find(|(k, _)| *k == g) {
                let l = label_from_text(text);
                if !l.name.is_empty() {
                    return l;
                }
            }
        }
        if let Some(custom) = p.params.iter().find_map(android_custom_label) {
            return Label::custom(&custom);
        }
        label_from_types(&p.types(), field)
    }
}

fn strip_scheme<'a>(v: &'a str, scheme: &str) -> &'a str {
    match v.get(..scheme.len()) {
        Some(h) if h.eq_ignore_ascii_case(scheme) => &v[scheme.len()..],
        _ => v,
    }
}

/// `tel:+1-555-0180;ext=12` reads `+1-555-0180 x12`.
fn phone_value(p: &Prop<'_>) -> String {
    let text = p.text();
    let t = strip_scheme(text.trim(), "tel:");
    let is_uri = t.len() != text.trim().len();
    match t.split_once(";ext=") {
        Some((n, ext)) if is_uri => format!("{n} x{ext}"),
        // Parameters of a tel: URI are not part of the number; in plain text a semicolon is.
        None if is_uri => t.split(';').next().unwrap_or("").to_string(),
        _ => t.to_string(),
    }
}

fn nth(c: &[String], i: usize) -> &str {
    c.get(i).map_or("", |s| s.trim())
}

fn photo_of(p: &Prop<'_>, line: usize) -> Option<Photo> {
    let value = String::from_utf8_lossy(p.value);
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    let encoding_is_b = p
        .param("ENCODING")
        .is_some_and(|e| e.eq_ignore_ascii_case(b"b") || e.eq_ignore_ascii_case(b"base64"))
        || p.params
            .iter()
            .any(|x| x.value.eq_ignore_ascii_case(b"BASE64"));
    if let Some(rest) = v.strip_prefix("data:").or_else(|| v.strip_prefix("DATA:")) {
        let mime = rest.split([';', ',']).next().filter(|m| !m.is_empty());
        return Some(Photo::Embedded {
            line,
            mime: mime.map(str::to_string),
        });
    }
    if encoding_is_b {
        let mime = p.types().into_iter().next().map(|t| {
            if t.contains('/') {
                t
            } else {
                format!("image/{t}")
            }
        });
        return Some(Photo::Embedded { line, mime });
    }
    Some(Photo::Location(codec::unescape(v)))
}

const IM_PROPS: [(&str, &str); 11] = [
    ("X-JABBER", "jabber"),
    ("X-AIM", "aim"),
    ("X-ICQ", "icq"),
    ("X-YAHOO", "yahoo"),
    ("X-MSN", "msn"),
    ("X-SKYPE", "skype"),
    ("X-GOOGLE-TALK", "google talk"),
    ("X-GADUGADU", "gadu-gadu"),
    ("X-GROUPWISE", "groupwise"),
    ("X-MS-IMADDRESS", "ms"),
    ("X-QQ", "qq"),
];

/// Android type numbers for `vnd.android.cursor.item/relation`.
fn android_relation(n: &str) -> &'static str {
    match n {
        "1" => "assistant",
        "2" => "brother",
        "3" => "child",
        "4" => "domestic partner",
        "5" => "father",
        "6" => "friend",
        "7" => "manager",
        "8" => "mother",
        "9" => "parent",
        "10" => "partner",
        "11" => "referred by",
        "12" => "relative",
        "13" => "sister",
        "14" => "spouse",
        _ => "",
    }
}

fn push_unique(list: &mut Vec<String>, s: String) {
    if !s.is_empty() && !list.contains(&s) {
        list.push(s);
    }
}

fn email_address(text: &str) -> (String, String) {
    let t = text.trim();
    if let (Some(l), Some(r)) = (t.rfind('<'), t.rfind('>'))
        && l < r
    {
        let name = t[..l].trim().trim_matches('"').trim().to_string();
        return (name, t[l + 1..r].trim().to_string());
    }
    (String::new(), strip_scheme(t, "mailto:").to_string())
}

struct EmailLine {
    line: usize,
    entry: Labeled<String>,
    member_name: String,
    member_uid: Option<String>,
}

/// Builds the model from a document.
pub fn read(doc: &Document) -> Contact {
    let mut group_labels: Vec<(Vec<u8>, String)> = Vec::new();
    let mut has_begin = false;
    doc.for_each_prop(|_, p| {
        if p.is("BEGIN") {
            has_begin = true;
        }
        if p.is("X-ABLABEL")
            && let Some(g) = p.group
        {
            group_labels.push((g.to_ascii_lowercase(), p.text()));
        }
    });
    let labeler = Labeler { group_labels };
    let mut c = Contact::default();
    let mut fn_text = String::new();
    let mut show_as_company = false;
    let mut is_list = false;
    let mut emails: Vec<EmailLine> = Vec::new();
    let mut inside = !has_begin;
    let mut done = false;

    doc.for_each_prop(|line, p| {
        if done {
            return;
        }
        if p.is("BEGIN") && p.value.trim_ascii().eq_ignore_ascii_case(b"VCARD") {
            inside = true;
            return;
        }
        if p.is("END") && p.value.trim_ascii().eq_ignore_ascii_case(b"VCARD") {
            done = true;
            return;
        }
        if !inside {
            return;
        }
        let preferred = p.is_preferred();
        let name = String::from_utf8_lossy(p.name).to_ascii_uppercase();
        match name.as_str() {
            "UID" if c.uid.is_empty() => c.uid = p.text().trim().to_string(),
            "FN" if fn_text.is_empty() => {
                fn_text = p.text().trim().to_string();
                c.lines.full_name = Some(line);
            }
            "N" if c.name == NameParts::default() => {
                let n = p.components();
                c.lines.name = Some(line);
                c.name = NameParts {
                    family: nth(&n, 0).into(),
                    given: nth(&n, 1).into(),
                    additional: nth(&n, 2).into(),
                    prefix: nth(&n, 3).into(),
                    suffix: nth(&n, 4).into(),
                };
            }
            "NICKNAME" => {
                c.lines.nicknames.push(line);
                for n in p.list() {
                    push_unique(&mut c.nicknames, n);
                }
            }
            "ORG" if c.organization.name.is_empty() => {
                let o = p.components();
                c.lines.organization = Some(line);
                c.organization = Organization {
                    name: nth(&o, 0).into(),
                    units: o
                        .iter()
                        .skip(1)
                        .map(|u| u.trim().to_string())
                        .filter(|u| !u.is_empty())
                        .collect(),
                };
            }
            "TITLE" if c.title.is_empty() => {
                c.title = p.text().trim().into();
                c.lines.title = Some(line);
            }
            "ROLE" if c.role.is_empty() => {
                c.role = p.text().trim().into();
                c.lines.role = Some(line);
            }
            "TEL" => {
                let v = phone_value(p);
                if !v.trim().is_empty() {
                    c.lines.phones.push(line);
                    c.phones.push(Labeled {
                        value: v,
                        label: labeler.of(p, Field::Phone),
                        preferred,
                    });
                }
            }
            "EMAIL" => {
                let (n, v) = email_address(&p.text());
                if !v.is_empty() {
                    let text_of =
                        |k: &str| p.param(k).map(|u| String::from_utf8_lossy(u).into_owned());
                    emails.push(EmailLine {
                        line,
                        entry: Labeled {
                            value: v,
                            label: labeler.of(p, Field::Email),
                            preferred,
                        },
                        member_name: text_of("X-EVOLUTION-DEST-NAME").unwrap_or(n),
                        member_uid: text_of("X-EVOLUTION-DEST-CONTACT-UID"),
                    });
                }
            }
            "ADR" => {
                let a = p.components();
                let adr = Address {
                    po_box: nth(&a, 0).into(),
                    extended: nth(&a, 1).into(),
                    street: nth(&a, 2).into(),
                    locality: nth(&a, 3).into(),
                    region: nth(&a, 4).into(),
                    postal_code: nth(&a, 5).into(),
                    country: nth(&a, 6).into(),
                };
                if !adr.is_empty() {
                    c.lines.addresses.push(line);
                    c.addresses.push(Labeled {
                        value: adr,
                        label: labeler.of(p, Field::Other),
                        preferred,
                    });
                }
            }
            "URL" => {
                let v = p.text().trim().to_string();
                if !v.is_empty() {
                    c.lines.urls.push(line);
                    c.urls.push(Labeled {
                        value: v,
                        label: labeler.of(p, Field::Other),
                        preferred,
                    });
                }
            }
            "BDAY" => {
                if c.birthday.is_none() {
                    c.birthday =
                        PartialDate::parse(&p.text(), p.param("X-APPLE-OMIT-YEAR").is_some());
                    if c.birthday.is_some() {
                        c.lines.birthday = Some(line);
                    }
                }
            }
            "ANNIVERSARY" | "X-EVOLUTION-ANNIVERSARY" => {
                if let Some(d) = PartialDate::parse(&p.text(), false) {
                    c.lines.dates.push(line);
                    c.dates.push(Labeled {
                        value: d,
                        label: Label::known("anniversary"),
                        preferred,
                    });
                }
            }
            "X-ABDATE" => {
                if let Some(d) =
                    PartialDate::parse(&p.text(), p.param("X-APPLE-OMIT-YEAR").is_some())
                {
                    c.lines.dates.push(line);
                    c.dates.push(Labeled {
                        value: d,
                        label: labeler.of(p, Field::Other),
                        preferred,
                    });
                }
            }
            "X-ABRELATEDNAMES" | "RELATED" => {
                let v = p.text().trim().to_string();
                if !v.is_empty() {
                    c.lines.related.push(line);
                    let is_uri = p
                        .param("VALUE")
                        .is_some_and(|x| x.eq_ignore_ascii_case(b"uri"))
                        || v.to_ascii_lowercase().starts_with("urn:");
                    let related = if is_uri {
                        Related {
                            name: String::new(),
                            reference: Some(v),
                        }
                    } else {
                        Related {
                            name: v,
                            reference: None,
                        }
                    };
                    c.related.push(Labeled {
                        value: related,
                        label: labeler.of(p, Field::Other),
                        preferred,
                    });
                }
            }
            "X-EVOLUTION-SPOUSE" | "X-EVOLUTION-MANAGER" | "X-EVOLUTION-ASSISTANT" => {
                let v = p.text().trim().to_string();
                if !v.is_empty() {
                    let who = name.trim_start_matches("X-EVOLUTION-").to_lowercase();
                    c.lines.related.push(line);
                    c.related.push(Labeled {
                        value: Related {
                            name: v,
                            reference: None,
                        },
                        label: Label::known(&who),
                        preferred,
                    });
                }
            }
            "IMPP" => {
                let v = p.text().trim().to_string();
                if let Some((scheme, addr)) = v.split_once(':')
                    && !addr.is_empty()
                {
                    let service = p
                        .param("X-SERVICE-TYPE")
                        .map(|s| String::from_utf8_lossy(s).to_lowercase())
                        .unwrap_or_else(|| scheme.to_lowercase());
                    c.messaging.push(Labeled {
                        value: Im {
                            service,
                            address: addr.to_string(),
                        },
                        label: labeler.of(p, Field::Other),
                        preferred,
                    });
                }
            }
            "X-SOCIALPROFILE" | "SOCIALPROFILE" => {
                let url = p.text().trim().to_string();
                if !url.is_empty() {
                    c.social.push(Social {
                        service: p
                            .types()
                            .into_iter()
                            .find(|t| t != "pref")
                            .unwrap_or_default(),
                        user: p
                            .param("X-USER")
                            .map(|u| String::from_utf8_lossy(u).into_owned())
                            .unwrap_or_default(),
                        url,
                    });
                }
            }
            "NOTE" => {
                let t = p.text();
                if !t.trim().is_empty() {
                    c.lines.notes.push(line);
                    if !c.notes.is_empty() {
                        c.notes.push('\n');
                    }
                    c.notes.push_str(t.trim_end());
                }
            }
            "CATEGORIES" => {
                c.lines.categories.push(line);
                for cat in p.list() {
                    if !c.categories.iter().any(|x| fold(x) == fold(&cat)) {
                        c.categories.push(cat);
                    }
                }
            }
            "PHOTO" => {
                c.lines.photos.push(line);
                if c.photo.is_none() {
                    c.photo = photo_of(p, line);
                }
            }
            "REV" if c.revision.is_empty() => c.revision = p.text().trim().into(),
            "KIND" => match p.text().trim().to_ascii_lowercase().as_str() {
                "org" => show_as_company = true,
                "group" => c.kind = Kind::AppleGroup,
                _ => {}
            },
            "X-ADDRESSBOOKSERVER-KIND" => {
                if p.text().trim().eq_ignore_ascii_case("group") {
                    c.kind = Kind::AppleGroup;
                }
            }
            "X-ADDRESSBOOKSERVER-MEMBER" | "MEMBER" => {
                let v = p.text().trim().to_string();
                let uid = strip_scheme(&v, "urn:uuid:").to_string();
                if !uid.is_empty() {
                    c.members.push(Member {
                        uid: Some(uid),
                        ..Member::default()
                    });
                }
            }
            "X-ABSHOWAS" => {
                if p.text().trim().eq_ignore_ascii_case("company") {
                    show_as_company = true;
                }
            }
            "X-EVOLUTION-LIST" => is_list = p.text().trim().eq_ignore_ascii_case("true"),
            "X-ANDROID-CUSTOM" => {
                let a = p.components();
                match nth(&a, 0) {
                    "vnd.android.cursor.item/nickname" => {
                        c.lines.nicknames.push(line);
                        push_unique(&mut c.nicknames, nth(&a, 1).to_string())
                    }
                    "vnd.android.cursor.item/relation" if !nth(&a, 1).is_empty() => {
                        c.lines.related.push(line);
                        c.related.push(Labeled {
                            value: Related {
                                name: nth(&a, 1).to_string(),
                                reference: None,
                            },
                            label: match android_relation(nth(&a, 2)) {
                                "" => Label::default(),
                                l => Label::known(l),
                            },
                            preferred: false,
                        });
                    }
                    "vnd.android.cursor.item/contact_event" => {
                        if let Some(d) = PartialDate::parse(nth(&a, 1), false) {
                            match nth(&a, 2) {
                                "3" if c.birthday.is_none() => {
                                    c.lines.birthday = Some(line);
                                    c.birthday = Some(d)
                                }
                                "1" => {
                                    c.lines.dates.push(line);
                                    c.dates.push(Labeled {
                                        value: d,
                                        label: Label::known("anniversary"),
                                        preferred: false,
                                    })
                                }
                                "2" => {
                                    c.lines.dates.push(line);
                                    c.dates.push(Labeled {
                                        value: d,
                                        label: Label::known("other"),
                                        preferred: false,
                                    })
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            other => {
                if let Some((_, service)) = IM_PROPS.iter().find(|(n, _)| *n == other) {
                    let v = p.text().trim().to_string();
                    if !v.is_empty() {
                        c.messaging.push(Labeled {
                            value: Im {
                                service: (*service).to_string(),
                                address: v,
                            },
                            label: labeler.of(p, Field::Other),
                            preferred,
                        });
                    }
                }
            }
        }
    });

    if is_list && c.kind == Kind::Person {
        c.kind = Kind::MailingList;
    }
    if c.kind == Kind::MailingList {
        for e in emails {
            c.members.push(Member {
                name: e.member_name,
                email: e.entry.value,
                uid: e.member_uid,
            });
        }
    } else {
        c.lines.emails = emails.iter().map(|e| e.line).collect();
        c.emails = emails.into_iter().map(|e| e.entry).collect();
    }

    let no_name_parts = c.name == NameParts::default();
    if c.kind == Kind::Person
        && (show_as_company
            || (no_name_parts
                && c.nicknames.is_empty()
                && !c.organization.name.is_empty()
                && (fn_text.is_empty() || fn_text == c.organization.name)))
    {
        c.kind = Kind::Company;
    }
    c.full_name = fn_text.clone();
    choose_display_name(&mut c, &fn_text);
    c
}

/// The name boxes of a person: the card's N, or a guess from FN when N holds nothing.
pub(crate) fn editable_name(c: &Contact) -> NameParts {
    if c.name != NameParts::default() || c.kind == Kind::Company {
        return c.name.clone();
    }
    let fn_text = c.full_name.as_str();
    // With an organization and no N the card reads as a company; its FN is not split into a person's name.
    if fn_text.is_empty() || !c.organization.name.is_empty() {
        return NameParts::default();
    }
    if let Some((family, given)) = fn_text.split_once(',') {
        return NameParts {
            family: family.trim().to_string(),
            given: given.trim().to_string(),
            ..NameParts::default()
        };
    }
    let words: Vec<&str> = fn_text.split_whitespace().collect();
    match words.as_slice() {
        [] => NameParts::default(),
        [one] => NameParts {
            given: one.to_string(),
            ..NameParts::default()
        },
        [first, middle @ .., last] => NameParts {
            given: first.to_string(),
            additional: middle.join(" "),
            family: last.to_string(),
            ..NameParts::default()
        },
    }
}

pub(crate) fn join_name(n: &NameParts) -> String {
    [&n.prefix, &n.given, &n.additional, &n.family, &n.suffix]
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

fn choose_display_name(c: &mut Contact, fn_text: &str) {
    let composed = join_name(&c.name);
    let org = c.organization.name.clone();
    let candidates: [(String, NameSource); 6] = if c.kind == Kind::Company {
        [
            (org.clone(), NameSource::Company),
            (fn_text.to_string(), NameSource::Name),
            (composed, NameSource::Name),
            (String::new(), NameSource::Name),
            (String::new(), NameSource::Name),
            (String::new(), NameSource::Name),
        ]
    } else {
        [
            (fn_text.to_string(), NameSource::Name),
            (composed, NameSource::Name),
            (
                c.nicknames.first().cloned().unwrap_or_default(),
                NameSource::Nickname,
            ),
            (org, NameSource::Company),
            (
                Contact::primary(&c.emails)
                    .map(|e| e.value.clone())
                    .unwrap_or_default(),
                NameSource::Email,
            ),
            (
                Contact::primary(&c.phones)
                    .map(|e| e.value.clone())
                    .unwrap_or_default(),
                NameSource::Phone,
            ),
        ]
    };
    for (text, source) in candidates {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            c.display_name = text;
            c.name_source = source;
            return;
        }
    }
    if c.kind == Kind::Company {
        // A company with no usable text still falls back like a person.
        if let Some(e) = Contact::primary(&c.emails) {
            c.display_name = e.value.clone();
            c.name_source = NameSource::Email;
            return;
        }
        if let Some(p) = Contact::primary(&c.phones) {
            c.display_name = p.value.clone();
            c.name_source = NameSource::Phone;
            return;
        }
    }
    c.display_name = UNNAMED.to_string();
    c.name_source = NameSource::Unnamed;
}

/// The bytes of an embedded photo, decoded on request.
pub fn photo_bytes(doc: &Document, photo: &Photo) -> Option<Vec<u8>> {
    let Photo::Embedded { line, .. } = photo else {
        return None;
    };
    let l = doc.logical(*line)?;
    let p = Prop::parse(&l)?;
    let v = p.value.trim_ascii();
    if v.len() >= 5 && v[..5].eq_ignore_ascii_case(b"data:") {
        let comma = v.iter().position(|&b| b == b',')?;
        let head = &v[5..comma];
        let data = &v[comma + 1..];
        return if head.windows(7).any(|w| w.eq_ignore_ascii_case(b";base64")) {
            codec::base64(data)
        } else {
            Some(percent_decode(data))
        };
    }
    codec::base64(v)
}

pub(crate) fn percent_decode(v: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len());
    let mut i = 0;
    while i < v.len() {
        if v[i] == b'%'
            && i + 2 < v.len()
            && let Some(b) = std::str::from_utf8(&v[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(v[i]);
        i += 1;
    }
    out
}
