//! Servers and other devices around a save, on the private EDS of `tools/test-eds.sh`: a change from elsewhere right
//! after or during a save, a server whose reads are behind its writes, and one that stores titles its own way.
//! Run with `tools/test-eds.sh test`.

mod common;

use chrono::Duration;
use common::draft;
use common::gym::{Place, gym, plain, remote};
use eds_calendar::{Config, Failed, Handle, Op, Repeat, Reply, Request, Saved, Scope, start};

const SINGLE: &str = "BEGIN:VEVENT\r\nUID:gym\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Gym\r\nLOCATION:Hall\r\n\
DTSTART;TZID=America/New_York:20270308T090000\r\nDTEND;TZID=America/New_York:20270308T100000\r\nEND:VEVENT\r\n";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Single,
    Series,
    WithDays,
}
use Kind::{Series, Single, WithDays};

fn stored(kind: Kind) -> Vec<String> {
    match kind {
        Single => vec![SINGLE.to_string()],
        Series => gym("gym", "")[..1].to_vec(),
        WithDays => gym("gym", ""),
    }
}

/// `stored` an hour later. The rule's end is given in UTC.
fn later(kind: Kind) -> Vec<String> {
    let hour = |t: &String| {
        t.replace("T100000", "T110000")
            .replace("T090000", "T100000")
            .replace("T160000", "T170000")
            .replace("T150000", "T160000")
            .replace("T130000Z", "T140000Z")
    };
    stored(kind).iter().map(hour).collect()
}

