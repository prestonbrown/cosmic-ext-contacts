//! A reopened draft merges like the live form.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// Delete one address, add another; they relabeled the deleted one. The live form clashes; the draft must too.
#[test]
fn a_draft_with_a_deletion_and_an_addition_clashes_like_the_live_form() {
    let o = c3("item1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let mut f = Form::from_card(&o);
    f.addresses = vec![Item::new(
        Address {
            street: "9 Z".into(),
            ..Default::default()
        },
        Label::known("work"),
    )];
    let mut edit = Edit::begin(&o, &NoPhotos);
    edit.form = f.clone();
    let d = Edit::reopen(&edit.draft("b", "u", DraftState::Editing)).form;
    let th = c3("item1.ADR;TYPE=HOME;PREF=1;TYPE=PREF;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let (live, reopened) = (merge(&o, &f, &th), merge(&o, &d, &th));
    assert!(!live.is_clean());
    assert_eq!(live.is_clean(), reopened.is_clean());
}
