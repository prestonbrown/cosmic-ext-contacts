//! Drafts on disk.

mod common;
use common::cards::*;
use contacts_core::{Card, Draft, DraftError, DraftState, Drafts, Edit, NoPhotos, Picture};
use std::os::unix::fs::PermissionsExt;

fn old_card() -> Card {
    Card::parse("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Old\r\nEND:VCARD\r\n")
}

/// A draft of a card whose given name became "New é" and whose note is `note`.
fn draft_with(book: &str, uid: &str, note: &str) -> Draft {
    let mut e = Edit::begin(&old_card(), &NoPhotos);
    e.form.name.given = "New \u{e9}".into();
    e.form.notes = note.into();
    e.draft(book, uid, DraftState::Editing)
}

fn draft(book: &str, uid: &str) -> Draft {
    draft_with(book, uid, "")
}

fn mode(p: &std::path::Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn a_draft_round_trips_with_private_permissions() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("state/drafts");
    let drafts = Drafts::new(&dir);
    let d = draft("book/1", "uid with space\nand newline");
    let path = drafts.save(&d).unwrap();
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&path), 0o600);
    assert_eq!(
        drafts
            .load("book/1", "uid with space\nand newline")
            .unwrap(),
        Some(d)
    );
    assert_eq!(drafts.load("book/1", "other").unwrap(), None);
}

#[test]
fn a_loose_folder_is_tightened() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("d");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    Drafts::new(&dir).save(&draft("b", "u")).unwrap();
    assert_eq!(mode(&dir), 0o700);
}

#[test]
fn saving_again_replaces_the_draft_and_leaves_no_temporary_file() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let mut d = draft("b", "u");
    drafts.save(&d).unwrap();
    d.state = DraftState::WaitingToSync;
    d = draft_with("b", "u", "changed");
    d.state = DraftState::WaitingToSync;
    drafts.save(&d).unwrap();
    assert_eq!(drafts.load("b", "u").unwrap().unwrap(), d);
    let names: Vec<_> = std::fs::read_dir(t.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].ends_with(".draft"));
}

#[test]
fn a_new_card_draft_reopens_as_a_new_card() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let mut e = Edit::create();
    e.form.name.given = "Pat".into();
    let d = e.draft("b", "new-uid", DraftState::Failed);
    drafts.save(&d).unwrap();
    let back = drafts.load("b", "new-uid").unwrap().unwrap();
    assert_eq!(back, d);
    let r = Edit::reopen(&back);
    assert_eq!(r.card().bytes(), e.card().bytes());
    assert_eq!(r.original().bytes(), e.original().bytes());
}

#[test]
fn list_returns_every_draft_and_reports_what_is_not_one() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    drafts.save(&draft("b", "1")).unwrap();
    drafts.save(&draft("b", "2")).unwrap();
    std::fs::write(t.path().join("notes.draft"), "my shopping list\n").unwrap();
    std::fs::write(t.path().join("readme.txt"), "ignored").unwrap();
    let good = drafts.save(&draft("b", "3")).unwrap();
    let bytes = std::fs::read(&good).unwrap();
    std::fs::write(&good, &bytes[..bytes.len() - 20]).unwrap();
    let l = drafts.list();
    assert_eq!(l.drafts.len(), 2);
    assert_eq!(l.problems.len(), 2);
    let kinds: Vec<_> = l
        .problems
        .iter()
        .map(|p| {
            (
                p.path.file_name().unwrap().to_string_lossy().into_owned(),
                matches!(p.error, DraftError::Foreign),
                matches!(p.error, DraftError::Truncated),
            )
        })
        .collect();
    assert!(
        kinds
            .iter()
            .any(|(n, foreign, _)| n == "notes.draft" && *foreign),
        "{kinds:?}"
    );
    assert!(kinds.iter().any(|(_, _, trunc)| *trunc), "{kinds:?}");
}

#[test]
fn damaged_files_are_reported_and_never_deleted() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    let good = std::fs::read(&path).unwrap();

    // Every cut-off length: an error, never a panic, and the file stays.
    for n in 0..good.len() {
        std::fs::write(&path, &good[..n]).unwrap();
        assert!(drafts.load("b", "1").is_err(), "cut at {n}");
        assert!(drafts.delete("b", "1").is_err());
        assert!(path.exists());
    }
    // A changed byte in the card fails the checksum.
    let mut bad = good.clone();
    let at = good.windows(3).position(|w| w == b"New").unwrap();
    bad[at] = b'X';
    std::fs::write(&path, &bad).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::Corrupt(_))));
    assert!(path.exists());
    // Garbage.
    std::fs::write(&path, [0u8, 159, 146, 150]).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::Foreign)));
    assert!(drafts.delete("b", "1").is_err());
    assert!(path.exists());
}

#[test]
fn delete_removes_only_a_valid_draft_of_that_card() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    drafts.save(&draft("b", "1")).unwrap();
    drafts.save(&draft("b", "2")).unwrap();
    assert!(drafts.delete("b", "1").unwrap());
    assert!(!drafts.delete("b", "1").unwrap());
    assert_eq!(drafts.list().drafts.len(), 1);
    assert!(drafts.load("b", "2").unwrap().is_some());
}

