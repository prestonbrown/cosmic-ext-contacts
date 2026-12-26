//! Changes that stop half way, and what the next one of the same event makes of them, on the private EDS of
//! `tools/test-eds.sh`. Run with `tools/test-eds.sh test`.

mod common;

use std::time::{Duration, Instant};

use common::draft;
use common::gym::{Place, gym, plain, remote};
use eds_calendar::{Config, Handle, Op, Repeat, Reply, Request, Saved, Scope, start};

const TRIP: [&str; 3] = [
    "BEGIN:VEVENT\r\nUID:trip\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Trip\r\nDTSTART;VALUE=DATE:20270308\r\n\
DTEND;VALUE=DATE:20270309\r\nRRULE:FREQ=DAILY;UNTIL=20270319\r\nEND:VEVENT\r\n",
    "BEGIN:VEVENT\r\nUID:trip\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Eleven\r\n\
RECURRENCE-ID;VALUE=DATE:20270311\r\nDTSTART;VALUE=DATE:20270311\r\nDTEND;VALUE=DATE:20270313\r\nEND:VEVENT\r\n",
    "BEGIN:VEVENT\r\nUID:trip\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Sixteen\r\n\
RECURRENCE-ID;VALUE=DATE:20270316\r\nDTSTART;VALUE=DATE:20270316\r\nDTEND;VALUE=DATE:20270318\r\nEND:VEVENT\r\n",
];

