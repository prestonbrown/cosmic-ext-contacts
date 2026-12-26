//! What a server does with a save, and what the calendar holds before a Restore, on the private EDS of
//! `tools/test-eds.sh`: servers that leave out or refuse changed days, events changed since a failed save, and
//! the removal of one changed day. Run with `tools/test-eds.sh test`.

mod common;

use chrono::Duration;
use common::draft;
use common::gym::{Place, guests, gym, local, plain, remote};
use eds_calendar::{Client, Event, Failed, Repeat, Saved, Scope};

fn an_hour_later(at: &Place, uid: &str) -> Result<Option<Saved>, Failed> {
    let e = at.on(uid, 8);
    let hour = Duration::hours(1);
    let mut d = draft(&e.summary, e.start + hour, e.start + e.duration + hour);
    d.location = e.location.clone();
    d.repeat = Repeat::Unchanged;
    at.client
        .modify_event_saving(&at.source, &e, Scope::All, &d)
}

/// `gym` with every time an hour later.
fn later(uid: &str, who: &str) -> Vec<String> {
    let hour = |t: &String| {
        t.replace("T100000", "T110000")
            .replace("T090000", "T100000")
            .replace("T160000", "T170000")
            .replace("T150000", "T160000")
            .replace("T130000Z", "T140000Z")
    };
    plain(&gym(uid, who).iter().map(hour).collect::<Vec<_>>())
}

/// Changes the server's copy of `uid`, as another device does, and lets EDS fetch it.
fn elsewhere(at: &Place, uid: &str, change: impl Fn(&str) -> Option<String>) {
    let files = std::fs::read_dir(at.dir()).unwrap();
    let file = files
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ics"))
        .find(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            text.contains(&format!("UID:{uid}\r"))
        })
        .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    match change(&text) {
        Some(new) => {
            assert_ne!(new, text);
            std::fs::write(&file, new).unwrap();
        }
        None => std::fs::remove_file(&file).unwrap(),
    }
    fetched(at, uid);
}

/// Has EDS fetch the calendar, until it holds what the server does.
fn fetched(at: &Place, uid: &str) {
    at.client.refresh(&at.source).unwrap();
    common::wait("fetch", || (at.stored(uid) == at.held(uid)).then_some(()));
}

#[test]
fn changed_days_follow_a_new_time_on_a_server_that_wants_a_place_for_each() {
    let at = remote();
    for (n, (places, etag)) in [("drop", true), ("drop", false), ("refuse", true)]
        .into_iter()
        .enumerate()
    {
        let uid = format!("gym-{n}");
        at.add(&uid, "");
        at.control("places", Some(places));
        if !etag {
            at.control("noetag", Some(""));
        }
        let saved = an_hour_later(&at, &uid).unwrap().unwrap();
        assert_eq!(at.held(&uid), later(&uid, ""), "{places}, {etag}");
        at.client.restore_event(&at.source, &saved).unwrap();
        assert_eq!(at.held(&uid), plain(&gym(&uid, "")), "{places}, {etag}");
        assert_eq!(at.stored(&uid), at.held(&uid));
        at.control("places", None);
        if !etag {
            at.control("noetag", None);
        }
        at.remove(&uid);
    }
}

/// With guests no write is added that would mail them, so the days are without a place for a while. EDS sends
/// them again with the last write unless it has read the event back in between.
#[test]
fn a_save_whose_changed_days_the_server_dropped_is_taken_back() {
    let at = remote();
    let who = guests();
    at.add("gym", &who);
    at.control("places", Some("drop"));
    at.control("noetag", Some(""));
    let failed = an_hour_later(&at, "gym").unwrap_err();
    assert_eq!((failed.error.0.as_str(), &failed.kept), ("not-kept", &None));
    assert_eq!(at.held("gym"), plain(&gym("gym", &who)));
    assert_eq!(at.stored("gym"), at.held("gym"));
}

#[test]
fn a_day_the_server_loses_every_time_is_offered_for_restore() {
    let at = remote();
    at.add("gym", "");
    at.control("forget", Some("X-DAY:12"));
    let failed = an_hour_later(&at, "gym").unwrap_err();
    assert_eq!(failed.error.0, "not-kept");
    let kept = failed.kept.expect("something to put back");
    at.control("forget", None);
    at.client.restore_event(&at.source, &kept).unwrap();
    assert_eq!(at.held("gym"), plain(&gym("gym", "")));
}

/// Leaves `uid` half changed: the server takes two writes and is away until the tries end.
fn half_saved(at: &Place, uid: &str) -> Box<Saved> {
    at.control("allow", Some("2"));
    let failed = an_hour_later(at, uid).unwrap_err();
    at.control("allow", None);
    assert_ne!(at.held(uid), plain(&gym(uid, "")));
    failed.kept.expect("something to put back")
}