fn put(at: &Place, components: Vec<String>) {
    let saved = Saved {
        components,
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

/// The edit of the whole event to `hours` later.
fn edit(at: &Place, hours: i64) -> Op {
    let e = at.on("gym", 8);
    let start = e.start + Duration::hours(hours);
    let mut draft = draft(&e.summary, start, start + e.duration);
    draft.location = e.location.clone();
    draft.repeat = Repeat::Unchanged;
    Op::Modify {
        source: at.source.clone(),
        occurrence: Box::new(e),
        scope: Scope::All,
        draft,
    }
}

fn send(worker: &Handle, id: u64, op: Op) {
    let op = Box::new(op);
    worker.send(Request::Write { id, op });
}

/// The next reply that `f` takes, and after how many seconds it came.
fn reply<T>(worker: &Handle, f: impl Fn(Reply) -> Option<T>) -> (T, f64) {
    let asked = std::time::Instant::now();
    loop {
        assert!(asked.elapsed().as_secs() < 30, "no reply");
        match worker.replies().try_recv() {
            Ok(r) => {
                if let Some(found) = f(r) {
                    return (found, asked.elapsed().as_secs_f64());
                }
            }
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
}

type Answer = (u64, Result<(), String>, Option<Box<Saved>>);

fn answer(worker: &Handle) -> (Answer, f64) {
    reply(worker, |r| match r {
        Reply::Written { id, result, saved } => Some((id, result.map_err(|e| e.0), saved)),
        _ => None,
    })
}

/// The hours at which `gym` starts, as a window reads them.
fn hours(at: &Place, worker: &Handle) -> (Vec<String>, f64) {
    worker.send(Request::Events {
        seq: 1,
        from: common::utc(2027, 3, 8),
        to: common::utc(2027, 3, 13),
        zone: chrono_tz::America::New_York,
        sources: vec![at.source.clone()],
    });
    reply(worker, |r| {
        let Reply::Events(r) = r else { return None };
        let mut events = r.calendars[0].1.as_ref().unwrap().events.clone();
        events.sort_by_key(|e| e.start);
        let own = events.iter().filter(|e| e.uid == "gym");
        Some(own.map(|e| e.start.format("%d %H").to_string()).collect())
    })
}

/// Saves the whole event `hours` later, with another title when one is given.
fn save(at: &Place, hours: i64, title: Option<&str>) -> Result<Option<Saved>, Failed> {
    let e = at.on("gym", 8);
    let start = e.start + Duration::hours(hours);
    let mut d = draft(title.unwrap_or(&e.summary), start, start + e.duration);
    d.location = e.location.clone();
    d.repeat = match e.repeats {
        true => Repeat::Unchanged,
        false => Repeat::Never,
    };
    at.client
        .modify_event_saving(&at.source, &e, Scope::All, &d)
}

/// An Undo of `saved` leaves the event as it is. Without an ETag EDS has read the other device's change with its own
/// write, and there is no Undo.
fn no_undo(at: &Place, saved: Option<Saved>, what: &str) {
    assert_eq!(saved.is_some(), what.ends_with("true"), "{what}");
    let before = at.held("gym");
    if let Some(saved) = saved {
        let undone = at.client.restore_event_saving(&at.source, &saved);
        assert_eq!(code(undone), ("changed".into(), false), "{what}");
    }
    assert_eq!(at.held("gym"), before, "{what}");
}

/// Runs `f` for each kind of event on a server with and without ETags; `f` gets how many writes the save takes.
fn each(f: impl Fn(&Place, Kind, &str, usize)) {
    let at = remote();
    for etag in [true, false] {
        if !etag {
            at.control("noetag", Some(""));
        }
        for kind in [Single, Series, WithDays] {
            put(&at, stored(kind));
            let before = at.puts().len();
            let saved = save(&at, 1, None).unwrap().unwrap();
            let writes = at.puts().len() - before;
            at.client.restore_event(&at.source, &saved).unwrap();
            assert_eq!(at.held("gym"), plain(&stored(kind)));
            f(&at, kind, &format!("{kind:?}, ETag {etag}"), writes);
            at.remove("gym");
        }
    }
}

fn code(r: Result<(), Failed>) -> (String, bool) {
    let failed = r.expect_err("a failure");
    (failed.error.0, failed.kept.is_some())
}

#[test]
fn a_new_title_from_another_device_stays_and_the_save_stands() {
    each(|at, kind, what, writes| {
        at.control(
            "after",
            Some(&format!("{writes}|SUMMARY:Gym=>SUMMARY:Phone")),
        );
        let saved = save(at, 1, None).expect(what);
        let both: Vec<String> = later(kind)
            .iter()
            .map(|t| t.replace("SUMMARY:Gym", "SUMMARY:Phone"))
            .collect();
        assert_eq!(at.held("gym"), plain(&both), "{what}");
        no_undo(at, saved, what);
    });
}

#[test]
fn a_new_time_from_another_device_is_never_written_over() {
    each(|at, kind, what, writes| {
        // The first day of the event, or the changed 12th.
        let (old, new) = match kind {
            WithDays => ("20270312T160000", "20270312T163000"),
            _ => ("20270308T100000", "20270308T103000"),
        };
        at.control("after", Some(&format!("{writes}|{old}=>{new}")));
        let done = save(at, 1, None);
        let both: Vec<String> = later(kind).iter().map(|t| t.replace(old, new)).collect();
        assert_eq!(at.held("gym"), plain(&both), "{what}");
        match done {
            Ok(saved) => {
                assert_ne!(kind, WithDays, "{what}");
                no_undo(at, saved, what);
            }
            Err(e) => {
                assert_eq!(kind, WithDays, "{what}");
                assert_eq!(code(Err(e)), ("changed-there".into(), false), "{what}");
            }
        }
        assert_eq!(at.held("gym"), plain(&both), "{what}");
    });
}

#[test]
fn a_server_whose_reads_are_behind_keeps_the_save() {
    each(|at, kind, what, writes| {
        for lag in ["0.5", "0.5 unnamed", "2"] {
            let before = at.puts().len();
            at.control("lag", Some(lag));
            let saved = save(at, 1, None);
            assert_eq!(at.held("gym"), plain(&later(kind)), "{what}, {lag} s");
            let saved = saved.expect(what).expect(what);
            assert_eq!(at.puts().len() - before, writes, "{what}, {lag} s");
            let undone = at.client.restore_event_saving(&at.source, &saved);
            undone.expect(what);
            at.control("lag", None);
            assert_eq!(at.held("gym"), plain(&stored(kind)), "{what}, {lag} s");
            common::wait("reads", || {
                at.client.refresh(&at.source).unwrap();
                (at.stored("gym") == at.held("gym")).then_some(())
            });
        }
    });
}

#[test]
fn a_title_the_server_writes_its_own_way_is_saved_and_undone() {
    each(|at, kind, what, _| {
        for (way, typed, stored_as) in [
            ("nfc", "Cafe\u{301}", "Caf\u{e9}"),
            ("amp", "Bread & tea", "Bread &amp; tea"),
            ("untitled", "", "(No title)"),
        ] {
            at.control("titles", Some(way));
            let saved = save(at, 1, Some(typed)).expect(what).expect(what);
            let titled: Vec<String> = later(kind)
                .iter()
                .map(|t| t.replace("SUMMARY:Gym", &format!("SUMMARY:{stored_as}")))
                .collect();
            assert_eq!(at.held("gym"), plain(&titled), "{what}, {way}");
            let undone = at.client.restore_event_saving(&at.source, &saved);
            undone.unwrap_or_else(|f| panic!("{what}, {way}: {:?}", f.error));
            at.control("titles", None);
            assert_eq!(at.held("gym"), plain(&stored(kind)), "{what}, {way}");
        }
    });
}

/// Every write of an Undo comes back with lines of the server's own, and the next one still knows it.
#[test]
fn an_undo_goes_to_its_end_on_a_server_that_adds_lines() {
    each(|at, kind, what, _| {
        at.control("titles", Some("mark"));
        let unmarked = || -> Vec<String> {
            let held = at.held("gym");
            assert!(held.iter().all(|t| t.contains("X-MARK:1")), "{what}");
            held.iter().map(|t| t.replace("|X-MARK:1", "")).collect()
        };
        if kind == WithDays {
            // The Undo of a deletion makes the event anew.
            let e = at.on("gym", 8);
            let gone = at.client.remove_event_saving(&at.source, &e, Scope::All);
            assert_eq!(at.held("gym"), Vec::<String>::new());
            let done = at.client.restore_event(&at.source, &gone.expect(what));
            assert_eq!(done, Ok(()), "{what}");
            assert_eq!(unmarked(), plain(&stored(kind)), "{what}");
            // A Restore of the state a save stopped in.
            at.control("allow", Some("3"));
            let kept = save(at, 1, None).expect_err(what).kept;
            at.control("allow", None);
            let kept = kept.expect("something to put back");
            assert_eq!(at.client.restore_event(&at.source, &kept), Ok(()), "{what}");
            assert_eq!(unmarked(), plain(&stored(kind)), "{what}");
        }
        let saved = save(at, 1, None).expect(what).expect(what);
        assert_eq!(unmarked(), plain(&later(kind)), "{what}");
        let undone = at.client.restore_event_saving(&at.source, &saved);
        undone.unwrap_or_else(|f| panic!("{what}: {:?}", f.error));
        assert_eq!(unmarked(), plain(&stored(kind)), "{what}");
        at.control("titles", None);
    });
}

/// The save stops half way. Another device changes the event after the put-back has looked at it.
#[test]
fn a_change_from_elsewhere_during_the_put_back_stays() {
    let at = remote();
    put(&at, stored(WithDays));
    at.control("forget", Some("X-DAY:12"));
    let before = at.puts().len();
    let failed = save(&at, 1, None).unwrap_err();
    assert_eq!(failed.error.0, "not-kept");
    let first_back = later_puts(&at, before);
    at.control("forget", None);
    let kept = failed.kept.expect("something to put back");
    at.client.restore_event(&at.source, &kept).unwrap();
    assert_eq!(at.held("gym"), plain(&stored(WithDays)));

    at.control("forget", Some("X-DAY:12"));
    let change = format!("{first_back}|SUMMARY:Eleven=>SUMMARY:Phone");
    at.control("before", Some(&change));
    let failed = save(&at, 1, None).unwrap_err();
    assert_eq!(
        (failed.error.0.as_str(), &failed.kept),
        ("changed-there", &None)
    );
    assert!(at.held("gym").iter().any(|t| t.contains("SUMMARY:Phone")));
}

/// Which PUT since `before` was the first of the put-back: the first whose series is at 9:00 again after 10:00.
fn later_puts(at: &Place, before: usize) -> usize {
    let nine = |t: &String| t.contains("DTSTART;TZID=America/New_York:20270308T090000");
    let puts: Vec<bool> = at.puts()[before..].iter().map(nine).collect();
    let saved = puts.iter().position(|n| !n).expect("the save");
    puts[saved..].iter().position(|n| *n).expect("the put-back") + saved + 1
}

/// The same for a Restore pressed later.
#[test]
fn a_change_from_elsewhere_during_an_undo_stays() {
    each(|at, _, what, _| {
        let saved = save(at, 1, None).expect(what).expect(what);
        at.control("before", Some("1|LOCATION:Hall=>LOCATION:Phone"));
        let undone = at.client.restore_event_saving(&at.source, &saved);
        assert_eq!(code(undone), ("changed".into(), false), "{what}");
        assert!(
            at.held("gym").iter().all(|t| t.contains("LOCATION:Phone")),
            "{what}"
        );
        at.client.refresh(&at.source).unwrap();
        common::wait("fetch", || {
            (at.stored("gym") == at.held("gym")).then_some(())
        });
    });
}

/// A server without ETags cannot refuse a write; EDS reads the change with its own write, and the next one sees it.
#[test]
fn a_change_from_elsewhere_between_two_writes_of_an_undo_stays() {
    let at = remote();
    at.control("noetag", Some(""));
    put(&at, stored(WithDays));
    let saved = save(&at, 1, None).unwrap().unwrap();
    at.control("after", Some("1|SUMMARY:Twelve=>SUMMARY:Phone"));
    let undone = at.client.restore_event_saving(&at.source, &saved);
    assert_eq!(code(undone), ("changed".into(), false));
    let held = at.held("gym").join("");
    assert!(
        held.contains("SUMMARY:Phone") && !held.contains("SUMMARY:Twelve"),
        "{held}"
    );
}

/// The window goes on while a server's reads are behind: it has its answer, shows what was saved, and an Undo waits
/// for the end.
#[test]
fn the_worker_answers_at_once_and_looks_again_later() {
    let at = remote();
    let worker = start(Config {
        bus_address: Some(at.rig.bus.clone()),
        ..Config::default()
    });
    put(&at, stored(WithDays));
    at.control("lag", Some("2 unnamed"));
    send(&worker, 1, edit(&at, 1));
    let ((id, result, saved), took) = answer(&worker);
    assert_eq!((id, result), (1, Ok(())));
    // The server's reads are 2 s behind.
    assert!(took < 2.0, "answered after {took} s");
    let later_days = ["08 10", "10 10", "11 16", "12 16"];
    let (shown, took) = hours(&at, &worker);
    assert_eq!(shown, later_days);
    assert!(took < 0.5, "read after {took} s");
    let undo = |saved: Option<Box<Saved>>| Op::Restore {
        source: at.source.clone(),
        saved: *saved.expect("an undo"),
    };
    send(&worker, 2, undo(saved));
    let ((id, result, _), _) = answer(&worker);
    assert_eq!((id, result), (2, Ok(())));
    assert_eq!(at.held("gym"), plain(&stored(WithDays)));
    std::thread::sleep(std::time::Duration::from_secs(3));

    // Without an Undo the look ends by itself, and the window hears that there is something to read.
    at.client.refresh(&at.source).unwrap();
    send(&worker, 3, edit(&at, 1));
    assert_eq!(answer(&worker).0.0, 3);
    let own = |r| matches!(r, Reply::Changed(_)).then_some(());
    reply(&worker, own);
    assert_eq!(hours(&at, &worker).0, later_days);
    at.control("lag", None);
    at.remove("gym");
}

/// The other device's change shows only after the save was answered.
#[test]
fn a_change_from_elsewhere_that_shows_late_is_told_late() {
    let at = remote();
    let worker = start(Config {
        bus_address: Some(at.rig.bus.clone()),
        ..Config::default()
    });
    put(&at, stored(WithDays));
    let before = at.puts().len();
    let saved = save(&at, 1, None).unwrap().unwrap();
    let writes = at.puts().len() - before;
    at.client.restore_event(&at.source, &saved).unwrap();
    at.control("lag", Some("1"));
    let change = format!("{writes}|20270312T160000=>20270312T163000");
    at.control("after", Some(&change));
    send(&worker, 1, edit(&at, 1));
    let (first, second) = (answer(&worker).0, answer(&worker).0);
    assert_eq!((first.0, first.1), (1, Ok(())));
    let told = Err("changed-there".to_string());
    assert_eq!((second.0, second.1, second.2), (1, told, None));
    let days = at.held("gym");
    assert!(days.iter().any(|t| t.contains("T163000")), "{days:?}");
    assert_eq!(hours(&at, &worker).0, ["08 10", "10 10", "11 16", "12 16"]);
}
