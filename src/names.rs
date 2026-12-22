//! How a contact is named in the list and on the card.

use std::ops::Range;

use contacts_core::{Contact, Heading, Kind, NameSource, SortOrder, fold};

use crate::settings::NameOrder;

/// The name to show. A person with both a given and a family name follows the name order; every other name is
/// shown as the card gives it.
pub fn display_name(c: &Contact, order: NameOrder) -> String {
    crate::actions::strip_direction_overrides(&ordered_name(c, order))
}

fn ordered_name(c: &Contact, order: NameOrder) -> String {
    if order == NameOrder::LastFirst
        && c.kind == Kind::Person
        && c.name_source == NameSource::Name
        && !c.name.family.is_empty()
        && !c.name.given.is_empty()
    {
        return format!("{}, {}", c.name.family, c.name.given);
    }
    c.display_name.clone()
}

/// The part of the displayed name that is the family name, as a byte range, for drawing it bold. Only a person
/// named from both parts has one; every other name is drawn plain. In first-last order the last match counts, so a
/// family name that also appears in the given name or a title is not the one picked.
pub fn bold_range(c: &Contact, order: NameOrder) -> Option<Range<usize>> {
    if c.kind != Kind::Person
        || c.name_source != NameSource::Name
        || c.name.family.is_empty()
        || c.name.given.is_empty()
    {
        return None;
    }
    let shown = display_name(c, order);
    let family = crate::actions::strip_direction_overrides(&c.name.family);
    let start = match order {
        NameOrder::LastFirst => shown.starts_with(&family).then_some(0)?,
        NameOrder::FirstLast => shown.rfind(&family)?,
    };
    Some(start..start + family.len())
}

/// What a list row draws bold: the whole name on the selected row, otherwise the family name.
pub fn row_bold(c: &Contact, order: NameOrder, selected: bool) -> Option<Range<usize>> {
    if selected {
        let len = display_name(c, order).len();
        return (len > 0).then_some(0..len);
    }
    bold_range(c, order)
}

/// One or two letters for a picture-less avatar: the first letters of the first and last words, or the first
/// letter of a single word.
pub fn initials(name: &str) -> String {
    let only_titles = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
        .all(is_title);
    let mut words = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty() && (!is_title(w) || only_titles))
        .filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let Some(first) = words.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().collect();
    // Arabic letters join into one shape when written side by side, so a second initial would merge with the first.
    if let (false, Some(last)) = (joins(first), words.next_back()) {
        out.extend(last.to_uppercase());
    }
    out
}

fn joins(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

const TITLES: &[&str] = &[
    "dr", "prof", "mr", "mrs", "ms", "mx", "sir", "dame", "rev", "hon", "jr", "sr", "ii", "iii",
    "iv", "md", "phd",
];

fn is_title(word: &str) -> bool {
    TITLES.contains(&word.trim_matches('.').to_lowercase().as_str())
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0x20000..=0x2FFFF)
}

fn first_letter(s: &str) -> Option<char> {
    s.chars().find(|c| c.is_alphanumeric())
}

/// The letters in a picture-less avatar. A person with a structured name gets the first letters of the given and
/// family names, so titles and suffixes never count; any other name uses the first and last words that are not
/// titles.
pub fn contact_initials(c: &Contact) -> String {
    if c.kind == Kind::Person && c.name_source == NameSource::Name {
        let given = first_letter(&c.name.given);
        let family = first_letter(&c.name.family);
        let letters: Option<(char, Option<char>)> = match (given, family) {
            (Some(g), Some(f)) if is_han(g) || is_han(f) => {
                Some((if is_han(f) { f } else { g }, None))
            }
            (Some(g), Some(_)) if joins(g) => Some((g, None)),
            (Some(g), Some(f)) => Some((g, Some(f))),
            (Some(l), None) | (None, Some(l)) => Some((l, None)),
            (None, None) => None,
        };
        if let Some((a, b)) = letters {
            let mut out: String = a.to_uppercase().collect();
            if let Some(b) = b {
                out.extend(b.to_uppercase());
            }
            return out;
        }
    }
    initials(&c.display_name)
}

/// The entries of the letter strip, each the letter drawn and the heading a click goes to. Every Latin letter A to Z
/// and the symbols entry are always there, whether or not a contact has that letter. Between Z and the symbols
/// entry come the other alphabets that have contacts: one entry each, drawn as a letter that cannot be taken for a
/// Latin one and leading to its first heading in list order.
pub fn strip_entries(headings: &[Heading]) -> Vec<(char, Heading)> {
    let mut out: Vec<(char, Heading)> = ('A'..='Z').map(|c| (c, Heading(c))).collect();
    let mut seen: Vec<&'static str> = Vec::new();
    for h in headings {
        let c = h.0;
        if c.is_ascii() {
            continue;
        }
        let script = script_of(c);
        if script == "latin" {
            continue;
        }
        if !seen.contains(&script) {
            seen.push(script);
            out.push((script_letter(script).unwrap_or(c), *h));
        }
    }
    out.push(('#', Heading::SYMBOLS));
    out
}

