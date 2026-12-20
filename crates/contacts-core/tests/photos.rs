//! Pictures are compared by their bytes: a `file:` link says nothing (CardDAV keeps one link while the file behind
//! it changes; a local book hands out a new link).

use contacts_core::raw::*;
use contacts_core::*;
use std::collections::HashMap;

fn card(body: &str) -> Card {
    Card::parse(&format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:A\r\n{body}END:VCARD\r\n"
    ))
}
fn link(name: &str) -> Card {
    card(&format!("PHOTO;VALUE=uri:file:///d/{name}\r\n"))
}
fn png(b: &[u8]) -> PhotoEdit {
    PhotoEdit::Replace {
        bytes: b.to_vec(),
        mime: "image/png".into(),
    }
}
/// A folder of pictures: the bytes behind each link name.
fn disk(files: &[(&str, &[u8])]) -> impl Fn(&str) -> Option<Vec<u8>> {
    let m: HashMap<String, Vec<u8>> = files
        .iter()
        .map(|(n, b)| (format!("file:///d/{n}"), b.to_vec()))
        .collect();
    move |l: &str| m.get(l).cloned()
}
fn replaced(o: &Card, bytes: &[u8]) -> Card {
    let mut f = Form::from_card(o);
    f.photo = png(bytes);
    apply(o, &f)
}
fn removed(o: &Card) -> Card {
    let mut f = Form::from_card(o);
    f.photo = PhotoEdit::Remove;
    apply(o, &f)
}
fn with_photo(c: &Card, bytes: &[u8]) -> Form {
    let mut f = Form::from_card(c);
    f.photo = png(bytes);
    f
}
const DATA: &str = "PHOTO;ENCODING=b;TYPE=PNG:AQID\r\n";

#[test]
fn carddav_same_link_new_bytes_is_present() {
    let o = link("p.png");
    let e = replaced(&o, &[9]);
    let after = disk(&[("p.png", &[9])]);
    assert!(edit_present_with(&o, &e, &o, &after));
}

#[test]
fn carddav_same_link_old_bytes_means_the_edit_was_lost() {
    let o = link("p.png");
    let e = replaced(&o, &[9]);
    let lost = disk(&[("p.png", &[1])]);
    assert_eq!(edit_missing_with(&o, &e, &o, &lost), vec![Field::Photo]);
}

#[test]
fn someone_elses_picture_behind_a_new_link_is_not_my_edit() {
    let o = link("p0.png");
    let e = replaced(&o, &[9]);
    let theirs = disk(&[("p1.png", &[5])]);
    assert_eq!(
        edit_missing_with(&o, &e, &link("p1.png"), &theirs),
        vec![Field::Photo]
    );
}

#[test]
fn local_book_new_link_new_bytes_is_present() {
    let o = link("p0.png");
    let e = replaced(&o, &[9]);
    let after = disk(&[("p1.png", &[9])]);
    assert!(edit_present_with(&o, &e, &link("p1.png"), &after));
}

#[test]
fn an_unreadable_picture_is_neither_present_nor_lost() {
    let o = link("p0.png");
    let e = replaced(&o, &[9]);
    let nothing = disk(&[]);
    assert_eq!(
        edit_missing_with(&o, &e, &link("p1.png"), &nothing),
        vec![Field::PhotoUnknown]
    );
    assert!(!edit_present(&o, &e, &link("p1.png")));
}

#[test]
fn a_removed_picture_is_present_only_when_the_card_has_none() {
    let o = link("p.png");
    let e = removed(&o);
    let disk = disk(&[("p.png", &[1])]);
    assert!(edit_present_with(&o, &e, &card(""), &disk));
    assert_eq!(edit_missing_with(&o, &e, &o, &disk), vec![Field::Photo]);
    // A link that cannot be read is still a picture.
    assert_eq!(
        edit_missing_with(&o, &e, &o, &self::disk(&[])),
        vec![Field::Photo]
    );
}

#[test]
fn an_embedded_original_replaced_reads_back_as_a_link() {
    let o = card(DATA);
    let e = replaced(&o, &[9]);
    let after = disk(&[("p1.png", &[9])]);
    assert!(edit_present_with(&o, &e, &link("p1.png"), &after));
}

