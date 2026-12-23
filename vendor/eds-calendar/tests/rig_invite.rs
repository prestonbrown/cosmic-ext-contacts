//! Invitations on the private EDS of `tools/test-eds.sh`: answers and guests on a local calendar, and what
//! EDS sends to a CalDAV server that does the scheduling (`tools/fake-caldav.py`). Nothing is mailed.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use common::{Rig, draft, nd, read, source};
use eds_calendar::ical::Reply;
use eds_calendar::invite::lines_of;
use eds_calendar::{CalendarRead, Client, Source};

const ME: &str = "river@example.test";

fn mine(e: &eds_calendar::Event) -> Reply {
    e.attendees
        .iter()
        .find(|p| p.email == ME)
        .expect("invited")
        .reply
}

#[test]
fn an_answer_changes_only_the_users_own_line_and_the_alert_stays() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    c.answer_event(&work, "review", ME, Reply::Accepted)
        .unwrap();
    let e = read(&c, &list, "Work", (3, 11), (3, 12)).remove(1);
    assert_eq!(e.uid, "review");
    assert_eq!(mine(&e), Reply::Accepted);
    let lena = e
        .attendees
        .iter()
        .find(|p| p.email.starts_with("lena"))
        .unwrap();
    assert_eq!(lena.reply, Reply::Tentative);
    assert_eq!(e.alarms, [chrono::Duration::minutes(15)]);
    assert_eq!(
        c.answer_event(&work, "review", "nobody@example.test", Reply::Accepted)
            .unwrap_err()
            .0,
        "not-invited"
    );
}

#[test]
fn guests_are_set_on_a_new_event_and_changed_later() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let d = draft("Lunch", nd(2027, 3, 12, 12, 0), nd(2027, 3, 12, 13, 0));
    let uid = c
        .create_invited_event(&work, &d, ME, &["lena@example.test".into()])
        .unwrap();
    let lunch = || {
        read(&c, &list, "Work", (3, 12), (3, 13))
            .into_iter()
            .find(|e| e.uid == uid)
            .unwrap()
    };
    assert_eq!(lunch().organizer.unwrap().email, ME);
    let people = |e: &eds_calendar::Event| {
        let mut v: Vec<String> = e.attendees.iter().map(|p| p.email.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(people(&lunch()), ["lena@example.test", ME]);
    c.set_guests(&work, &uid, ME, &["priya@example.test".into()])
        .unwrap();
    assert_eq!(people(&lunch()), ["priya@example.test", ME]);
    assert_eq!(
        c.set_guests(&work, &uid, ME, &["x@y\r\nSUMMARY:z".into()])
            .unwrap_err()
            .0,
        "bad-address"
    );
}

#[test]
fn a_calendar_says_whether_it_holds_any_event() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    assert!(c.has_events(&source(&list, "Work")).unwrap());
    let dentist = read(&c, &list, "Personal", (3, 9), (3, 10)).remove(0);
    let personal = source(&list, "Personal");
    c.remove_event(&personal, &dentist, eds_calendar::Scope::This)
        .unwrap();
    assert!(!c.has_events(&personal).unwrap());
}

#[test]
fn a_local_calendar_sends_nothing() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let r = calendar(&c, &source(&list, "Work"));
    assert!(!r.sends_invitations);
    assert_eq!(r.address, "");
}

fn calendar(c: &Client, s: &Source) -> CalendarRead {
    c.read_calendar(
        s,
        chrono_tz::America::New_York,
        common::utc(2027, 3, 1),
        common::utc(2027, 4, 1),
    )
    .unwrap()
}

/// The CalDAV server with its one invitation, and the rig's source for it.
struct Server {
    dir: PathBuf,
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "no {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn serve(rig: &Rig) -> (Server, Client, Source) {
    let dir = rig.dir.join("caldav");
    std::fs::create_dir_all(&dir).unwrap();
    let invitation = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VEVENT\r\nUID:offsite\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Offsite\r\nDTSTART:20270315T150000Z\r\nDTEND:20270315T160000Z\r\n\
ORGANIZER;CN=Tomas Reyes:mailto:tomas@example.test\r\n\
ATTENDEE;CN=Tomas Reyes;PARTSTAT=ACCEPTED:mailto:tomas@example.test\r\n\
ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:river@example.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    std::fs::write(dir.join("offsite.ics"), invitation).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/fake-caldav.py");
    let child = Command::new(script).arg(&dir).spawn().unwrap();
    let server = Server {
        dir: dir.clone(),
        child,
    };
    let port = wait("port", || std::fs::read_to_string(dir.join("port")).ok());
    std::fs::write(
        rig.dir.join("config/evolution/sources/rig-dav.source"),
        format!(
            "[Data Source]\nDisplayName=Server\nEnabled=true\n\n[Calendar]\nBackendName=caldav\n\n\
[WebDAV Backend]\nResourcePath=/cal/\nCalendarAutoSchedule=true\nEmailAddress={ME}\n\n\
[Authentication]\nHost=127.0.0.1\nPort={port}\nMethod=none\n\n[Security]\nMethod=none\n\n\
[Offline]\nStaySynchronized=true\n"
        ),
    )
    .unwrap();
    let c = rig.client();
    let s = wait("source", || {
        c.sources()
            .unwrap()
            .into_iter()
            .find(|s| s.name == "Server")
    });
    (server, c, s)
}

fn puts(server: &Server) -> Vec<String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(server.dir.join("puts"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    names.sort();
    names
        .iter()
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect()
}

#[test]
fn the_answer_reaches_a_scheduling_server_as_a_put_it_replies_from() {
    let rig = Rig::start();
    let (server, c, s) = serve(&rig);
    let r = wait("event", || {
        let r = calendar(&c, &s);
        (!r.events.is_empty() && r.sends_invitations).then_some(r)
    });
    assert_eq!(r.address, ME);
    c.answer_event(&s, "offsite", ME, Reply::Accepted).unwrap();
    let sent = wait("put", || puts(&server).into_iter().next());
    let lines = lines_of(&sent);
    assert!(
        lines.contains(&format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}")),
        "{sent}"
    );
    // SCHEDULE-AGENT=CLIENT would tell the server to send nothing.
    assert!(!sent.contains("SCHEDULE-AGENT"), "{sent}");
}

#[test]
fn a_new_event_with_guests_reaches_the_server_as_one_it_invites_from() {
    let rig = Rig::start();
    let (server, c, s) = serve(&rig);
    wait("event", || {
        (!calendar(&c, &s).events.is_empty()).then_some(())
    });
    let d = draft("Lunch", nd(2027, 3, 12, 12, 0), nd(2027, 3, 12, 13, 0));
    c.create_invited_event(&s, &d, ME, &["lena@example.test".into()])
        .unwrap();
    let sent = wait("put", || puts(&server).into_iter().next());
    let lines = lines_of(&sent);
    assert!(lines.contains(&format!("ORGANIZER:mailto:{ME}")), "{sent}");
    assert!(
        lines
            .iter()
            .any(|l| l.ends_with("mailto:lena@example.test")),
        "{sent}"
    );
    assert!(!sent.contains("SCHEDULE-AGENT"), "{sent}");
}
