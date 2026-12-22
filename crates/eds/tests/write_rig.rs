//! Write tests against private EDS rigs (tools/test-eds.sh). Each test starts its own rig, so the
//! tests run side by side. Every test checks what the state machine reports and what the server holds.
#![allow(dead_code)]

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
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

#[test]
fn a_plain_save_is_saved_and_the_server_has_it() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "saved plainly");
    let card = saved_card(f.save(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "saved plainly");
    assert_ne!(eds::etag_of(&card), eds::etag_of(&orig));
    assert_eq!(f.server_note("book", UID).as_deref(), Some("saved plainly"));
    assert_eq!(f.proxy.count("PUT"), 1);
    f.s.logs.assert_clean();
}

#[test]
fn a_change_on_the_server_comes_back_for_a_merge_and_the_server_keeps_it() {
    let f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.put_on_server(UID, &card(UID, "Bryn Theirs"));
    let out = f.save(DAV, Some(&orig), &with_note(&orig, "mine"));
    match out {
        SaveOutcome::Changed { newer } => assert!(newer.contains("FN:Bryn Theirs"), "{newer}"),
        other => panic!("{other:?}"),
    }
    let server = f.rig.server_card("book", UID).unwrap();
    assert!(
        server.contains("FN:Bryn Theirs") && !server.contains("NOTE:mine"),
        "{server}"
    );
}

#[test]
fn a_local_book_that_changed_after_editing_began_returns_the_newer_card() {
    let f = Fixture::new();
    let uid = "rig-local-00000";
    let orig = f.card(LOCAL, uid);
    let other = with_note(&orig, "somebody else");
    assert_eq!(
        note_of(&saved_card(f.save(LOCAL, Some(&orig), &other))),
        "somebody else"
    );
    let out = f.save(LOCAL, Some(&orig), &with_note(&orig, "mine"));
    match out {
        SaveOutcome::Changed { newer } => assert_eq!(note_of(&newer), "somebody else"),
        other => panic!("{other:?}"),
    }
    let now = recv(&f.s.handle.read_card(LOCAL, uid), 30)
        .unwrap()
        .unwrap();
    assert_eq!(note_of(&now), "somebody else");
}

#[test]
fn an_offline_save_waits_then_reaches_the_server_after_reconnecting() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "written offline");
    f.go_offline();
    let out = f.save(DAV, Some(&orig), &edited);
    match &out {
        SaveOutcome::WaitingToSync { card } => assert_eq!(note_of(card), "written offline"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("Made-up contact number 1.")
    );
    assert_eq!(f.proxy.count("PUT"), 0);
    f.go_online();
    let card = saved_card(f.verify_until_settled(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "written offline");
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("written offline")
    );
}

#[test]
fn a_queued_edit_that_loses_to_a_newer_server_version_is_reported_replaced() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "queued and lost");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, Some(&orig), &edited),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.put_on_server(UID, &card(UID, "Bryn Theirs"));
    f.go_online();
    match f.verify_until_settled(DAV, Some(&orig), &edited) {
        SaveOutcome::ReplacedByNewer { newer } => {
            assert!(newer.contains("FN:Bryn Theirs"), "{newer}")
        }
        other => panic!("{other:?}"),
    }
    let server = f.rig.server_card("book", UID).unwrap();
    assert!(
        server.contains("FN:Bryn Theirs") && !server.contains("queued and lost"),
        "{server}"
    );
}

#[test]
fn an_online_refusal_of_a_new_card_leaves_nothing_behind() {
    let f = Fixture::new();
    f.proxy.set(Mode::RefuseWrites(400));
    let out = f.save(DAV, None, &card(NEW_UID, "Newly Made"));
    assert!(matches!(out, SaveOutcome::NotSaved { .. }), "{out:?}");
    assert_eq!(f.rig.server_card("book", NEW_UID), None);
    assert_eq!(recv(&f.s.handle.read_card(DAV, NEW_UID), 30), Ok(None));
}

#[test]
fn a_new_card_the_server_keeps_refusing_is_refused_and_eds_copy_removed() {
    let mut f = Fixture::new();
    let fresh = card(NEW_UID, "Newly Made");
    f.go_offline();
    assert!(matches!(
        f.save(DAV, None, &fresh),
        SaveOutcome::WaitingToSync { .. }
    ));
    f.proxy.set(Mode::RefuseWrites(400));
    f.go_online();
    match f.verify_until_settled(DAV, None, &fresh) {
        SaveOutcome::RefusedByServer {
            local_copy_removed, ..
        } => assert!(local_copy_removed),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.rig.server_card("book", NEW_UID), None);
    assert_eq!(recv(&f.s.handle.read_card(DAV, NEW_UID), 30), Ok(None));
    // Without the stuck card the book syncs again.
    f.proxy.set(Mode::Pass);
    let r = recv(&f.s.handle.refresh_book(DAV), 120);
    assert!(r.clean, "{r:?}");
}

