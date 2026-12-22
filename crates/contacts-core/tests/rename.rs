//! Renaming a person rewrites the full name (FN) whatever shape it had, and a card with only an FN shows
//! that name in the name boxes.

use contacts_core::raw::*;
use contacts_core::*;

fn card(b: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{b}END:VCARD\r\n"
    ))
}
fn text(c: &Card) -> String {
    String::from_utf8_lossy(c.bytes()).into_owned()
}

#[test]
fn fn_only_card_fills_the_name_boxes() {
    let c = card("FN:Jamie Q. Smaple\r\n");
    let f = Form::from_card(&c);
    assert_eq!(f.name.given, "Jamie");
    assert_eq!(f.name.additional, "Q.");
    assert_eq!(f.name.family, "Smaple");
}

#[test]
fn fn_only_card_comma_form_fills_family_then_given() {
    let f = Form::from_card(&card("FN:Sample, Jamie\r\n"));
    assert_eq!(f.name.given, "Jamie");
    assert_eq!(f.name.family, "Sample");
}

#[test]
fn fn_only_single_word_is_the_given_name() {
    let f = Form::from_card(&card("FN:Jamie\r\n"));
    assert_eq!(f.name.given, "Jamie");
    assert_eq!(f.name.family, "");
}

#[test]
fn fn_only_company_card_keeps_empty_name_boxes() {
    let f = Form::from_card(&card("FN:Acme Tools\r\nORG:Acme Tools\r\n"));
    assert_eq!(f.name, NameParts::default());
}

#[test]
fn saving_an_untouched_fn_only_card_changes_nothing() {
    let c = card("FN:Jamie Smaple\r\n");
    let e = apply(&c, &Form::from_card(&c));
    assert_eq!(e.bytes(), c.bytes());
}

#[test]
fn renaming_a_fn_only_card_writes_fn_and_n() {
    let c = card("FN:Jamie Smaple\r\n");
    let mut f = Form::from_card(&c);
    f.name.family = "Sample".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Sample\r\nN:Sample;Jamie;;;\r\nEND:VCARD\r\n"
    );
}

#[test]
fn renaming_when_fn_omits_the_middle_name() {
    let c = card("FN:Jamie Sample\r\nN:Sample;Jamie;Q.;;\r\n");
    let mut f = Form::from_card(&c);
    f.name.family = "Example".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Q. Example\r\nN:Example;Jamie;Q.;;\r\nEND:VCARD\r\n"
    );
}

#[test]
fn renaming_when_fn_is_family_comma_given() {
    let c = card("FN:Sample, Jamie\r\nN:Sample;Jamie;;;\r\n");
    let mut f = Form::from_card(&c);
    f.name.given = "Jaime".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jaime Sample\r\nN:Sample;Jaime;;;\r\n\
         END:VCARD\r\n"
    );
}

#[test]
fn org_change_leaves_a_custom_fn_alone() {
    let c = card("FN:Jamie Sample\r\nN:Sample;Jamie;Q.;;\r\nORG:Acme\r\n");
    let mut f = Form::from_card(&c);
    f.organization.name = "Initech".into();
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:Jamie Sample\r\nN:Sample;Jamie;Q.;;\r\nORG:Initech\r\nEND:VCARD\r\n"
    );
}

#[test]
fn setting_a_birthday_replaces_a_free_text_one() {
    let c = card("FN:A\r\nBDAY;VALUE=text:circa 1800\r\n");
    let mut f = Form::from_card(&c);
    f.birthday = Some(PartialDate {
        year: Some(1990),
        month: 4,
        day: 2,
    });
    assert_eq!(
        text(&apply(&c, &f)),
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\nFN:A\r\nBDAY:1990-04-02\r\nEND:VCARD\r\n"
    );
}

#[test]
fn fn_only_card_with_an_organization_is_not_split() {
    let f = Form::from_card(&card("FN:Acme Incorporated\r\nORG:Acme\r\n"));
    assert_eq!(f.name, NameParts::default());
}
