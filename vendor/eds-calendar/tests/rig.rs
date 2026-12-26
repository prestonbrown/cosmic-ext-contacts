//! Tests against a private EDS started by `tools/test-eds.sh` (see its header for the fixture).
//! Run them with `tools/test-eds.sh test`; `cargo test` does not build them.
//!
//! The rig has: Work (orange, in the account river@example.test) with a weekday standup that has
//! one skipped day and one moved day, and a meeting with attendees; Family (green); Hidden (disabled);
//! Holidays (blue, a read-only file); Chores (a task list); and the built-in Personal calendar.

mod common;

use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime};
use chrono_tz::America::New_York;
use common::{Rig, draft, nd, read, source, starts, utc};
use eds_calendar::{Answer, Client, Config, Kind, Reply, Request, Source, Status, start};

#[test]
fn sources_come_with_colors_enabled_state_accounts_and_kinds() {
    let rig = Rig::start();
    let list = rig.client().sources().unwrap();
    let work = source(&list, "Work");
    assert_eq!(work.kind, Kind::Calendar);
    assert_eq!(work.color.as_deref(), Some("#e66100"));
    assert!(work.enabled);
    assert_eq!(work.account, "river@example.test");
    assert_eq!(work.backend, "local");
    assert_eq!(source(&list, "Family").color.as_deref(), Some("#33d17a"));
    let hidden = source(&list, "Hidden");
    assert!(!hidden.enabled);
    assert_eq!(hidden.color.as_deref(), Some("#9141ac"));
    let chores = source(&list, "Chores");
    assert_eq!(chores.kind, Kind::TaskList);
    assert_eq!(chores.color.as_deref(), Some("#f6d32d"));
    // The calendars EDS makes itself (Personal, Birthdays) belong to this computer and come first.
    let personal = source(&list, "Personal");
    assert_eq!(personal.kind, Kind::Calendar);
    assert_eq!(personal.account, "");
    let first_with_account = list.iter().position(|s| !s.account.is_empty()).unwrap();
    assert!(
        list[..first_with_account]
            .iter()
            .any(|s| s.uid == personal.uid)
    );
    assert!(
        list[first_with_account..]
            .iter()
            .all(|s| !s.account.is_empty())
    );
    // Account sources and address books are not calendars.
    assert!(list.iter().all(|s| s.uid != "rig-acct"));
}

#[test]
fn a_weekly_series_expands_with_a_skipped_and_a_moved_day() {
    let rig = Rig::start();
    let c = rig.client();
    let work = source(&c.sources().unwrap(), "Work");
    // Mon 1 to Sun 7 March 2027, in UTC. Wed 3 is skipped; Thu 4 moved from 09:00 to 10:00.
    let read = c
        .read_calendar(&work, New_York, utc(2027, 3, 1), utc(2027, 3, 8))
        .unwrap();
    let mut starts: Vec<NaiveDateTime> = read
        .events
        .iter()
        .filter(|e| e.summary == "Standup")
        .map(|e| e.start)
        .collect();
    starts.sort();
    assert_eq!(
        starts,
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 2, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
    assert!(read.events.iter().all(|e| e.source == work.uid));
    assert!(read.events.iter().all(|e| e.repeats));
    assert!(read.writable);
}

#[test]
fn only_the_events_in_the_range_come_back() {
    let rig = Rig::start();
    let c = rig.client();
    let work = source(&c.sources().unwrap(), "Work");
    // 12 March is a Friday: one standup, and the review on the 11th is out of range.
    let read = c
        .read_calendar(&work, New_York, utc(2027, 3, 12), utc(2027, 3, 13))
        .unwrap();
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].summary, "Standup");
}

