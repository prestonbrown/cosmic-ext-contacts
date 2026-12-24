//! The worker against a server that answers slowly, on the private EDS of `tools/test-eds.sh`: what is on this
//! computer is answered without waiting for the server.

mod common;

use std::time::{Duration, Instant};

use common::{Rig, caldav, dav_source, source, utc};
use eds_calendar::{Config, Handle, Kind, Reply, Request, Source, start};

const EVENT: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VEVENT\r\nUID:far\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Far\r\nDTSTART:20270315T150000Z\r\nDTEND:20270315T160000Z\r\n\
END:VEVENT\r\nEND:VCALENDAR\r\n";
const TASK: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VTODO\r\nUID:far\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Far\r\nSTATUS:NEEDS-ACTION\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

/// What a reply answers, as `events:uid,uid` or `tasks:uid,uid`; None for anything else.
fn answered(r: &Reply) -> Option<String> {
    let join = |v: Vec<&str>| v.join(",");
    match r {
        Reply::Events(e) => {
            assert!(e.calendars.iter().all(|(_, r)| r.is_ok()), "{e:?}");
            Some(format!(
                "events:{}",
                join(e.calendars.iter().map(|(u, _)| u.as_str()).collect())
            ))
        }
        Reply::Tasks(t) => {
            assert!(t.iter().all(|(_, r)| r.is_ok()), "{t:?}");
            Some(format!(
                "tasks:{}",
                join(t.iter().map(|(u, _)| u.as_str()).collect())
            ))
        }
        _ => None,
    }
}

/// The next `n` answers to reads, in the order they came.
fn answers(handle: &Handle, n: usize) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(60);
    let mut out = Vec::new();
    while out.len() < n {
        match handle.replies().try_recv() {
            Ok(r) => out.extend(answered(&r)),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
        assert!(Instant::now() < end, "only {out:?}");
    }
    out
}

fn ask(handle: &Handle, sources: &[Source]) {
    let of = |kind| -> Vec<Source> { sources.iter().filter(|s| s.kind == kind).cloned().collect() };
    handle.send(Request::Tasks(of(Kind::TaskList)));
    handle.send(Request::Events {
        seq: 1,
        from: utc(2027, 3, 1),
        to: utc(2027, 4, 1),
        zone: chrono_tz::America::New_York,
        sources: of(Kind::Calendar),
    });
}

fn worker(rig: &Rig, answer_each: bool) -> Handle {
    start(Config {
        bus_address: Some(rig.bus.clone()),
        answer_each,
        ..Config::default()
    })
}

#[test]
fn each_calendar_and_list_is_answered_when_it_is_read_and_not_when_the_slowest_is() {
    let rig = Rig::start();
    let (_calendar, port) = caldav(&rig, "cal", EVENT, &["--delay", "1.5"]);
    let (c, _) = dav_source(&rig, "rig-slow", "Slow", "Calendar", &port, "");
    let (_tasks, port) = caldav(&rig, "todo", TASK, &["--delay", "1.5", "--tasks"]);
    dav_source(&rig, "rig-slow-list", "Slow list", "Task List", &port, "");
    let all = c.sources().unwrap();
    let asked = [
        source(&all, "Slow"),
        source(&all, "Work"),
        source(&all, "Slow list"),
        source(&all, "Chores"),
    ];
    let handle = worker(&rig, true);
    ask(&handle, &asked);
    let got = answers(&handle, 4);
    let mut first = got[..2].to_vec();
    first.sort();
    assert_eq!(first, ["events:rig-work", "tasks:rig-chores"], "{got:?}");
    let mut last = got[2..].to_vec();
    last.sort();
    assert_eq!(last, ["events:rig-slow", "tasks:rig-slow-list"], "{got:?}");
}

#[test]
fn a_slow_task_list_does_not_hold_up_events_answered_together() {
    let rig = Rig::start();
    let (_tasks, port) = caldav(&rig, "todo", TASK, &["--delay", "1.5", "--tasks"]);
    let (c, _) = dav_source(&rig, "rig-slow-list", "Slow list", "Task List", &port, "");
    let all = c.sources().unwrap();
    let asked = [
        source(&all, "Slow list"),
        source(&all, "Work"),
        source(&all, "Family"),
    ];
    let handle = worker(&rig, false);
    ask(&handle, &asked);
    assert_eq!(
        answers(&handle, 2),
        ["events:rig-work,rig-family", "tasks:rig-slow-list"]
    );
}
