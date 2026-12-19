//! Tests against a private EDS (tools/test-eds.sh). Run with `tools/test-eds.sh test`.
//! A missing EDS, D-Bus or Radicale fails the run with what to install; nothing is skipped.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_io::Timer;
use eds::{
    Book, Config, Event, Handle, PhotoError, PhotoRoots, Status, Unavailable, read_photo_in,
};
use futures_lite::future;

// ------------------------------------------------------------------------------------------ rig

struct Rig {
    dir: PathBuf,
    open_port: u16,
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/test-eds.sh")
}

impl Rig {
    fn start(args: &[&str]) -> Rig {
        let out = Command::new(script())
            .arg("start")
            .args(args)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY")
            .output()
            .expect("tools/test-eds.sh runs");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "the rig did not start:\n{stderr}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let dir = PathBuf::from(
            stdout
                .lines()
                .last()
                .expect("the rig prints its folder")
                .trim(),
        );
        let ports = std::fs::read_to_string(dir.join("ports.env")).unwrap();
        let port = |k: &str| -> u16 {
            ports
                .lines()
                .find_map(|l| l.strip_prefix(k))
                .and_then(|v| v.strip_prefix('='))
                .unwrap()
                .parse()
                .unwrap()
        };
        Rig {
            open_port: port("RIG_RADICALE_OPEN_PORT"),
            dir,
        }
    }

    fn bus(&self) -> String {
        format!("unix:path={}/run/bus", self.dir.display())
    }

    fn ctl(&self, args: &[&str]) -> String {
        let out = Command::new(script())
            .arg("ctl")
            .arg(&self.dir)
            .args(args)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "ctl {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn sources_dir(&self) -> PathBuf {
        self.dir.join("config/evolution/sources")
    }

    fn photo_roots(&self) -> PhotoRoots {
        PhotoRoots::from_dirs(
            Some(self.dir.join("data")),
            Some(self.dir.join("cache")),
            Some(self.dir.join("home")),
        )
    }

    fn config(&self, logs: &Logs) -> Config {
        Config {
            bus_address: Some(self.bus()),
            log: logs.sink(),
            call_timeout: Duration::from_secs(20),
            open_timeout: Duration::from_secs(20),
            retry_min: Duration::from_millis(300),
            retry_max: Duration::from_secs(2),
            ..Config::default()
        }
    }

    /// An HTTP request to the open Radicale server. Returns the status code.
    fn dav(&self, method: &str, path: &str, body: &str) -> u16 {
        let mut s = TcpStream::connect(("127.0.0.1", self.open_port)).unwrap();
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/vcard\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut reply = String::new();
        s.read_to_string(&mut reply).unwrap();
        reply.split(' ').nth(1).unwrap().parse().unwrap()
    }

    fn dump(&self, book: &str) -> String {
        let out = Command::new(script())
            .arg("ctl")
            .arg(&self.dir)
            .args(["exec", "python3", "-I"])
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/rig-cards.py"))
            .args(["dump", book])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "dump {book}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Every card file and collection property on the open server, by name, with its bytes.
    fn server_files(&self) -> BTreeMap<String, Vec<u8>> {
        let root = self.dir.join("radicale-open/data/collection-root");
        let mut out = BTreeMap::new();
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                if p.is_dir() {
                    if name != ".Radicale.cache" {
                        stack.push(p);
                    }
                } else if name.ends_with(".vcf") || name == ".Radicale.props" {
                    out.insert(
                        p.strip_prefix(&root).unwrap().display().to_string(),
                        std::fs::read(&p).unwrap(),
                    );
                }
            }
        }
        out
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = Command::new(script())
            .arg("stop")
            .arg(&self.dir)
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output();
    }
}

fn doc_portal_mounted() -> bool {
    std::fs::read_to_string("/proc/self/mountinfo")
        .unwrap()
        .lines()
        .any(|l| l.contains(" /run/user/1000/doc "))
}