/// The heading a press on entry `index` of the strip scrolls to: that entry's own heading when the list has it,
/// else the nearest later entry that has one, else the nearest earlier one. `None` for an empty list.
pub fn jump_target(
    entries: &[(char, Heading)],
    present: &[Heading],
    index: usize,
) -> Option<Heading> {
    let has = |e: &(char, Heading)| present.contains(&e.1);
    let index = index.min(entries.len().checked_sub(1)?);
    entries[index..]
        .iter()
        .find(|e| has(e))
        .or_else(|| entries[..index].iter().rev().find(|e| has(e)))
        .map(|e| e.1)
}

fn script_letter(script: &str) -> Option<char> {
    Some(match script {
        "greek" => '\u{3A9}',
        "cyrillic" => '\u{42F}',
        "hebrew" => '\u{5D0}',
        "arabic" => '\u{639}',
        "devanagari" => '\u{905}',
        "thai" => '\u{E01}',
        "hangul" => '\u{D55C}',
        "cjk" => '\u{6587}',
        _ => return None,
    })
}

fn script_of(c: char) -> &'static str {
    match c as u32 {
        0x0370..=0x03FF | 0x1F00..=0x1FFF => "greek",
        0x0400..=0x052F => "cyrillic",
        0x0590..=0x05FF => "hebrew",
        0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            "arabic"
        }
        0x0900..=0x097F => "devanagari",
        0x0E00..=0x0E7F => "thai",
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => "hangul",
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF => "cjk",
        0x00C0..=0x02AF => "latin",
        _ => "other",
    }
}

/// What the type-to-jump matches against, in the order the list is sorted.
pub fn jump_key(c: &Contact, sort: SortOrder) -> String {
    match sort {
        SortOrder::Last
            if c.kind == Kind::Person
                && c.name_source == NameSource::Name
                && !c.name.family.is_empty() =>
        {
            fold(&format!("{} {}", c.name.family, c.name.given))
        }
        _ => fold(&c.display_name),
    }
}

/// What the second line of a row says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subtitle {
    Company(String),
    MailingList,
    Group,
    None,
}