#[test]
fn a_two_megabyte_draft_round_trips() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let note: String = (0..2_000_000u32)
        .map(|i| char::from(b'a' + (i % 23) as u8))
        .collect();
    let d = draft_with("b", "big", &note);
    drafts.save(&d).unwrap();
    assert_eq!(drafts.load("b", "big").unwrap().unwrap(), d);
}

#[test]
fn the_file_name_does_not_hold_the_uids() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts
        .save(&draft("secret-book", "secret-contact"))
        .unwrap();
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(!name.contains("secret"));
}

#[test]
fn saving_over_a_damaged_draft_keeps_the_damaged_file() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    std::fs::write(&path, b"cosmic-ext-contacts-draft 1\nbook b\n").unwrap();
    drafts.save(&draft("b", "1")).unwrap();
    assert!(drafts.load("b", "1").unwrap().is_some());
    let kept: Vec<_> = std::fs::read_dir(t.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.contains("damaged"))
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(
        std::fs::read(t.path().join(&kept[0])).unwrap(),
        b"cosmic-ext-contacts-draft 1\nbook b\n"
    );
}

#[test]
fn the_original_picture_survives_a_round_trip() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path().join("d"));
    let files = disk(&[(LINK, &[1, 2, 3])]);
    for (card, pic) in [
        (c3(""), Picture::Absent),
        (with_link(), Picture::Unknown),
        (
            c3("PHOTO;VALUE=uri:http://x.example/a b.png\r\n"),
            Picture::Link("http://x.example/a b.png".into()),
        ),
        (with_link(), Picture::of_bytes(&[1, 2, 3])),
    ] {
        let reader: &dyn contacts_core::PhotoReader = if pic == Picture::Unknown {
            &NoPhotos
        } else {
            &files
        };
        let d = Edit::begin(&card, reader).draft("b", "u", DraftState::Editing);
        drafts.save(&d).unwrap();
        let back = drafts.load("b", "u").unwrap().unwrap();
        assert_eq!(back.original_picture(), &pic);
    }
}

#[test]
fn a_draft_of_an_unknown_version_is_reported_and_left_alone() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let path = drafts.save(&draft("b", "1")).unwrap();
    let mut future = std::fs::read(&path).unwrap();
    future[b"cosmic-ext-contacts-draft ".len()] = b'2';
    std::fs::write(&path, &future).unwrap();
    assert!(matches!(drafts.load("b", "1"), Err(DraftError::UnknownVersion(v)) if v == "2"));
    assert!(matches!(
        drafts.save(&draft("b", "1")),
        Err(DraftError::UnknownVersion(_))
    ));
    assert!(drafts.delete("b", "1").is_err());
    assert_eq!(std::fs::read(&path).unwrap(), future);
    assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 1);
    let l = drafts.list();
    assert!(matches!(l.problems[0].error, DraftError::UnknownVersion(_)));
}

#[test]
fn a_reopened_draft_keeps_the_origin_of_every_entry() {
    let o = c3("TEL;TYPE=HOME:111\r\nTEL;TYPE=WORK:222\r\n");
    let mut e = Edit::begin(&o, &NoPhotos);
    e.form.phones[0].value = "999".into();
    e.form.phones.remove(1);
    e.form.phones.push(contacts_core::Item::new(
        "333".into(),
        contacts_core::Label::known("mobile"),
    ));
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    drafts
        .save(&e.draft("b", "u", DraftState::Editing))
        .unwrap();
    let r = Edit::reopen(&drafts.load("b", "u").unwrap().unwrap());
    let origins: Vec<_> = r
        .form
        .phones
        .iter()
        .map(|p| (p.value.as_str(), p.origin))
        .collect();
    assert_eq!(origins, [("999", e.form.phones[0].origin), ("333", None)]);
    assert!(e.form.phones[0].origin.is_some());
}

#[test]
fn the_old_picture_bytes_behind_a_link_survive_a_round_trip() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let old: &[u8] = b"\x89PNG\r\n\x1a\nold";
    let files = disk(&[(LINK, old)]);
    let mut e = Edit::begin(&with_link(), &files);
    e.form.photo = png(&[9]);
    drafts
        .save(&e.draft("b", "u", DraftState::Editing))
        .unwrap();
    let r = Edit::reopen(&drafts.load("b", "u").unwrap().unwrap());
    let after = with_link();
    let now = disk(&[(LINK, &[9])]);
    let m = r.undo(&after, &now).against(&after, &now);
    assert!(m.is_clean(), "{:?}", m.clashes);
    assert_eq!(
        m.form.photo,
        contacts_core::PhotoEdit::Replace {
            bytes: old.to_vec(),
            mime: "image/png".into()
        }
    );
}

/// The picture the edit began with is kept in the draft: while their file is unchanged, my picture merges cleanly.
#[test]
fn a_reopened_draft_merges_a_picture_against_the_picture_it_began_with() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let files = disk(&[(LINK, b"old")]);
    let mut e = Edit::begin(&with_link(), &files);
    e.form.photo = png(&[9]);
    drafts
        .save(&e.draft("b", "u", DraftState::Editing))
        .unwrap();
    let r = Edit::reopen(&drafts.load("b", "u").unwrap().unwrap());
    assert!(r.merge(&with_link(), &files).is_clean());
    assert!(
        !r.merge(&with_link(), &disk(&[(LINK, b"theirs")]))
            .is_clean()
    );
}
