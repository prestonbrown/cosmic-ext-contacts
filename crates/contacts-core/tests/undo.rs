//! Undo brings back what the edit changed, and nothing else.
mod common;
use common::cards::*;
use contacts_core::*;

const OLD: &[u8] = b"\x89PNG\r\n\x1a\nold picture";
const NEW: &[u8] = b"\x89PNG\r\n\x1a\nnew picture";

/// An edit of a card whose picture is a link, as EDS returns it. The file holds the old picture while editing begins
/// and the new one once the save has run, behind the same link.
fn replaced() -> (Edit, Card, impl Fn(&str) -> Option<Vec<u8>>) {
    let before = disk(&[(LINK, OLD)]);
    let mut e = Edit::begin(&with_link(), &before);
    e.form.photo = png(NEW);
    (e, with_link(), disk(&[(LINK, NEW)]))
}

#[test]
fn undoing_a_picture_change_restores_the_old_picture() {
    let (e, after, saved) = replaced();
    let m = e.undo(&after, &saved).against(&after, &saved);
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert_eq!(
        m.form.photo,
        PhotoEdit::Replace {
            bytes: OLD.to_vec(),
            mime: "image/png".into()
        }
    );
}

#[test]
fn undoing_a_picture_removal_restores_the_old_picture() {
    let before = disk(&[(LINK, OLD)]);
    let mut e = Edit::begin(&with_link(), &before);
    e.form.photo = PhotoEdit::Remove;
    let after = c3("");
    let m = e.undo(&after, &NoPhotos).against(&after, &NoPhotos);
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert!(matches!(m.form.photo, PhotoEdit::Replace { ref bytes, .. } if bytes == OLD));
}

#[test]
fn undoing_a_new_picture_on_a_card_without_one_removes_it() {
    let mut e = Edit::begin(&c3(""), &NoPhotos);
    e.form.photo = png(NEW);
    let after = with_link();
    let saved = disk(&[(LINK, NEW)]);
    let m = e.undo(&after, &saved).against(&after, &saved);
    assert!(m.is_clean());
    assert_eq!(m.form.photo, PhotoEdit::Remove);
}

/// The old bytes were unreadable when editing began: undo cannot bring the picture back and says so.
#[test]
fn undoing_a_picture_change_with_unknown_old_bytes_clashes() {
    let mut e = Edit::begin(&with_link(), &NoPhotos);
    e.form.photo = png(NEW);
    let after = with_link();
    let saved = disk(&[(LINK, NEW)]);
    let m = e.undo(&after, &saved).against(&after, &saved);
    assert_eq!(
        m.clashes.iter().map(|c| &c.field).collect::<Vec<_>>(),
        [&Field::PhotoUnknown]
    );
}

#[test]
fn a_picture_over_the_size_limit_is_compared_but_not_kept() {
    let big = vec![7u8; MAX_PICTURE_BYTES + 1];
    let files = disk(&[(LINK, &big)]);
    let mut e = Edit::begin(&with_link(), &files);
    e.form.photo = png(NEW);
    let after = with_link();
    let saved = disk(&[(LINK, NEW)]);
    let m = e.undo(&after, &saved).against(&after, &saved);
    assert_eq!(m.clashes.len(), 1);
    // The digest is still kept: their change to the picture is noticed.
    let theirs = disk(&[(LINK, &[1])]);
    assert!(!e.merge(&with_link(), &theirs).is_clean());
    assert!(e.merge(&with_link(), &files).is_clean());
}

#[test]
fn undoing_an_edit_that_left_the_picture_alone_does_not_touch_it() {
    let files = disk(&[(LINK, OLD)]);
    let mut e = Edit::begin(&with_link(), &files);
    e.form.title = "Boss".into();
    let after = with_link();
    let m = e.undo(&after, &files).against(&after, &files);
    assert!(m.is_clean());
    assert_eq!(m.form.photo, PhotoEdit::Keep);
}

#[test]
fn undoing_a_deletion_brings_back_parameters_and_hidden_lines() {
    let o = c3("item1.ADR;TYPE=HOME;X-P=1:;;1 A;T;;;\r\nitem1.X-ABADR:us\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.addresses.clear();
    let saved = e.card();
    let r = text(
        &e.undo(&saved, &NoPhotos)
            .against(&saved, &NoPhotos)
            .apply(&saved),
    );
    assert!(r.contains("X-P=1") && r.contains("X-ABADR:us"), "{r}");
}