// --------------------------------------------------------------------------------------- logging

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<String>>>);

impl Logs {
    fn sink(&self) -> eds::LogSink {
        let v = self.0.clone();
        Arc::new(move |l| v.lock().unwrap().push(l.to_string()))
    }

    fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// Logs hold counts, timings and error codes: nothing of the rig's made-up data may appear.
    fn assert_clean(&self) {
        let lines = self.lines();
        assert!(!lines.is_empty(), "no log lines at all");
        for line in &lines {
            for secret in [
                "rig-",
                "Rig account",
                "Locked account",
                "Writable",
                "Read only",
                "Locked",
                "Ashgrove",
                "Alder",
                "example.test",
                "Pixel",
                "ldap",
                "system-address-book",
                "127.0.0.1",
                "contacts-rig",
            ] {
                assert!(!line.contains(secret), "log line leaks {secret:?}: {line}");
            }
            let b = line.as_bytes();
            assert!(
                b.len() > 13
                    && b[2] == b':'
                    && b[5] == b':'
                    && b[8] == b'.'
                    && &line[12..18] == " eds: ",
                "{line}"
            );
        }
    }
}

// ----------------------------------------------------------------------------------------- model

/// What a caller would hold after applying the events, checking the order guarantees as it goes.
#[derive(Default)]
struct Model {
    books: BTreeMap<String, Book>,
    cards: HashMap<String, BTreeMap<String, String>>,
    first_loads: HashMap<String, usize>,
    unavailable: Vec<Unavailable>,
    available: usize,
    events: usize,
    batches: usize,
    biggest_batch: usize,
}

fn uid_of(card: &str) -> String {
    eds::card_uid(card).expect("every card has a UID")
}

fn fn_of(card: &str) -> String {
    card.lines()
        .find_map(|l| l.strip_prefix("FN:"))
        .unwrap_or("")
        .trim_end_matches('\r')
        .to_string()
}

impl Model {
    fn apply(&mut self, ev: Event) {
        self.events += 1;
        match ev {
            Event::Available => self.available += 1,
            Event::Unavailable(u) => self.unavailable.push(u),
            Event::BookFound(b) => {
                assert!(self.available > 0, "a book before Available");
                assert!(!self.books.contains_key(&b.uid), "book found twice");
                self.cards.insert(b.uid.clone(), BTreeMap::new());
                self.books.insert(b.uid.clone(), b);
            }
            Event::BookChanged(b) => {
                let old = self.books.insert(b.uid.clone(), b.clone());
                assert!(old.is_some(), "changed before found");
                assert_ne!(old.unwrap(), b, "a change event that changes nothing");
            }
            Event::BookGone { uid } => {
                assert!(self.books.remove(&uid).is_some(), "gone before found");
                self.cards.remove(&uid);
                self.first_loads.remove(&uid);
            }
            Event::Cards(batch) => {
                let cards = self
                    .cards
                    .get_mut(&batch.book)
                    .expect("cards before the book was found");
                self.batches += 1;
                self.biggest_batch = self
                    .biggest_batch
                    .max(batch.added.len() + batch.changed.len() + batch.removed.len());
                for c in batch.added {
                    let uid = uid_of(&c);
                    assert!(
                        cards.insert(uid.clone(), c).is_none(),
                        "card {uid} added twice"
                    );
                }
                for c in batch.changed {
                    let uid = uid_of(&c);
                    assert!(
                        cards.insert(uid.clone(), c).is_some(),
                        "card {uid} changed but never added"
                    );
                }
                for uid in batch.removed {
                    assert!(
                        cards.remove(&uid).is_some(),
                        "card {uid} removed but never added"
                    );
                }
            }
            Event::FirstLoadFinished { book } => {
                assert!(
                    self.books.contains_key(&book),
                    "first load of an unknown book"
                );
                *self.first_loads.entry(book).or_default() += 1;
            }
        }
    }

