//! A picture edit merges only against a picture whose bytes are provably the base's.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;
use std::collections::HashSet;

/// CardDAV keeps one link while the file behind it changes. With no stored base digest the base link is read now and
/// returns their new picture, so "nobody changed it" would always hold.
#[test]
fn their_new_picture_is_not_overwritten_without_a_base_digest() {
    let b = with_link();
    let now = disk(&[(LINK, &[5])]);
    for edit in [png(&[9]), PhotoEdit::Remove] {
        let mut f = Form::from_card(&b);
        f.photo = edit;
        let m = merge_with(
            &b,
            &f,
            &b,
            &Pictures {
                reader: &now,
                base: None,
            },
        );
        assert!(!m.is_clean());
    }
}

#[test]
fn an_unknown_or_absent_base_picture_clashes() {
    let b = with_link();
    let now = disk(&[(LINK, &[5])]);
    let mut f = Form::from_card(&b);
    f.photo = png(&[9]);
    for p in [Picture::Unknown, Picture::Absent] {
        let pics = Pictures {
            reader: &now,
            base: Some(&p),
        };
        assert!(!merge_with(&b, &f, &b, &pics).is_clean());
    }
}

#[test]
fn choosing_theirs_keeps_their_picture() {
    let b = with_link();
    let mut f = Form::from_card(&b);
    f.photo = png(&[9]);
    let m = merge_choosing(&b, &f, &b, &HashSet::from([Field::Photo]));
    assert_eq!(text(&m.apply(&b)), text(&b));
}

#[test]
fn plain_calls_without_a_reader_are_loud() {
    let o = with_link();
    let mut f = Form::from_card(&o);
    f.photo = png(&[9]);
    let e = apply(&o, &f);
    assert_eq!(edit_missing(&o, &e, &o), vec![Field::PhotoUnknown]);
    assert!(!merge(&o, &f, &o).is_clean());
    assert!(!Undo::new(&c3(""), &o).against(&o, &NoPhotos).is_clean());
}