pub fn subtitle(c: &Contact) -> Subtitle {
    match c.kind {
        Kind::MailingList => Subtitle::MailingList,
        Kind::AppleGroup => Subtitle::Group,
        _ => {
            let org = &c.organization.name;
            if org.is_empty() || (c.name_source == NameSource::Company && *org == c.display_name) {
                Subtitle::None
            } else {
                Subtitle::Company(org.clone())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use contacts_core::Card;

    fn contact(vcard: &str) -> Contact {
        Card::parse(&format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\n{vcard}END:VCARD\r\n"
        ))
        .contact()
        .clone()
    }

    /// The bold part of the name shown for `vcard`.
    fn bold(vcard: &str, order: NameOrder) -> Option<String> {
        let c = contact(vcard);
        let shown = display_name(&c, order);
        bold_range(&c, order).map(|r| shown[r].to_string())
    }

    #[test]
    fn the_family_name_is_bold_in_either_order() {
        let v = "UID:1\r\nFN:Aaron Michalove\r\nN:Michalove;Aaron;;;\r\n";
        assert_eq!(bold(v, NameOrder::FirstLast).as_deref(), Some("Michalove"));
        assert_eq!(bold(v, NameOrder::LastFirst).as_deref(), Some("Michalove"));
        let c = contact(v);
        assert_eq!(bold_range(&c, NameOrder::FirstLast), Some(6..15));
        assert_eq!(bold_range(&c, NameOrder::LastFirst), Some(0..9));
    }

    #[test]
    fn particles_and_other_scripts_stay_in_the_bold_part() {
        let v = "UID:1\r\nFN:Jan van der Berg\r\nN:van der Berg;Jan;;;\r\n";
        assert_eq!(
            bold(v, NameOrder::FirstLast).as_deref(),
            Some("van der Berg")
        );
        let v = "UID:2\r\nFN:Zoë Ångström\r\nN:Ångström;Zoë;;;\r\n";
        assert_eq!(bold(v, NameOrder::FirstLast).as_deref(), Some("Ångström"));
        assert_eq!(bold(v, NameOrder::LastFirst).as_deref(), Some("Ångström"));
        let v = "UID:3\r\nFN:Иван Петров\r\nN:Петров;Иван;;;\r\n";
        assert_eq!(bold(v, NameOrder::FirstLast).as_deref(), Some("Петров"));
        let v = "UID:4\r\nFN:太郎 山田\r\nN:山田;太郎;;;\r\n";
        assert_eq!(bold(v, NameOrder::FirstLast).as_deref(), Some("山田"));
    }

    #[test]
    fn a_family_name_repeated_in_the_name_bolds_the_last_one() {
        let v = "UID:1\r\nFN:Lee Lee\r\nN:Lee;Lee;;;\r\n";
        let c = contact(v);
        assert_eq!(bold_range(&c, NameOrder::FirstLast), Some(4..7));
        let v = "UID:2\r\nFN:Dr. Ann Placeholder Jr.\r\nN:Placeholder;Ann;;Dr.;Jr.\r\n";
        assert_eq!(
            bold(v, NameOrder::FirstLast).as_deref(),
            Some("Placeholder")
        );
    }

    #[test]
    fn the_selected_row_is_bold_all_through() {
        let two = contact("UID:1\r\nFN:Aaron Michalove\r\nN:Michalove;Aaron;;;\r\n");
        assert_eq!(row_bold(&two, NameOrder::FirstLast, true), Some(0..15));
        assert_eq!(row_bold(&two, NameOrder::LastFirst, true), Some(0..16));
        assert_eq!(row_bold(&two, NameOrder::FirstLast, false), Some(6..15));
        let one = contact("UID:2\r\nFN:Madonna\r\nN:;Madonna;;;\r\n");
        assert_eq!(row_bold(&one, NameOrder::FirstLast, true), Some(0..7));
        assert_eq!(row_bold(&one, NameOrder::FirstLast, false), None);
    }

    #[test]
    fn names_without_two_parts_have_no_bold() {
        assert_eq!(
            bold(
                "UID:1\r\nFN:Madonna\r\nN:;Madonna;;;\r\n",
                NameOrder::FirstLast
            ),
            None
        );
        assert_eq!(
            bold(
                "UID:2\r\nFN:Placeholder\r\nN:Placeholder;;;;\r\n",
                NameOrder::FirstLast
            ),
            None
        );
        let company = "UID:3\r\nFN:Example Co\r\nORG:Example Co\r\nX-ABShowAs:COMPANY\r\n";
        assert_eq!(bold(company, NameOrder::LastFirst), None);
        let list = "UID:4\r\nFN:Book club\r\nX-EVOLUTION-LIST:TRUE\r\n";
        assert_eq!(bold(list, NameOrder::FirstLast), None);
    }

    #[test]
    fn a_name_cannot_reorder_the_text_around_it() {
        let c = contact("FN:Ann \u{202e}tset\u{202c}\r\nN:;Ann;;;\r\n");
        assert_eq!(display_name(&c, NameOrder::FirstLast), "Ann tset");
    }

    #[test]
    fn last_first_order_writes_family_name_first() {
        let c = contact("UID:1\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n");
        assert_eq!(display_name(&c, NameOrder::FirstLast), "Ann Placeholder");
        assert_eq!(display_name(&c, NameOrder::LastFirst), "Placeholder, Ann");
    }

    #[test]
    fn names_without_both_parts_are_shown_as_given() {
        let one = contact("UID:1\r\nFN:Madonna\r\nN:;Madonna;;;\r\n");
        assert_eq!(display_name(&one, NameOrder::LastFirst), "Madonna");
        let company = contact("UID:2\r\nFN:Example Co\r\nORG:Example Co\r\nX-ABShowAs:COMPANY\r\n");
        assert_eq!(
            display_name(&company, NameOrder::LastFirst),
            company.display_name
        );
    }

    #[test]
    fn initials_cover_several_scripts() {
        assert_eq!(initials("Ann Placeholder"), "AP");
        assert_eq!(initials("ann"), "A");
        assert_eq!(initials("Anna Maria von Beispiel"), "AB");
        assert_eq!(initials("Иван Петров"), "ИП");
        assert_eq!(initials("王小明"), "王");
        assert_eq!(initials("محمد علي"), "م");
        assert_eq!(initials("ليلى الحسن"), "ل");
        assert_eq!(initials("Ann ليلى"), "Aل");
        assert_eq!(initials("Placeholder, Ann"), "PA");
        assert_eq!(initials("  "), "");
        assert_eq!(initials("(555) 0100"), "50");
    }

    #[test]
    fn titles_and_suffixes_do_not_count_as_initials() {
        assert_eq!(
            initials("Dr. Maximiliana Featherstonehaugh-Ravenscroft III"),
            "MF"
        );
        assert_eq!(initials("Prof. Ann Placeholder"), "AP");
        assert_eq!(initials("Ann Placeholder Jr."), "AP");
        assert_eq!(initials("Dr."), "D");
        assert_eq!(initials("Dr. Prof."), "DP");
    }

    #[test]
    fn a_structured_name_gives_the_initials() {
        let c = contact("UID:1\r\nFN:Dr. Max Feather III\r\nN:Feather;Max;;Dr.;III\r\n");
        assert_eq!(contact_initials(&c), "MF");
        let only_title = contact("UID:2\r\nFN:Dr.\r\n");
        assert_eq!(contact_initials(&only_title), "D");
        let han = contact("UID:3\r\nFN:李小龙\r\nN:李;小龙;;;\r\n");
        assert_eq!(contact_initials(&han), "李");
        let arabic = contact("UID:4\r\nFN:ليلى الحسن\r\nN:الحسن;ليلى;;;\r\n");
        assert_eq!(contact_initials(&arabic), "ل");
        let given_only = contact("UID:5\r\nFN:Cher\r\nN:;Cher;;;\r\n");
        assert_eq!(contact_initials(&given_only), "C");
    }

    #[test]
    fn the_strip_always_has_every_letter_and_adds_the_alphabets_in_use() {
        let h = |c: char| Heading(c);
        let heads = [
            h('A'),
            h('B'),
            h('Α'),
            h('Б'),
            h('В'),
            h('ל'),
            h('ก'),
            h('ข'),
            h('ㄱ'),
            h('文'),
            h('#'),
        ];
        let got = strip_entries(&heads);
        let letters: String = got.iter().map(|e| e.0).collect();
        assert_eq!(
            letters,
            "ABCDEFGHIJKLMNOPQRSTUVWXYZ\u{3A9}\u{42F}\u{5D0}\u{E01}\u{D55C}\u{6587}#"
        );
        assert_eq!(got[2], ('C', h('C')));
        assert_eq!(got[26], ('\u{3A9}', h('Α')));
        assert_eq!(got[27], ('\u{42F}', h('Б')));
        assert_eq!(got[32], ('#', Heading::SYMBOLS));
        let none: String = strip_entries(&[]).iter().map(|e| e.0).collect();
        assert_eq!(none, "ABCDEFGHIJKLMNOPQRSTUVWXYZ#");
    }

    #[test]
    fn a_letter_with_no_contacts_jumps_forward_then_back() {
        let h = Heading;
        let entries = strip_entries(&[]);
        let present = [h('B'), h('D'), h('M')];
        let at = |c: char| entries.iter().position(|e| e.0 == c).unwrap();
        // Present: itself.
        assert_eq!(jump_target(&entries, &present, at('D')), Some(h('D')));
        // Absent: the next section that exists.
        assert_eq!(jump_target(&entries, &present, at('A')), Some(h('B')));
        assert_eq!(jump_target(&entries, &present, at('C')), Some(h('D')));
        assert_eq!(jump_target(&entries, &present, at('E')), Some(h('M')));
        // Nothing after: the previous one.
        assert_eq!(jump_target(&entries, &present, at('Z')), Some(h('M')));
        assert_eq!(jump_target(&entries, &present, at('#')), Some(h('M')));
        // The symbols section is the end of the list.
        let with_symbols = [h('B'), Heading::SYMBOLS];
        assert_eq!(
            jump_target(&entries, &with_symbols, at('Q')),
            Some(Heading::SYMBOLS)
        );
        assert_eq!(jump_target(&entries, &[], at('Q')), None);
    }

    #[test]
    fn jump_key_follows_the_sort_order_and_ignores_accents() {
        let c = contact("UID:1\r\nFN:Ánn Placeholder\r\nN:Placeholder;Ánn;;;\r\n");
        assert_eq!(jump_key(&c, SortOrder::First), "ann placeholder");
        assert_eq!(jump_key(&c, SortOrder::Last), "placeholder ann");
    }

    #[test]
    fn rows_name_lists_and_groups_instead_of_a_company() {
        let list = contact("UID:1\r\nFN:Book club\r\nX-EVOLUTION-LIST:TRUE\r\nORG:Ignored\r\n");
        assert_eq!(subtitle(&list), Subtitle::MailingList);
        let group = contact("UID:2\r\nFN:Chess\r\nX-ADDRESSBOOKSERVER-KIND:group\r\n");
        assert_eq!(subtitle(&group), Subtitle::Group);
        let p =
            contact("UID:3\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\nORG:Example Co\r\n");
        assert_eq!(subtitle(&p), Subtitle::Company("Example Co".into()));
        let none = contact("UID:4\r\nFN:Ann Placeholder\r\nN:Placeholder;Ann;;;\r\n");
        assert_eq!(subtitle(&none), Subtitle::None);
    }
}
