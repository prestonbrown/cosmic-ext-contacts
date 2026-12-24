//! Editing a card: each test changes one thing and states by hand which lines come out different.

mod common;
use common::edit::{changed, physical, text};
use contacts_core::raw::*;
use contacts_core::*;

fn form(prefix: &str) -> (Card, Form) {
    let c = common::card(prefix);
    let f = Form::from_card(&c);
    (c, f)
}

fn lines(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_form_equal_to_the_card_returns_the_same_bytes() {
    for (name, bytes) in common::all_fixtures() {
        let c = Card::from_bytes(&bytes);
        let out = apply(&c, &Form::from_card(&c));
        assert_eq!(out.bytes(), &bytes[..], "{name}");
    }
}

#[test]
fn renaming_changes_n_and_the_matching_fn_only() {
    let (c, mut f) = form("01");
    f.name.given = "Jaime".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(
        old,
        lines(&["FN:Dr. Jamie Q. Sample Jr.", "N:Sample;Jamie;Q.;Dr.;Jr."])
    );
    assert_eq!(
        new,
        lines(&["FN:Dr. Jaime Q. Sample Jr.", "N:Sample;Jaime;Q.;Dr.;Jr."])
    );
}

#[test]
fn renaming_rewrites_a_full_name_that_is_not_the_composed_name() {
    let (c, mut f) = form("05");
    f.name.family = "Changed".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        old,
        lines(&[
            "FN;PREF=1:Sam Fixture",
            "FN;LANGUAGE=de:Sam Vorlage",
            "N:Fixture;Sam;A.,B.;;"
        ])
    );
    assert_eq!(
        new,
        lines(&[
            "FN;PREF=1:Sam A.\\,B. Changed",
            "FN;LANGUAGE=de:Sam Vorlage",
            "N:Changed;Sam;A.\\,B.;;"
        ])
    );
}

#[test]
fn phone_value_keeps_the_lines_label_and_group() {
    let (c, mut f) = form("01");
    f.phones[1].value = "+1 555-0199".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["item2.TEL:+1 555-0101"]));
    assert_eq!(new, lines(&["item2.TEL:+1 555-0199"]));
}

#[test]
fn a_known_label_replaces_the_type_words() {
    let (c, mut f) = form("01");
    f.phones[0].label = Label::known("work");
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["TEL;TYPE=CELL:+1 555-0100"]));
    assert_eq!(new, lines(&["TEL;TYPE=WORK:+1 555-0100"]));
}

#[test]
fn a_known_label_on_a_grouped_line_removes_the_group_label() {
    let (c, mut f) = form("01");
    f.phones[1].label = Label::known("home");
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(
        old,
        lines(&["item2.TEL:+1 555-0101", "item2.X-ABLabel:Cabin"])
    );
    assert_eq!(new, lines(&["item2.TEL;TYPE=HOME:+1 555-0101"]));
    assert_eq!(out.contact().phones[1].label, Label::known("home"));
}

#[test]
fn a_custom_label_rewrites_the_apple_label_line() {
    let (c, mut f) = form("01");
    f.phones[1].label = Label::custom("Lake house");
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["item2.X-ABLabel:Cabin"]));
    assert_eq!(new, lines(&["item2.X-ABLabel:Lake house"]));
}

#[test]
fn a_custom_label_on_a_plain_line_makes_a_new_group_with_the_label_right_after() {
    let (c, mut f) = form("01");
    f.phones[0].label = Label::custom("Boat");
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["TEL;TYPE=CELL:+1 555-0100"]));
    assert_eq!(
        new,
        lines(&["item6.TEL:+1 555-0100", "item6.X-ABLabel:Boat"])
    );
    assert_eq!(out.contact().phones[0].label, Label::custom("Boat"));
}

#[test]
fn apple_builtin_labels_are_written_the_apple_way() {
    let (c, mut f) = form("02");
    let i = f
        .related
        .iter()
        .position(|r| r.label.name == "mother")
        .unwrap();
    f.related[i].label = Label::known("father");
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["item4.X-ABLabel:_$!<Mother>!$_"]));
    assert_eq!(new, lines(&["item4.X-ABLabel:_$!<Father>!$_"]));
}

