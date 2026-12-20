//! Write tests for the hard cases: other cards' refusals, temporary server answers, cards created from text
//! with an ETag, slow servers, crashes and a closed book. Private EDS rigs (tools/test-eds.sh), one per test.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_io::Timer;
use eds::{
    Book, Config, DeleteOutcome, Event, Handle, PhotoRoots, Save, SaveOutcome, Status, Unavailable,
};
use futures_lite::future;

include!("common/shared.rs");

include!("common/write.rs");

/// The server refuses one of two queued cards. The other must not be judged refused and lose EDS's copy.
/// EDS uploads the newest first and stops at the first refusal, so the good card is queued first.
#[test]
fn another_cards_refusal_does_not_remove_a_good_queued_card() {
    let mut lost = Vec::new();
    for (bad, good) in [("newa", "newb"), ("newb", "newa")] {
        let mut f = Fixture::new();
        f.go_offline();
        for (tail, name) in [(good, "Good One"), (bad, "Refused One")] {
            let c = card(&format!("rig-dav-{tail}"), name);
            assert!(matches!(
                f.save(DAV, None, &c),
                SaveOutcome::WaitingToSync { .. }
            ));
        }
        f.proxy.set(Mode::RefusePath(bad, 400));
        f.go_online();
        let uid = format!("rig-dav-{good}");
        let out = f.verify_until_settled(DAV, None, &card(&uid, "Good One"));
        let eds = recv(&f.s.handle.read_card(DAV, &uid), 30)
            .unwrap()
            .is_some();
        let server = f.rig.server_card("book", &uid).is_some();
        if !eds && !server {
            lost.push(good);
        }
        assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
        assert!(server);
    }
    assert!(lost.is_empty(), "in neither EDS nor the server: {lost:?}");
}

/// Temporary answers (and 401/403) must leave the queued card queued.
#[test]
fn temporary_server_answers_keep_a_queued_new_card() {
    let mut bad = Vec::new();
    for status in [503u16, 429, 401] {
        let mut f = Fixture::new();
        let c = card(NEW_UID, "Newly Made");
        f.go_offline();
        assert!(matches!(
            f.save(DAV, None, &c),
            SaveOutcome::WaitingToSync { .. }
        ));
        f.proxy.set(Mode::RefuseWrites(status));
        f.go_online();
        let mut last = None;
        for _ in 0..3 {
            let out = recv(&f.s.handle.verify(save_of(DAV, None, &c)), 200);
            let stop = !matches!(out, SaveOutcome::WaitingToSync { .. });
            last = Some(out);
            if stop {
                break;
            }
        }
        let kept = recv(&f.s.handle.read_card(DAV, NEW_UID), 60);
        if matches!(kept, Ok(None)) || !matches!(last, Some(SaveOutcome::WaitingToSync { .. })) {
            bad.push((status, last));
        }
    }
    assert!(bad.is_empty(), "EDS's only copy was removed after {bad:?}");
}

/// Undo of a delete: the same text, ETag line included, is created again.
#[test]
fn a_card_created_again_from_text_with_its_etag_stays_on_the_server() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    let out = f.save(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(f.rig.server_card("book", UID).is_some());
}

/// The same after one round trip through EDS, so that the text is what EDS itself writes.
#[test]
fn undoing_a_delete_of_a_card_that_went_through_eds_stays_on_the_server() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let seen = saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "once through EDS")));
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    let out = f.save(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(f.rig.server_card("book", UID).is_some());
}

#[test]
fn saving_without_a_change_is_saved() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let once = saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "once through EDS")));
    let out = f.save(DAV, Some(&once), &once);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
}

/// EDS sends the Error signal after the Progress signal that ends the wait.
#[test]
fn a_refresh_whose_upload_failed_is_never_called_clean() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.go_offline();
    assert!(matches!(
        f.save(DAV, Some(&orig), &with_note(&orig, "stuck")),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.proxy.set(Mode::RefuseWrites(503));
    f.go_online();
    f.s.settle(2000);
    let (mut clean, n) = (0, 60);
    for _ in 0..n {
        if recv(&f.s.handle.refresh_book(DAV), 60).clean {
            clean += 1;
        }
    }
    assert_eq!(clean, 0);
}

/// A server whose sync takes longer than the 1.5 s the code waits for the signals.
#[test]
fn a_delete_works_on_a_slow_server() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    f.proxy.set(Mode::DelayAll(Duration::from_millis(2000)));
    let out = recv(&f.s.handle.delete(DAV, &seen), 200);
    assert_eq!(out, DeleteOutcome::Deleted);
}

