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

// ------------------------------------------------------------------------------------------ proxy

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Pass,
    /// Every connection is closed at once: the server looks unreachable.
    Down,
    /// PUT and DELETE get this status and never reach the server.
    RefuseWrites(u16),
    /// PUT and DELETE reach the server after this long.
    DelayWrites(Duration),
}

/// A forwarding HTTP proxy between EDS and the open Radicale server. One request per connection.
struct Proxy {
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    stop: Arc<AtomicBool>,
}

impl Proxy {
    fn start(listen: u16, upstream: u16) -> Proxy {
        let listener =
            std::net::TcpListener::bind(("127.0.0.1", listen)).expect("the proxy port is free");
        listener.set_nonblocking(true).unwrap();
        let p = Proxy {
            mode: Arc::new(Mutex::new(Mode::Pass)),
            seen: Arc::default(),
            stop: Arc::default(),
        };
        let (mode, seen, stop) = (p.mode.clone(), p.seen.clone(), p.stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((conn, _)) => {
                        let (mode, seen) = (mode.clone(), seen.clone());
                        std::thread::spawn(move || {
                            let _ = forward(conn, upstream, mode, seen);
                        });
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        p
    }

    fn set(&self, m: Mode) {
        *self.mode.lock().unwrap() = m;
    }

    /// How many requests with this method reached or were stopped by the proxy.
    fn count(&self, method: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, _)| m == method)
            .count()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn forward(
    mut client: TcpStream,
    upstream: u16,
    mode: Arc<Mutex<Mode>>,
    seen: Arc<Mutex<Vec<(String, String)>>>,
) -> std::io::Result<()> {
    client.set_nonblocking(false)?;
    let current = mode.lock().unwrap().clone();
    if current == Mode::Down {
        return Ok(());
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        let n = client.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let length: usize = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())?
        })
        .unwrap_or(0);
    while buf.len() < head_end + length {
        let n = client.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let mut first = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (
        first.next().unwrap_or("").to_string(),
        first.next().unwrap_or("").to_string(),
    );
    seen.lock().unwrap().push((method.clone(), path));
    let is_write = method == "PUT" || method == "DELETE";
    match current {
        Mode::RefuseWrites(status) if is_write => {
            write!(
                client,
                "HTTP/1.1 {status} Refused\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            )?;
            return Ok(());
        }
        Mode::DelayWrites(d) if is_write => std::thread::sleep(d),
        _ => {}
    }
    let mut out = Vec::new();
    for line in head.split("\r\n").filter(|l| !l.is_empty()) {
        if !line.to_ascii_lowercase().starts_with("connection:") {
            out.extend_from_slice(line.as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
    out.extend_from_slice(b"Connection: close\r\n\r\n");
    out.extend_from_slice(&buf[head_end..head_end + length.min(buf.len() - head_end)]);
    let mut up = TcpStream::connect(("127.0.0.1", upstream))?;
    up.write_all(&out)?;
    let mut reply = Vec::new();
    up.read_to_end(&mut reply)?;
    client.write_all(&reply)?;
    Ok(())
}

// ----------------------------------------------------------------------------------------- helpers

/// Strict and simple: every FN and NOTE line of the intended card is a line of the stored one.
fn notes_match() -> eds::Matcher {
    Arc::new(|intended: &str, stored: &str| {
        let stored: Vec<&str> = stored.lines().collect();
        intended
            .lines()
            .filter(|l| l.starts_with("FN:") || l.starts_with("NOTE:"))
            .all(|l| stored.contains(&l))
    })
}

fn recv<T>(rx: &eds::Receiver<T>, secs: u64) -> T {
    future::block_on(future::or(async { rx.recv().await.ok() }, async {
        Timer::after(Duration::from_secs(secs)).await;
        None
    }))
    .unwrap_or_else(|| panic!("no answer within {secs} s"))
}

fn card(uid: &str, name: &str) -> String {
    format!(
        "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nNOTE:made up\r\nEND:VCARD\r\n"
    )
}

/// The card with its NOTE line replaced.
fn with_note(card: &str, note: &str) -> String {
    let mut out = String::new();
    for l in card.split("\r\n") {
        if l.starts_with("NOTE:") {
            out.push_str(&format!("NOTE:{note}\r\n"));
        } else if l.starts_with("END:VCARD") {
            out.push_str("END:VCARD\r\n");
        } else if !l.is_empty() {
            out.push_str(l);
            out.push_str("\r\n");
        }
    }
    out
}

fn note_of(card: &str) -> String {
    card.lines()
        .find_map(|l| l.strip_prefix("NOTE:"))
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

impl Rig {
    /// The card file the server holds, if any.
    fn server_card(&self, collection: &str, uid: &str) -> Option<String> {
        let p = self.dir.join(format!(
            "radicale-open/data/collection-root/u/{collection}/{uid}.vcf"
        ));
        std::fs::read_to_string(p).ok()
    }
}

struct Fixture {
    rig: Rig,
    proxy: Proxy,
    s: Session,
}

impl Fixture {
    /// A rig whose "dav" book goes through the proxy, with every book loaded.
    fn new() -> Fixture {
        let rig = Rig::start(&["--proxy"]);
        let proxy = Proxy::start(rig.proxy_port.unwrap(), rig.open_port);
        let mut s = Session::new(&rig);
        s.all_loaded(&[LOCAL, DAV, RO]);
        s.wait("the writable book to be ready", 30, |m| {
            m.books.get(DAV).is_some_and(|b| b.status == Status::Ready)
        });
        // EDS may have tried the book before the proxy listened.
        for _ in 0..8 {
            if recv(&s.handle.refresh_book(DAV), 120).clean {
                break;
            }
            s.settle(1000);
        }
        s.wait("the writable book's cards", 30, |m| m.count(DAV) == 12);
        Fixture { rig, proxy, s }
    }

    fn card(&self, book: &str, uid: &str) -> String {
        self.s.model.cards[book][uid].clone()
    }

    fn save(&self, book: &str, original: Option<&str>, edited: &str) -> SaveOutcome {
        recv(&self.s.handle.save(save_of(book, original, edited)), 120)
    }

    /// Goes offline as EDS sees it: the proxy cuts the connection and a refresh notices.
    fn go_offline(&mut self) {
        self.rig.ctl(&["network", "down"]);
        self.s.wait("the book to go offline", 30, |m| {
            m.books
                .get(DAV)
                .is_some_and(|b| b.status == Status::Offline)
        });
    }

    fn go_online(&mut self) {
        self.rig.ctl(&["network", "up"]);
        self.s.wait("the book to come back", 30, |m| {
            m.books.get(DAV).is_some_and(|b| b.status == Status::Ready)
        });
    }
}

fn save_of(book: &str, original: Option<&str>, edited: &str) -> Save {
    Save {
        book: book.into(),
        original: original.map(str::to_string),
        edited: edited.into(),
        matcher: notes_match(),
    }
}

const UID: &str = "rig-dav-00001";

impl Fixture {
    /// Verifies a waiting save once a second until it is no longer waiting.
    fn verify_until_settled(
        &mut self,
        book: &str,
        original: Option<&str>,
        edited: &str,
    ) -> SaveOutcome {
        for _ in 0..60 {
            let out = recv(&self.s.handle.verify(save_of(book, original, edited)), 120);
            if !matches!(out, SaveOutcome::WaitingToSync { .. }) {
                return out;
            }
            self.s.settle(1000);
        }
        panic!(
            "still waiting to sync after a minute\n{}",
            self.s.logs.lines().join("\n")
        );
    }

    fn server_note(&self, collection: &str, uid: &str) -> Option<String> {
        self.rig.server_card(collection, uid).map(|c| note_of(&c))
    }

    fn put_on_server(&self, uid: &str, body: &str) {
        let status = self.rig.dav("PUT", &format!("/u/book/{uid}.vcf"), body);
        assert!(matches!(status, 200 | 201 | 204), "PUT {status}");
    }
}

fn saved_card(out: SaveOutcome) -> String {
    match out {
        SaveOutcome::Saved { card } => card,
        other => panic!("not saved: {other:?}"),
    }
}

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

const NEW_UID: &str = "rig-dav-new1";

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
    assert!(
        matches!(created, SaveOutcome::NotSaved { .. }),
        "{created:?}"
    );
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
        SaveOutcome::NotSaved { .. } | SaveOutcome::WaitingToSync { .. } => {}
        other => panic!("{other:?}"),
    }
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
