//! Changes of a repeating event that fail half way, on the private EDS of `tools/test-eds.sh`: the server refuses
//! after some writes, or EDS is killed before one. Whatever happens, the event ends as it was or as it was to
//! be, with every changed day. Run with `tools/test-eds.sh test`.

mod common;

use std::time::Duration as Wait;

use chrono::Duration;
use common::gym::{Place, guests, gym, local, plain, remote};
use common::{draft, utc, wait};
use eds_calendar::{Draft, Event, Failed, Repeat, Saved, Scope};

/// An edit: its name, the day opened, what it reaches, the draft, and how many changed days it takes away.
struct Case {
    name: &'static str,
    day: u32,
    scope: Scope,
    change: fn(&mut Draft),
    drops: usize,
    /// Runs without `RIG_ALL`.
    usual: bool,
}

fn later(d: &mut Draft) {
    d.start += Duration::days(1);
    d.end += Duration::days(1);
}

/// The cases to run: the four that write in different orders, or all with `RIG_ALL=1`.
fn cases() -> impl Iterator<Item = &'static Case> {
    let all = std::env::var_os("RIG_ALL").is_some();
    CASES.iter().filter(move |c| all || c.usual)
}

const CASES: [Case; 7] = [
    Case {
        name: "rename, all",
        day: 8,
        scope: Scope::All,
        change: |d| d.summary = "New".into(),
        drops: 0,
        usual: false,
    },
    Case {
        name: "place, all",
        day: 8,
        scope: Scope::All,
        change: |d| d.location = "Barn".into(),
        drops: 0,
        usual: true,
    },
    Case {
        name: "a day later, all",
        day: 8,
        scope: Scope::All,
        change: later,
        drops: 0,
        usual: true,
    },
    Case {
        name: "a day earlier, all",
        day: 8,
        scope: Scope::All,
        change: |d| {
            d.start -= Duration::days(1);
            d.end -= Duration::days(1);
        },
        drops: 0,
        usual: false,
    },
    // The 8th, 10th, 12th and so on: the 11th goes.
    Case {
        name: "every second day, all",
        day: 8,
        scope: Scope::All,
        change: |d| d.repeat = Repeat::Other("FREQ=DAILY;INTERVAL=2".into()),
        drops: 1,
        usual: false,
    },
    // From the 9th: the 11th moves to the 12th and goes, the 12th to the 13th.
    Case {
        name: "a day later and every second day, all",
        day: 8,
        scope: Scope::All,
        change: |d| {
            later(d);
            d.repeat = Repeat::Other("FREQ=DAILY;INTERVAL=2".into());
        },
        drops: 1,
        usual: true,
    },
    Case {
        name: "rename, this and following",
        day: 14,
        scope: Scope::Following,
        change: |d| d.summary = "New".into(),
        drops: 0,
        usual: true,
    },
];

fn draft_of(e: &Event, case: &Case) -> Draft {
    let mut d = draft(&e.summary, e.start, e.start + e.duration);
    d.location = e.location.clone();
    d.repeat = Repeat::Unchanged;
    (case.change)(&mut d);
    d
}

fn edit(at: &Place, uid: &str, case: &Case) -> Result<Option<Saved>, Failed> {
    let e = at.on(uid, case.day);
    at.client
        .modify_event_saving(&at.source, &e, case.scope, &draft_of(&e, case))
}

fn write_count(at: &Place) -> usize {
    at.puts().len()
}

/// The SEQUENCE of the series in each write of `uid`.
fn sequences(puts: &[String], uid: &str) -> Vec<u32> {
    puts.iter()
        .filter(|p| p.contains(&format!("UID:{uid}\r")))
        .map(|p| {
            let series = p.split("BEGIN:VEVENT").skip(1);
            let series = series.into_iter().find(|b| !b.contains("RECURRENCE-ID"));
            let line = series.unwrap().lines().find(|l| l.starts_with("SEQUENCE:"));
            line.map_or(0, |l| l[9..].trim().parse().unwrap())
        })
        .collect()
}

fn rising(all: &[u32]) -> bool {
    all.is_sorted()
}

/// One row of the table: how it ended.
fn row(
    at: &Place,
    uid: &str,
    case: &str,
    what: &str,
    new: &[String],
    r: &Result<Option<Saved>, Failed>,
) {
    let old = plain(&gym(uid, ""));
    let now = at.held(uid);
    let end = if now == old {
        "old"
    } else if now == new {
        "new"
    } else {
        "NEITHER"
    };
    let said = match r {
        Ok(_) => "saved",
        Err(Failed { kept: None, .. }) => "failed, put back",
        Err(_) => "failed, Restore",
    };
    println!("ROW | {case} | {what} | {said} | {end} |");
    assert!(end != "NEITHER", "{case}, {what}: {now:#?}");
    assert_eq!(end == "new", r.is_ok(), "{case}, {what}");
    assert_eq!(
        at.stored(uid),
        now,
        "{case}, {what}: EDS and the server differ"
    );
    assert_eq!(
        at.copies(),
        1 + usize::from(r.is_ok() && case.contains("following")),
        "{case}, {what}"
    );
}