    fn count(&self, book: &str) -> usize {
        self.cards.get(book).map_or(0, |c| c.len())
    }

    fn summary(&self) -> String {
        let books: Vec<String> = self
            .books
            .values()
            .map(|b| {
                format!(
                    "{}:{:?}:{}cards:loads={}",
                    b.uid,
                    b.status,
                    self.count(&b.uid),
                    self.first_loads.get(&b.uid).unwrap_or(&0)
                )
            })
            .collect();
        format!(
            "available={} unavailable={:?} books=[{}]",
            self.available,
            self.unavailable,
            books.join(" ")
        )
    }
}

struct Session {
    handle: Handle,
    model: Model,
    logs: Logs,
    began: Instant,
}

impl Session {
    fn new(rig: &Rig) -> Session {
        let logs = Logs::default();
        Session {
            handle: eds::start(rig.config(&logs)),
            model: Model::default(),
            logs,
            began: Instant::now(),
        }
    }

    fn with_config(config: Config, logs: Logs) -> Session {
        Session {
            handle: eds::start(config),
            model: Model::default(),
            logs,
            began: Instant::now(),
        }
    }

    /// Applies events until `done` holds. Fails with the model's summary after `secs`.
    fn wait(&mut self, what: &str, secs: u64, done: impl Fn(&Model) -> bool) -> Duration {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            if done(&self.model) {
                return self.began.elapsed();
            }
            let left = deadline.saturating_duration_since(Instant::now());
            let rx = self.handle.events().clone();
            let got = future::block_on(future::or(async { rx.recv().await.ok() }, async {
                Timer::after(left).await;
                None
            }));
            match got {
                Some(ev) => self.model.apply(ev),
                None => panic!(
                    "timed out ({secs}s) waiting for {what}: {}\nlog:\n{}",
                    self.model.summary(),
                    self.logs.lines().join("\n")
                ),
            }
        }
    }

    /// Applies whatever arrives during `ms` milliseconds.
    fn settle(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            let rx = self.handle.events().clone();
            let got = future::block_on(future::or(async { rx.recv().await.ok() }, async {
                Timer::after(left).await;
                None
            }));
            match got {
                Some(ev) => self.model.apply(ev),
                None => break,
            }
        }
    }

    fn all_loaded(&mut self, books: &[&str]) -> Duration {
        let books: Vec<String> = books.iter().map(|s| s.to_string()).collect();
        self.wait("every book's first load", 60, move |m| {
            books
                .iter()
                .all(|b| m.first_loads.get(b).copied().unwrap_or(0) >= 1)
        })
    }
}

const LOCAL: &str = "system-address-book";
const DAV: &str = "rig-dav";
const RO: &str = "rig-ro";
const LOCKED: &str = "rig-locked";

fn cpu_ticks() -> u64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    let f: Vec<&str> = rest.split(' ').collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

fn card(uid: &str, name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{uid}\r\nFN:{name}\r\nN:{name};;;;\r\nEND:VCARD\r\n")
}

// ---------------------------------------------------------------------------------------- tests

