//! Saves of a series with changed days on a server that changes those days by itself when the series is written, as
//! Google Calendar does: the `spread` mode of the made-up server. The calendar must show the same as on any other
//! server, and as before after an Undo. On the private EDS of `tools/test-eds.sh`. Run with `tools/test-eds.sh test`.

mod common;

use chrono::Duration;
use common::gym::{Place, gym, remote};
use common::{draft, utc};
use eds_calendar::{Draft, Event, Repeat, Saved, Scope};

#[derive(Clone, Copy, Debug)]
enum Edit {
    Hour,
    DayLater,
    Longer,
    Title,
    Notes,
    Room,
    /// An hour later, half an hour longer, and another title.
    Much,
    /// An hour later from the 10th on, with another title.
    Following,
}

const ALL: [Edit; 8] = [
    Edit::Hour,
    Edit::DayLater,
    Edit::Longer,
    Edit::Title,
    Edit::Notes,
    Edit::Room,
    Edit::Much,
    Edit::Following,
];

fn put(at: &Place) {
    let saved = Saved {
        components: gym("gym", ""),
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

/// The event as it is opened for `edit`, what it reaches, and the draft.
fn opened(at: &Place, edit: Edit) -> (Event, Scope, Draft) {
    let (day, scope) = match edit {
        Edit::Following => (10, Scope::Following),
        _ => (8, Scope::All),
    };
    let e = at.on("gym", day);
    let (later, longer) = match edit {
        Edit::Hour | Edit::Following => (60, 0),
        Edit::DayLater => (24 * 60, 0),
        Edit::Longer => (0, 30),
        Edit::Much => (60, 30),
        Edit::Title | Edit::Notes | Edit::Room => (0, 0),
    };
    let start = e.start + Duration::minutes(later);
    let title = match edit {
        Edit::Title | Edit::Much | Edit::Following => "New",
        _ => "Gym",
    };
    let mut d = draft(title, start, start + e.duration + Duration::minutes(longer));
    d.location = if matches!(edit, Edit::Room) {
        "Roof"
    } else {
        "Hall"
    }
    .into();
    d.description = if matches!(edit, Edit::Notes) {
        "Towel"
    } else {
        ""
    }
    .into();
    d.repeat = Repeat::Unchanged;
    (e, scope, d)
}

fn save(at: &Place, edit: Edit) -> Saved {
    let (e, scope, d) = opened(at, edit);
    let saved = at.client.modify_event_saving(&at.source, &e, scope, &d);
    saved
        .unwrap_or_else(|f| panic!("{edit:?}: {f}"))
        .unwrap_or_else(|| panic!("{edit:?}: no way back"))
}

/// Every day of March that the calendar shows but `other`, with its hours and texts.
fn shown(at: &Place) -> Vec<String> {
    let zone = chrono_tz::America::New_York;
    let read = at
        .rig
        .client()
        .read_calendar(&at.source, zone, utc(2027, 3, 1), utc(2027, 4, 1));
    let mut all: Vec<String> = read
        .unwrap()
        .events
        .iter()
        .filter(|e| e.uid != "other")
        .map(|e| {
            let end = e.start + e.duration;
            let texts = [&*e.summary, &*e.location, &*e.description].join("/");
            format!(
                "{}-{} {texts}",
                e.start.format("%d %H:%M"),
                end.format("%H:%M")
            )
        })
        .collect();
    all.sort();
    all
}

/// What EDS shows is what the server holds, and no extra date is left there.
fn settled(at: &Place, what: &str) {
    let held = at.held("gym");
    assert_eq!(held, at.stored("gym"), "{what}");
    assert!(
        !held.iter().any(|t| t.contains("RDATE")),
        "{what}: {held:?}"
    );
}

/// The days 08 to 19 at `hours` with `title`, without the 9th and with the lines of `changed` for their days.
fn expected(first: u32, hours: &str, texts: &str, changed: &[&str]) -> Vec<String> {
    let mut all: Vec<String> = (first..first + 12)
        .filter(|d| *d != first + 1)
        .map(|d| format!("{d:02} {hours} {texts}"))
        .filter(|l| !changed.iter().any(|c| c[..2] == l[..2]))
        .collect();
    all.extend(changed.iter().map(|c| c.to_string()));
    all.sort();
    all
}

fn after(edit: Edit) -> Vec<String> {
    let own = |gym: &'static str| {
        [
            "11 15:00-16:00 Eleven/Hall/",
            "12 15:00-16:00 Twelve/Hall/",
            gym,
        ]
    };
    match edit {
        Edit::Hour => expected(
            8,
            "10:00-11:00",
            "Gym/Hall/",
            &[
                "11 16:00-17:00 Eleven/Hall/",
                "12 16:00-17:00 Twelve/Hall/",
                "16 16:00-17:00 Gym/Hall/",
            ],
        ),
        Edit::DayLater => expected(
            9,
            "09:00-10:00",
            "Gym/Hall/",
            &[
                "12 15:00-16:00 Eleven/Hall/",
                "13 15:00-16:00 Twelve/Hall/",
                "17 15:00-16:00 Gym/Hall/",
            ],
        ),
        Edit::Longer => expected(
            8,
            "09:00-10:30",
            "Gym/Hall/",
            &own("16 15:00-16:00 Gym/Hall/"),
        ),
        Edit::Title => expected(
            8,
            "09:00-10:00",
            "New/Hall/",
            &own("16 15:00-16:00 New/Hall/"),
        ),
        Edit::Much => expected(
            8,
            "10:00-11:30",
            "New/Hall/",
            &[
                "11 16:00-17:00 Eleven/Hall/",
                "12 16:00-17:00 Twelve/Hall/",
                "16 16:00-17:00 New/Hall/",
            ],
        ),
        // The changed days go along with their own texts.
        Edit::Following => expected(
            8,
            "10:00-11:00",
            "New/Hall/",
            &[
                "08 09:00-10:00 Gym/Hall/",
                "11 16:00-17:00 Eleven/Hall/",
                "12 16:00-17:00 Twelve/Hall/",
                "16 16:00-17:00 Gym/Hall/",
            ],
        ),
        // A changed day had the texts of the series, so it gets the new ones.
        Edit::Notes => expected(
            8,
            "09:00-10:00",
            "Gym/Hall/Towel",
            &[
                "11 15:00-16:00 Eleven/Hall/Towel",
                "12 15:00-16:00 Twelve/Hall/Towel",
                "16 15:00-16:00 Gym/Hall/Towel",
            ],
        ),
        Edit::Room => expected(
            8,
            "09:00-10:00",
            "Gym/Roof/",
            &[
                "11 15:00-16:00 Eleven/Roof/",
                "12 15:00-16:00 Twelve/Roof/",
                "16 15:00-16:00 Gym/Roof/",
            ],
        ),
    }
}

#[test]
fn a_save_and_its_undo_show_the_same_on_every_server() {
    let at = remote();
    for spread in [false, true] {
        if spread {
            at.control("spread", Some(""));
        }
        for edit in ALL {
            let what = format!("{edit:?}, spread {spread}");
            put(&at);
            let before = shown(&at);
            let saved = save(&at, edit);
            assert_eq!(shown(&at), after(edit), "{what}");
            settled(&at, &what);
            at.client
                .restore_event(&at.source, &saved)
                .unwrap_or_else(|e| panic!("{what}: undo: {e}"));
            assert_eq!(shown(&at), before, "{what}: undo");
            settled(&at, &what);
            at.remove("gym");
        }
    }
}

#[test]
fn saves_one_after_the_other_go_back_one_by_one() {
    let at = remote();
    at.control("spread", Some(""));
    put(&at);
    let mut states = vec![shown(&at)];
    let mut ways = Vec::new();
    for edit in [Edit::Hour, Edit::Title] {
        let e = match edit {
            Edit::Hour => save(&at, edit),
            _ => {
                let mut first = at
                    .client
                    .read_calendar(
                        &at.source,
                        chrono_tz::America::New_York,
                        utc(2027, 3, 8),
                        utc(2027, 3, 9),
                    )
                    .unwrap()
                    .events;
                let e = first.remove(0);
                let mut d = draft("New", e.start, e.start + e.duration);
                d.location = "Hall".into();
                d.repeat = Repeat::Unchanged;
                let saved = at
                    .client
                    .modify_event_saving(&at.source, &e, Scope::All, &d);
                saved.unwrap().unwrap()
            }
        };
        ways.push(e);
        states.push(shown(&at));
    }
    assert!(
        states[2].contains(&"11 16:00-17:00 Eleven/Hall/".to_string()),
        "{states:?}"
    );
    assert!(
        states[2].contains(&"16 16:00-17:00 New/Hall/".to_string()),
        "{states:?}"
    );
    // The versions of an older change are gone, so only the last one goes back.
    at.client.restore_event(&at.source, &ways[1]).unwrap();
    assert_eq!(shown(&at), states[1]);
    settled(&at, "undo of the title");
}

/// Another device changes a day of its own while the server changes ours: that one stays.
#[test]
fn a_day_changed_by_someone_else_meanwhile_stays() {
    let at = remote();
    at.control("spread", Some(""));
    put(&at);
    // Right after the last write of the series: the server's own changes are in it, and one more.
    let writes = {
        let before = at.puts().len();
        let saved = save(&at, Edit::Title);
        let writes = at.puts().len() - before;
        at.client.restore_event(&at.source, &saved).unwrap();
        writes
    };
    at.control(
        "after",
        Some(&format!("{writes}|SUMMARY:Twelve=>SUMMARY:Theirs")),
    );
    let e = at.on("gym", 8);
    let mut d = draft("New", e.start, e.start + e.duration);
    d.location = "Hall".into();
    d.repeat = Repeat::Unchanged;
    let _ = at
        .client
        .modify_event_saving(&at.source, &e, Scope::All, &d);
    let now = shown(&at);
    assert!(
        now.contains(&"12 15:00-16:00 Theirs/Hall/".to_string()),
        "{now:?}"
    );
    assert!(
        now.contains(&"11 15:00-16:00 Eleven/Hall/".to_string()),
        "{now:?}"
    );
}

/// How many writes `f` takes.
fn counted<T>(at: &Place, f: impl FnOnce() -> T) -> (T, usize) {
    at.rig.fail_write(1000);
    let done = f();
    let writes = 999 - at.rig.writes_left();
    at.rig.clear_fault();
    (done, writes)
}

/// A write that fails, at each point of a save and of its Undo: the event ends as it was.
#[test]
fn a_save_or_an_undo_that_fails_half_way_leaves_the_event_as_it_was() {
    let at = remote();
    at.control("spread", Some(""));
    for edit in [Edit::Hour, Edit::DayLater, Edit::Title, Edit::Following] {
        put(&at);
        let before = shown(&at);
        let (saved, writes) = counted(&at, || save(&at, edit));
        let restore = |saved: &Saved| at.client.restore_event_saving(&at.source, saved);
        let (done, back) = counted(&at, || restore(&saved));
        done.unwrap();
        assert!(writes > 1 && back > 1, "{edit:?}: {writes}, {back}");
        for nth in 1..=writes {
            let what = format!("{edit:?}, write {nth} of {writes}");
            at.rig.fail_write(nth);
            let (e, scope, d) = opened(&at, edit);
            let failed = at.client.modify_event_saving(&at.source, &e, scope, &d);
            // It takes fewer writes when the server has brought days back before.
            if at.rig.clear_fault() {
                restore(&failed.unwrap().unwrap()).unwrap();
                continue;
            }
            let failed = failed.expect_err(&what);
            assert!(failed.kept.is_none(), "{what}: {failed}");
            assert_eq!(shown(&at), before, "{what}");
            settled(&at, &what);
        }
        for nth in 1..=back {
            let what = format!("undo of {edit:?}, write {nth} of {back}");
            let saved = save(&at, edit);
            at.rig.fail_write(nth);
            restore(&saved).unwrap_or_else(|f| panic!("{what}: {f}"));
            at.rig.clear_fault();
            assert_eq!(shown(&at), before, "{what}");
            settled(&at, &what);
        }
        at.remove("gym");
    }
}

/// The server's own changes are in what the event holds, and no save of ours knows that version: an Undo that
/// stopped half way somewhere else, or a save made by an app that did not write the days again.
#[test]
fn an_undo_over_a_state_it_does_not_know_writes_nothing() {
    let at = remote();
    put(&at);
    let saved = save(&at, Edit::Hour);
    at.control("spread", Some(""));
    let mut half = gym("gym", "");
    // An hour later, with the changed days at their places: the series and the 11th.
    for text in &mut half {
        *text = text.replace("T090000", "T100000").replace(
            "DTSTART;TZID=America/New_York:20270311T150000",
            "DTSTART;TZID=America/New_York:20270311T100000",
        );
    }
    let object = format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\n{}END:VCALENDAR\r\n",
        half.concat()
    );
    let file = std::fs::read_dir(at.dir())
        .unwrap()
        .map(|f| f.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "ics") && !p.ends_with("other.ics"))
        .unwrap();
    std::fs::write(&file, &object).unwrap();
    let before = at.puts().len();
    let failed = at.client.restore_event(&at.source, &saved);
    assert_eq!(failed.unwrap_err().0, "changed");
    assert_eq!(at.puts().len(), before);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), object);
}

