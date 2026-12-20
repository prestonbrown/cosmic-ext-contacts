//! A lost edit is never reported as saved.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// I delete 111 (Home). The server keeps its own card, where 111 is now Work: my deletion is lost.
#[test]
fn a_deletion_lost_to_their_relabel_is_missing() {
    let o = c3("TEL;TYPE=HOME:111\r\nEMAIL:a@example.com\r\n");
    let mut f = Form::from_card(&o);
    f.phones.clear();
    let e = apply(&o, &f);
    let cur = c3("TEL;TYPE=WORK:111\r\nEMAIL:a@example.com\r\n");
    assert!(!edit_present(&o, &e, &cur));
    assert_eq!(edit_missing(&o, &e, &cur).len(), 1);
}

#[test]
fn a_relabel_is_present_when_saved_and_missing_when_lost() {
    let o = c3("TEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let mut f = Form::from_card(&o);
    f.phones[0].label = Label::known("mobile");
    let e = apply(&o, &f);
    assert!(edit_present(&o, &e, &e));
    assert!(!edit_present(&o, &e, &o));
}
