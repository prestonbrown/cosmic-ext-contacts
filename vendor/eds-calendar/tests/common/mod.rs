//! The private EDS every rig test starts (`tools/test-eds.sh`).
#![allow(dead_code)]

pub mod edits;
pub mod gym;

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use chrono::{NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::America::New_York;
pub use eds_calendar::rig::Rig;
use eds_calendar::{Client, Draft, Repeat, Source};

/// The user's address on the CalDAV server.
pub const ME: &str = "river@example.test";

pub fn source(list: &[Source], name: &str) -> Source {
    list.iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no source named {name}"))
        .clone()
}

pub fn utc(y: i32, m: u32, d: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
}

pub fn nd(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, min, 0)
        .unwrap()
}

pub fn draft(summary: &str, start: NaiveDateTime, end: NaiveDateTime) -> Draft {
    Draft {
        summary: summary.into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start,
        end,
        zone: New_York,
        repeat: Repeat::Never,
        alarms: None,
    }
}

/// The events of `name` from `from` to `to` (UTC midnights), sorted by start.
pub fn read(
    c: &Client,
    list: &[Source],
    name: &str,
    from: (u32, u32),
    to: (u32, u32),
) -> Vec<eds_calendar::Event> {
    let mut v = c
        .read_calendar(
            &source(list, name),
            New_York,
            utc(2027, from.0, from.1),
            utc(2027, to.0, to.1),
        )
        .unwrap()
        .events;
    v.sort_by_key(|e| (e.start_utc(), e.summary.clone()));
    v
}

pub fn starts(events: &[eds_calendar::Event], summary: &str) -> Vec<NaiveDateTime> {
    events
        .iter()
        .filter(|e| e.summary == summary)
        .map(|e| e.start)
        .collect()
}

/// The CalDAV server with its one invitation, and the rig's source for it.
pub struct Server {
    pub dir: PathBuf,
    child: Child,
}

impl Server {
    /// Starts it again where it listened, after it has ended.
    pub fn again(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let port = std::fs::read_to_string(self.dir.join("port")).unwrap();
        std::fs::remove_file(self.dir.join("port")).unwrap();
        self.child = Command::new(caldav_script())
            .args(["--port", port.trim()])
            .arg(&self.dir)
            .spawn()
            .unwrap();
        wait("port", || {
            std::fs::read_to_string(self.dir.join("port")).ok()
        });
    }
}

fn caldav_script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/fake-caldav.py")
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "no {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// A `tools/fake-caldav.py` holding `object` as `name.ics`, started with `options`.
pub fn caldav(rig: &Rig, name: &str, object: &str, options: &[&str]) -> (Server, String) {
    let dir = rig.dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{name}.ics")), object).unwrap();
    let child = Command::new(caldav_script())
        .args(options)
        .arg(&dir)
        .spawn()
        .unwrap();
    let server = Server {
        dir: dir.clone(),
        child,
    };
    let port = wait("port", || std::fs::read_to_string(dir.join("port")).ok());
    (server, port)
}

/// Adds the rig's source `uid` for the server on `port`: `section` is `Calendar` or `Task List`, `webdav` more
/// lines for its WebDAV section. Returns it once the registry lists it.
pub fn dav_source(
    rig: &Rig,
    uid: &str,
    name: &str,
    section: &str,
    port: &str,
    webdav: &str,
) -> (Client, Source) {
    std::fs::write(
        rig.dir
            .join(format!("config/evolution/sources/{uid}.source")),
        format!(
            "[Data Source]\nDisplayName={name}\nEnabled=true\n\n[{section}]\nBackendName=caldav\n\n\
[WebDAV Backend]\nResourcePath=/cal/\n{webdav}\n\
[Authentication]\nHost=127.0.0.1\nPort={port}\nMethod=none\n\n[Security]\nMethod=none\n\n\
[Offline]\nStaySynchronized=true\n"
        ),
    )
    .unwrap();
    let c = rig.client();
    let s = wait("source", || {
        c.sources().unwrap().into_iter().find(|s| s.name == name)
    });
    (c, s)
}

pub fn serve(rig: &Rig) -> (Server, Client, Source) {
    let invitation = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VEVENT\r\nUID:offsite\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Offsite\r\nDTSTART:20270315T150000Z\r\nDTEND:20270315T160000Z\r\n\
ORGANIZER;CN=Tomas Reyes:mailto:tomas@example.test\r\n\
ATTENDEE;CN=Tomas Reyes;PARTSTAT=ACCEPTED:mailto:tomas@example.test\r\n\
ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:river@example.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    let (server, port) = caldav(rig, "offsite", invitation, &[]);
    let webdav = format!("CalendarAutoSchedule=true\nEmailAddress={ME}\n");
    let (c, s) = dav_source(rig, "rig-dav", "Server", "Calendar", &port, &webdav);
    (server, c, s)
}
