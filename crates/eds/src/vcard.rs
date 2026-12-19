//! The little this crate needs to know about vCard text: a card's UID.

/// The value of the card's `UID` line, with folded continuation lines joined.
pub fn card_uid(card: &str) -> Option<String> {
    let mut lines = card.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    while let Some(line) = lines.next() {
        let name_end = line.find([':', ';']).unwrap_or(line.len());
        // "item1.UID" is a grouped property; the group does not change what it is.
        let name = line[..name_end].rsplit('.').next().unwrap_or("");
        if !name.eq_ignore_ascii_case("UID") || name_end == line.len() {
            continue;
        }
        let value_start = line.find(':')? + 1;
        let mut value = line[value_start..].to_string();
        // Peek at continuation lines: they start with one space or tab.
        for next in lines.clone() {
            match next.strip_prefix([' ', '\t']) {
                Some(more) => value.push_str(more),
                None => break,
            }
        }
        return (!value.is_empty()).then_some(value);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_uid_among_other_lines() {
        let c = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ana Test\r\nUID:abc-123\r\nEND:VCARD\r\n";
        assert_eq!(card_uid(c).as_deref(), Some("abc-123"));
    }

    #[test]
    fn joins_a_folded_uid() {
        let c = "BEGIN:VCARD\r\nUID:abcdef\r\n ghijkl\r\n\tmn\r\nFN:X\r\nEND:VCARD\r\n";
        assert_eq!(card_uid(c).as_deref(), Some("abcdefghijklmn"));
    }

    #[test]
    fn ignores_lines_that_only_start_like_uid() {
        let c = "BEGIN:VCARD\r\nUIDX:nope\r\nX-UID:nope\r\nFN:UID:nope\r\nEND:VCARD\r\n";
        assert_eq!(card_uid(c), None);
    }

    #[test]
    fn accepts_lowercase_groups_and_parameters() {
        assert_eq!(
            card_uid("BEGIN:VCARD\nitem3.uid:g-1\nEND:VCARD").as_deref(),
            Some("g-1")
        );
        assert_eq!(
            card_uid("BEGIN:VCARD\nUID;VALUE=text:p-2\nEND:VCARD").as_deref(),
            Some("p-2")
        );
    }

    #[test]
    fn a_card_without_uid_has_none() {
        assert_eq!(card_uid("BEGIN:VCARD\r\nFN:A\r\nEND:VCARD\r\n"), None);
        assert_eq!(card_uid("BEGIN:VCARD\r\nUID:\r\nEND:VCARD\r\n"), None);
    }
}