#[test]
fn a_new_card_the_server_renames_is_not_reported_unsaved() {
    let f = Fixture::new();
    f.proxy.set(Mode::RenameOnPut);
    let out = f.save(DAV, None, &card(NEW_UID, "Newly Made"));
    let server = f.rig.server_card("book", NEW_UID);
    assert!(!(server.is_some() && matches!(out, SaveOutcome::NotSaved { .. })));
}

/// The view's text against a direct read, for every card of every book.
#[test]
fn an_unchanged_card_never_looks_changed() {
    let rig = Rig::start(&["--photos", "4"]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let mut bad = Vec::new();
    let mut n = 0;
    for book in [LOCAL, DAV, RO] {
        for (uid, seen) in &s.model.cards[book] {
            let now = recv(&s.handle.read_card(book, uid), 30).unwrap().unwrap();
            n += 1;
            if !eds::same_card(seen, &now) {
                bad.push(format!("{book}/{uid}\nVIEW {seen}\nREAD {now}"));
            }
        }
    }
    assert!(n > 20 && bad.is_empty(), "{}", bad.join("\n"));
}

/// A create whose reply is lost: the server has the card, so "nothing was written" is wrong.
#[test]
fn a_create_cut_off_by_an_eds_crash_is_not_called_unsaved() {
    let mut f = Fixture::new();
    f.proxy.set(Mode::DelayWrites(Duration::from_millis(5000)));
    let rx =
        f.s.handle
            .save(save_of(DAV, None, &card(NEW_UID, "Newly Made")));
    f.s.settle(600);
    f.rig.ctl(&["eds-kill"]);
    let out = recv(&rx, 200);
    f.s.settle(6000);
    let server = f.rig.server_card("book", NEW_UID).is_some();
    assert!(
        !(server && matches!(out, SaveOutcome::NotSaved { .. })),
        "{out:?} {}",
        f.s.logs.lines().join("\n")
    );
}

/// Verifying a queued edit while the book is closed knows nothing about it.
#[test]
fn verify_while_the_book_is_closed_never_says_not_saved() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "queued");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, Some(&orig), &edited),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.rig.ctl(&["eds-kill"]);
    let mut seen = Vec::new();
    for _ in 0..40 {
        let out = recv(&f.s.handle.verify(save_of(DAV, Some(&orig), &edited)), 320);
        if let SaveOutcome::NotSaved { reason } = out {
            seen.push(reason);
        }
        f.s.settle(20);
    }
    assert!(seen.is_empty(), "{seen:?}");
}

/// The upload arrived but its answer was lost, so every upload is answered 412. The queued copy is removed,
/// EDS sends no DELETE for a card it never synced, and the server's own card comes in and is judged by the
/// matcher.
#[test]
fn a_card_the_server_already_has_ends_saved_and_is_left_alone() {
    let mut f = Fixture::new();
    let c = card(NEW_UID, "Newly Made");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, None, &c),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.put_on_server(NEW_UID, &c);
    let before = f.rig.server_card("book", NEW_UID).unwrap();
    f.go_online();
    let out = f.verify_until_settled(DAV, None, &c);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert_eq!(f.proxy.count("DELETE"), 0, "EDS deleted the server's card");
    assert_eq!(f.rig.server_card("book", NEW_UID), Some(before));
}