#[test]
fn first_load_delivers_every_book_with_full_cards() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    s.wait("the locked book to report", 30, |m| {
        m.books
            .get(LOCKED)
            .is_some_and(|b| b.status == Status::NeedsSignIn)
    });
    s.wait("the other books to be ready", 30, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.books.get(*b).is_some_and(|b| b.status == Status::Ready))
    });

    let m = &s.model;
    assert_eq!(m.available, 1);
    let local = &m.books[LOCAL];
    assert!(local.writable);
    assert_eq!(local.account, "");
    let dav = &m.books[DAV];
    assert_eq!(
        (dav.name.as_str(), dav.account.as_str(), dav.writable),
        ("Writable", "Rig account", true)
    );
    let ro = &m.books[RO];
    assert_eq!((ro.name.as_str(), ro.writable), ("Read only", false));
    let locked = &m.books[LOCKED];
    assert_eq!(
        (locked.account.as_str(), locked.status),
        ("Locked account", Status::NeedsSignIn)
    );

    // 12 made-up cards and 4 photo cards; 12; 3; and none from the server that needs a login.
    assert_eq!(m.count(LOCAL), 16);
    assert_eq!(m.count(DAV), 12);
    assert_eq!(m.count(RO), 3);
    assert_eq!(m.count(LOCKED), 0);

    // The whole card arrives, not a summary.
    let first = &m.cards[LOCAL]["rig-local-00000"];
    assert_eq!(fn_of(first), "Alder Ashgrove");
    for line in [
        "N:Ashgrove;Alder;;;",
        "ORG:Ashgrove Works",
        "NOTE:Made-up contact number 0.",
        "CATEGORIES:Book club",
        "EMAIL;TYPE=INTERNET,HOME:alder.ashgrove0@example.test",
    ] {
        assert!(first.contains(line), "missing {line:?} in {first}");
    }
    s.logs.assert_clean();
    assert!(doc_portal_mounted());
}

#[test]
fn a_card_changed_on_the_server_arrives_after_a_refresh() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let before = s.model.cards[DAV]["rig-dav-00001"].clone();
    assert_eq!(fn_of(&before), "Bryn Hartsedge");

    // Changed, added and removed behind EDS's back.
    let changed = card("rig-dav-00001", "Bryn Renamed");
    assert!(matches!(
        rig.dav("PUT", "/u/book/rig-dav-00001.vcf", &changed),
        200 | 201 | 204
    ));
    let added = card("rig-dav-new", "Newly Added");
    assert_eq!(rig.dav("PUT", "/u/book/rig-dav-new.vcf", &added), 201);
    assert_eq!(rig.dav("DELETE", "/u/book/rig-dav-00002.vcf", ""), 200);
    s.handle.refresh();

    s.wait("the server's changes", 30, |m| {
        let c = &m.cards[DAV];
        c.get("rig-dav-00001")
            .is_some_and(|c| fn_of(c) == "Bryn Renamed")
            && c.contains_key("rig-dav-new")
            && !c.contains_key("rig-dav-00002")
    });
    assert_eq!(s.model.count(DAV), 12);
    s.logs.assert_clean();
}

#[test]
fn books_added_renamed_disabled_and_removed_while_running() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);

    let file = rig.sources_dir().join("rig-extra.source");
    let text = |name: &str, enabled: bool| {
        format!(
            "[Data Source]\nDisplayName={name}\nEnabled={enabled}\nParent=local-stub\n\n[Address Book]\nBackendName=local\n"
        )
    };
    std::fs::write(&file, text("Extra", true)).unwrap();
    s.wait("the new book", 30, |m| {
        m.books.get("rig-extra").is_some_and(|b| b.name == "Extra")
    });
    s.all_loaded(&["rig-extra"]);
    assert_eq!(s.model.count("rig-extra"), 0);

    std::fs::write(&file, text("Extra renamed", true)).unwrap();
    s.wait("the rename", 30, |m| {
        m.books
            .get("rig-extra")
            .is_some_and(|b| b.name == "Extra renamed")
    });

    std::fs::write(&file, text("Extra renamed", false)).unwrap();
    s.wait("the disabled book to go", 30, |m| {
        !m.books.contains_key("rig-extra")
    });

    std::fs::write(&file, text("Back", true)).unwrap();
    s.wait("the book to come back", 30, |m| {
        m.books.get("rig-extra").is_some_and(|b| b.name == "Back")
    });
    std::fs::remove_file(&file).unwrap();
    s.wait("the removed book to go", 30, |m| {
        !m.books.contains_key("rig-extra")
    });
    // The other books never noticed.
    assert_eq!(s.model.count(LOCAL), 16);
    assert_eq!(s.model.first_loads[DAV], 1);
    s.logs.assert_clean();
}