#[test]
fn preferred_is_a_type_word_in_30_and_a_parameter_in_40() {
    let (c, mut f) = form("01");
    f.phones[0].preferred = true;
    let (_, new) = changed(&c, &apply(&c, &f));
    assert_eq!(new, lines(&["TEL;TYPE=CELL,PREF:+1 555-0100"]));
    let (c, mut f) = form("05");
    f.phones[1].preferred = true;
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["TEL;TYPE=work:555 0141"]));
    assert_eq!(new, lines(&["TEL;TYPE=work;PREF=1:555 0141"]));
}

#[test]
fn removing_an_entry_removes_its_group_lines() {
    let (c, mut f) = form("01");
    f.phones.remove(1);
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        old,
        lines(&["item2.TEL:+1 555-0101", "item2.X-ABLabel:Cabin"])
    );
    assert!(new.is_empty());
}

#[test]
fn removing_an_address_removes_the_apple_address_marker_too() {
    let (c, mut f) = form("02");
    f.addresses.clear();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old.len(), 2, "{old:?}");
    assert!(old[1].starts_with("item2.X-ABADR"), "{old:?}");
    assert!(new.is_empty());
}

#[test]
fn a_new_phone_goes_before_end_in_the_cards_own_style() {
    let (c, mut f) = form("06");
    f.phones
        .push(Item::new("(555) 555-0199".into(), Label::known("home")));
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert!(old.is_empty());
    assert_eq!(new, lines(&["TEL;HOME:(555) 555-0199"]));
    assert!(
        text(&out).ends_with("REV:20261201T101112Z\r\nTEL;HOME:(555) 555-0199\r\nEND:VCARD\r\n")
    );
}

#[test]
fn non_ascii_text_in_a_21_card_becomes_quoted_printable_with_a_charset() {
    let (c, mut f) = form("06");
    f.name.given = "Zoë".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        old,
        lines(&["N;LANGUAGE=en-us:Mockup;Dana", "FN:Dana Mockup"])
    );
    assert_eq!(
        new,
        lines(&[
            "N;LANGUAGE=en-us;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Mockup;Zo=C3=AB;;=",
            ";",
            "FN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Zo=C3=AB Mockup",
        ])
    );
}

#[test]
fn a_quoted_printable_line_stays_quoted_printable_and_keeps_its_charset() {
    let (c, mut f) = form("07");
    f.name.given = "Josué".into();
    let (_, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        new,
        lines(&[
            "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=C3=BCller;Josu=C3=A9;;;",
            "FN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Josu=C3=A9 M=C3=BCller",
        ])
    );
}

#[test]
fn a_latin1_line_is_rewritten_as_utf8_with_the_charset_fixed() {
    let (c, mut f) = form("14");
    f.name.given = "Renata".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old.len(), 2);
    assert_eq!(
        new,
        lines(&[
            "N;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Andr=C3=A9;Renata;;;",
            "FN;ENCODING=QUOTED-PRINTABLE;CHARSET=UTF-8:Renata Andr=C3=A9",
        ])
    );
    assert_eq!(out.contact().name.given, "Renata");
    // The other raw Latin-1 line is untouched.
    assert_eq!(
        physical(&out).iter().filter(|l| l.contains(&0xE9)).count(),
        0
    );
}

#[test]
fn a_multi_line_note_in_a_21_card_is_quoted_printable() {
    let (c, mut f) = form("06");
    f.notes = "one\ntwo=2".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(
        old,
        lines(&[
            "NOTE;ENCODING=QUOTED-PRINTABLE:First line=0D=0A=",
            "Second line, with = sign: 1=3D1=0D=0A"
        ])
    );
    assert_eq!(
        new,
        lines(&["NOTE;ENCODING=QUOTED-PRINTABLE:one=0Atwo=3D2"])
    );
    assert_eq!(out.contact().notes, "one\ntwo=2");
}

#[test]
fn values_are_escaped_in_30() {
    let (c, mut f) = form("01");
    f.notes = "a;b,c\\d\ne".into();
    let out = apply(&c, &f);
    let (_, new) = changed(&c, &out);
    assert_eq!(new, lines(&["NOTE:a\\;b\\,c\\\\d\\ne"]));
    assert_eq!(out.contact().notes, "a;b,c\\d\ne");
}