#[test]
fn a_read_only_collection_refuses_a_new_card_and_an_edit_and_the_server_is_untouched() {
    let f = Fixture::new();
    let before = f.rig.server_files();
    let uid = f.s.model.cards[RO].keys().next().unwrap().clone();
    let orig = f.card(RO, &uid);
    let created = f.save(RO, None, &card("rig-ro-new1", "Newly Made"));
    match &created {
        SaveOutcome::NotSaved { reason } => assert!(eds::is_permission_denied(reason), "{reason}"),
        other => panic!("{other:?}"),
    }
    let edited = f.save(RO, Some(&orig), &with_note(&orig, "edit"));
    assert!(matches!(edited, SaveOutcome::NotSaved { .. }), "{edited:?}");
    assert_eq!(f.rig.server_files(), before);
}

#[test]
fn a_delete_removes_the_card_from_the_server() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    let out = recv(&f.s.handle.delete(DAV, &seen), 120);
    assert_eq!(out, DeleteOutcome::Deleted);
    assert_eq!(f.rig.server_card("book", UID), None);
    assert_eq!(f.proxy.count("DELETE"), 1);
    assert_eq!(recv(&f.s.handle.read_card(DAV, UID), 30), Ok(None));
}

#[test]
fn a_card_that_changed_on_the_server_is_not_deleted() {
    let f = Fixture::new();
    let seen = f.card(DAV, UID);
    f.put_on_server(UID, &card(UID, "Bryn Theirs"));
    match recv(&f.s.handle.delete(DAV, &seen), 120) {
        DeleteOutcome::Changed { newer } => assert!(newer.contains("FN:Bryn Theirs"), "{newer}"),
        other => panic!("{other:?}"),
    }
    assert!(
        f.rig
            .server_card("book", UID)
            .unwrap()
            .contains("FN:Bryn Theirs")
    );
    assert_eq!(f.proxy.count("DELETE"), 0);
}

#[test]
fn a_delete_while_offline_is_refused_and_never_queued() {
    let mut f = Fixture::new();
    let seen = f.card(DAV, UID);
    f.go_offline();
    assert_eq!(
        recv(&f.s.handle.delete(DAV, &seen), 120),
        DeleteOutcome::Offline
    );
    f.go_online();
    f.s.settle(3000);
    let r = recv(&f.s.handle.refresh_book(DAV), 120);
    assert!(r.clean, "{r:?}");
    assert!(
        f.rig.server_card("book", UID).is_some(),
        "the delete was queued"
    );
    assert_eq!(f.proxy.count("DELETE"), 0);
    assert!(recv(&f.s.handle.read_card(DAV, UID), 30).unwrap().is_some());
}

#[test]
fn eds_killed_during_a_save_is_read_back_after_it_returns() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    let edited = with_note(&orig, "written across a restart");
    f.proxy.set(Mode::DelayWrites(Duration::from_millis(1500)));
    let rx = f.s.handle.save(save_of(DAV, Some(&orig), &edited));
    f.s.settle(600);
    f.rig.ctl(&["eds-kill"]);
    // The call's reply is lost. The answer comes from reading the card back once EDS returns.
    let out = recv(&rx, 200);
    let server = f.server_note("book", UID);
    match &out {
        SaveOutcome::Saved { card } => {
            assert_eq!(note_of(card), "written across a restart");
            assert_eq!(server.as_deref(), Some("written across a restart"));
        }
        // The server had not received the write yet: the draft stays and a later check settles it.
        SaveOutcome::NotSaved { .. }
        | SaveOutcome::WaitingToSync { .. }
        | SaveOutcome::Unknown { .. } => {}
        other => panic!("{other:?}"),
    }
    // The read-back waited for EDS to return instead of giving up on the dead connection.
    let lines = f.s.logs.lines();
    assert!(
        !lines.iter().any(|l| l.contains("read failed")),
        "{}",
        lines.join("\n")
    );
    f.s.settle(3000);
    let r = recv(&f.s.handle.refresh_book(DAV), 120);
    assert!(r.clean, "{r:?}");
    let card = saved_card(f.verify_until_settled(DAV, Some(&orig), &edited));
    assert_eq!(note_of(&card), "written across a restart");
    assert_eq!(
        f.server_note("book", UID).as_deref(),
        Some("written across a restart")
    );
}

#[test]
fn quitting_during_a_save_tells_the_caller_it_was_interrupted() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.proxy.set(Mode::DelayWrites(Duration::from_secs(5)));
    let rx =
        f.s.handle
            .save(save_of(DAV, Some(&orig), &with_note(&orig, "cut short")));
    f.s.settle(800);
    let began = Instant::now();
    let Fixture { s, .. } = f;
    drop(s);
    assert_eq!(recv(&rx, 10), SaveOutcome::Interrupted);
    assert!(
        began.elapsed() < Duration::from_secs(4),
        "quitting waited for the save"
    );
}