#[test]
fn an_event_carries_its_people_link_alarm_and_notes() {
    let rig = Rig::start();
    let c = rig.client();
    let work = source(&c.sources().unwrap(), "Work");
    let read = c
        .read_calendar(&work, New_York, utc(2027, 3, 11), utc(2027, 3, 12))
        .unwrap();
    let e = read
        .events
        .iter()
        .find(|e| e.summary == "Quarterly design review")
        .expect("the review is listed");
    // Daylight time begins on the 14th, so on the 11th New York is UTC-5.
    assert_eq!(e.start_utc().to_rfc3339(), "2027-03-11T15:00:00+00:00");
    assert_eq!(e.duration, chrono::Duration::minutes(90));
    assert_eq!(e.location, "Harbor Room");
    assert_eq!(e.description, "Agenda: Q2 roadmap, sidebar redesign.");
    assert_eq!(e.conference, "https://meet.example.test/qdr-4821");
    assert_eq!(
        eds_calendar::alarm::editable(&e.alarms),
        [chrono::Duration::minutes(15)]
    );
    assert_eq!(e.status, Status::Confirmed);
    assert!(!e.repeats);
    let organizer = e.organizer.as_ref().unwrap();
    assert_eq!(organizer.name, "Tomas Reyes");
    assert_eq!(organizer.email, "tomas@example.test");
    let replies: Vec<(&str, Answer)> = e
        .attendees
        .iter()
        .map(|p| (p.email.as_str(), p.reply))
        .collect();
    assert_eq!(
        replies,
        [
            ("tomas@example.test", Answer::Accepted),
            ("priya@example.test", Answer::Accepted),
            ("lena@example.test", Answer::Tentative),
            ("river@example.test", Answer::NeedsAction),
        ]
    );
}

#[test]
fn an_all_day_event_keeps_its_dates_in_any_zone() {
    let rig = Rig::start();
    let c = rig.client();
    let family = source(&c.sources().unwrap(), "Family");
    let read = c
        .read_calendar(&family, New_York, utc(2027, 3, 7), utc(2027, 3, 14))
        .unwrap();
    let brk = read
        .events
        .iter()
        .find(|e| e.summary == "Spring break")
        .expect("the break is listed");
    assert!(brk.all_day);
    let (from, to) = brk.local_span(chrono_tz::Asia::Tokyo);
    assert_eq!((from, to), (nd(2027, 3, 8, 0, 0), nd(2027, 3, 11, 0, 0)));
    // A timed event moves with the zone it is shown in: 17:00 New York is 07:00 next day in Tokyo.
    let dinner = read
        .events
        .iter()
        .find(|e| e.summary == "Family dinner")
        .unwrap();
    assert_eq!(
        dinner.local_span(chrono_tz::Asia::Tokyo).0,
        nd(2027, 3, 8, 7, 0)
    );
}