#[test]
fn eds_killed_and_restarted_recovers_without_duplicate_or_lost_cards() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let local_before = s.model.cards[LOCAL].clone();
    let dav_before = s.model.cards[DAV].clone();

    // A card deleted on the server while EDS is down must be reported as removed after the restart.
    rig.ctl(&["eds-kill"]);
    s.wait("the loss to be noticed", 30, |m| {
        m.unavailable.contains(&Unavailable::ServiceLost)
    });
    s.wait("EDS to come back", 60, |m| m.available >= 2);
    s.wait("every book to load again", 60, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 2)
    });

    // The model panics on a duplicate add; here the contents must also be what they were.
    assert_eq!(s.model.cards[LOCAL], local_before);
    assert_eq!(s.model.cards[DAV], dav_before);
    assert_eq!(s.model.books.len(), 4, "books are not announced again");
    s.logs.assert_clean();
}

#[test]
fn a_reload_after_a_restart_reports_what_changed_in_between() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    rig.ctl(&["eds-kill"]);
    s.wait("the loss to be noticed", 30, |m| {
        m.unavailable.contains(&Unavailable::ServiceLost)
    });
    s.wait("EDS to come back", 60, |m| m.available >= 2);
    s.wait("every book to load again", 60, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 2)
    });
    // Now change the server and restart again: the second reload must carry the difference only.
    assert_eq!(rig.dav("DELETE", "/u/book/rig-dav-00003.vcf", ""), 200);
    assert_eq!(
        rig.dav(
            "PUT",
            "/u/book/rig-dav-extra.vcf",
            &card("rig-dav-extra", "Extra Person")
        ),
        201
    );
    s.handle.refresh();
    s.wait("the server's changes", 30, |m| {
        m.cards[DAV].contains_key("rig-dav-extra") && !m.cards[DAV].contains_key("rig-dav-00003")
    });
    rig.ctl(&["eds-kill"]);
    s.wait("the second loss", 30, |m| {
        m.available >= 2 && m.unavailable.len() >= 2
    });
    s.wait("the second recovery", 60, |m| {
        m.available >= 3
            && [LOCAL, DAV, RO]
                .iter()
                .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 3)
    });
    assert_eq!(s.model.count(DAV), 12);
    assert!(s.model.cards[DAV].contains_key("rig-dav-extra"));
    s.logs.assert_clean();
}

#[test]
fn a_reload_reports_cards_that_changed_while_eds_was_down() {
    let rig = Rig::start(&[]);
    let logs = Logs::default();
    let config = Config {
        retry_min: Duration::from_secs(3),
        retry_max: Duration::from_secs(3),
        ..rig.config(&logs)
    };
    let mut s = Session::with_config(config, logs);
    s.all_loaded(&[LOCAL, DAV, RO]);
    assert_eq!(
        fn_of(&s.model.cards[LOCAL]["rig-local-00004"]),
        "Elwin Dewhurst"
    );

    rig.ctl(&["eds-kill"]);
    s.wait("the loss to be noticed", 30, |m| {
        m.unavailable.contains(&Unavailable::ServiceLost)
    });
    // EDS is down: edit its own database, as another program could, before it comes back.
    let edit = "import sqlite3, sys, glob\n\
        c = sqlite3.connect(glob.glob(sys.argv[1] + '/data/evolution/addressbook/system/contacts.db')[0])\n\
        c.execute(\"delete from folder_id where uid = 'rig-local-00003'\")\n\
        c.execute(\"update folder_id set vcard = replace(vcard, 'FN:Elwin Dewhurst', 'FN:Elwin Edited') where uid = 'rig-local-00004'\")\n\
        c.commit()\n";
    let dir = rig.dir.display().to_string();
    rig.ctl(&["exec", "python3", "-I", "-c", edit, &dir]);

    s.wait("EDS to come back", 60, |m| m.available >= 2);
    s.wait("every book to load again", 60, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 2)
    });
    assert!(
        !s.model.cards[LOCAL].contains_key("rig-local-00003"),
        "the deleted card is still held"
    );
    assert_eq!(
        fn_of(&s.model.cards[LOCAL]["rig-local-00004"]),
        "Elwin Edited"
    );
    assert_eq!(s.model.count(LOCAL), 15);
    s.logs.assert_clean();
}