/// Runs `case` whole, to learn what it leaves and how many writes it takes.
fn whole(at: &Place, case: &Case, uid: &str) -> (Vec<String>, usize) {
    at.add(uid, "");
    at.rig.fail_write(1000);
    let saved = edit(at, uid, case).unwrap().unwrap();
    let writes = 999 - at.rig.writes_left();
    let new = at.held(uid);
    let days = new.iter().filter(|t| t.contains("RECURRENCE-ID")).count();
    let added = saved.modified.as_ref().unwrap().added.as_ref();
    let added = added.map_or(0, |(_, t)| {
        t.iter().filter(|t| t.contains("RECURRENCE-ID")).count()
    });
    assert_eq!(days + added, 3 - case.drops, "{}", case.name);
    at.client.restore_event(&at.source, &saved).unwrap();
    assert_eq!(at.held(uid), plain(&gym(uid, "")), "undo of {}", case.name);
    at.remove(uid);
    (new, writes)
}

fn named(new: &[String], was: &str, uid: &str) -> Vec<String> {
    let mut v: Vec<String> = new
        .iter()
        .map(|t| t.replace(&format!("UID:{was}"), &format!("UID:{uid}")))
        .collect();
    v.sort();
    v
}

fn eds_killed(at: &Place, place: &str) {
    for (n, case) in cases().enumerate() {
        let (new, writes) = whole(at, case, "gym-whole");
        for nth in 1..=writes {
            let uid = format!("gym-{n}-{nth}");
            at.add(&uid, "");
            at.rig.kill_before_write(nth);
            let r = edit(at, &uid, case);
            assert!(!at.rig.clear_fault(), "{}: no write {nth}", case.name);
            let what = format!("{place}, EDS killed before write {nth} of {writes}");
            row(
                at,
                &uid,
                case.name,
                &what,
                &named(&new, "gym-whole", &uid),
                &r,
            );
            at.remove(&uid);
            if case.scope == Scope::Following && r.is_ok() {
                panic!("a killed EDS takes no write");
            }
        }
    }
}

#[test]
fn a_local_series_survives_an_eds_that_dies_before_any_write() {
    eds_killed(&local(), "local");
}

#[test]
fn a_server_series_survives_an_eds_that_dies_before_any_write() {
    eds_killed(&remote(), "server");
}

#[test]
fn a_series_survives_a_server_that_refuses_after_any_write() {
    let at = remote();
    let allow = at.dir().join("allow");
    for (n, case) in cases().enumerate() {
        let (new, writes) = whole(&at, case, "gym-whole");
        for after in 0..writes {
            for soon in [true, false] {
                let uid = format!("gym-{n}-{after}-{soon}");
                at.add(&uid, "");
                let first = write_count(&at);
                std::fs::write(&allow, after.to_string()).unwrap();
                // The server is back while the tries go on, or only after them.
                let back = soon.then(|| {
                    let (allow, puts) = (allow.clone(), at.dir().join("puts"));
                    std::thread::spawn(move || {
                        wait("refusal", || {
                            let taken = std::fs::read_dir(&puts).unwrap().count() - first;
                            (taken >= after).then_some(())
                        });
                        std::thread::sleep(Wait::from_millis(700));
                        std::fs::remove_file(allow).unwrap();
                    })
                });
                let r = edit(&at, &uid, case);
                let when = match back {
                    Some(back) => {
                        back.join().unwrap();
                        "back soon"
                    }
                    None => {
                        std::fs::remove_file(&allow).unwrap();
                        "back later"
                    }
                };
                let failed = r.as_ref().unwrap_err();
                assert_eq!(
                    failed.kept.is_some(),
                    !soon && after > 0,
                    "{} {after}",
                    case.name
                );
                // What a person presses Restore for.
                if let Some(kept) = &failed.kept {
                    at.client.restore_event(&at.source, kept).unwrap();
                }
                let what = format!("server refuses after {after} of {writes}, {when}");
                row(
                    &at,
                    &uid,
                    case.name,
                    &what,
                    &named(&new, "gym-whole", &uid),
                    &r,
                );
                let sent = sequences(&at.puts()[first..], &uid);
                assert!(rising(&sent), "{}, {what}: {sent:?}", case.name);
                at.remove(&uid);
            }
        }
    }
}