#[test]
fn birthday_without_a_year_is_written_for_the_version() {
    let (c, mut f) = form("01");
    f.birthday = Some(PartialDate {
        year: None,
        month: 4,
        day: 2,
    });
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["BDAY:19800402"]));
    assert_eq!(new, lines(&["BDAY;X-APPLE-OMIT-YEAR=1604:1604-04-02"]));

    let (c, mut f) = form("05");
    f.birthday = Some(PartialDate {
        year: None,
        month: 5,
        day: 9,
    });
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["BDAY;VALUE=DATE-AND-OR-TIME:--0402"]));
    assert_eq!(new, lines(&["BDAY;VALUE=DATE-AND-OR-TIME:--0509"]));
}

#[test]
fn giving_a_yearless_birthday_a_year_drops_the_omit_year_marker() {
    let (c, mut f) = form("02");
    f.birthday = Some(PartialDate {
        year: Some(1975),
        month: 4,
        day: 2,
    });
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["BDAY;X-APPLE-OMIT-YEAR=1604:1604-04-02"]));
    assert_eq!(new, lines(&["BDAY:1975-04-02"]));
}

#[test]
fn clearing_a_field_removes_its_line() {
    let (c, mut f) = form("01");
    f.title.clear();
    f.birthday = None;
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["TITLE:Engineer", "BDAY:19800402"]));
    assert!(new.is_empty());
    assert_eq!(out.contact().title, "");
    assert_eq!(out.contact().birthday, None);
}

#[test]
fn long_values_fold_at_75_octets_never_inside_a_character() {
    let (c, mut f) = form("01");
    // "NOTE:" is 5 octets; 69 letters make 74, so the 4-octet emoji would straddle octet 75.
    f.notes = format!("{}😀tail", "a".repeat(69));
    let out = apply(&c, &f);
    let note = physical(&out)
        .into_iter()
        .position(|l| l.starts_with(b"NOTE:"))
        .unwrap();
    let phys = physical(&out);
    assert_eq!(
        phys[note],
        format!("NOTE:{}\r\n", "a".repeat(69)).into_bytes()
    );
    assert_eq!(phys[note + 1], " 😀tail\r\n".as_bytes());
    assert_eq!(out.contact().notes, f.notes);
}

#[test]
fn a_combining_mark_at_the_fold_survives() {
    let (c, mut f) = form("01");
    f.notes = format!("{}e\u{301}x", "a".repeat(69));
    let out = apply(&c, &f);
    for l in physical(&out) {
        assert!(std::str::from_utf8(&l).is_ok());
        assert!(l.len() <= 77);
    }
    assert_eq!(out.contact().notes, f.notes);
}

#[test]
fn a_two_megabyte_photo_replaces_the_old_one() {
    let (c, mut f) = form("02");
    let bytes: Vec<u8> = (0..2_000_000u32).map(|i| (i * 7 + i / 13) as u8).collect();
    f.photo = PhotoEdit::Replace {
        bytes: bytes.clone(),
        mime: "image/png".into(),
    };
    let out = apply(&c, &f);
    assert_eq!(out.photo_bytes().unwrap(), bytes);
    let (old, _) = changed(&c, &out);
    assert!(
        old[0].starts_with("PHOTO;ENCODING=b;TYPE=JPEG:"),
        "{}",
        old[0]
    );
    for l in physical(&out) {
        assert!(l.len() <= 77, "{}", l.len());
    }
    // Every line outside the photo is the same.
    let a: Vec<_> = physical(&c)
        .into_iter()
        .filter(|l| !l.starts_with(b"PHOTO") && !l.starts_with(b" "))
        .collect();
    let b: Vec<_> = physical(&out)
        .into_iter()
        .filter(|l| !l.starts_with(b"PHOTO") && !l.starts_with(b" "))
        .collect();
    assert_eq!(a, b);
}

#[test]
fn removing_a_photo_removes_the_line_and_the_21_terminator() {
    let (c, mut f) = form("06");
    f.photo = PhotoEdit::Remove;
    let out = apply(&c, &f);
    assert!(out.contact().photo.is_none());
    assert!(!text(&out).contains("PHOTO"));
    assert!(text(&out).contains("EMAIL;PREF;INTERNET:dana@example.com\r\nX-MS-IMADDRESS:dana@chat.example.com\r\nX-MS-OL-DESIGN"));
}