/// Such a server keeps no all-day changed day in a series with times, so nothing can be written before the series.
#[test]
fn a_series_that_cannot_become_all_day_stays_as_it_was() {
    let at = remote();
    at.control("spread", Some(""));
    put(&at);
    let before = shown(&at);
    let e = at.on("gym", 8);
    let day = e.start.date().and_time(chrono::NaiveTime::MIN);
    let mut d = draft("Gym", day, day + Duration::days(1));
    d.all_day = true;
    d.location = "Hall".into();
    d.repeat = Repeat::Unchanged;
    let done = at
        .client
        .modify_event_saving(&at.source, &e, Scope::All, &d);
    assert_eq!(done.unwrap_err().error.0, "not-kept");
    assert_eq!(shown(&at), before);
}

/// The event with these days changed: each at 15:00 with a title and notes of its own.
fn put_days(at: &Place, days: &[u32]) {
    let all = gym("gym", "");
    let mut components = vec![all[0].clone()];
    components.extend(days.iter().map(|day| {
        let text = all[1].replace("20270311T", &format!("202703{day:02}T"));
        text.replace("Eleven", &format!("Own {day}"))
            .replace("X-DAY:11", &format!("DESCRIPTION:Notes {day}"))
    }));
    let saved = Saved {
        components,
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
}

/// An hour or a day later from the day `from` on, or for all with the 8th; the days changed in the event.
const MOVES: [(u32, i64, &[u32]); 8] = [
    (8, 1, &[11]),
    (8, 1, &[11, 14]),
    (8, 1, &[11, 12, 16]),
    (8, 24, &[11]),
    (8, 24, &[11, 14]),
    (8, 24, &[11, 12, 16]),
    (13, 1, &[10, 11, 14, 16]),
    (13, 24, &[10, 11, 14, 16]),
];

fn move_from(at: &Place, from: u32, hours: i64) -> Saved {
    let e = at.on("gym", from);
    let start = e.start + Duration::hours(hours);
    let mut d = draft("Gym", start, start + e.duration);
    d.location = "Hall".into();
    d.repeat = Repeat::Unchanged;
    let scope = if from == 8 {
        Scope::All
    } else {
        Scope::Following
    };
    let saved = at.client.modify_event_saving(&at.source, &e, scope, &d);
    saved.unwrap().expect("a way back")
}

#[test]
fn a_move_with_one_or_more_changed_days_goes_through_and_back() {
    let mut ordinary = Vec::new();
    for spread in [None, Some(""), Some("over")] {
        let at = remote();
        if spread.is_some() {
            at.control("spread", spread);
        }
        for (nth, (from, hours, days)) in MOVES.into_iter().enumerate() {
            let what = format!("{hours} hours from the {from}, {days:?}, spread {spread:?}");
            put_days(&at, days);
            let before = shown(&at);
            let saved = move_from(&at, from, hours);
            let now = shown(&at);
            for day in days {
                let to = if *day < from {
                    *day
                } else {
                    day + hours as u32 / 24
                };
                let hour = if *day >= from && hours == 1 { 16 } else { 15 };
                let line = format!(
                    "{to:02} {hour}:00-{}:00 Own {day}/Hall/Notes {day}",
                    hour + 1
                );
                assert!(now.contains(&line), "{what}: {line} in {now:?}");
            }
            match spread {
                None => ordinary.push(now),
                Some(_) => assert_eq!(now, ordinary[nth], "{what}"),
            }
            at.client
                .restore_event(&at.source, &saved)
                .unwrap_or_else(|e| panic!("{what}: undo: {e}"));
            assert_eq!(shown(&at), before, "{what}: undo");
            settled(&at, &what);
            at.remove("gym");
        }
    }
}

/// Every component the server holds of the event that is a changed day, but for the ones that say what the series does.
fn own_days(at: &Place) -> Vec<String> {
    let mut all = at.held("gym");
    all.retain(|t| t.contains("RECURRENCE-ID") && t.contains("SUMMARY:Own"));
    all
}

/// A deleted day comes back with all its own: also when the server refuses its write for as long as one try takes,
/// and has brought the day back by itself by then, saying what the series says.
#[test]
fn a_deleted_day_of_a_series_with_changed_days_comes_back() {
    for way in ["", "over"] {
        delete_and_undo(way);
    }
}

fn delete_and_undo(way: &str) {
    let at = remote();
    at.control("spread", Some(way));
    let mut components = gym("gym", "");
    components.truncate(2);
    components[1] = components[1]
        .replace("SUMMARY:Eleven", "SUMMARY:Own")
        .replace("LOCATION:Hall", "LOCATION:Roof")
        .replace("T160000", "T173000")
        .replace(
            "X-DAY:11\r\n",
            "DESCRIPTION:Towel\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Own\r\n\
TRIGGER:-PT25M\r\nEND:VALARM\r\n",
        );
    let saved = Saved {
        components,
        ..Default::default()
    };
    at.client.restore_event(&at.source, &saved).unwrap();
    let (before, own) = (shown(&at), own_days(&at));
    assert!(before.contains(&"11 15:00-17:30 Own/Roof/Towel".to_string()));
    let zone = chrono_tz::America::New_York;
    // A changed day and one of the rule.
    for (day, busy) in [
        ("11", "0 0 0"),
        ("11", "3 409 1"),
        ("11", "4 503 1"),
        ("13", "0 0 0"),
    ] {
        let what = format!("{day}, busy {busy}");
        let read = at
            .client
            .read_calendar(&at.source, zone, utc(2027, 3, 8), utc(2027, 3, 20));
        let all = read.unwrap().events;
        let e = all
            .iter()
            .find(|e| e.start.format("%d").to_string() == day)
            .unwrap();
        let removed = at
            .client
            .remove_event_saving(&at.source, e, Scope::This)
            .unwrap();
        assert_eq!(shown(&at).len(), before.len() - 1, "{what}");
        at.control("busy", Some(busy));
        let mut done = at.client.restore_event_saving(&at.source, &removed);
        at.control("busy", None);
        if let Err(failed) = done {
            done = at
                .client
                .restore_event_saving(&at.source, &failed.kept.expect(&what));
        }
        done.unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(shown(&at), before, "{what}");
        assert_eq!(own_days(&at), own, "{what}");
        settled(&at, &what);
    }
}

/// The third of three changed days is refused for good, so the series has the days twice: Restore ends it.
#[test]
fn an_undo_that_is_refused_at_the_third_changed_day_is_ended_by_restore() {
    let at = remote();
    at.control("spread", Some(""));
    for (from, days) in [(8, &[11, 14, 16][..]), (10, &[8, 11, 14, 16][..])] {
        put_days(&at, days);
        let before = shown(&at);
        let saved = move_from(&at, from, 1);
        at.control("busy", Some("99 409 3"));
        let failed = at.client.restore_event_saving(&at.source, &saved);
        at.control("busy", None);
        let failed = failed.expect_err("a refusal");
        assert!(failed.error.0.ends_with("Code409"), "{failed}");
        assert_ne!(shown(&at), before);
        let kept = failed.kept.expect("what Restore needs");
        at.client.restore_event(&at.source, &kept).unwrap();
        assert_eq!(shown(&at), before);
        settled(&at, "restored");
        at.remove("gym");
    }
}

/// The server is busy with something else, or gives the same event another version, in the middle of an Undo.
#[test]
fn an_undo_goes_on_after_a_refusal_when_the_event_is_the_same() {
    let at = remote();
    at.control("spread", Some(""));
    put_days(&at, &[11, 14]);
    let before = shown(&at);
    for (control, text) in [
        ("busy", "2 409 0"),
        ("busy", "2 412 0"),
        ("after", "3|=>touch"),
    ] {
        let saved = move_from(&at, 8, 1);
        at.control(control, Some(text));
        at.client
            .restore_event(&at.source, &saved)
            .unwrap_or_else(|e| panic!("{text}: {e}"));
        assert_eq!(shown(&at), before, "{text}");
        settled(&at, text);
    }
}

/// An Undo that stops for good after any of its writes offers Restore, which ends it, also when nobody knows the
/// version of what is there.
#[test]
fn an_undo_that_stopped_half_way_is_ended_by_restore() {
    for known in [true, false] {
        let at = remote();
        at.control("spread", Some(""));
        put_days(&at, &[11, 14]);
        let before = shown(&at);
        // Six and more writes; the others are the repair of two days.
        for writes in 1..=5 {
            let what = format!("after {writes}, version known {known}");
            let saved = move_from(&at, 8, 1);
            at.control("allow", Some(&writes.to_string()));
            let failed = at.client.restore_event_saving(&at.source, &saved);
            at.control("allow", None);
            let mut kept = failed.expect_err(&what).kept.expect(&what);
            if !known {
                kept.unfinished.as_mut().expect(&what).versions = [None, None];
            }
            at.client
                .restore_event(&at.source, &kept)
                .unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!(shown(&at), before, "{what}");
            settled(&at, &what);
        }
    }
}

/// Google gives every part of the event a higher SEQUENCE, and EDS has not heard of it. `title` is a day's new title.
fn raise(at: &Place, title: Option<&str>) {
    let mut files = std::fs::read_dir(at.dir())
        .unwrap()
        .map(|f| f.unwrap().path());
    let file = files
        .find(|p| {
            p.extension().is_some_and(|e| e == "ics")
                && std::fs::read_to_string(p).unwrap().contains("UID:gym\r")
        })
        .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    let lines = text
        .split("\r\n")
        .map(|l| match l.strip_prefix("SEQUENCE:") {
            Some(n) => format!("SEQUENCE:{}", n.parse::<u32>().unwrap() + 4),
            None => l.to_string(),
        });
    let mut text = lines.collect::<Vec<_>>().join("\r\n");
    if let Some(title) = title {
        text = text.replace("SUMMARY:Own 14", &format!("SUMMARY:{title}"));
    }
    std::fs::write(file, text).unwrap();
}

/// How many writes the server refused for a low SEQUENCE.
fn refusals(at: &Place) -> usize {
    let file = at.dir().join("refusals");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    text.lines().count()
}

fn change(at: &Place, what: &str) -> Result<Saved, eds_calendar::Failed> {
    let e = |day: u32| at.on("gym", day);
    let modify = |day: u32, scope: Scope, title: &str, later: i64| {
        let e = e(day);
        let start = e.start + Duration::hours(later);
        let mut d = draft(title, start, start + e.duration);
        d.location = "Hall".into();
        d.repeat = Repeat::Unchanged;
        let saved = at.client.modify_event_saving(&at.source, &e, scope, &d);
        saved.map(|s| s.expect("a way back"))
    };
    match what {
        "a day" => modify(13, Scope::This, "New", 1),
        "title of all" => modify(8, Scope::All, "New", 0),
        "hour of all" => modify(8, Scope::All, "Gym", 1),
        "hour from the 10th" => modify(10, Scope::Following, "Gym", 1),
        "delete a day" => at
            .client
            .remove_event_saving(&at.source, &e(13), Scope::This),
        "delete from the 13th" => {
            at.client
                .remove_event_saving(&at.source, &e(13), Scope::Following)
        }
        "delete all" => at.client.remove_event_saving(&at.source, &e(8), Scope::All),
        _ => unreachable!(),
    }
}

const CHANGES: [&str; 7] = [
    "a day",
    "title of all",
    "hour of all",
    "hour from the 10th",
    "delete a day",
    "delete from the 13th",
    "delete all",
];

#[test]
fn a_change_goes_through_when_the_server_has_raised_the_sequence_since() {
    let at = remote();
    at.control("spread", Some(""));
    for what in CHANGES {
        put_days(&at, &[11, 14]);
        let before = shown(&at);
        assert_eq!(refusals(&at), 0, "{what}: made");
        raise(&at, None);
        let saved = change(&at, what).unwrap_or_else(|f| panic!("{what}: {f}"));
        assert_ne!(shown(&at), before, "{what}");
        assert!(refusals(&at) <= 1, "{what}");
        at.client
            .restore_event(&at.source, &saved)
            .unwrap_or_else(|e| panic!("{what}: undo: {e}"));
        assert_eq!(shown(&at), before, "{what}: undo");
        assert_eq!(refusals(&at), 0, "{what}: undo");
        at.remove("gym");
    }
}

/// The server has another device's change as well: it stays, whether EDS hears of it before the edit or the edit is
/// refused.
#[test]
fn a_change_from_elsewhere_with_a_higher_sequence_stays() {
    let at = remote();
    at.control("spread", Some(""));
    for what in &CHANGES[..5] {
        put_days(&at, &[11, 14]);
        let mut theirs = shown(&at);
        for line in &mut theirs {
            *line = line.replace("Own 14", "Theirs");
        }
        raise(&at, Some("Theirs"));
        let done = change(&at, what);
        let now = shown(&at);
        match done {
            Ok(_) => assert!(
                now.iter().any(|l| l.contains(" Theirs/")),
                "{what}: {now:?}"
            ),
            Err(_) => assert_eq!(now, theirs, "{what}"),
        }
        refusals(&at);
        at.remove("gym");
    }
}
