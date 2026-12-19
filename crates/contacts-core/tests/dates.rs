//! Dates with multi-byte characters never panic and are left out of the contact.
use contacts_core::Card;

fn card_with(line: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ana Test\r\n{line}\r\nEND:VCARD\r\n"
    ))
}

#[test]
fn a_short_date_with_a_multibyte_character_is_ignored() {
    for line in [
        "BDAY:--a\u{20ac}",
        "BDAY:--\u{20ac}ab",
        "BDAY:--0\u{e9}1",
        "BDAY:--0-\u{20ac}0",
        "ANNIVERSARY:--a\u{20ac}",
        "X-EVOLUTION-ANNIVERSARY:--a\u{20ac}",
        "X-ABDATE:--a\u{20ac}",
        "BDAY:1990\u{20ac}0402",
        "BDAY:199004\u{20ac}\u{20ac}",
    ] {
        let c = card_with(line);
        assert!(c.contact().birthday.is_none(), "{line}");
        assert!(c.contact().dates.is_empty(), "{line}");
    }
}

#[test]
fn a_well_formed_date_still_reads() {
    let c = card_with("BDAY:--0402");
    assert_eq!(c.contact().birthday.unwrap().to_string(), "--04-02");
}

#[test]
fn a_day_the_month_does_not_have_is_left_out() {
    for line in [
        "BDAY:1999-02-31",
        "BDAY:19990431",
        "BDAY:--02-30",
        "BDAY:--0631",
        "BDAY:1999-02-29",
        "BDAY:19000229",
    ] {
        assert!(card_with(line).contact().birthday.is_none(), "{line}");
    }
}

#[test]
fn the_last_day_of_each_month_is_kept() {
    for (line, shown) in [
        ("BDAY:1999-02-28", "1999-02-28"),
        ("BDAY:20000229", "2000-02-29"),
        ("BDAY:--02-29", "--02-29"),
        ("BDAY:19990430", "1999-04-30"),
        ("BDAY:--12-31", "--12-31"),
    ] {
        let d = card_with(line).contact().birthday;
        assert_eq!(d.map(|d| d.to_string()).as_deref(), Some(shown), "{line}");
    }
}

fn quoted_printable_card(n: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:2.1\r\n{n}\r\nEND:VCARD\r\n"
    ))
}

#[test]
fn an_encoded_delimiter_in_a_21_name_stays_inside_its_part() {
    let c = quoted_printable_card("N;ENCODING=QUOTED-PRINTABLE:Do=3Be;Ann;;;");
    let n = &c.contact().name;
    assert_eq!((n.family.as_str(), n.given.as_str()), ("Do;e", "Ann"));
}

#[test]
fn an_encoded_comma_in_a_21_category_stays_inside_its_name() {
    let c = quoted_printable_card("CATEGORIES;ENCODING=QUOTED-PRINTABLE:Smith=2C Jones,Club");
    assert_eq!(c.contact().categories, ["Smith, Jones", "Club"]);
}

#[test]
fn encoded_letters_still_decode_in_each_part() {
    let c =
        quoted_printable_card("N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:=C3=96=C3=A9;=C3=89va;;;");
    let n = &c.contact().name;
    assert_eq!(
        (n.family.as_str(), n.given.as_str()),
        ("\u{d6}\u{e9}", "\u{c9}va")
    );
}

#[test]
fn a_category_spelled_with_and_without_accents_counts_once() {
    let c = Card::parse(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann Test\r\nCATEGORIES:Caf\u{e9},Cafe,CAF\u{c9}\r\nEND:VCARD\r\n",
    );
    assert_eq!(c.contact().categories, ["Caf\u{e9}"]);
}