/// Reads and watchers that open the same fresh calendars at once, as an app does at start-up, all
/// see the writable calendars as writable.
#[test]
fn reads_and_watches_opening_the_same_calendars_at_once_keep_them_writable() {
    let rig = Rig::start();
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    let list = rig.client().sources().unwrap();
    let shown: Vec<Source> = ["Personal", "Work", "Family", "Holidays"]
        .iter()
        .map(|n| source(&list, n))
        .collect();
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (bus, shown) = (rig.bus.clone(), shown.clone());
            std::thread::spawn(move || {
                let c = Client::connect(Some(&bus), Duration::from_secs(30)).unwrap();
                shown
                    .iter()
                    .map(|s| {
                        let r = c.read_calendar(s, New_York, utc(2027, 3, 1), utc(2027, 4, 1));
                        (s.name.clone(), r.unwrap().writable)
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    handle.send(Request::Watch(shown.clone()));
    handle.send(Request::Events {
        seq: 1,
        from: utc(2027, 3, 1),
        to: utc(2027, 4, 1),
        zone: New_York,
        sources: shown.clone(),
    });
    let r = loop {
        match handle.replies().recv_blocking().unwrap() {
            Reply::Events(r) => break r,
            Reply::SourcesChanged | Reply::Changed(_) => {}
            _ => panic!("expected events"),
        }
    };
    let mut seen: Vec<(String, bool)> = r
        .calendars
        .iter()
        .map(|(uid, res)| {
            let name = shown.iter().find(|s| &s.uid == uid).unwrap().name.clone();
            (name, res.as_ref().unwrap().writable)
        })
        .collect();
    for t in threads {
        seen.extend(t.join().unwrap());
    }
    for (name, writable) in seen {
        assert_eq!(writable, name != "Holidays", "{name}");
    }
}

#[test]
fn a_read_only_calendar_says_so() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let read = c
        .read_calendar(
            &source(&list, "Holidays"),
            New_York,
            utc(2027, 3, 1),
            utc(2027, 4, 1),
        )
        .unwrap();
    assert!(!read.writable);
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].summary, "Spring festival");
}

#[test]
fn the_built_in_calendar_is_read() {
    let rig = Rig::start();
    let c = rig.client();
    let personal = source(&c.sources().unwrap(), "Personal");
    let read = c
        .read_calendar(&personal, New_York, utc(2027, 3, 9), utc(2027, 3, 10))
        .unwrap();
    assert_eq!(read.events.len(), 1);
    assert_eq!(read.events[0].summary, "Dentist");
}

#[test]
fn a_task_list_is_not_read_as_a_calendar() {
    let rig = Rig::start();
    let c = rig.client();
    let chores = source(&c.sources().unwrap(), "Chores");
    let r = c.read_calendar(&chores, New_York, utc(2027, 3, 1), utc(2027, 4, 1));
    assert_eq!(r.unwrap_err().0, "not-a-calendar");
}

#[test]
fn the_worker_answers_sources_and_events_and_echoes_the_sequence() {
    let rig = Rig::start();
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Sources);
    // The registry's own start-up signals may come first.
    let list = loop {
        match handle.replies().recv_blocking().unwrap() {
            Reply::Sources(Ok(list)) => break list,
            Reply::SourcesChanged | Reply::Changed(_) => {}
            _ => panic!("expected the sources"),
        }
    };
    let shown: Vec<Source> = ["Work", "Family"]
        .iter()
        .map(|n| source(&list, n))
        .collect();
    handle.send(Request::Events {
        seq: 7,
        from: utc(2027, 3, 8),
        to: utc(2027, 3, 15),
        zone: New_York,
        sources: shown.clone(),
    });
    // The registry's own start-up signals may come first.
    let r = loop {
        match handle.replies().recv_blocking().unwrap() {
            Reply::Events(r) => break r,
            Reply::SourcesChanged | Reply::Changed(_) => {}
            _ => panic!("expected events"),
        }
    };
    assert_eq!(r.seq, 7);
    let names: Vec<&str> = r.calendars.iter().map(|(u, _)| u.as_str()).collect();
    assert_eq!(names, [shown[0].uid.as_str(), shown[1].uid.as_str()]);
    let count = |i: usize| r.calendars[i].1.as_ref().unwrap().events.len();
    // Work: five standups (Mon 8 to Fri 12) and the review. Family: the break; the dinner on the
    // 7th at 17:00 New York is 22:00 UTC that day, before the range.
    assert_eq!(count(0), 6);
    assert_eq!(count(1), 1);
}

#[test]
fn a_bus_that_is_not_there_gives_an_error_reply_not_a_hang() {
    let handle = start(Config {
        bus_address: Some("unix:path=/nonexistent/calendar-rig/bus".into()),
        call_timeout: Duration::from_secs(5),
        ..Config::default()
    });
    handle.send(Request::Sources);
    let Reply::Sources(r) = handle.replies().recv_blocking().unwrap() else {
        panic!("expected sources");
    };
    assert!(r.is_err());
}

// ---- writing ----

use eds_calendar::{Op, Repeat, Scope};

#[test]
fn a_created_event_reads_back_with_its_times_and_text() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let family = source(&list, "Family");
    let mut d = draft(
        "Picnic, with friends",
        nd(2027, 3, 20, 12, 0),
        nd(2027, 3, 20, 14, 30),
    );
    d.location = "The park".into();
    d.description = "Bring a blanket;\nand food".into();
    let uid = c.create_event(&family, &d).unwrap();
    let got = read(&c, &list, "Family", (3, 20), (3, 22));
    assert_eq!(got.len(), 1);
    let e = &got[0];
    assert_eq!(e.uid, uid);
    assert_eq!(e.summary, "Picnic, with friends");
    assert_eq!(e.location, "The park");
    assert_eq!(e.description, "Bring a blanket;\nand food");
    assert_eq!(e.start, nd(2027, 3, 20, 12, 0));
    assert_eq!(e.tz, New_York);
    assert_eq!(e.duration, chrono::Duration::minutes(150));
    assert!(!e.repeats);
}