#[test]
fn a_photo_in_a_40_card_is_a_data_uri() {
    let (c, mut f) = form("05");
    f.photo = PhotoEdit::Replace {
        bytes: vec![1, 2, 3, 4],
        mime: "image/jpeg".into(),
    };
    let out = apply(&c, &f);
    assert!(text(&out).contains("PHOTO:data:image/jpeg;base64,AQIDBA==\r\n"));
    assert_eq!(out.photo_bytes().unwrap(), vec![1, 2, 3, 4]);
}

#[test]
fn identical_phones_are_edited_by_line() {
    let c = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:Dup\nTEL:555 1\nTEL:555 1\nEND:VCARD\n");
    let mut f = Form::from_card(&c);
    f.phones[1].value = "555 2".into();
    let out = apply(&c, &f);
    assert_eq!(
        text(&out),
        "BEGIN:VCARD\nVERSION:3.0\nFN:Dup\nTEL:555 1\nTEL:555 2\nEND:VCARD\n"
    );
    let mut f = Form::from_card(&c);
    f.phones.remove(0);
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\nVERSION:3.0\nFN:Dup\nTEL:555 1\nEND:VCARD\n"
    );
}

#[test]
fn a_property_that_appears_twice_changes_the_one_the_model_reads() {
    let c = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:Two\nTITLE:First\nTITLE:Second\nEND:VCARD\n");
    let mut f = Form::from_card(&c);
    assert_eq!(f.title, "First");
    f.title = "Changed".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\nVERSION:3.0\nFN:Two\nTITLE:Changed\nTITLE:Second\nEND:VCARD\n"
    );
}

#[test]
fn empty_values_are_not_written_and_empty_lines_stay() {
    let c = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:E\nTEL:\nEND:VCARD\n");
    let mut f = Form::from_card(&c);
    assert!(f.phones.is_empty());
    f.phones.push(Item::new("  ".into(), Label::known("home")));
    assert_eq!(apply(&c, &f).bytes(), c.bytes());
    let c = Card::parse("BEGIN:VCARD\nVERSION:3.0\nFN:E\nTEL:555 1\nEND:VCARD\n");
    let mut f = Form::from_card(&c);
    f.phones[0].value = "".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\nVERSION:3.0\nFN:E\nEND:VCARD\n"
    );
}

#[test]
fn lines_without_a_final_line_ending_and_mixed_endings_survive() {
    let (c, mut f) = form("12");
    f.emails[0].value = "alex@new.example.com".into();
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["EMAIL:alex@example.com"]));
    assert_eq!(new, lines(&["EMAIL:alex@new.example.com"]));
    assert!(out.bytes().ends_with(b"END:VCARD"));
    // The CRLF of the edited line is kept.
    assert!(
        out.bytes()
            .windows(30)
            .any(|w| w == b"EMAIL:alex@new.example.com\r\nEM")
    );
}

#[test]
fn categories_and_nicknames_edits() {
    let (c, mut f) = form("01");
    f.categories = vec!["myContacts".into(), "Book club".into(), "New, group".into()];
    let out = apply(&c, &f);
    let (old, new) = changed(&c, &out);
    assert_eq!(old, lines(&["CATEGORIES:myContacts,starred,Book club"]));
    assert_eq!(
        new,
        lines(&["CATEGORIES:myContacts,Book club,New\\, group"])
    );
    assert_eq!(
        out.contact().categories,
        vec!["myContacts", "Book club", "New, group"]
    );
}

#[test]
fn android_lines_are_replaced_by_standard_ones_when_edited() {
    let (c, mut f) = form("07");
    f.related[0].value.name = "Rob".into();
    let out = apply(&c, &f);
    assert!(
        text(&out).contains("X-ABRELATEDNAMES:Rob"),
        "{}",
        text(&out)
    );
    assert!(!text(&out).contains("relation"));
    assert_eq!(out.contact().related[0].value.name, "Rob");
}

