//! Edits of the event `gym` sent to the worker, as a window sends them.
#![allow(dead_code)]

use std::time::{Duration, Instant};

use eds_calendar::{Config, Event, Handle, Op, Repeat, Reply, Request, Saved, Scope, start};

use super::gym::{Place, gym, plain};
use super::{draft, utc};

pub const SINGLE: &str = "BEGIN:VEVENT\r\nUID:gym\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Gym\r\nLOCATION:Hall\r\n\
DTSTART;TZID=America/New_York:20270308T090000\r\nDTEND;TZID=America/New_York:20270308T100000\r\nEND:VEVENT\r\n";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Single,
    Series,
    WithDays,
}

pub const KINDS: [Kind; 3] = [Kind::Single, Kind::Series, Kind::WithDays];

pub fn stored(kind: Kind) -> Vec<String> {
    match kind {
        Kind::Single => vec![SINGLE.to_string()],
        Kind::Series => gym("gym", "")[..1].to_vec(),
        Kind::WithDays => gym("gym", ""),
    }
}

/// What a server holds of `kind` `hours` later (at most 5) with the title of all that had the first one.
pub fn title_and_hour(kind: Kind, title: &str, hours: u32) -> Vec<String> {
    let later = |t: &String| {
        // Highest first, so that no time is moved twice.
        let mut t = t.replace("SUMMARY:Gym", &format!("SUMMARY:{title}"));
        t = t.replace("T130000Z", &format!("T{:02}0000Z", 13 + hours));
        for hour in [16, 15, 10, 9] {
            let (from, to) = (
                format!("T{hour:02}0000\r"),
                format!("T{:02}0000\r", hour + hours),
            );
            t = t.replace(&from, &to);
        }
        t
    };
    plain(&stored(kind).iter().map(later).collect::<Vec<_>>())
}

pub fn put(at: &Place, components: Vec<String>) {
    let saved = Saved {
        components,
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

pub fn worker(at: &Place) -> Handle {
    start(Config {
        bus_address: Some(at.rig.bus.clone()),
        ..Config::default()
    })
}

pub fn send(worker: &Handle, id: u64, op: Op) {
    let op = Box::new(op);
    worker.send(Request::Write { id, op });
}

fn reply<T>(worker: &Handle, f: impl Fn(Reply) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < end, "no reply");
        match worker.replies().try_recv() {
            Ok(r) => {
                if let Some(found) = f(r) {
                    return found;
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

pub struct Answer {
    pub id: u64,
    pub result: Result<(), String>,
    pub saved: Option<Box<Saved>>,
}

pub fn saved_as(result: &Result<(), String>) -> &str {
    result.as_ref().map_or_else(String::as_str, |()| "ok")
}

/// The next answer to a write.
pub fn answer(worker: &Handle) -> Answer {
    reply(worker, |r| match r {
        Reply::Written { id, result, saved } => Some(Answer {
            id,
            result: result.map_err(|e| e.0),
            saved,
        }),
        _ => None,
    })
}

/// The answers to writes that come within `time`, as `id: result`.
pub fn answers_within(worker: &Handle, time: Duration) -> Vec<String> {
    let end = Instant::now() + time;
    let mut all = Vec::new();
    while Instant::now() < end {
        match worker.replies().try_recv() {
            Ok(Reply::Written { id, result, .. }) => {
                let result = result.map_err(|e| e.0);
                all.push(format!("{id}: {}", saved_as(&result)));
            }
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    all
}

/// The first day of `gym` as a window shows it.
pub fn shown(at: &Place, worker: &Handle) -> Event {
    worker.send(Request::Events {
        seq: 1,
        from: utc(2027, 3, 1),
        to: utc(2027, 4, 1),
        zone: chrono_tz::America::New_York,
        sources: vec![at.source.clone()],
    });
    let all = reply(worker, |r| match r {
        Reply::Events(r) => Some(r.calendars[0].1.as_ref().unwrap().events.clone()),
        _ => None,
    });
    let mut own: Vec<Event> = all.into_iter().filter(|e| e.uid == "gym").collect();
    own.sort_by_key(|e| e.start);
    own.remove(0)
}

/// The edit of all of the event of `e`: `hours` later, with `title` and `notes` as given.
pub fn edit(at: &Place, e: &Event, hours: i64, title: &str, notes: &str) -> Op {
    let start = e.start + chrono::Duration::hours(hours);
    let mut draft = draft(title, start, start + e.duration);
    draft.location = e.location.clone();
    draft.description = notes.into();
    draft.repeat = match e.repeats {
        true => Repeat::Unchanged,
        false => Repeat::Never,
    };
    Op::Modify {
        source: at.source.clone(),
        occurrence: Box::new(e.clone()),
        scope: if e.repeats { Scope::All } else { Scope::This },
        draft,
    }
}