#[test]
fn the_book_factory_dying_alone_reopens_the_books() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    let local_before = s.model.cards[LOCAL].clone();
    rig.ctl(&["factory-kill"]);
    s.wait("every book to load again", 60, |m| {
        [LOCAL, DAV, RO]
            .iter()
            .all(|b| m.first_loads.get(*b).copied().unwrap_or(0) >= 2)
    });
    assert_eq!(s.model.cards[LOCAL], local_before);
    assert_eq!(s.model.available, 1, "the registry never went away");
    s.logs.assert_clean();
}

#[test]
fn a_book_that_needs_a_sign_in_does_not_hold_up_the_others() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    let others = s.all_loaded(&[LOCAL, DAV, RO]);
    s.wait("the locked book's status", 30, |m| {
        m.books
            .get(LOCKED)
            .is_some_and(|b| b.status == Status::NeedsSignIn)
    });
    let locked_at = s.began.elapsed();
    eprintln!("TIMING others loaded at {others:?}, locked book reported at {locked_at:?}");
    // Opening the locked book takes about two seconds; the others do not wait for it.
    assert!(
        others < Duration::from_millis(1500),
        "others took {others:?}"
    );
    assert!(others < locked_at);
    s.logs.assert_clean();
}

#[test]
fn a_server_that_goes_away_keeps_its_cards_and_returns() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    rig.ctl(&["radicale-stop", "open"]);
    s.handle.refresh();
    s.settle(3000);
    assert_eq!(
        s.model.count(DAV),
        12,
        "cached cards stay while the server is down"
    );
    assert_eq!(s.model.count(RO), 3);
    eprintln!(
        "TIMING with the server down: dav status {:?}",
        s.model.books[DAV].status
    );

    rig.ctl(&["radicale-start", "open"]);
    assert!(matches!(
        rig.dav(
            "PUT",
            "/u/book/rig-dav-back.vcf",
            &card("rig-dav-back", "Back Again")
        ),
        201
    ));
    s.handle.refresh();
    s.wait("the card added while the client was cut off", 30, |m| {
        m.cards[DAV].contains_key("rig-dav-back")
    });
    assert_eq!(s.model.books[DAV].status, Status::Ready);
    s.logs.assert_clean();
}

#[test]
fn eds_not_installed_is_reported_and_recovery_follows_installation() {
    let rig = Rig::start(&["--no-eds"]);
    let mut s = Session::new(&rig);
    s.wait("the report", 30, |m| {
        m.unavailable.contains(&Unavailable::NotInstalled)
    });
    assert!(s.model.books.is_empty());
    assert_eq!(s.model.available, 0);

    rig.ctl(&["install-eds"]);
    s.handle.retry();
    s.wait("EDS to start and answer", 60, |m| m.available == 1);
    s.all_loaded(&[DAV, RO]);
    assert_eq!(s.model.count(DAV), 12);
    s.logs.assert_clean();
}

#[test]
fn no_bus_is_reported_and_stopping_is_prompt() {
    let logs = Logs::default();
    let config = Config {
        bus_address: Some("unix:path=/nonexistent-folder-for-eds-test/bus".into()),
        log: logs.sink(),
        retry_min: Duration::from_millis(200),
        ..Config::default()
    };
    let mut s = Session::with_config(config, logs.clone());
    s.wait("the report", 10, |m| {
        m.unavailable.contains(&Unavailable::NoBus)
    });
    let began = Instant::now();
    drop(s);
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "dropping the handle took {:?}",
        began.elapsed()
    );
    logs.assert_clean();
}

