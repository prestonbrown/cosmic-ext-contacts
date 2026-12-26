//! Edits that reach the worker while it still looks for an earlier save of the same event, on the private EDS of
//! `tools/test-eds.sh`. Such an edit is made on the event as it is shown, so when the save is taken back or never
//! shows up, the edit has nothing to stand on: it is not written, and fails as well. Run with
//! `tools/test-eds.sh test`.

mod common;

use std::time::{Duration, Instant};

use common::draft;
use common::gym::{Place, gym, plain, remote};
use eds_calendar::{Config, Event, Handle, Op, Repeat, Reply, Request, Scope, start};

#[derive(Clone, Copy, Debug)]
enum Second {
    TitleOfADay,
    DeleteADay,
    FollowingHour,
    DeleteAll,
}
use Second::{DeleteADay, DeleteAll, FollowingHour, TitleOfADay};

const SECONDS: [Second; 4] = [TitleOfADay, DeleteADay, FollowingHour, DeleteAll];

fn worker(at: &Place) -> Handle {
    start(Config {
        bus_address: Some(at.rig.bus.clone()),
        ..Config::default()
    })
}

fn send(worker: &Handle, id: u64, op: Op) {
    let op = Box::new(op);
    worker.send(Request::Write { id, op });
}

fn reply<T>(worker: &Handle, f: impl Fn(Reply) -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(40);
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

/// The next answer to a write: its id and the error.
fn answer(worker: &Handle) -> (u64, Result<(), String>) {
    reply(worker, |r| match r {
        Reply::Written { id, result, .. } => Some((id, result.map_err(|e| e.0))),
        _ => None,
    })
}

/// The occurrence of `uid` on `day` as a window shows it.
fn shown(at: &Place, worker: &Handle, uid: &str, day: u32) -> Event {
    worker.send(Request::Events {
        seq: 1,
        from: common::utc(2027, 3, 1),
        to: common::utc(2027, 4, 1),
        zone: chrono_tz::America::New_York,
        sources: vec![at.source.clone()],
    });
    let all = reply(worker, |r| match r {
        Reply::Events(r) => Some(r.calendars[0].1.as_ref().unwrap().events.clone()),
        _ => None,
    });
    let day = format!("{day:02}");
    all.into_iter()
        .find(|e| e.uid == uid && e.start.format("%d").to_string() == day)
        .unwrap()
}

fn modify(at: &Place, e: Event, scope: Scope, hours: i64, title: &str) -> Op {
    let start = e.start + chrono::Duration::hours(hours);
    let mut draft = draft(title, start, start + e.duration);
    draft.location = e.location.clone();
    draft.repeat = Repeat::Unchanged;
    Op::Modify {
        source: at.source.clone(),
        occurrence: Box::new(e),
        scope,
        draft,
    }
}

fn hour_later(at: &Place) -> Op {
    modify(at, at.on("gym", 8), Scope::All, 1, "Gym")
}

/// `second`, made from what the window shows.
fn second(at: &Place, worker: &Handle, second: Second) -> Op {
    let day = shown(at, worker, "gym", 10);
    assert_eq!(
        day.start.format("%H").to_string(),
        "10",
        "the save is shown"
    );
    let remove = |scope| Op::Remove {
        source: at.source.clone(),
        occurrence: Box::new(day.clone()),
        scope,
    };
    match second {
        TitleOfADay => modify(at, day, Scope::This, 0, "One"),
        DeleteADay => remove(Scope::This),
        FollowingHour => modify(at, day, Scope::Following, 1, "Gym"),
        DeleteAll => remove(Scope::All),
    }
}

/// The server leaves the changed day Twelve out, and its reads show that only after a while.
#[test]
fn an_edit_made_before_the_save_was_taken_back_is_not_written() {
    for edit in SECONDS {
        let at = remote();
        let worker = worker(&at);
        at.add("gym", "");
        at.control("lag", Some("2"));
        at.control("forget", Some("SUMMARY:Twelve"));
        send(&worker, 1, hour_later(&at));
        assert_eq!(answer(&worker), (1, Ok(())), "{edit:?}");
        at.control("forget", None);
        at.control("lag", None);
        send(&worker, 2, second(&at, &worker, edit));
        let not_kept = || Err("not-kept".to_string());
        assert_eq!(answer(&worker), (1, not_kept()), "{edit:?}");
        assert_eq!(answer(&worker), (2, not_kept()), "{edit:?}");
        assert_eq!(at.held("gym"), plain(&gym("gym", "")), "{edit:?}");
        // The next edit is made on what is there.
        send(&worker, 3, hour_later(&at));
        assert_eq!(answer(&worker), (3, Ok(())), "{edit:?}");
    }
}

/// The server answers every read with the event from before the save, for longer than anyone looks.
#[test]
fn an_edit_of_an_event_that_stays_as_it_was_is_not_written() {
    for edit in SECONDS {
        let at = remote();
        let worker = worker(&at);
        at.add("gym", "");
        at.control("lag", Some("60 first"));
        send(&worker, 1, hour_later(&at));
        assert_eq!(answer(&worker), (1, Ok(())), "{edit:?}");
        let puts = at.puts().len();
        send(&worker, 2, second(&at, &worker, edit));
        let not_kept = || Err("not-kept".to_string());
        assert_eq!(answer(&worker), (1, not_kept()), "{edit:?}");
        assert_eq!(answer(&worker), (2, not_kept()), "{edit:?}");
        assert_eq!(at.puts().len(), puts, "{edit:?}");
        assert!(!at.held("gym").is_empty(), "{edit:?}");
    }
}

/// The edit was sent while the save was still being written.
#[test]
fn an_edit_behind_a_save_that_failed_is_not_written() {
    let at = remote();
    let worker = worker(&at);
    at.add("gym", "");
    let title = modify(&at, at.on("gym", 10), Scope::This, 0, "One");
    let first = hour_later(&at);
    at.control("allow", Some("3"));
    let puts = at.puts().len();
    send(&worker, 1, first);
    send(&worker, 2, title);
    let (id, result) = answer(&worker);
    assert!(id == 1 && result.is_err(), "{result:?}");
    at.control("allow", None);
    assert_eq!(answer(&worker), (2, Err("not-kept".into())));
    assert_eq!(at.puts().len(), puts + 3);
}

#[test]
fn edits_wait_for_a_save_that_shows_up_late_and_keep_their_order() {
    let at = remote();
    let worker = worker(&at);
    at.add("gym", "");
    at.control("lag", Some("2 unnamed"));
    send(&worker, 1, hour_later(&at));
    assert_eq!(answer(&worker), (1, Ok(())));
    at.control("lag", None);
    let day = shown(&at, &worker, "gym", 10);
    send(&worker, 2, modify(&at, day.clone(), Scope::This, 0, "One"));
    send(&worker, 3, modify(&at, day, Scope::This, 0, "Two"));
    assert_eq!(answer(&worker), (2, Ok(())));
    assert_eq!(answer(&worker), (3, Ok(())));
    let held = at.held("gym").join("\n");
    assert!(held.contains("SUMMARY:Two") && !held.contains("SUMMARY:One"));
    assert_eq!(held.matches("20270310T").count(), 3, "{held}");
}

#[test]
fn other_events_and_reads_do_not_wait() {
    let at = remote();
    let worker = worker(&at);
    at.add("gym", "");
    at.add("swim", "");
    at.control("lag", Some("60 first"));
    send(&worker, 1, hour_later(&at));
    assert_eq!(answer(&worker), (1, Ok(())));
    let asked = Instant::now();
    send(&worker, 2, second(&at, &worker, TitleOfADay));
    let swim = shown(&at, &worker, "swim", 10);
    let read = asked.elapsed();
    assert!(read < Duration::from_secs(1), "read after {read:?}");
    let remove = Op::Remove {
        source: at.source.clone(),
        occurrence: Box::new(swim),
        scope: Scope::All,
    };
    send(&worker, 3, remove);
    assert_eq!(answer(&worker), (3, Ok(())));
    let written = asked.elapsed();
    assert!(
        written < Duration::from_secs(3),
        "written after {written:?}"
    );
}

/// What another device wrote tells at once how the save ended.
#[test]
fn an_edit_ends_the_wait_when_another_device_has_changed_the_event() {
    let at = remote();
    let worker = worker(&at);
    at.add("gym", "");
    let before = at.puts().len();
    send(&worker, 1, hour_later(&at));
    assert_eq!(answer(&worker), (1, Ok(())));
    let writes = at.puts().len() - before;
    at.remove("gym");
    at.add("gym", "");
    let moved = format!("{writes}|20270312T160000=>20270312T163000");
    at.control("after", Some(&moved));
    send(&worker, 2, hour_later(&at));
    assert_eq!(answer(&worker), (2, Ok(())));
    let asked = Instant::now();
    send(&worker, 3, second(&at, &worker, TitleOfADay));
    assert_eq!(answer(&worker), (2, Err("changed-there".into())));
    assert_eq!(answer(&worker), (3, Ok(())));
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(3), "written after {took:?}");
    let held = at.held("gym").join("\n");
    assert!(held.contains("T163000") && held.contains("SUMMARY:One"));
}
