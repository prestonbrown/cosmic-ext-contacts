// Second-look tests for edit-core at 4d7f8b1. Copy to crates/contacts-core/tests/. `ok_*`, reformatted_then_label_present, case_only,
// role_org_clear, shared_custom_label and draft_of_new_card_keeps_photo pass; every other one fails and is in the report.
use contacts_core::*;
fn cv(v: &str, b: &str) -> Card {
    Card::parse(&format!("BEGIN:VCARD\r\nVERSION:{v}\r\n{b}END:VCARD\r\n"))
}
fn c3(b: &str) -> Card {
    cv("3.0", b)
}
fn t(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}
fn png(b: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: b.to_vec(),
        mime: "image/png".into(),
    }
}
#[test]
fn ok_reformatted_phone_present() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555 0199".into();
    let e = apply(&o, &f);
    assert!(edit_present(
        &o,
        &e,
        &c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-99\r\n")
    ));
}
#[test]
fn reformatted_then_label_present() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("work");
    let e = apply(&o, &f);
    assert!(edit_present(
        &o,
        &e,
        &c3("FN:A\r\nTEL;TYPE=WORK:(555) 01-00\r\n")
    ));
}
#[test]
fn theirs_only_reformatted_i_change() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555 0199".into();
    let m = merge(&o, &f, &c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-00\r\n"));
    assert!(m.is_clean(), "{:?}", m.clashes);
}
#[test]
fn theirs_only_reformatted_i_delete() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones.clear();
    let m = merge(&o, &f, &c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-00\r\n"));
    assert!(m.is_clean(), "{:?}", m.clashes);
}
#[test]
fn both_same_change_other_format() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555 0199".into();
    let m = merge(&o, &f, &c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-99\r\n"));
    assert!(m.is_clean(), "{:?}", m.clashes);
}
#[test]
fn mislabeled_utf8() {
    let o = cv(
        "2.1",
        "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=FCller;Jan\r\n",
    );
    assert_eq!(o.contact().name.family, "Müller");
}
#[test]
fn mislabeled_utf8_edit() {
    let o = cv(
        "2.1",
        "N;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:M=FCller;Jan\r\n",
    );
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = apply(&o, &f);
    assert!(!t(&r).contains("=EF=BF=BD"), "{}", t(&r));
}
#[test]
fn type_list_gets_quoted() {
    let o = c3("FN:A\r\nTEL;TYPE=WORK,VOICE,PREF:111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = false;
    let r = t(&apply(&o, &f));
    assert!(r.contains("TEL;TYPE=WORK,VOICE:111"), "{r}");
}
#[test]
fn tel_uri_pause() {
    let o = cv("4.0", "FN:A\r\nTEL;VALUE=uri:tel:+1-555-0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "+1-555-0100;77".into();
    let e = apply(&o, &f);
    assert!(
        e.contact().phones[0].value.contains("77") && !edit_present(&o, &e, &o),
        "{}",
        t(&e)
    );
}
#[test]
fn undo_two_same_label_keeps_lines() {
    let o = c3(
        "FN:A\r\nitem1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\nitem2.ADR;TYPE=HOME;X-P=2:;;2 B;T;;;\r\nitem2.X-ABADR:ca\r\n",
    );
    let mut f = Form::from_card(&o);
    f.addresses[0].value.street = "3 C".into();
    f.addresses[1].value.street = "4 D".into();
    let e = apply(&o, &f);
    let m = Undo::new(&o, &e).against(&e);
    assert!(m.is_clean());
    assert_eq!(t(&m.apply(&e)), t(&o));
}
#[test]
fn draft_two_same_label_like_live() {
    let o = c3(
        "FN:A\r\nitem1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\nitem2.ADR;TYPE=HOME;X-P=2:;;2 B;T;;;\r\nitem2.X-ABADR:ca\r\n",
    );
    let mut f = Form::from_card(&o);
    f.addresses[0].value.street = "3 C".into();
    f.addresses[1].value.street = "4 D".into();
    let e = apply(&o, &f);
    assert_eq!(
        t(&merge(&o, &Form::from_draft(&o, &e), &o).apply(&o)),
        t(&e)
    );
}
#[test]
fn draft_value_and_label_like_live() {
    let o = c3("FN:A\r\nitem1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let mut f = Form::from_card(&o);
    f.addresses[0].value.street = "3 C".into();
    f.addresses[0].label = Label::known("work");
    let e = apply(&o, &f);
    assert_eq!(
        t(&merge(&o, &Form::from_draft(&o, &e), &o).apply(&o)),
        t(&e)
    );
}
#[test]
fn draft_of_new_card_keeps_photo() {
    let mut f = Form::default();
    f.name.given = "A".into();
    f.photo = png(&[5]);
    let c = new_card(&f);
    assert!(matches!(
        Form::from_draft(&Card::parse(""), &c).photo,
        PhotoEdit::Replace { .. }
    ));
}
#[test]
fn merge_same_origin_twice() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:111\r\n");
    let mut f = Form::from_card(&o);
    let mut d = f.phones[0].clone();
    d.value = "222".into();
    f.phones.push(d);
    assert_eq!(merge(&o, &f, &o).apply(&o).contact().phones.len(), 2);
}
#[test]
fn shared_custom_label() {
    let o = c3("FN:A\r\nitem1.TEL:111\r\nitem1.EMAIL:a@example.com\r\nitem1.X-ABLabel:Boat\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::custom("Car");
    let r = apply(&o, &f);
    assert_eq!(
        (
            r.contact().phones[0].label.name.as_str(),
            r.contact().emails[0].label.name.as_str()
        ),
        ("Car", "Boat")
    );
}
#[test]
fn role_org_clear() {
    let o = c3("FN:A\r\nROLE:x\r\nROLE:y\r\nORG:p\r\nORG:q\r\n");
    let mut f = Form::from_card(&o);
    f.role.clear();
    f.organization = Organization::default();
    let r = apply(&o, &f);
    assert!(r.contact().role.is_empty() && r.contact().organization.name.is_empty());
}
#[test]
fn case_only() {
    let o = c3("FN:A\r\nEMAIL;TYPE=HOME:ann@example.com\r\nCATEGORIES:resume\r\nNICKNAME:Jose\r\n");
    for k in 0..3 {
        let mut f = Form::from_card(&o);
        match k {
            0 => f.emails[0].value = "Ann@example.com".into(),
            1 => f.categories = vec!["Résumé".into()],
            _ => f.nicknames = vec!["José".into()],
        }
        let e = apply(&o, &f);
        assert!(
            !edit_present(&o, &e, &o)
                && edit_present(&o, &e, &e)
                && t(&merge(&o, &f, &o).apply(&o)) == t(&e),
            "{k}"
        );
    }
}
#[test]
fn undecodable_text_keeps_every_byte_through_an_edit_elsewhere() {
    // Labeled UTF-8, but the family holds a lone 0xFC and a lone 0x81: no character set fits, no byte may vanish.
    let raw = b"BEGIN:VCARD\r\nVERSION:3.0\r\nN;CHARSET=UTF-8:M\xFCll\x81er;Jan;;;\r\nFN:x\r\nEND:VCARD\r\n";
    let o = Card::from_bytes(raw);
    let before = o.contact().name.family.clone();
    assert_eq!(before.chars().count(), 7, "{before:?}");
    assert!(!before.contains('\u{FFFD}'));
    let mut f = Form::from_card(&o);
    f.name.given = "Petr".into();
    let r = apply(&o, &f);
    assert_eq!(r.contact().name.family, before);
    assert_eq!(r.contact().name.given, "Petr");
}
#[test]
fn quoted_type_lists_are_never_written_into_a_30_card() {
    // Toggling preferred and relabeling both rewrite the TYPE list.
    let o = c3("FN:A\r\nTEL;TYPE=\"WORK,VOICE,PREF\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = false;
    assert!(t(&apply(&o, &f)).contains("TEL;TYPE=WORK,VOICE:111"));
    let o = c3("FN:A\r\nTEL;TYPE=\"WORK,VOICE\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = true;
    let r = t(&apply(&o, &f));
    assert!(r.contains("TEL;TYPE=WORK,VOICE,PREF:111"), "{r}");
}
#[test]
fn a_quoted_list_in_a_40_card_stays_quoted() {
    let o = cv("4.0", "FN:A\r\nTEL;TYPE=\"work,voice,pref\":111\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].preferred = false;
    let r = t(&apply(&o, &f));
    assert!(r.contains("TEL;TYPE=\"work,voice\":111"), "{r}");
}
#[test]
fn an_untouched_type_token_is_not_rewritten() {
    let o = c3("FN:A\r\nTEL;TYPE=WORK,VOICE;X-P=1:111\r\nTEL;TYPE=HOME:222\r\n");
    let mut f = Form::from_card(&o);
    f.phones[1].preferred = true;
    assert!(t(&apply(&o, &f)).contains("TEL;TYPE=WORK,VOICE;X-P=1:111\r\n"));
}
#[test]
fn a_value_with_a_semicolon_leaves_the_tel_uri_form() {
    let o = cv("4.0", "FN:A\r\nTEL;VALUE=uri:tel:+1-555-0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "+1-555-0100;77".into();
    let e = apply(&o, &f);
    assert_eq!(e.contact().phones[0].value, "+1-555-0100;77");
    assert!(t(&e).contains("TEL:+1-555-0100\\;77\r\n"), "{}", t(&e));
    assert!(!edit_present(&o, &e, &o));
    assert!(edit_present(&o, &e, &e));
    // An extension still uses the URI form.
    let mut f = Form::from_card(&o);
    f.phones[0].value = "+1-555-0100 x12".into();
    assert!(t(&apply(&o, &f)).contains("tel:+1-555-0100;ext=12"));
}
#[test]
fn a_reformatted_value_keeps_theirs_when_i_change_only_the_label() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("work");
    let th = c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-00\r\n");
    let r = merge(&o, &f, &th);
    assert!(r.is_clean());
    let out = r.apply(&th);
    assert_eq!(out.contact().phones[0].value, "(555) 01-00");
    assert_eq!(out.contact().phones[0].label, Label::known("work"));
}
#[test]
fn two_reformattings_of_one_number_take_mine() {
    let o = c3("FN:A\r\nTEL;TYPE=HOME:555 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555-0100".into();
    let th = c3("FN:A\r\nTEL;TYPE=HOME:(555) 01-00\r\n");
    let r = merge(&o, &f, &th);
    assert!(r.is_clean());
    assert_eq!(r.apply(&th).contact().phones[0].value, "555-0100");
}
