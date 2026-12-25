//! What the card pane shows for a contact: which fields, in which order, and what a click on each one opens.
//! Pure data; `app.rs` turns it into widgets.

use contacts_core::{
    Contact, ContactId, Directory, Entry, Kind, Label, ListKind, NameParts, NameSource,
    Organization, PartialDate, Related, label_choices,
};

use crate::actions::{self, Handlers, Launch, MapChoice};
use crate::fl;
use crate::layout::Slot;
use crate::names;
use crate::settings::NameOrder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Phone,
    Email,
    Address,
    Url,
    Messaging,
    Social,
    Date,
    Related,
    Nickname,
    Company,
    Title,
    Role,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub kind: FieldKind,
    /// The label as shown ("Mobile", "Home"); empty when the entry has none.
    pub label: String,
    pub text: String,
    /// The value as stored, for the copy button; `text` writes invisible characters out.
    pub raw: String,
    /// What a click on the value does.
    pub click: Option<Launch>,
    /// Whether the copy button is offered.
    pub copyable: bool,
    /// The room the row takes; the form gives the field the same.
    pub slot: Slot,
}

/// A button in the row under the name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Mail,
    Call,
    Message,
    Map,
    Web,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub email: String,
    pub open: Option<ContactId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardView {
    pub name: String,
    /// The letters of the avatar when the card has no photo.
    pub initials: String,
    pub kind: Kind,
    /// Weak names (a phone number used as the name) are drawn dimmer.
    pub name_is_weak: bool,
    /// Nickname, company, job title and role, in the rows after the name.
    pub work: Vec<Field>,
    /// The department of a card that is a company, shown under its name.
    pub department: String,
    pub actions: Vec<(ActionKind, Launch)>,
    pub fields: Vec<Field>,
    pub groups: Vec<String>,
    pub notes: String,
    pub members: Vec<Member>,
    pub book_name: Option<String>,
    pub read_only: bool,
    pub has_photo: bool,
}

pub struct Ctx<'a> {
    pub dir: &'a Directory,
    pub name_order: NameOrder,
    pub map: MapChoice,
    pub handlers: Handlers,
    pub book_name: Option<String>,
    pub read_only: bool,
}

pub fn month_name(m: u8) -> String {
    match m {
        1 => fl!("month-1"),
        2 => fl!("month-2"),
        3 => fl!("month-3"),
        4 => fl!("month-4"),
        5 => fl!("month-5"),
        6 => fl!("month-6"),
        7 => fl!("month-7"),
        8 => fl!("month-8"),
        9 => fl!("month-9"),
        10 => fl!("month-10"),
        11 => fl!("month-11"),
        _ => fl!("month-12"),
    }
}

pub fn format_date(d: PartialDate) -> String {
    let month = month_name(d.month);
    match d.year {
        Some(y) => fl!("date-full", month = month, day = d.day, year = y),
        None => fl!("date-short", month = month, day = d.day),
    }
}

/// The card a related name opens: the card its reference names, or the only card with exactly that name.
pub fn resolve_related(dir: &Directory, book: &str, r: &Related) -> Option<ContactId> {
    if let Some(reference) = &r.reference {
        let uid = reference.strip_prefix("urn:uuid:").unwrap_or(reference);
        let same = ContactId::new(book, uid);
        if dir.get(&same).is_some() {
            return Some(same);
        }
    }
    dir.only_named(&r.name).map(|e| e.id().clone())
}