fn refused(at: &Place, uid: &str, kept: &Saved) {
    let before = at.held(uid);
    let r = at.client.restore_event_saving(&at.source, kept);
    let failed = r.expect_err(uid);
    assert_eq!((failed.error.0.as_str(), &failed.kept), ("changed", &None));
    assert_eq!(at.held(uid), before);
}

#[test]
fn a_restore_leaves_an_event_that_changed_since() {
    let at = remote();
    // Another title on one day.
    at.add("gym-a", "");
    let kept = half_saved(&at, "gym-a");
    elsewhere(&at, "gym-a", |t| {
        Some(t.replace("SUMMARY:Twelve", "SUMMARY:Phone 555-0100"))
    });
    refused(&at, "gym-a", &kept);
    // One more changed day.
    at.add("gym-b", "");
    let kept = half_saved(&at, "gym-b");
    elsewhere(&at, "gym-b", |t| {
        let day = "BEGIN:VEVENT\r\nUID:gym-b\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Ten\r\n\
RECURRENCE-ID;TZID=America/New_York:20270310T090000\r\nDTSTART;TZID=America/New_York:20270310T120000\r\n\
DTEND;TZID=America/New_York:20270310T130000\r\nEND:VEVENT\r\nEND:VCALENDAR";
        Some(t.replace("END:VCALENDAR", day))
    });
    refused(&at, "gym-b", &kept);
    // One more day skipped.
    at.add("gym-c", "");
    let kept = half_saved(&at, "gym-c");
    elsewhere(&at, "gym-c", |t| {
        let skipped = "EXDATE;TZID=America/New_York:20270315T090000\r\nEXDATE";
        Some(t.replacen("EXDATE", skipped, 1))
    });
    refused(&at, "gym-c", &kept);
    // The whole event deleted.
    at.add("gym-d", "");
    let kept = half_saved(&at, "gym-d");
    elsewhere(&at, "gym-d", |_| None);
    refused(&at, "gym-d", &kept);
    // The change made again, and stored.
    at.add("gym-e", "");
    let kept = half_saved(&at, "gym-e");
    let e = at.on("gym-e", 8);
    let mut d = draft("Second try", e.start, e.start + e.duration);
    d.location = e.location.clone();
    d.repeat = Repeat::Unchanged;
    at.client
        .modify_event(&at.source, &e, Scope::All, &d)
        .unwrap();
    refused(&at, "gym-e", &kept);
}

/// The server took a write whose answer was lost, and EDS learns of it before Restore is pressed.
#[test]
fn a_restore_knows_its_own_write_that_was_not_answered() {
    let at = remote();
    for after in 0..5 {
        let uid = format!("gym-{after}");
        at.add(&uid, "");
        at.control("mute", Some(""));
        at.control("allow", Some(&after.to_string()));
        let failed = an_hour_later(&at, &uid).unwrap_err();
        at.control("allow", None);
        at.control("mute", None);
        fetched(&at, &uid);
        if let Some(kept) = failed.kept {
            at.client.restore_event(&at.source, &kept).unwrap();
        }
        assert_eq!(at.held(&uid), plain(&gym(&uid, "")), "{after}");
    }
}

/// The 11th stored with its place in UTC, as some calendars write it.
fn in_utc() -> Vec<String> {
    let mut all = gym("gym", "");
    all[1] = all[1].replace(
        "RECURRENCE-ID;TZID=America/New_York:20270311T090000",
        "RECURRENCE-ID:20270311T140000Z",
    );
    all
}

#[test]
fn a_changed_day_stored_in_utc_is_deleted_and_comes_back() {
    for at in [local(), remote()] {
        let saved = Saved {
            components: in_utc(),
            ..Default::default()
        };
        at.client.restore_event(&at.source, &saved).unwrap();
        let days = || -> Vec<Event> {
            let read = at.client.read_calendar(
                &at.source,
                chrono_tz::America::New_York,
                common::utc(2027, 3, 11),
                common::utc(2027, 3, 12),
            );
            let mut all = read.unwrap().events;
            all.retain(|e| e.uid == "gym" && e.start.date().to_string() == "2027-03-11");
            all
        };
        let day = days().remove(0);
        assert_eq!(day.summary, "Eleven");
        let removed = at
            .client
            .remove_event_saving(&at.source, &day, Scope::This)
            .unwrap();
        assert_eq!(days(), []);
        assert!(!at.held("gym").iter().any(|t| t.contains("Eleven")));
        at.client.restore_event(&at.source, &removed).unwrap();
        assert_eq!(at.held("gym"), plain(&in_utc()));
    }
}

