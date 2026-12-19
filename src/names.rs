//! How a contact is named in the list and on the card.

use contacts_core::{Contact, Kind, NameSource, SortOrder, fold};

use crate::settings::NameOrder;

/// The name to show. A person with both a given and a family name follows the name order; every other name is
/// shown as the card gives it.
pub fn display_name(c: &Contact, order: NameOrder) -> String {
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

/// One or two letters for a picture-less avatar: the first letters of the first and last words, or the first
/// letter of a single word.
pub fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|w| !w.is_empty())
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