/// A built-in label name, or a word of the app's own, as people write it: "iPhone", "Work fax".
pub(crate) fn label_title(name: &str) -> String {
    if name == "iphone" {
        return "iPhone".to_string();
    }
    let mut c = name.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// A contact's label as it is shown. One that was typed stays exactly as typed. A custom label that is one of the
/// built-in words ("spouse", read from a TYPE list) reads like the built-in one.
pub(crate) fn shown_label(label: &Label) -> String {
    let built_in = [
        ListKind::Phones,
        ListKind::Emails,
        ListKind::Dates,
        ListKind::Related,
    ]
    .iter()
    .any(|k| label_choices(*k).contains(&label.name.as_str()));
    if label.custom && !built_in {
        label.name.clone()
    } else {
        label_title(&label.name)
    }
}

fn field(kind: FieldKind, label: &str, text: &str, click: Option<Launch>) -> Field {
    Field {
        kind,
        label: label.to_string(),
        text: actions::escape_invisible(text),
        raw: text.to_string(),
        click: click.or_else(|| Some(actions::copy(text))),
        copyable: true,
        slot: Slot::Line,
    }
}

/// An address as the card writes it, a line for each of the form's lines, the city, region and postal code
/// sharing one.
fn address_lines(a: &contacts_core::Address) -> Vec<String> {
    let region = [a.region.as_str(), a.postal_code.as_str()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    let city = [a.locality.as_str(), region.as_str()]
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    [
        a.street.as_str(),
        a.extended.as_str(),
        a.po_box.as_str(),
        city.as_str(),
        a.country.as_str(),
    ]
    .iter()
    .filter(|p| !p.is_empty())
    .map(|p| actions::escape_invisible(p))
    .collect()
}

/// A row after the name: plain text that only copies.
fn work_row(kind: FieldKind, label: String, text: &str) -> Field {
    Field {
        kind,
        label,
        text: actions::escape_invisible(text),
        raw: text.to_string(),
        click: None,
        copyable: true,
        slot: Slot::Line,
    }
}

/// The most characters of a name the card shows; the model keeps all of it.
pub const NAME_LIMIT: usize = 200;
/// The most characters of the notes the card shows.
pub const NOTES_LIMIT: usize = 20_000;

/// `text` cut to `limit` characters with an ellipsis at the end when it was longer.
fn cap(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}\u{2026}", &text[..end]),
        None => text.to_string(),
    }
}

/// The chat accounts and profiles of a card: shown on the card, and in the form as they are (it cannot edit them).
pub fn chat_rows(c: &Contact) -> Vec<Field> {
    let mut out = Vec::new();
    for m in &c.messaging {
        out.push(field(
            FieldKind::Messaging,
            &label_title(&m.value.service),
            &m.value.address,
            None,
        ));
    }
    for s in &c.social {
        let text = if s.user.is_empty() { &s.url } else { &s.user };
        if text.is_empty() {
            continue;
        }
        out.push(field(
            FieldKind::Social,
            &label_title(&s.service),
            text,
            actions::web(&s.url),
        ));
    }
    out
}

/// Whether a contact is a company: it has no personal name and has an organization. Then the organization is the
/// contact's name, so the card and the form show no separate company line.
pub fn is_company(name: &NameParts, org: &Organization) -> bool {
    *name == NameParts::default() && !org.name.is_empty()
}

/// The slots of the rows the card shows, top to bottom: the rows after the name, the fields, the groups and the
/// notes. The form lays its fields out in the same order.
pub fn slots(v: &CardView) -> Vec<Slot> {
    let mut out: Vec<Slot> = v.work.iter().chain(&v.fields).map(|f| f.slot).collect();
    if !v.groups.is_empty() {
        out.push(Slot::Line);
    }
    if !v.notes.is_empty() {
        out.push(Slot::Notes);
    }
    out
}