#[test]
fn a_new_card_is_30_with_a_fresh_uid() {
    let mut f = Form::default();
    f.name.given = "Kim".into();
    f.name.family = "Placeholder".into();
    f.emails
        .push(Item::new("kim@example.com".into(), Label::known("home")));
    f.phones
        .push(Item::new("555 0100".into(), Label::custom("Studio")));
    let a = new_card(&f);
    let b = new_card(&f);
    let t = text(&a);
    assert!(t.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:"), "{t}");
    assert!(t.contains("FN:Kim Placeholder\r\n") && t.contains("N:Placeholder;Kim;;;\r\n"));
    assert!(t.contains("EMAIL;TYPE=HOME:kim@example.com\r\n"));
    assert!(
        t.contains("item1.TEL:555 0100\r\nitem1.X-ABLabel:Studio\r\nEND:VCARD\r\n"),
        "{t}"
    );
    assert_eq!(a.contact().display_name, "Kim Placeholder");
    assert_ne!(a.contact().uid, b.contact().uid);
    assert_eq!(a.contact().uid.len(), 36);
}

#[test]
fn a_company_card_gets_its_organization_as_the_full_name() {
    let mut f = Form::default();
    f.organization.name = "Example Co".into();
    let c = new_card(&f);
    assert!(text(&c).contains("FN:Example Co\r\n"));
    assert_eq!(c.contact().kind, Kind::Company);
}

#[test]
fn unknown_lines_groups_and_order_survive_a_phone_edit() {
    let (c, mut f) = form("02");
    f.phones[0].value = "555-0000".into();
    let (old, new) = changed(&c, &apply(&c, &f));
    assert_eq!(old, lines(&["TEL;type=CELL;type=VOICE;type=pref:555-0110"]));
    assert_eq!(new, lines(&["TEL;type=CELL;type=VOICE;type=pref:555-0000"]));
}

#[test]
fn tel_uri_values_stay_uris() {
    let (c, mut f) = form("05");
    f.phones[0].value = "+1 555 0199 x12".into();
    let (_, new) = changed(&c, &apply(&c, &f));
    assert_eq!(
        new,
        lines(&["TEL;VALUE=uri;PREF=1;TYPE=\"voice,cell\":tel:+1-555-0199;ext=12"])
    );
}

#[test]
fn a_date_added_to_a_40_card_uses_anniversary() {
    let (c, mut f) = form("05");
    f.dates.push(Item::new(
        PartialDate {
            year: Some(2020),
            month: 1,
            day: 9,
        },
        Label::known("other"),
    ));
    let out = apply(&c, &f);
    assert!(
        text(&out).contains("item1.X-ABDATE:20200109\n")
            || text(&out).contains("item1.X-ABDATE:20200109\r\n")
    );
    assert_eq!(
        out.contact().dates.last().unwrap().label,
        Label::known("other")
    );
}

#[test]
fn a_40_card_keeps_non_ascii_text_as_plain_utf8() {
    let (c, mut f) = form("05");
    f.title = "Dr. Zoë ✓".into();
    let out = apply(&c, &f);
    assert!(text(&out).contains("TITLE:Dr. Zoë ✓\r\n") || text(&out).contains("TITLE:Dr. Zoë ✓\n"));
    assert_eq!(out.contact().title, "Dr. Zoë ✓");
}

#[test]
fn a_30_card_keeps_non_ascii_text_as_plain_utf8() {
    let (c, mut f) = form("01");
    f.title = "Zoë".into();
    let (_, new) = changed(&c, &apply(&c, &f));
    assert_eq!(new, lines(&["TITLE:Zoë"]));
}

#[test]
fn a_quoted_printable_line_wraps_without_splitting_an_escape() {
    let (c, mut f) = form("06");
    f.notes = "é".repeat(40);
    let out = apply(&c, &f);
    let phys = physical(&out);
    let start = phys.iter().position(|l| l.starts_with(b"NOTE")).unwrap();
    let mut n = 0;
    for l in &phys[start..] {
        let body = String::from_utf8_lossy(l).trim_end().to_string();
        assert!(body.len() <= 76, "{body}");
        let cut_escape = body.len() >= 2 && body[..body.len() - 1].ends_with('=') && body != "=";
        assert!(!cut_escape, "{body}");
        n += 1;
        if !body.ends_with('=') {
            break;
        }
    }
    assert!(
        n >= 3,
        "80 octets of text should wrap more than twice, wrapped over {n} lines"
    );
    assert_eq!(out.contact().notes, "é".repeat(40));
}

#[test]
fn a_birthday_not_fully_picked_writes_no_line() {
    let c = Card::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Ann\r\nEND:VCARD\r\n");
    let mut f = Form::from_card(&c);
    f.birthday = Some(PartialDate {
        year: None,
        month: 3,
        day: 0,
    });
    assert_eq!(apply(&c, &f).bytes(), c.bytes());
}