/// The same, but the server's card has other content: the draft is kept and the server's card is offered.
#[test]
fn a_different_card_with_the_same_uid_on_the_server_is_replaced_and_untouched() {
    let mut f = Fixture::new();
    let c = card(NEW_UID, "Newly Made");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, None, &c),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.put_on_server(NEW_UID, &card(NEW_UID, "Someone Else"));
    let before = f.rig.server_card("book", NEW_UID).unwrap();
    f.go_online();
    let out = f.verify_until_settled(DAV, None, &c);
    match &out {
        SaveOutcome::ReplacedByNewer { newer } => {
            assert!(newer.contains("Someone Else"), "{newer}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(f.proxy.count("DELETE"), 0, "EDS deleted the server's card");
    assert_eq!(f.rig.server_card("book", NEW_UID), Some(before));
}

/// What the direct call says: the status is in the D-Bus error name, whatever the language.
/// The proposed rule: a queued card is removed and created again while online, so the answer is its own.
/// Undo of a delete in a book that has a second, identical history: copy to another book of the same server kind
/// is the same case. Here: undone while offline, then synced.
#[test]
fn undoing_a_delete_offline_survives_the_sync() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let seen = saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "once through EDS")));
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Deleted
    );
    f.go_offline();
    let queued = f.save(DAV, None, &seen);
    assert!(
        matches!(queued, SaveOutcome::WaitingToSync { .. }),
        "{queued:?}"
    );
    f.go_online();
    let out = f.verify_until_settled(DAV, None, &seen);
    assert!(matches!(out, SaveOutcome::Saved { .. }), "{out:?}");
    assert!(
        f.rig.server_card("book", UID).is_some(),
        "the app deleted the card from the server"
    );
    assert_eq!(f.proxy.count("DELETE"), 1, "only the user's own delete");
}

/// A 401 or 403 puts the source in `awaiting-credentials`; a queued edit stays waiting.
#[test]
fn a_queued_edit_stays_waiting_while_the_server_wants_credentials() {
    for status in [401u16, 403] {
        let mut f = Fixture::new();
        let orig = f.card(DAV, UID);
        let edited = with_note(&orig, "queued");
        f.go_offline();
        assert!(matches!(
            f.save(DAV, Some(&orig), &edited),
            SaveOutcome::WaitingToSync { .. }
        ));
        f.proxy.set(Mode::RefuseWrites(status));
        f.go_online();
        let out = recv(&f.s.handle.verify(save_of(DAV, Some(&orig), &edited)), 300);
        assert!(
            matches!(out, SaveOutcome::WaitingToSync { .. }),
            "{status}: {out:?}"
        );
    }
}

/// The create call's own error name carries the status, whatever the language.
#[test]
fn an_online_create_names_a_refusal_only_for_400_413_415_and_422() {
    let f = Fixture::new();
    for (status, refused) in [
        (400u16, true),
        (413, true),
        (422, true),
        (503, false),
        (429, false),
        (412, false),
    ] {
        f.proxy.set(Mode::RefuseWrites(status));
        let out = f.save(DAV, None, &card(NEW_UID, "Newly Made"));
        match (refused, &out) {
            (_, SaveOutcome::NotSaved { reason }) => {
                assert_eq!(eds::is_refusal_code(reason), refused, "{status}: {reason}");
            }
            _ => panic!("{status}: {out:?}"),
        }
    }
}

/// A card the caller's matcher panics on is answered, and the writer keeps serving requests.
#[test]
fn a_panic_in_the_matcher_is_answered_and_later_requests_still_are() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let mut s = save_of(DAV, Some(&orig), &with_note(&orig, "x"));
    s.matcher = std::sync::Arc::new(|_, _| panic!("matcher bug"));
    let out = recv(&f.s.handle.save(s), 60);
    assert!(matches!(out, SaveOutcome::Unknown { .. }), "{out:?}");
    let queued = f.s.handle.read_card(DAV, UID);
    assert!(recv(&queued, 30).unwrap().is_some());
}

/// A server that wants credentials leaves the source awaiting them: no refresh is clean, whatever the signals.
#[test]
fn a_refresh_against_a_server_that_wants_credentials_is_never_clean() {
    let mut f = Fixture::new();
    f.proxy.set(Mode::RefuseAll(401));
    let r = recv(&f.s.handle.refresh_book(DAV), 300);
    assert!(!r.clean && !r.rejected, "{r:?}");
    f.proxy.set(Mode::Pass);
    f.s.settle(500);
}