#[test]
fn an_unchanged_picture_needs_no_reader() {
    let o = link("p.png");
    let mut f = Form::from_card(&o);
    f.name.given = "Zed".into();
    let e = apply(&o, &f);
    assert!(edit_missing(&o, &e, &e).is_empty());
}

#[test]
fn the_same_picture_again_is_not_a_change() {
    let o = card(DATA);
    let e = replaced(&o, &[1, 2, 3]);
    assert!(edit_missing(&o, &e, &card("")).is_empty());
}

#[test]
fn merge_lets_my_picture_through_when_their_bytes_equal_the_base_bytes() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    let same = disk(&[("p.png", &[1])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &same,
        base: Some(&base),
    };
    assert!(merge_with(&b, &f, &b, &pics).is_clean());
}

#[test]
fn merge_clashes_when_someone_else_replaced_the_picture_behind_the_same_link() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    let changed = disk(&[("p.png", &[5])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &changed,
        base: Some(&base),
    };
    let m = merge_with(&b, &f, &b, &pics);
    assert_eq!(
        m.clashes
            .iter()
            .map(|c| c.field.clone())
            .collect::<Vec<_>>(),
        vec![Field::Photo]
    );
}

#[test]
fn merge_with_the_stored_base_digest_is_clean_while_the_file_is_unchanged() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    let d = disk(&[("p.png", &[1])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &d,
        base: Some(&base),
    };
    assert!(merge_with(&b, &f, &b, &pics).is_clean());
}

#[test]
fn merge_with_an_unreadable_picture_asks_the_person() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    assert!(!merge(&b, &f, &b).is_clean());
}

#[test]
fn merge_is_clean_when_theirs_already_holds_my_bytes() {
    let b = link("p.png");
    let f = with_photo(&b, &[9]);
    let d = disk(&[("p.png", &[9])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &d,
        base: Some(&base),
    };
    let m = merge_with(&b, &f, &b, &pics);
    assert!(m.is_clean());
    assert_eq!(m.form.photo, PhotoEdit::Keep);
}

#[test]
fn removal_clashes_with_their_new_picture_behind_the_same_link() {
    let b = link("p.png");
    let mut f = Form::from_card(&b);
    f.photo = PhotoEdit::Remove;
    let d = disk(&[("p.png", &[5])]);
    let base = Picture::of_bytes(&[1]);
    let pics = Pictures {
        reader: &d,
        base: Some(&base),
    };
    assert!(!merge_with(&b, &f, &b, &pics).is_clean());
}

#[test]
fn the_next_edit_based_on_the_sent_card_compares_bytes() {
    let sent = card(DATA);
    let f = with_photo(&sent, &[8]);
    let same = disk(&[("p1.png", &[1, 2, 3])]);
    let pics = Pictures {
        reader: &same,
        base: None,
    };
    assert!(merge_with(&sent, &f, &link("p1.png"), &pics).is_clean());
    let other = disk(&[("p1.png", &[4])]);
    let pics = Pictures {
        reader: &other,
        base: None,
    };
    assert!(!merge_with(&sent, &f, &link("p1.png"), &pics).is_clean());
}

#[test]
fn undo_of_an_added_picture_compares_bytes() {
    let u = Undo::new(&card(""), &card(DATA));
    let same = disk(&[("p1.png", &[1, 2, 3])]);
    let m = u.against(&link("p1.png"), &same);
    assert!(m.is_clean());
    assert!(m.apply(&link("p1.png")).contact().photo.is_none());
    let other = disk(&[("p1.png", &[4])]);
    assert!(!u.against(&link("p1.png"), &other).is_clean());
}

#[test]
fn undo_remembers_the_picture_behind_a_read_back_link() {
    let at_save = disk(&[("p.png", &[9])]);
    let u = Undo::with_reader(&card(""), &link("p.png"), &at_save);
    let still = disk(&[("p.png", &[9])]);
    assert!(u.against(&link("p.png"), &still).is_clean());
    let changed = disk(&[("p.png", &[5])]);
    assert!(!u.against(&link("p.png"), &changed).is_clean());
}