/// The 11th was called off, and stays in the series as a canceled day.
#[test]
fn a_canceled_day_is_deleted_and_comes_back() {
    let at = local();
    let mut all = gym("gym", "");
    all[1] = all[1].replace("SUMMARY", "STATUS:CANCELLED\r\nSUMMARY");
    let saved = Saved {
        components: all.clone(),
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
    let mut events = saved.events().into_iter();
    let day = events.find(|e| e.summary == "Eleven").unwrap();
    let removed = at
        .client
        .remove_event_saving(&at.source, &day, Scope::This)
        .unwrap();
    assert!(!at.stored("gym").iter().any(|t| t.contains("Eleven")));
    let done = at.client.restore_event(&at.source, &removed);
    assert_eq!(done, Ok(()));
    assert_eq!(at.stored("gym"), plain(&all));
}

#[test]
fn a_move_stays_home_when_the_other_server_does_not_keep_every_day() {
    let at = remote();
    let sources = at.client.sources().unwrap();
    let home = common::source(&sources, "Work");
    let saved = Saved {
        components: gym("gym", ""),
        ..Default::default()
    };
    at.client.restore_event(&home, &saved).unwrap();
    let read = at.client.read_calendar(
        &home,
        chrono_tz::America::New_York,
        common::utc(2027, 3, 8),
        common::utc(2027, 3, 9),
    );
    let mut all = read.unwrap().events;
    all.retain(|e| e.uid == "gym");
    let first = all.remove(0);
    let mut d = draft("Gym", first.start, first.start + first.duration);
    d.location = first.location.clone();
    d.repeat = Repeat::Unchanged;
    at.control("forget", Some("X-DAY:12"));
    let failed = at
        .client
        .move_event_saving(&home, &at.source, &first, &d, false)
        .unwrap_err();
    assert_eq!((failed.error.0.as_str(), &failed.kept), ("not-kept", &None));
    let there = at.client.snapshot_event(&home, "gym").unwrap().components;
    assert_eq!(plain(&there), plain(&gym("gym", "")));
    assert_eq!(at.held("gym"), [""; 0]);
}

/// The server is slow to remove the old copy: the answer comes too late, and the removal happens all the same.
#[test]
fn a_move_whose_removal_is_answered_too_late_says_so_and_keeps_the_new_copy() {
    let at = remote();
    let home = common::source(&at.client.sources().unwrap(), "Work");
    at.add("gym", "");
    let first = at.on("gym", 8);
    let mut d = draft("Gym", first.start, first.start + first.duration);
    d.location = first.location.clone();
    d.repeat = Repeat::Unchanged;
    at.control("delaydelete", Some("5"));
    let hasty = Client::connect(Some(&at.rig.bus), std::time::Duration::from_secs(3)).unwrap();
    let failed = hasty
        .move_event_saving(&at.source, &home, &first, &d, false)
        .unwrap_err();
    assert_eq!(
        (failed.error.0.as_str(), &failed.kept),
        ("remove: io; copy-left", &None)
    );
    let there = at.client.snapshot_event(&home, "gym").unwrap().components;
    assert_eq!(plain(&there), plain(&gym("gym", "")));
    common::wait("removal", || at.stored("gym").is_empty().then_some(()));
    assert_eq!(at.held("gym"), [""; 0]);
}

/// The series with no zone, as another program can store it: a day of it goes, and so does a changed one.
#[test]
fn a_day_of_a_series_without_a_zone_is_deleted_and_comes_back() {
    for at in [local(), remote()] {
        let floating: Vec<String> = gym("gym", "")
            .iter()
            .map(|t| {
                t.replace(";TZID=America/New_York", "")
                    .replace("130000Z", "090000")
            })
            .collect();
        let saved = Saved {
            components: floating.clone(),
            ..Default::default()
        };
        at.client.restore_event(&at.source, &saved).unwrap();
        let shown = || -> Vec<Event> {
            let read = at.client.read_calendar(
                &at.source,
                chrono_tz::America::New_York,
                common::utc(2027, 3, 10),
                common::utc(2027, 3, 12),
            );
            let mut all = read.unwrap().events;
            all.retain(|e| e.uid == "gym");
            all.sort_by_key(|e| e.start);
            all
        };
        let days = |all: &[Event]| -> Vec<String> {
            all.iter()
                .map(|e| e.start.format("%d %H").to_string())
                .collect()
        };
        let before = shown();
        assert_eq!(days(&before), ["10 09", "11 15"]);
        for (n, left) in [(0, "11 15"), (1, "10 09")] {
            let removed = at
                .client
                .remove_event_saving(&at.source, &before[n], Scope::This)
                .unwrap();
            assert_eq!(days(&shown()), [left]);
            at.client.restore_event(&at.source, &removed).unwrap();
            assert_eq!(at.held("gym"), plain(&floating));
        }
    }
}