#[test]
fn a_created_all_day_repeating_event_expands() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let mut d = draft("Trash day", nd(2027, 3, 2, 0, 0), nd(2027, 3, 3, 0, 0));
    d.all_day = true;
    d.repeat = Repeat::Weekly;
    c.create_event(&source(&list, "Family"), &d).unwrap();
    let got = read(&c, &list, "Family", (3, 1), (3, 23));
    let days: Vec<_> = got
        .iter()
        .filter(|e| e.summary == "Trash day")
        .map(|e| e.start)
        .collect();
    assert_eq!(
        days,
        [
            nd(2027, 3, 2, 0, 0),
            nd(2027, 3, 9, 0, 0),
            nd(2027, 3, 16, 0, 0)
        ]
    );
    assert!(
        got.iter()
            .filter(|e| e.summary == "Trash day")
            .all(|e| e.all_day && e.repeats)
    );
}

#[test]
fn editing_a_single_event_keeps_its_people_and_alarm() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let review = read(&c, &list, "Work", (3, 11), (3, 12))
        .into_iter()
        .find(|e| e.summary == "Quarterly design review")
        .unwrap();
    let mut d = draft(
        "Design review (moved)",
        nd(2027, 3, 11, 13, 0),
        nd(2027, 3, 11, 14, 0),
    );
    d.location = "Atrium".into();
    c.modify_event(&work, &review, Scope::All, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 11), (3, 12));
    let e = after
        .iter()
        .find(|e| e.summary == "Design review (moved)")
        .unwrap();
    assert_eq!(e.start, nd(2027, 3, 11, 13, 0));
    assert_eq!(e.duration, chrono::Duration::minutes(60));
    assert_eq!(e.location, "Atrium");
    assert_eq!(e.description, "");
    assert_eq!(e.attendees.len(), 4);
    assert_eq!(
        eds_calendar::alarm::editable(&e.alarms),
        [chrono::Duration::minutes(15)]
    );
    assert_eq!(e.conference, "https://meet.example.test/qdr-4821");
    assert!(after.iter().all(|e| e.summary != "Quarterly design review"));
}

fn standup(c: &Client, list: &[Source], day: u32) -> eds_calendar::Event {
    read(c, list, "Work", (3, 1), (3, 8))
        .into_iter()
        .find(|e| {
            e.summary == "Standup"
                && e.start.date() == NaiveDate::from_ymd_opt(2027, 3, day).unwrap()
        })
        .unwrap_or_else(|| panic!("no standup on {day} March"))
}

#[test]
fn editing_one_occurrence_leaves_the_series_alone() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let tue = standup(&c, &list, 2);
    let d = draft(
        "Standup (late)",
        nd(2027, 3, 2, 14, 0),
        nd(2027, 3, 2, 14, 15),
    );
    c.modify_event(&work, &tue, Scope::This, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 8));
    assert_eq!(
        starts(&after, "Standup"),
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
    assert_eq!(starts(&after, "Standup (late)"), [nd(2027, 3, 2, 14, 0)]);
}

#[test]
fn editing_all_events_moves_every_occurrence_but_keeps_the_exceptions() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let tue = standup(&c, &list, 2);
    let mut d = draft("Daily sync", nd(2027, 3, 2, 9, 30), nd(2027, 3, 2, 9, 45));
    d.repeat = Repeat::Weekdays;
    c.modify_event(&work, &tue, Scope::All, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 8));
    // The skipped Wednesday stays skipped; Thursday's moved instance had the series' title, so it
    // takes the new one and moves with the series: 10:00 became 10:30.
    assert_eq!(
        starts(&after, "Daily sync"),
        [
            nd(2027, 3, 1, 9, 30),
            nd(2027, 3, 2, 9, 30),
            nd(2027, 3, 4, 10, 30),
            nd(2027, 3, 5, 9, 30)
        ]
    );
    assert_eq!(
        after
            .iter()
            .filter(|e| e.summary == "Daily sync" || e.summary == "Standup")
            .count(),
        4
    );
    assert!(starts(&after, "Standup").is_empty());
}

#[test]
fn removing_one_occurrence_skips_that_day_only() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let tue = standup(&c, &list, 2);
    c.remove_event(&source(&list, "Work"), &tue, Scope::This)
        .unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 8));
    assert_eq!(
        starts(&after, "Standup"),
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
}

