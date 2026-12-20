//! Whether a saved picture is there, judged by its bytes.
mod common;
use common::cards::*;
use contacts_core::raw::*;
use contacts_core::*;

/// A server that turns the stored picture into a web link: the card cannot say whether the save held.
#[test]
fn a_web_link_after_a_save_cannot_be_confirmed() {
    let o = c3("");
    let mut f = Form::from_card(&o);
    f.photo = png(&[9]);
    let e = apply(&o, &f);
    let cur = c3("PHOTO;VALUE=uri:https://example.com/x.png\r\n");
    assert_eq!(edit_missing(&o, &e, &cur), vec![Field::PhotoUnknown]);
}

#[test]
fn a_half_written_picture_file_is_not_saved() {
    let o = with_link();
    let mut f = Form::from_card(&o);
    f.photo = png(&[9, 8, 7]);
    let e = apply(&o, &f);
    for part in [&[][..], &[9][..], &[9, 8][..]] {
        let r = disk(&[(LINK, part)]);
        assert_eq!(edit_missing_with(&o, &e, &o, &r), vec![Field::Photo]);
    }
}
