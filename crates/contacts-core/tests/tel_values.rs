//! Phone numbers on a `tel:` line read back as typed and never start a new line.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

#[test]
fn a_line_break_in_a_tel_number_does_not_start_a_line() {
    let o = cv("4.0", "TEL;VALUE=uri:tel:+1-555-0100\r\nNOTE:n\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555\nX-EVIL:1".into();
    let e = apply(&o, &f);
    assert!(!text(&e).contains("\nX-EVIL"), "{}", text(&e));
    assert_eq!(e.contact().phones.len(), 1);
}

#[test]
fn tel_numbers_read_back_as_typed() {
    let norm = |s: &str| s.replace([' ', '-'], "");
    for v in [
        "+1 555 0100",
        "+1-555-0100 x12",
        "555,,12",
        "555;77",
        "555-0100-x12;3",
        "555 x",
        "x12",
        "*86#",
        "555\\1",
        "tel:555",
        "555;ext=9",
        "555 ext 9",
        "1-800-x-tra",
        "5\\5\\5",
        "555\r\n0100",
    ] {
        let o = cv("4.0", "TEL;VALUE=uri:tel:+1-555-9999\r\n");
        let mut f = Form::from_card(&o);
        f.phones[0].value = v.into();
        let e = apply(&o, &f);
        let got = &e.contact().phones[0].value;
        assert_eq!(norm(got), norm(v), "{}", text(&e));
    }
}

#[test]
fn a_lost_tel_edit_is_missing() {
    for v in ["555;77", "555 x12", "555,,12"] {
        let o = cv("4.0", "TEL;VALUE=uri:tel:555\r\n");
        let mut f = Form::from_card(&o);
        f.phones[0].value = v.into();
        let e = apply(&o, &f);
        assert!(edit_present(&o, &e, &e), "{v}");
        assert!(!edit_present(&o, &e, &o), "{v}");
    }
}

/// A relabel keeps the URI parameters the form does not show.
#[test]
fn relabeling_keeps_tel_parameters() {
    let o = cv("4.0", "TEL;VALUE=uri:tel:0100;phone-context=+1555\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("work");
    assert!(text(&apply(&o, &f)).contains("tel:0100;phone-context=+1555"));
}