#[test]
fn removing_all_events_removes_the_series() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let tue = standup(&c, &list, 2);
    c.remove_event(&source(&list, "Work"), &tue, Scope::All)
        .unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 15));
    assert!(after.iter().all(|e| e.summary != "Standup"));
    assert!(after.iter().any(|e| e.summary == "Quarterly design review"));
}

#[test]
fn a_single_event_is_removed() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let dentist = read(&c, &list, "Personal", (3, 9), (3, 10)).remove(0);
    c.remove_event(&source(&list, "Personal"), &dentist, Scope::This)
        .unwrap();
    assert!(read(&c, &list, "Personal", (3, 9), (3, 10)).is_empty());
}

#[test]
fn writing_to_a_read_only_calendar_fails_with_an_error_code() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let d = draft("Nope", nd(2027, 3, 17, 9, 0), nd(2027, 3, 17, 10, 0));
    let err = c.create_event(&source(&list, "Holidays"), &d).unwrap_err();
    assert!(!err.0.is_empty());
    assert!(
        read(&c, &list, "Holidays", (3, 17), (3, 18))
            .iter()
            .all(|e| e.summary != "Nope")
    );
}

fn next_reply(h: &eds_calendar::Handle, secs: u64) -> Option<Reply> {
    h.replies().recv_blocking_timeout(Duration::from_secs(secs))
}

trait RecvTimeout {
    fn recv_blocking_timeout(&self, d: Duration) -> Option<Reply>;
}

impl RecvTimeout for eds_calendar::Receiver<Reply> {
    fn recv_blocking_timeout(&self, d: Duration) -> Option<Reply> {
        let end = std::time::Instant::now() + d;
        while std::time::Instant::now() < end {
            if let Ok(r) = self.try_recv() {
                return Some(r);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }
}

#[test]
fn a_change_by_another_program_is_reported_and_a_write_is_answered() {
    let rig = Rig::start();
    let other = rig.client();
    let list = other.sources().unwrap();
    let family = source(&list, "Family");
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![family.clone()]));
    // The watcher needs a moment to load its view; the initial load itself must not be reported.
    std::thread::sleep(Duration::from_secs(2));
    assert!(next_reply(&handle, 1).is_none_or(|r| !matches!(r, Reply::Changed(_))));
    let t = std::time::Instant::now();
    other
        .create_event(
            &family,
            &draft(
                "From elsewhere",
                nd(2027, 3, 21, 9, 0),
                nd(2027, 3, 21, 10, 0),
            ),
        )
        .unwrap();
    let mut changed = false;
    while let Some(r) = next_reply(&handle, 5) {
        if let Reply::Changed(uid) = r {
            assert_eq!(uid, family.uid);
            changed = true;
            break;
        }
    }
    assert!(changed, "no change was reported");
    assert!(t.elapsed() < Duration::from_secs(5));

    // An edit sent through the worker is answered with its id, and also reported as a change.
    handle.send(Request::Write {
        id: 41,
        op: Box::new(Op::Create {
            source: family.clone(),
            draft: draft(
                "Through the worker",
                nd(2027, 3, 22, 9, 0),
                nd(2027, 3, 22, 10, 0),
            ),
        }),
    });
    let (mut written, mut changed) = (false, false);
    while !(written && changed) {
        match next_reply(&handle, 5).expect("replies keep coming") {
            Reply::Written { id, result, .. } => {
                assert_eq!(id, 41);
                assert!(result.is_ok());
                written = true;
            }
            Reply::Changed(_) => changed = true,
            _ => {}
        }
    }
    let got = read(&other, &list, "Family", (3, 22), (3, 23));
    assert_eq!(got.len(), 1);
}

#[test]
fn a_new_calendar_is_reported_as_a_change_of_sources() {
    let rig = Rig::start();
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(Vec::new()));
    std::thread::sleep(Duration::from_secs(2));
    while next_reply(&handle, 1).is_some() {}
    std::fs::write(
        rig.dir.join("config/evolution/sources/rig-new.source"),
        "[Data Source]\nDisplayName=Added later\nEnabled=true\n\n[Calendar]\nBackendName=local\nColor=#ff0000\n",
    )
    .unwrap();
    let mut seen = false;
    while let Some(r) = next_reply(&handle, 10) {
        if matches!(r, Reply::SourcesChanged) {
            seen = true;
            break;
        }
    }
    assert!(seen, "no source change was reported");
}

