//! Drafts on disk.

use contacts_core::{Draft, DraftError, DraftState, Drafts, Picture};
use std::os::unix::fs::PermissionsExt;

fn draft(book: &str, uid: &str) -> Draft {
    Draft {
        book_uid: book.into(),
        contact_uid: uid.into(),
        state: DraftState::Editing,
        original: Some(b"BEGIN:VCARD\r\nFN:Old\r\nEND:VCARD\r\n".to_vec()),
        original_picture: Picture::Absent,
        edited: b"BEGIN:VCARD\r\nFN:New \xc3\xa9\r\nEND:VCARD\r\n".to_vec(),
    }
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
    d.edited = b"changed".to_vec();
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
fn a_new_card_draft_has_no_original() {
    let t = tempfile::tempdir().unwrap();
    let drafts = Drafts::new(t.path());
    let mut d = draft("b", "new-uid");
    d.original = None;
    d.state = DraftState::Failed;
    drafts.save(&d).unwrap();
    assert_eq!(drafts.load("b", "new-uid").unwrap().unwrap(), d);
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
    let mut d = draft("b", "big");
    d.edited = (0..2_000_000u32).map(|i| (i % 251) as u8).collect();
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
    for pic in [
        Picture::Absent,
        Picture::Unknown,
        Picture::Link("http://x.example/a b.png".into()),
        Picture::of_bytes(&[1, 2, 3]),
    ] {
        let mut d = draft("b", "u");
        d.original_picture = pic.clone();
        drafts.save(&d).unwrap();
        assert_eq!(
            drafts.load("b", "u").unwrap().unwrap().original_picture,
            pic
        );
    }
}