#[test]
fn an_idle_worker_uses_no_cpu() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL, DAV, RO]);
    s.settle(3000);
    let (t0, w0) = (cpu_ticks(), Instant::now());
    s.settle(8000);
    let (t1, w1) = (cpu_ticks(), Instant::now());
    let ticks = t1 - t0;
    eprintln!(
        "TIMING idle: {ticks} ticks of CPU in {:?} (100 ticks = 1 s)",
        w1 - w0
    );
    assert!(ticks <= 2, "{ticks} ticks in 8 s while idle");

    // Also while EDS is not installed and the worker only waits for its next poll.
    let rig2 = Rig::start(&["--no-eds"]);
    let mut s2 = Session::new(&rig2);
    s2.wait("the report", 30, |m| {
        m.unavailable.contains(&Unavailable::NotInstalled)
    });
    let t0 = cpu_ticks();
    s2.settle(5000);
    let ticks = cpu_ticks() - t0;
    eprintln!("TIMING idle while not installed: {ticks} ticks in 5 s");
    assert!(ticks <= 2, "{ticks} ticks in 5 s while waiting");
}

#[test]
fn a_session_leaves_every_card_byte_identical_and_makes_only_read_calls() {
    let rig = Rig::start(&[]);
    // EDS caches the server's books on first open; take that out of the comparison.
    {
        let mut warm = Session::new(&rig);
        warm.all_loaded(&[LOCAL, DAV, RO]);
        warm.handle.refresh();
        warm.settle(1500);
    }
    let books = [LOCAL, DAV, RO];
    let before: Vec<String> = books.iter().map(|b| rig.dump(b)).collect();
    let server_before = rig.server_files();
    assert!(!server_before.is_empty());

    let mut monitor = Command::new("dbus-monitor")
        .args(["--address", &rig.bus(), "type='method_call'"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let calls = spawn_call_reader(&mut monitor);
    std::thread::sleep(Duration::from_millis(500));

    let mut s = Session::new(&rig);
    s.all_loaded(&books);
    s.handle.refresh();
    s.settle(2500);
    drop(s);
    std::thread::sleep(Duration::from_millis(300));
    monitor.kill().unwrap();
    monitor.wait().unwrap();

    let after: Vec<String> = books.iter().map(|b| rig.dump(b)).collect();
    assert_eq!(
        before, after,
        "EDS holds different cards after a view session"
    );
    assert!(before.iter().all(|d| !d.is_empty()));
    assert_eq!(
        rig.server_files(),
        server_before,
        "the server's files changed"
    );

    let calls = calls.lock().unwrap().clone();
    let us = calls
        .iter()
        .find(|c| c.member == "ListNames")
        .expect("our first call")
        .sender
        .clone();
    let ours: HashSet<String> = calls
        .iter()
        .filter(|c| c.sender == us)
        .map(|c| c.member.clone())
        .collect();
    let allowed: HashSet<String> = [
        "Hello",
        "AddMatch",
        "RemoveMatch",
        "ListNames",
        "ListActivatableNames",
        "GetNameOwner",
        "Get",
        "GetManagedObjects",
        "OpenAddressBook",
        "Open",
        "Close",
        "Refresh",
        "GetView",
        "SetFlags",
        "Start",
        "Stop",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let extra: Vec<&String> = ours.difference(&allowed).collect();
    assert!(
        extra.is_empty(),
        "calls outside the read-only list: {extra:?}"
    );
    for needed in [
        "OpenAddressBook",
        "Open",
        "GetView",
        "Start",
        "GetManagedObjects",
        "Refresh",
    ] {
        assert!(ours.contains(needed), "never called {needed}: {ours:?}");
    }
}

#[derive(Clone)]
struct SeenCall {
    sender: String,
    member: String,
}

fn spawn_call_reader(monitor: &mut Child) -> Arc<Mutex<Vec<SeenCall>>> {
    let out = monitor.stdout.take().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = calls.clone();
    std::thread::spawn(move || {
        let mut pending: Option<String> = None;
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if line.starts_with("method call") {
                pending = line
                    .split(" sender=")
                    .nth(1)
                    .and_then(|r| r.split(' ').next())
                    .map(str::to_string);
            }
            if let (Some(sender), Some(member)) = (&pending, line.split("member=").nth(1)) {
                sink.lock().unwrap().push(SeenCall {
                    sender: sender.clone(),
                    member: member.trim().to_string(),
                });
                pending = None;
            }
        }
    });
    calls
}

#[test]
fn photos_resolve_to_files_inside_edss_folders_only() {
    let rig = Rig::start(&[]);
    let mut s = Session::new(&rig);
    s.all_loaded(&[LOCAL]);
    let roots = rig.photo_roots();
    let link = |uid: &str| -> String {
        let c = &s.model.cards[LOCAL][uid];
        let unfolded = c.replace("\r\n ", "").replace("\n ", "");
        let line = unfolded
            .lines()
            .find(|l| l.starts_with("PHOTO"))
            .unwrap_or_else(|| panic!("no photo in {c}"))
            .to_string();
        line.split_once(':').unwrap().1.trim().to_string()
    };
    // EDS moved the inline picture into a file and sent a link to it.
    let inline = link("rig-photo-inline");
    assert!(inline.starts_with("file://"), "{inline}");
    let bytes = read_photo_in(&roots, &inline, 1 << 20).unwrap();
    assert_eq!(&bytes[..4], &[0x89, b'P', b'N', b'G']);
    assert_eq!(
        read_photo_in(&roots, &inline, 10),
        Err(PhotoError::TooLarge)
    );
    assert_eq!(
        read_photo_in(&roots, &link("rig-photo-web"), 1 << 20),
        Err(PhotoError::NotLocal)
    );
    assert_eq!(
        read_photo_in(&roots, &link("rig-photo-outside"), 1 << 20),
        Err(PhotoError::Outside)
    );
    assert!(!s.model.cards[LOCAL]["rig-photo-none"].contains("PHOTO"));
}

#[test]
fn five_thousand_cards_cold_warm_and_first_ever() {
    let rig = Rig::start(&["--local", "5000", "--dav", "5000"]);
    let cores = std::thread::available_parallelism().unwrap();
    let load = || {
        std::fs::read_to_string("/proc/loadavg")
            .unwrap()
            .split(' ')
            .take(3)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut rows = Vec::new();
    let mut run = |label: &str| {
        let load_before = load();
        let mut s = Session::new(&rig);
        let t_local = s.wait("the local book", 120, |m| m.first_loads.contains_key(LOCAL));
        assert_eq!(
            s.model.count(LOCAL),
            5004,
            "every local card is there when its load finishes"
        );
        let t_dav_first = s.wait("the 5,000 server cards", 180, |m| m.count(DAV) >= 5000);
        s.wait("first load of the server book", 60, |m| {
            m.first_loads.contains_key(DAV)
        });
        let (batches, biggest) = (s.model.batches, s.model.biggest_batch);
        let setup = s
            .logs
            .lines()
            .iter()
            .find_map(|l| l.split("setup_ms=").nth(1).map(str::to_string))
            .unwrap_or_default();
        rows.push(format!(
            "{label:<22} EDS answered after {setup:>5} ms  local first load {t_local:>9.3?}  server 5,000 cards {t_dav_first:>9.3?}  batches={batches} biggest={biggest}  load before: {load_before}  after: {}",
            load()
        ));
        s.logs.assert_clean();
    };
    // The server book's cache is empty the first time; EDS downloads it from Radicale.
    run("first ever (EDS up)");
    run("warm (EDS up)");
    rig.ctl(&["eds-stop"]);
    run("cold (EDS started)");
    eprintln!("TIMING cores={cores}");
    for r in &rows {
        eprintln!("TIMING {r}");
    }
}
