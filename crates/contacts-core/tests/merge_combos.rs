//! Combined changes on both sides of one number.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

#[test]
fn their_relabel_and_reformat_with_my_new_number() {
    let o = c3("TEL;TYPE=HOME:555 0100\r\n");
    let th = c3("TEL;TYPE=WORK:(555) 0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].value = "555 0199".into();
    let m = merge(&o, &f, &th);
    let r = m.apply(&th);
    let p = &r.contact().phones;
    assert!(m.is_clean());
    assert_eq!(
        (p.len(), p[0].value.as_str(), p[0].label.name.as_str()),
        (1, "555 0199", "work")
    );
}

#[test]
fn deleting_one_of_two_same_numbers_matches_the_plain_edit() {
    let o = c3("TEL;TYPE=HOME;X-A=1:555 0100\r\nTEL;TYPE=HOME;X-A=2:555-0100\r\n");
    let mut f = Form::from_card(&o);
    f.phones.remove(1);
    let m = merge(&o, &f, &o);
    assert_eq!(text(&m.apply(&o)), text(&apply(&o, &f)));
}