#[test]
fn moving_all_events_to_another_day_moves_the_weekdays_the_series_repeats_on() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let mon = standup(&c, &list, 1);
    let mut d = draft("Standup", nd(2027, 3, 2, 10, 0), nd(2027, 3, 2, 10, 15));
    d.repeat = Repeat::Weekdays;
    c.modify_event(&work, &mon, Scope::All, &d).unwrap();
    // Monday to Friday became Tuesday to Saturday, an hour later. The skipped Wednesday is now the
    // skipped Thursday, and the moved Thursday instance is the moved Friday one (an hour after its slot).
    let after = read(&c, &list, "Work", (3, 1), (3, 15));
    let got = starts(&after, "Standup");
    assert_eq!(
        got,
        [
            nd(2027, 3, 2, 10, 0),
            nd(2027, 3, 3, 10, 0),
            nd(2027, 3, 5, 11, 0),
            nd(2027, 3, 6, 10, 0),
            nd(2027, 3, 9, 10, 0),
            nd(2027, 3, 10, 10, 0),
            nd(2027, 3, 11, 10, 0),
            nd(2027, 3, 12, 10, 0),
            nd(2027, 3, 13, 10, 0),
        ]
    );
}

#[test]
fn moving_one_occurrence_later_in_the_series_keeps_its_title() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let tue = read(&c, &list, "Work", (3, 8), (3, 15))
        .into_iter()
        .find(|e| e.summary == "Standup" && e.start == nd(2027, 3, 9, 9, 0))
        .unwrap();
    let mut d = draft("Standup", nd(2027, 3, 9, 10, 15), nd(2027, 3, 9, 10, 30));
    d.repeat = Repeat::Weekdays;
    c.modify_event(&work, &tue, Scope::This, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 8), (3, 15));
    assert_eq!(
        starts(&after, "Standup"),
        [
            nd(2027, 3, 8, 9, 0),
            nd(2027, 3, 9, 10, 15),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 11, 9, 0),
            nd(2027, 3, 12, 9, 0)
        ]
    );
}

#[test]
fn an_edit_is_visible_to_other_readers_while_a_watcher_is_running() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![work.clone()]));
    std::thread::sleep(Duration::from_secs(2));
    let tue = read(&c, &list, "Work", (3, 8), (3, 15))
        .into_iter()
        .find(|e| e.summary == "Standup" && e.start == nd(2027, 3, 9, 9, 0))
        .unwrap();
    let mut d = draft("Standup", nd(2027, 3, 9, 10, 15), nd(2027, 3, 9, 10, 30));
    d.repeat = Repeat::Weekdays;
    c.modify_event(&work, &tue, Scope::This, &d).unwrap();
    let other = rig.client();
    let after = read(&other, &list, "Work", (3, 8), (3, 15));
    assert!(
        starts(&after, "Standup").contains(&nd(2027, 3, 9, 10, 15)),
        "{:?}",
        starts(&after, "Standup")
    );
}

#[test]
fn removing_one_occurrence_of_a_series_in_another_zone_removes_it() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    c.create_event_text(
        &work,
        "BEGIN:VEVENT\r\nUID:la@rig\r\nDTSTAMP:20270301T000000Z\r\nSUMMARY:West coast sync\r\n\
         DTSTART;TZID=America/Los_Angeles:20270322T090000\r\nDTEND;TZID=America/Los_Angeles:20270322T100000\r\n\
         RRULE:FREQ=DAILY;COUNT=4\r\nEND:VEVENT\r\n",
    )
    .unwrap();
    // Read on a New York computer: 09:00 in Los Angeles is 12:00 there.
    let find = |c: &Client| {
        c.read_calendar(&work, New_York, utc(2027, 3, 22), utc(2027, 3, 27))
            .unwrap()
            .events
            .into_iter()
            .filter(|e| e.summary == "West coast sync")
            .collect::<Vec<_>>()
    };
    let before = find(&c);
    assert_eq!(before.len(), 4);
    c.remove_event(&work, &before[1], Scope::This).unwrap();
    let after = find(&c);
    assert_eq!(after.len(), 3);
    assert!(after.iter().all(|e| e.start_utc() != before[1].start_utc()));
}