#[test]
fn events_keep_arriving_while_a_save_is_in_progress() {
    let mut f = Fixture::new();
    let orig = f.card(DAV, UID);
    f.proxy.set(Mode::DelayWrites(Duration::from_secs(6)));
    let rx =
        f.s.handle
            .save(save_of(DAV, Some(&orig), &with_note(&orig, "slow")));
    f.s.settle(500);
    // A save to another book, and its change event, go through while the first waits.
    let uid = "rig-local-00001";
    let local = f.card(LOCAL, uid);
    let began = Instant::now();
    saved_card(f.save(LOCAL, Some(&local), &with_note(&local, "meanwhile")));
    f.s.wait("the local card's change event during the save", 5, |m| {
        note_of(&m.cards[LOCAL][uid]) == "meanwhile"
    });
    assert!(
        rx.try_recv().is_err(),
        "the slow save finished first; the test proves nothing"
    );
    assert!(began.elapsed() < Duration::from_secs(4));
    assert!(matches!(recv(&rx, 60), SaveOutcome::Saved { .. }));
}

#[test]
fn every_write_call_carries_the_fail_on_conflict_flag_and_only_that() {
    let f = Fixture::new();
    let mut monitor = Command::new("dbus-monitor")
        .args(["--address", &f.rig.bus(), "type='method_call'"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = monitor.stdout.take().unwrap();
    let flags: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let sink = flags.clone();
    let reader = std::thread::spawn(move || {
        let mut member: Option<String> = None;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(m) = line.split("member=").nth(1) {
                let m = m.trim();
                member = ["CreateContacts", "ModifyContacts", "RemoveContacts"]
                    .contains(&m)
                    .then(|| m.to_string());
            } else if let (Some(m), Some(n)) = (&member, line.trim().strip_prefix("uint32 ")) {
                sink.lock().unwrap().push((m.clone(), n.to_string()));
                member = None;
            }
        }
    });
    std::thread::sleep(Duration::from_millis(500));

    let orig = f.card(DAV, UID);
    saved_card(f.save(DAV, Some(&orig), &with_note(&orig, "flags")));
    saved_card(f.save(LOCAL, None, &card("rig-local-flags", "Flag Check")));
    let local = recv(&f.s.handle.read_card(LOCAL, "rig-local-flags"), 30)
        .unwrap()
        .unwrap();
    assert_eq!(
        recv(&f.s.handle.delete(LOCAL, &local), 60),
        DeleteOutcome::Deleted
    );
    std::thread::sleep(Duration::from_millis(500));
    monitor.kill().unwrap();
    monitor.wait().unwrap();
    reader.join().unwrap();

    let seen = flags.lock().unwrap().clone();
    for call in ["CreateContacts", "ModifyContacts", "RemoveContacts"] {
        assert!(
            seen.iter().any(|(m, _)| m == call),
            "never saw {call}: {seen:?}"
        );
    }
    assert!(seen.iter().all(|(_, n)| n == "1"), "{seen:?}");
}

/// The card with its picture line written inline (a one-pixel PNG).
fn with_inline_picture(card: &str) -> String {
    let mut out = String::new();
    for l in card.split("\r\n").filter(|l| !l.is_empty()) {
        if l.starts_with("PHOTO") {
            out.push_str(
                "PHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4\r\n \
                 nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==\r\n",
            );
        } else {
            out.push_str(&format!("{l}\r\n"));
        }
    }
    out
}

#[test]
fn a_deleted_card_with_a_picture_comes_back_only_when_the_picture_is_inline() {
    let f = Fixture::new();
    let (uid, seen) = f.s.model.cards[LOCAL]
        .iter()
        .find(|(_, c)| c.contains("PHOTO;VALUE=uri:file:"))
        .map(|(u, c)| (u.clone(), c.clone()))
        .expect("a photo card in the local book");
    let out = recv(&f.s.handle.delete(LOCAL, &seen), 120);
    assert!(matches!(out, DeleteOutcome::Deleted), "{out:?}");
    let linked = f.save(LOCAL, None, &seen);
    assert!(matches!(linked, SaveOutcome::NotSaved { .. }), "{linked:?}");
    let inline = f.save(LOCAL, None, &with_inline_picture(&seen));
    let card = saved_card(inline);
    assert!(card.contains(&format!("UID:{uid}")), "{card}");
    assert!(card.contains("PHOTO;VALUE=uri:file:"), "{card}");
}

#[test]
fn a_second_save_from_the_views_updated_text_is_not_a_conflict() {
    let mut f = Fixture::new();
    let first = f.card(DAV, UID);
    let note = |n: &str| with_note(&first, n);
    saved_card(f.save(DAV, Some(&first), &note("one")));
    f.s.wait("the view to show the first save", 30, |m| {
        m.cards[DAV][UID].contains("NOTE:one")
    });
    let second = f.card(DAV, UID);
    saved_card(f.save(DAV, Some(&second), &with_note(&second, "two")));
    assert_eq!(f.server_note("book", UID).as_deref(), Some("two"));
}