pub fn build(entry: &Entry, ctx: &Ctx) -> CardView {
    let c: &Contact = entry.contact();
    let book = &entry.id().book;
    let mut fields = Vec::new();
    let mut buttons: Vec<(ActionKind, Launch)> = Vec::new();

    for p in &c.phones {
        fields.push(field(
            FieldKind::Phone,
            &shown_label(&p.label),
            &p.value,
            actions::call(&p.value, ctx.handlers),
        ));
    }
    for e in &c.emails {
        fields.push(field(
            FieldKind::Email,
            &shown_label(&e.label),
            &e.value,
            actions::mail(&e.value),
        ));
    }
    for a in &c.addresses {
        let text = a.value.one_line();
        if text.is_empty() {
            continue;
        }
        let mut f = field(
            FieldKind::Address,
            &shown_label(&a.label),
            &text,
            actions::map(&a.value, ctx.map, ctx.handlers),
        );
        f.text = address_lines(&a.value).join("\n");
        f.slot = Slot::Address {
            po_box: !a.value.po_box.is_empty(),
        };
        fields.push(f);
    }
    for u in &c.urls {
        fields.push(field(
            FieldKind::Url,
            &shown_label(&u.label),
            &u.value,
            actions::web(&u.value),
        ));
    }
    fields.extend(chat_rows(c));
    if let Some(b) = c.birthday {
        fields.push(Field {
            kind: FieldKind::Date,
            label: fl!("label-birthday"),
            text: format_date(b),
            raw: format_date(b),
            click: None,
            copyable: true,
            slot: Slot::Line,
        });
    }
    for d in &c.dates {
        fields.push(Field {
            kind: FieldKind::Date,
            label: if d.label.name.is_empty() {
                fl!("label-date")
            } else {
                shown_label(&d.label)
            },
            text: format_date(d.value),
            raw: format_date(d.value),
            click: None,
            copyable: true,
            slot: Slot::Line,
        });
    }
    for r in &c.related {
        let text = if r.value.name.is_empty() {
            r.value.reference.clone().unwrap_or_default()
        } else {
            r.value.name.clone()
        };
        if text.is_empty() {
            continue;
        }
        let open = resolve_related(ctx.dir, book, &r.value).map(Launch::Show);
        fields.push(Field {
            kind: FieldKind::Related,
            label: shown_label(&r.label),
            raw: text.clone(),
            text,
            click: open,
            copyable: true,
            slot: Slot::Line,
        });
    }

    // The buttons under the name use the preferred value of each kind.
    if let Some(e) = Contact::primary(&c.emails).and_then(|e| actions::mail(&e.value)) {
        buttons.push((ActionKind::Mail, e));
    }
    if let Some(p) = Contact::primary(&c.phones) {
        if let Some(l) = actions::call(&p.value, ctx.handlers) {
            buttons.push((ActionKind::Call, l));
        }
        if let Some(l) = actions::message(&p.value, ctx.handlers) {
            buttons.push((ActionKind::Message, l));
        }
    }
    if let Some(l) =
        Contact::primary(&c.addresses).and_then(|a| actions::map(&a.value, ctx.map, ctx.handlers))
    {
        buttons.push((ActionKind::Map, l));
    }
    if let Some(l) = Contact::primary(&c.urls).and_then(|u| actions::web(&u.value)) {
        buttons.push((ActionKind::Web, l));
    }

    let is_the_name = is_company(&c.name, &c.organization);
    let mut work = Vec::new();
    if let Some(n) = c.nicknames.first().filter(|n| !n.is_empty()) {
        work.push(work_row(FieldKind::Nickname, fl!("add-nickname"), n));
    }
    if !is_the_name {
        let unit = c.organization.units.first().map_or("", String::as_str);
        let company: Vec<&str> = [c.organization.name.as_str(), unit]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        if !company.is_empty() {
            work.push(work_row(
                FieldKind::Company,
                fl!("add-company"),
                &company.join(" \u{b7} "),
            ));
        }
    }
    if !c.title.is_empty() {
        work.push(work_row(FieldKind::Title, fl!("add-title"), &c.title));
    }
    if !c.role.is_empty() {
        work.push(work_row(FieldKind::Role, fl!("add-role"), &c.role));
    }
    let department = if is_the_name {
        c.organization.units.first().cloned().unwrap_or_default()
    } else {
        String::new()
    };

    // A member the card names only by UID (an Apple group) is shown with the name and address of that contact.
    let members = c
        .members
        .iter()
        .map(|m| {
            let id = m.uid.as_ref().map(|u| ContactId::new(book, u));
            let known = id.as_ref().and_then(|id| ctx.dir.get(id));
            let (name, email) = match known {
                Some(k) if m.name.is_empty() && m.email.is_empty() => {
                    let k = k.contact();
                    (
                        names::display_name(k, ctx.name_order),
                        Contact::primary(&k.emails)
                            .map(|e| e.value.clone())
                            .unwrap_or_default(),
                    )
                }
                _ => (m.name.clone(), m.email.clone()),
            };
            Member {
                name,
                email,
                open: id.filter(|_| known.is_some()),
            }
        })
        // A member that names nobody known has nothing to show.
        .filter(|m| !(m.name.is_empty() && m.email.is_empty()))
        .collect();

    CardView {
        name: cap(&names::display_name(c, ctx.name_order), NAME_LIMIT),
        initials: names::contact_initials(c),
        kind: c.kind,
        name_is_weak: matches!(
            c.name_source,
            NameSource::Unnamed | NameSource::Phone | NameSource::Email
        ),
        work,
        department,
        actions: buttons,
        fields,
        groups: c.categories.clone(),
        notes: cap(&c.notes, NOTES_LIMIT),
        members,
        book_name: ctx.book_name.clone(),
        read_only: ctx.read_only,
        has_photo: c.photo.is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::Batch;

    fn dir(cards: &[(&str, &str, &str)]) -> Directory {
        let mut d = Directory::new();
        d.apply(Batch {
            put: cards
                .iter()
                .map(|(b, u, v)| {
                    (
                        ContactId::new(b, u),
                        format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{u}\r\n{v}END:VCARD\r\n"),
                    )
                })
                .collect(),
            remove: vec![],
        });
        d
    }

    const ALL: Handlers = Handlers {
        tel: true,
        sms: true,
        geo: true,
    };

    fn view(d: &Directory, book: &str, uid: &str, handlers: Handlers) -> CardView {
        build(
            d.get(&ContactId::new(book, uid)).unwrap(),
            &Ctx {
                dir: d,
                name_order: NameOrder::FirstLast,
                map: MapChoice::Automatic,
                handlers,
                book_name: Some("Personal".into()),
                read_only: false,
            },
        )
    }

    const ANN: &str = "FN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nORG:Example Co\r\nTITLE:Engineer\r\n\
        TEL;TYPE=CELL:+1 555 0100\r\nTEL;TYPE=WORK:555 0111\r\n\
        EMAIL;TYPE=WORK:ann@example.test\r\n\
        ADR;TYPE=HOME:;;1 Main St;Sampletown;;12345;\r\n\
        URL:example.test\r\nBDAY:19800402\r\nNOTE:Likes tea.\r\nCATEGORIES:Book club\r\n";

    #[test]
    fn fields_come_in_a_fixed_order_with_their_labels() {
        let d = dir(&[("p", "a", ANN)]);
        let v = view(&d, "p", "a", ALL);
        let got: Vec<(FieldKind, &str, &str)> = v
            .fields
            .iter()
            .map(|f| (f.kind, f.label.as_str(), f.text.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (FieldKind::Phone, "Mobile", "+1 555 0100"),
                (FieldKind::Phone, "Work", "555 0111"),
                (FieldKind::Email, "Work", "ann@example.test"),
                (FieldKind::Address, "Home", "1 Main St\nSampletown, 12345"),
                (FieldKind::Url, "", "example.test"),
                (FieldKind::Date, "Birthday", "April 2, 1980"),
            ]
        );
        let work: Vec<(FieldKind, &str)> =
            v.work.iter().map(|f| (f.kind, f.text.as_str())).collect();
        assert_eq!(
            work,
            [
                (FieldKind::Company, "Example Co"),
                (FieldKind::Title, "Engineer")
            ]
        );
        assert_eq!(v.notes, "Likes tea.");
        assert_eq!(v.groups, ["Book club"]);
    }

    #[test]
    fn a_value_with_a_direction_character_is_written_out_and_only_copies() {
        let d = dir(&[(
            "p",
            "a",
            "FN:Ann Placeholder\r\nEMAIL:ann@\u{202e}tset.elpmaxe\u{202c}.evil.test\r\n\
             URL:https://evil.test/\u{202e}tset.knab\r\nTEL:555\u{200b}0100\r\n",
        )]);
        let v = view(&d, "p", "a", ALL);
        assert!(v.actions.is_empty());
        let by_kind = |k| v.fields.iter().find(|f| f.kind == k).unwrap();
        let mail = by_kind(FieldKind::Email);
        assert_eq!(mail.text, "ann@<U+202E>tset.elpmaxe<U+202C>.evil.test");
        assert_eq!(mail.raw, "ann@\u{202e}tset.elpmaxe\u{202c}.evil.test");
        assert_eq!(mail.click, Some(Launch::Copy(mail.raw.clone())));
        let url = by_kind(FieldKind::Url);
        assert_eq!(url.text, "https://evil.test/<U+202E>tset.knab");
        assert_eq!(url.click, Some(Launch::Copy(url.raw.clone())));
        assert_eq!(by_kind(FieldKind::Phone).text, "555<U+200B>0100");
    }

    #[test]
    fn a_click_runs_the_fields_own_action() {
        let d = dir(&[("p", "a", ANN)]);
        let v = view(&d, "p", "a", ALL);
        let click = |i: usize| v.fields[i].click.clone();
        assert_eq!(click(0), Some(Launch::Open("tel:+15550100".into())));
        assert_eq!(
            click(2),
            Some(Launch::Open("mailto:ann@example.test".into()))
        );
        assert_eq!(
            click(3),
            Some(Launch::Open(
                "geo:0,0?q=1%20Main%20St%2C%20Sampletown%2C%2012345".into()
            ))
        );
        assert_eq!(click(4), Some(Launch::Open("https://example.test".into())));
    }

    #[test]
    fn without_a_phone_app_a_click_on_a_number_copies_it() {
        let d = dir(&[("p", "a", ANN)]);
        let v = view(&d, "p", "a", Handlers::default());
        assert_eq!(v.fields[0].click, Some(Launch::Copy("+1 555 0100".into())));
    }

    #[test]
    fn the_buttons_appear_only_for_what_an_installed_app_handles() {
        let d = dir(&[("p", "a", ANN)]);
        let kinds = |h| {
            view(&d, "p", "a", h)
                .actions
                .iter()
                .map(|a| a.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(ALL),
            [
                ActionKind::Mail,
                ActionKind::Call,
                ActionKind::Message,
                ActionKind::Map,
                ActionKind::Web
            ]
        );
        // No tel: or sms: handler: mail, the map (OpenStreetMap in the browser) and the link remain.
        assert_eq!(
            kinds(Handlers::default()),
            [ActionKind::Mail, ActionKind::Map, ActionKind::Web]
        );
    }

    #[test]
    fn the_buttons_use_the_preferred_value() {
        let d = dir(&[(
            "p",
            "a",
            "FN:Ann\r\nEMAIL:first@example.test\r\nEMAIL;TYPE=PREF:best@example.test\r\n",
        )]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(
            v.actions,
            [(
                ActionKind::Mail,
                Launch::Open("mailto:best@example.test".into())
            )]
        );
    }

    #[test]
    fn empty_fields_are_left_out() {
        let d = dir(&[("p", "a", "FN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n")]);
        let v = view(&d, "p", "a", ALL);
        assert!(v.fields.is_empty());
        assert!(v.actions.is_empty());
        assert!(v.work.is_empty());
        assert_eq!(v.notes, "");
        assert!(v.groups.is_empty());
    }

    #[test]
    fn a_birthday_without_a_year_shows_month_and_day() {
        let d = dir(&[("p", "a", "FN:Ann\r\nBDAY:--0402\r\n")]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(v.fields[0].text, "April 2");
        assert_eq!(v.fields[0].click, None);
    }

    #[test]
    fn labels_read_as_people_write_them_and_typed_ones_stay_as_typed() {
        let d = dir(&[(
            "p",
            "a",
            "FN:Ann Placeholder\r\nTEL;TYPE=IPHONE:1\r\nTEL;TYPE=WORK,FAX:2\r\nTEL;TYPE=CELL:3\r\n\
             item1.TEL:4\r\nitem1.X-ABLabel:lake house\r\nitem2.TEL:5\r\nitem2.X-ABLabel:eBay line\r\n\
             item3.TEL:6\r\nitem3.X-ABLabel:_$!<Main>!$_\r\nTEL:7\r\n",
        )]);
        let v = view(&d, "p", "a", ALL);
        let got: Vec<String> = v.fields.iter().map(crate::view::label_of).collect();
        assert_eq!(
            got,
            [
                "iPhone",
                "Work fax",
                "Mobile",
                "lake house",
                "eBay line",
                "Main",
                "Phone",
            ]
        );
    }

    #[test]
    fn a_related_name_opens_its_card_when_exactly_one_matches() {
        let d = dir(&[
            (
                "p",
                "a",
                "FN:Ann Placeholder\r\nRELATED;TYPE=spouse:Bea Example\r\n",
            ),
            ("p", "b", "FN:Bea Example\r\n"),
        ]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(v.fields[0].label, "Spouse");
        assert_eq!(
            v.fields[0].click,
            Some(Launch::Show(ContactId::new("p", "b")))
        );
    }

    #[test]
    fn a_related_name_with_two_matches_or_none_opens_nothing() {
        let d = dir(&[
            (
                "p",
                "a",
                "FN:Ann Placeholder\r\nRELATED;TYPE=spouse:Bea Example\r\nRELATED;TYPE=friend:Zed Nobody\r\n",
            ),
            ("p", "b", "FN:Bea Example\r\n"),
            ("w", "c", "FN:Bea Example\r\n"),
        ]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(v.fields[0].click, None);
        assert_eq!(v.fields[1].click, None);
    }

    #[test]
    fn a_related_reference_opens_that_card_in_the_same_book() {
        let d = dir(&[
            ("p", "a", "FN:Ann\r\nRELATED;TYPE=friend:urn:uuid:b\r\n"),
            ("p", "b", "FN:Bea\r\n"),
        ]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(
            v.fields[0].click,
            Some(Launch::Show(ContactId::new("p", "b")))
        );
    }

    #[test]
    fn a_very_long_name_and_note_are_cut_for_display_only() {
        let name = "\u{e9}".repeat(NAME_LIMIT + 50);
        let note = "n".repeat(NOTES_LIMIT + 5);
        let d = dir(&[("p", "a", &format!("FN:{name}\r\nNOTE:{note}\r\n"))]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(v.name, format!("{}\u{2026}", "\u{e9}".repeat(NAME_LIMIT)));
        assert_eq!(v.notes, format!("{}\u{2026}", "n".repeat(NOTES_LIMIT)));
        let full = d.get(&ContactId::new("p", "a")).unwrap().contact();
        assert_eq!(full.display_name.chars().count(), NAME_LIMIT + 50);
        assert_eq!(full.notes.chars().count(), NOTES_LIMIT + 5);
    }

    #[test]
    fn a_name_and_note_at_the_limit_are_shown_whole() {
        let name = "a".repeat(NAME_LIMIT);
        let note = "n".repeat(NOTES_LIMIT);
        let d = dir(&[("p", "a", &format!("FN:{name}\r\nNOTE:{note}\r\n"))]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!((v.name, v.notes), (name, note));
    }

    #[test]
    fn a_related_reference_is_looked_up_in_the_cards_own_book() {
        let d = dir(&[
            ("q", "a", "FN:Ann\r\nRELATED;TYPE=friend:urn:uuid:b\r\n"),
            ("q", "b", "FN:Bea\r\n"),
            ("p", "b", "FN:Other Bea\r\n"),
        ]);
        let v = view(&d, "q", "a", ALL);
        assert_eq!(
            v.fields[0].click,
            Some(Launch::Show(ContactId::new("q", "b")))
        );
    }

    #[test]
    fn a_related_name_matches_without_case_or_accents() {
        let d = dir(&[
            ("p", "a", "FN:Ann\r\nRELATED;TYPE=friend: jose  TEST\r\n"),
            ("p", "b", "FN:Jos\u{e9} Test\r\n"),
        ]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(v.fields[0].click, None, "inner spaces are not folded");
        let d = dir(&[
            ("p", "a", "FN:Ann\r\nRELATED;TYPE=friend: JOSE test \r\n"),
            ("p", "b", "FN:Jos\u{e9} Test\r\n"),
        ]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(
            v.fields[0].click,
            Some(Launch::Show(ContactId::new("p", "b")))
        );
    }

    #[test]
    fn a_mailing_list_shows_its_members_and_opens_known_ones() {
        let d = dir(&[
            (
                "p",
                "l",
                "FN:Book club list\r\nX-EVOLUTION-LIST:TRUE\r\nEMAIL:bea@example.test\r\nEMAIL:out@example.test\r\n",
            ),
            ("p", "b", "FN:Bea Example\r\nEMAIL:bea@example.test\r\n"),
        ]);
        let v = view(&d, "p", "l", ALL);
        assert_eq!(v.kind, Kind::MailingList);
        let emails: Vec<&str> = v.members.iter().map(|m| m.email.as_str()).collect();
        assert_eq!(emails, ["bea@example.test", "out@example.test"]);
    }

    #[test]
    fn an_apple_group_lists_its_members_by_name_and_opens_them() {
        let d = dir(&[
            (
                "p",
                "g",
                "FN:Chess night\r\nX-ADDRESSBOOKSERVER-KIND:group\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:b\r\nX-ADDRESSBOOKSERVER-MEMBER:urn:uuid:gone\r\n",
            ),
            ("p", "b", "FN:Bea Example\r\nEMAIL:bea@example.test\r\n"),
        ]);
        let v = view(&d, "p", "g", ALL);
        assert_eq!(v.kind, Kind::AppleGroup);
        assert_eq!(v.members.len(), 1);
        assert_eq!(
            (v.members[0].name.as_str(), v.members[0].email.as_str()),
            ("Bea Example", "bea@example.test")
        );
        assert_eq!(v.members[0].open, Some(ContactId::new("p", "b")));
    }

    #[test]
    fn the_name_follows_the_name_order() {
        let d = dir(&[("p", "a", ANN)]);
        let e = d.get(&ContactId::new("p", "a")).unwrap();
        let v = build(
            e,
            &Ctx {
                dir: &d,
                name_order: NameOrder::LastFirst,
                map: MapChoice::Automatic,
                handlers: ALL,
                book_name: None,
                read_only: true,
            },
        );
        assert_eq!(v.name, "Placeholder, Ann");
        assert!(v.read_only);
    }

    #[test]
    fn a_phone_number_used_as_the_name_is_weak() {
        let d = dir(&[("p", "a", "TEL:555 0100\r\n")]);
        assert!(view(&d, "p", "a", ALL).name_is_weak);
        let d = dir(&[("p", "a", ANN)]);
        assert!(!view(&d, "p", "a", ALL).name_is_weak);
    }

    #[test]
    fn a_web_link_to_another_scheme_is_copied_not_opened() {
        let d = dir(&[("p", "a", "FN:Ann\r\nURL:javascript:alert(1)\r\n")]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(
            v.fields[0].click,
            Some(Launch::Copy("javascript:alert(1)".into()))
        );
        assert!(v.actions.is_empty());
    }

    #[test]
    fn an_address_is_written_one_line_to_a_row_of_the_form() {
        let d = dir(&[(
            "p",
            "a",
            "FN:Ann\r\nADR;TYPE=WORK:Box 7;Suite 2;1 Main St;Sampletown;IL;12345;USA\r\n",
        )]);
        let v = view(&d, "p", "a", ALL);
        assert_eq!(
            v.fields[0].text,
            "1 Main St\nSuite 2\nBox 7\nSampletown, IL 12345\nUSA"
        );
        assert_eq!(v.fields[0].slot, Slot::Address { po_box: true });
        assert_eq!(
            v.fields[0].raw,
            "Box 7, Suite 2, 1 Main St, Sampletown, IL, 12345, USA"
        );
    }

    const RICH: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n\
        NICKNAME:Annie\r\nORG:Example Co;Design\r\nTITLE:Engineer\r\nROLE:Lead\r\n\
        TEL;TYPE=CELL:+1 555 0100\r\nTEL;TYPE=WORK:555 0111\r\nEMAIL;TYPE=WORK:ann@example.test\r\n\
        ADR;TYPE=HOME:Box 7;;1 Main St;Sampletown;IL;12345;USA\r\nADR;TYPE=WORK:;;2 Side St;Sampletown;;;\r\n\
        URL:example.test\r\nIMPP;X-SERVICE-TYPE=jabber:xmpp:ann@chat.example.test\r\n\
        BDAY:19800402\r\nANNIVERSARY:20100612\r\nX-EVOLUTION-SPOUSE:Pat Placeholder\r\n\
        CATEGORIES:Book club\r\nNOTE:Likes tea.\r\nEND:VCARD\r\n";

    /// The card and the form lay the same fields out in the same order, so each keeps its place on Edit.
    #[test]
    fn the_card_and_the_form_give_every_field_the_same_slot() {
        use contacts_core::{Card, NoPhotos};
        let d = dir(&[(
            "p",
            "a",
            &RICH["BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n".len()
                ..RICH.len() - "END:VCARD\r\n".len()],
        )]);
        let on_card = slots(&view(&d, "p", "a", ALL));
        let s = crate::editor::Session::begin("p", &Card::parse(RICH), RICH, &NoPhotos);
        let in_form = crate::edit_view::slots(&s);
        // Nickname, company, title, role, two phones, an email, two addresses, a link, a chat account,
        // birthday, anniversary, spouse, groups and notes.
        assert_eq!(
            on_card,
            [
                [Slot::Line; 7].as_slice(),
                &[
                    Slot::Address { po_box: true },
                    Slot::Address { po_box: false }
                ],
                &[Slot::Line; 6],
                &[Slot::Notes],
            ]
            .concat()
        );
        assert_eq!(in_form, on_card);
        let tops_card = crate::layout::tops(&on_card, 300.0);
        let tops_form = crate::layout::tops(&in_form, 300.0);
        assert_eq!(tops_card, tops_form);
        // 7 tiles of 78 + 8, then the first address starts at 300 + 7 * 86.
        assert_eq!(tops_card[7], 902.0);
    }

    fn both_slots(vcard_body: &str) -> (Vec<Slot>, Vec<Slot>) {
        use contacts_core::{Card, NoPhotos};
        let text = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{vcard_body}END:VCARD\r\n");
        let d = dir(&[("p", "a", vcard_body)]);
        let s = crate::editor::Session::begin("p", &Card::parse(&text), &text, &NoPhotos);
        (slots(&view(&d, "p", "a", ALL)), crate::edit_view::slots(&s))
    }

    /// A company named differently from its organization: the form has no company line, and neither has the card.
    #[test]
    fn a_company_with_its_own_full_name_has_no_company_tile_in_card_or_form() {
        let (card, form) = both_slots("FN:Acme Incorporated\r\nORG:Acme\r\n");
        assert_eq!(card, form);
        assert_eq!(card, Vec::<Slot>::new());
    }

    /// A person marked "show as company" keeps a company line in the card and the form alike.
    #[test]
    fn a_person_shown_as_company_has_a_company_tile_in_card_and_form() {
        let (card, form) =
            both_slots("FN:Jo Smith\r\nN:Smith;Jo;;;\r\nORG:Acme\r\nX-ABShowAs:COMPANY\r\n");
        assert_eq!(card, form);
        assert_eq!(card, [Slot::Line]);
    }

    #[test]
    fn the_form_is_built_from_its_plan() {
        use crate::edit_view::{Tile, plan};
        use contacts_core::{Card, NoPhotos};
        let s = crate::editor::Session::begin("p", &Card::parse(RICH), RICH, &NoPhotos);
        assert_eq!(
            plan(&s),
            [
                Tile::Nickname,
                Tile::Company,
                Tile::Title,
                Tile::Role,
                Tile::Phone(0),
                Tile::Phone(1),
                Tile::Email(0),
                Tile::Address(0),
                Tile::Address(1),
                Tile::Url(0),
                Tile::Chat(0),
                Tile::Birthday,
                Tile::Date(0),
                Tile::Related(0),
                Tile::Categories,
                Tile::Notes,
            ]
        );
    }
}
