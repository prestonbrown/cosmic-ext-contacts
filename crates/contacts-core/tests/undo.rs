//! Undo brings back what the edit changed, and nothing else.
mod common;
use common::cards::*;
use contacts_core::*;

/// Cards as EDS returns them: the picture is a link on both. The old file is gone once the save has run.
#[test]
fn undoing_a_picture_change_restores_the_old_picture_or_says_it_cannot() {
    let before = with_link();
    let after = with_link();
    let saved = disk(&[(LINK, &[9])]);
    let u = Undo::with_reader(&before, &after, &saved).against_with(&after, &saved);
    assert!(
        !(u.is_clean() && u.form.photo == PhotoEdit::Keep),
        "undo is clean and does nothing"
    );
}

#[test]
fn undoing_a_picture_removal_restores_the_picture_or_says_it_cannot() {
    let u = Undo::new(&with_link(), &c3("")).against(&c3(""));
    assert!(!(u.is_clean() && u.form.photo == PhotoEdit::Keep));
}

#[test]
fn undoing_a_deletion_brings_back_parameters_and_hidden_lines() {
    let o = c3("item1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let mut f = Form::from_card(&o);
    f.addresses.clear();
    let e = apply(&o, &f);
    let r = text(&Undo::new(&o, &e).against(&e).apply(&e));
    assert!(r.contains("X-P=1") && r.contains("X-ABADR:us"), "{r}");
}