fn put(at: &Place, components: &[String]) {
    let saved = Saved {
        components: components.to_vec(),
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

#[test]
fn an_all_day_series_that_gets_a_time_has_its_changed_days_after_every_write() {
    let at = remote();
    let trip = TRIP.map(String::from);
    let timed = || {
        let (from, to) = (common::utc(2027, 3, 1), common::utc(2027, 4, 1));
        let zone = chrono_tz::America::New_York;
        let read = at.client.read_calendar(&at.source, zone, from, to);
        let mut events = read.unwrap().events;
        events.retain(|e| e.uid == "trip");
        let e = events.into_iter().min_by_key(|e| e.start).unwrap();
        let midnight = e.start.date().and_hms_opt(0, 0, 0).unwrap();
        let mut d = draft("Trip", midnight, midnight + chrono::Duration::hours(1));
        d.repeat = Repeat::Unchanged;
        at.client
            .modify_event_saving(&at.source, &e, Scope::All, &d)
    };
    put(&at, &trip);
    let before = at.puts().len();
    let saved = timed().unwrap().unwrap();
    let puts = at.puts()[before..].to_vec();
    assert_eq!(puts.len(), 5);
    for (n, put) in puts.iter().enumerate() {
        for title in ["SUMMARY:Eleven", "SUMMARY:Sixteen"] {
            assert!(put.contains(title), "write {n} has no {title}");
        }
    }
    at.client.restore_event(&at.source, &saved).unwrap();
    assert_eq!(at.held("trip"), plain(&trip));
    for allowed in 1..puts.len() {
        at.control("allow", Some(&allowed.to_string()));
        let failed = timed().unwrap_err();
        at.control("allow", None);
        let kept = failed.kept.expect("something to put back");
        let done = at.client.restore_event(&at.source, &kept);
        assert_eq!(done, Ok(()), "after {allowed}");
        assert_eq!(at.held("trip"), plain(&trip), "after {allowed}");
    }
}

fn worker(at: &Place, limit: u64) -> Handle {
    start(Config {
        bus_address: Some(at.rig.bus.clone()),
        call_timeout: Duration::from_secs(limit),
        ..Config::default()
    })
}

type Answer = (Result<(), String>, Option<Box<Saved>>);

fn write(worker: &Handle, op: Op) -> Answer {
    worker.send(Request::Write {
        id: 7,
        op: Box::new(op),
    });
    let asked = Instant::now();
    loop {
        assert!(asked.elapsed().as_secs() < 60, "no reply");
        match worker.replies().try_recv() {
            Ok(Reply::Written { result, saved, .. }) => return (result.map_err(|e| e.0), saved),
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
}

/// The edit of `gym` to `hours` later, made from its occurrence on `day`.
fn edit(at: &Place, day: u32, scope: Scope, hours: i64) -> Op {
    let e = at.on("gym", day);
    let start = e.start + chrono::Duration::hours(hours);
    let mut d = draft(&e.summary, start, start + e.duration);
    d.location = e.location.clone();
    d.repeat = Repeat::Unchanged;
    Op::Modify {
        source: at.source.clone(),
        occurrence: Box::new(e),
        scope,
        draft: d,
    }
}

/// Leaves `gym` half an hour later: the server takes two writes and is away until the tries end.
fn half(at: &Place, worker: &Handle) -> Box<Saved> {
    let op = edit(at, 8, Scope::All, 1);
    at.control("allow", Some("2"));
    let (result, saved) = write(worker, op);
    at.control("allow", None);
    assert!(result.is_err());
    let held = at.held("gym").join("");
    assert!(held.contains("RDATE"), "{held}");
    saved.expect("something to put back")
}

#[test]
fn the_next_change_leaves_nothing_of_a_half_one() {
    let at = remote();
    let worker = worker(&at, 20);
    // One plain day two hours later, one plain day deleted, and the whole event.
    for next in 0..3 {
        put(&at, &gym("gym", ""));
        let clean = |at: &Place| match next {
            0 => edit(at, 15, Scope::This, 2),
            1 => Op::Remove {
                source: at.source.clone(),
                occurrence: Box::new(at.on("gym", 15)),
                scope: Scope::This,
            },
            _ => Op::Remove {
                source: at.source.clone(),
                occurrence: Box::new(at.on("gym", 15)),
                scope: Scope::All,
            },
        };
        assert_eq!(write(&worker, clean(&at)).0, Ok(()));
        let wanted = at.held("gym");
        assert_eq!(wanted.is_empty(), next == 2);
        if next < 2 {
            at.remove("gym");
        }
        put(&at, &gym("gym", ""));
        let kept = half(&at, &worker);
        let op = clean(&at);
        assert!(!kept.is_half_way(op.day()));
        assert_eq!(write(&worker, op).0, Ok(()));
        assert_eq!(at.held("gym"), wanted, "change {next}");
        if !wanted.is_empty() {
            at.remove("gym");
        }
    }
}

#[test]
fn a_change_of_a_half_way_day_keeps_what_was_kept() {
    let at = remote();
    let worker = worker(&at, 20);
    put(&at, &gym("gym", ""));
    let kept = half(&at, &worker);
    let ours = kept.unfinished.as_ref().unwrap().made.clone();
    let made = at.stored("gym").len();
    let events = kept.events();
    let mut day = events.into_iter().find(|e| e.recurrence_id.is_some());
    let day = day.as_mut().unwrap();
    // A day of the half change, by the place it was given.
    day.recurrence_id = day.recurrence_id.map(|at| at + chrono::Duration::hours(1));
    assert!(kept.is_half_way(Some(day)), "{ours:?}, {made}");
    let plain_day = at.on("gym", 15);
    assert!(!kept.is_half_way(Some(&plain_day)));
    assert!(!kept.is_half_way(None));
    // While the server is away the next change is not begun, and there is still something to restore.
    let op = edit(&at, 15, Scope::This, 2);
    at.control("allow", Some("0"));
    let (result, again) = write(&worker, op);
    at.control("allow", None);
    assert!(result.is_err());
    let restore = Op::Restore {
        source: at.source.clone(),
        saved: *again.expect("something to put back"),
    };
    assert_eq!(write(&worker, restore).0, Ok(()));
    assert_eq!(at.held("gym"), plain(&gym("gym", "")));
}

#[test]
fn a_server_that_asks_for_a_password_after_the_save_holds_it_up_once() {
    let at = remote();
    let worker = worker(&at, 4);
    put(&at, &gym("gym", ""));
    let op = edit(&at, 8, Scope::All, 1);
    at.control("noget", Some("401"));
    let asked = Instant::now();
    let (result, _) = write(&worker, op);
    let took = asked.elapsed().as_secs_f64();
    at.control("noget", None);
    assert_eq!(result, Ok(()));
    assert!(took < 6.0, "answered after {took} s");
}