/// An undo that the server refuses half way is finished by Restore.
#[test]
fn an_undo_survives_a_server_that_refuses_after_any_write() {
    let at = remote();
    let allow = at.dir().join("allow");
    for (n, case) in cases().enumerate() {
        for after in 0..8 {
            let uid = format!("gym-{n}-{after}");
            at.add(&uid, "");
            let saved = edit(&at, &uid, case).unwrap().unwrap();
            std::fs::write(&allow, after.to_string()).unwrap();
            let r = at.client.restore_event_saving(&at.source, &saved);
            std::fs::remove_file(&allow).unwrap();
            let whole = r.is_ok();
            if let Err(failed) = r {
                let kept = failed.kept.expect("the undo began");
                at.client.restore_event(&at.source, &kept).unwrap();
            }
            println!(
                "ROW | undo: {} | server refuses after {after} | {} | old |",
                case.name,
                if whole { "undone" } else { "failed, Restore" }
            );
            assert_eq!(
                at.held(&uid),
                plain(&gym(&uid, "")),
                "{} {after}",
                case.name
            );
            assert_eq!(at.copies(), 1, "{} {after}", case.name);
            at.remove(&uid);
            if whole {
                break;
            }
        }
    }
}

/// The server stores a write, but its answer never comes.
#[test]
fn a_series_survives_answers_that_never_come() {
    let at = remote();
    let (allow, mute) = (at.dir().join("allow"), at.dir().join("mute"));
    for (n, case) in cases().enumerate() {
        let (_, writes) = whole(&at, case, "gym-whole");
        for after in 0..writes {
            let uid = format!("gym-{n}-{after}");
            at.add(&uid, "");
            std::fs::write(&mute, "").unwrap();
            std::fs::write(&allow, after.to_string()).unwrap();
            let r = edit(&at, &uid, case);
            std::fs::remove_file(&allow).unwrap();
            std::fs::remove_file(&mute).unwrap();
            if let Some(kept) = &r.as_ref().unwrap_err().kept {
                at.client.restore_event(&at.source, kept).unwrap();
            }
            // What the server took shows at the next read of it.
            at.client.refresh(&at.source).unwrap();
            std::thread::sleep(Wait::from_secs(1));
            let what = format!("server silent after {after} of {writes}");
            row(&at, &uid, case.name, &what, &[], &r);
            at.remove(&uid);
        }
    }
}

/// No write that reaches the server leaves out a changed day, and none has a lower SEQUENCE than the last.
#[test]
fn every_state_the_server_sees_has_all_changed_days() {
    let at = remote();
    for (n, case) in CASES.iter().filter(|c| c.drops == 0).enumerate() {
        let uid = format!("gym-{n}");
        at.add(&uid, &guests());
        let first = write_count(&at);
        let saved = edit(&at, &uid, case).unwrap().unwrap();
        let middle = write_count(&at);
        at.client.restore_event(&at.source, &saved).unwrap();
        let puts = at.puts();
        for (step, puts) in [("edit", &puts[first..middle]), ("undo", &puts[middle..])] {
            // A split has the days in either of its two series.
            let mut held: std::collections::HashMap<String, String> = Default::default();
            for put in puts {
                let id = put.lines().find(|l| l.starts_with("UID:")).unwrap();
                held.insert(id.to_string(), put.clone());
                let all: String = held.values().cloned().collect();
                if !held.contains_key(&format!("UID:{uid}")) {
                    continue;
                }
                // The series repeats at any time, or the plain days are gone.
                assert!(
                    put.contains("RRULE:FREQ=DAILY") && !put.contains("EXRULE"),
                    "{}, {step}: the rule is gone",
                    case.name
                );
                for day in ["X-DAY:11", "X-DAY:12", "X-DAY:16"] {
                    assert!(all.contains(day), "{}, {step}: {day} is missing", case.name);
                }
            }
        }
        let sent = sequences(&puts[first..], &uid);
        println!("SEQUENCE | {} | {sent:?} |", case.name);
        assert!(
            rising(&sent) && sent.iter().all(|s| *s >= 3),
            "{}: {sent:?}",
            case.name
        );
        at.remove(&uid);
    }
}

/// An earlier day of a series is on show after it was cut before a changed day.
#[test]
fn a_cut_on_a_server_keeps_the_days_before_it() {
    let at = remote();
    let shown = |at: &Place| {
        let read = at.client.read_calendar(
            &at.source,
            chrono_tz::America::New_York,
            utc(2027, 3, 2),
            utc(2027, 3, 14),
        );
        let mut days: Vec<String> = read
            .unwrap()
            .events
            .iter()
            .map(|e| e.start.format("%d %H").to_string())
            .collect();
        days.sort();
        days
    };
    for remove in [false, true] {
        at.add("gym", "");
        let e = at.on("gym", 14);
        if remove {
            at.client
                .remove_event(&at.source, &e, Scope::Following)
                .unwrap();
        } else {
            edit(&at, "gym", &CASES[6]).unwrap();
        }
        assert_eq!(
            shown(&at),
            ["08 09", "10 09", "11 15", "12 15", "13 09"],
            "{remove}"
        );
        at.remove("gym");
        if !remove {
            let new = at.client.read_calendar(
                &at.source,
                chrono_tz::America::New_York,
                utc(2027, 3, 14),
                utc(2027, 3, 16),
            );
            let new = new.unwrap().events.remove(0);
            at.client
                .remove_event(&at.source, &new, Scope::All)
                .unwrap();
        }
    }
}
