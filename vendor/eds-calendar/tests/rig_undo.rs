//! Undoing a change of times (move, resize) on the private EDS of `tools/test-eds.sh`. Run with
//! `tools/test-eds.sh test`.

mod common;

use chrono::NaiveDateTime;
use common::{Rig, draft, nd, read, source, starts};
use eds_calendar::{Client, Event, Repeat, Saved, Scope, Source};

const WEEKLY: &str = "BEGIN:VEVENT\r\nUID:planning@rig\r\nDTSTAMP:20270301T080000Z\r\n\
SUMMARY:Planning\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
DTEND;TZID=America/New_York:20270303T093000\r\nRRULE:FREQ=WEEKLY;BYDAY=WE\r\n\
ATTENDEE;CN=Priya Nand;PARTSTAT=ACCEPTED:mailto:priya@example.test\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\n";

fn setup(rig: &Rig) -> (Client, Vec<Source>) {
    let c = rig.client();
    let list = c.sources().unwrap();
    c.create_event_text(&source(&list, "Work"), WEEKLY).unwrap();
    (c, list)
}

fn find(c: &Client, list: &[Source], uid: &str, start: NaiveDateTime) -> Event {
    read(c, list, "Work", (3, 1), (4, 15))
        .into_iter()
        .find(|e| e.uid == uid && e.start == start)
        .unwrap_or_else(|| panic!("no {uid} at {start}"))
}

/// Every occurrence in Work: title, start and length in minutes.
fn shown(c: &Client, list: &[Source]) -> Vec<(String, NaiveDateTime, i64)> {
    read(c, list, "Work", (3, 1), (4, 15))
        .into_iter()
        .map(|e| (e.summary, e.start, e.duration.num_minutes()))
        .collect()
}

fn stored(c: &Client, list: &[Source], uid: &str) -> String {
    c.snapshot_event(&source(list, "Work"), uid)
        .unwrap()
        .components
        .join("\n")
        .replace("\r\n ", "")
}

/// Changes the times of `occurrence` to `from`..`to` and returns what undoes it.
fn retime(
    c: &Client,
    list: &[Source],
    occurrence: &Event,
    scope: Scope,
    from: NaiveDateTime,
    to: NaiveDateTime,
) -> Saved {
    let mut d = draft(&occurrence.summary, from, to);
    d.location = occurrence.location.clone();
    d.description = occurrence.description.clone();
    d.repeat = Repeat::Unchanged;
    c.modify_event_saving(&source(list, "Work"), occurrence, scope, &d)
        .unwrap()
        .expect("the change can be undone")
}

fn undo(c: &Client, list: &[Source], saved: &Saved) {
    c.restore_event(&source(list, "Work"), saved).unwrap();
}

#[test]
fn a_moved_event_goes_back_with_its_people_and_alert() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let before = shown(&c, &list);
    let review = find(&c, &list, "review", nd(2027, 3, 11, 10, 0));
    let saved = retime(
        &c,
        &list,
        &review,
        Scope::This,
        nd(2027, 3, 12, 11, 0),
        nd(2027, 3, 12, 13, 0),
    );
    find(&c, &list, "review", nd(2027, 3, 12, 11, 0));
    undo(&c, &list, &saved);
    assert_eq!(shown(&c, &list), before);
    let back = find(&c, &list, "review", nd(2027, 3, 11, 10, 0));
    assert_eq!(back.attendees.len(), 4);
    assert_eq!(
        eds_calendar::alarm::editable(&back.alarms),
        [chrono::Duration::minutes(15)]
    );
}

#[test]
fn one_moved_occurrence_goes_back_into_its_series() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let before = shown(&c, &list);
    let third = find(&c, &list, "planning@rig", nd(2027, 3, 17, 9, 0));
    let saved = retime(
        &c,
        &list,
        &third,
        Scope::This,
        nd(2027, 3, 18, 11, 0),
        nd(2027, 3, 18, 12, 0),
    );
    assert_ne!(shown(&c, &list), before);
    undo(&c, &list, &saved);
    assert_eq!(shown(&c, &list), before);
    let text = stored(&c, &list, "planning@rig");
    assert!(
        !text.contains("EXDATE") && !text.contains("RECURRENCE-ID"),
        "{text}"
    );
}

#[test]
fn an_occurrence_moved_twice_goes_back_to_where_it_was_the_first_time() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let before = shown(&c, &list);
    let moved = find(&c, &list, "standup", nd(2027, 3, 4, 10, 0));
    let saved = retime(
        &c,
        &list,
        &moved,
        Scope::This,
        nd(2027, 3, 4, 14, 0),
        nd(2027, 3, 4, 14, 15),
    );
    undo(&c, &list, &saved);
    assert_eq!(shown(&c, &list), before);
}

#[test]
fn a_shifted_series_goes_back_with_its_skipped_and_moved_days() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let before = shown(&c, &list);
    let monday = find(&c, &list, "standup", nd(2027, 3, 1, 9, 0));
    let saved = retime(
        &c,
        &list,
        &monday,
        Scope::All,
        nd(2027, 3, 1, 11, 0),
        nd(2027, 3, 1, 11, 30),
    );
    assert_ne!(shown(&c, &list), before);
    undo(&c, &list, &saved);
    assert_eq!(shown(&c, &list), before);
}

#[test]
fn a_split_series_becomes_one_again() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let fourth = find(&c, &list, "planning@rig", nd(2027, 3, 24, 9, 0));
    retime(
        &c,
        &list,
        &fourth,
        Scope::This,
        nd(2027, 3, 24, 15, 0),
        nd(2027, 3, 24, 15, 30),
    );
    let before = shown(&c, &list);
    let third = find(&c, &list, "planning@rig", nd(2027, 3, 17, 9, 0));
    let saved = retime(
        &c,
        &list,
        &third,
        Scope::Following,
        nd(2027, 3, 17, 10, 0),
        nd(2027, 3, 17, 10, 45),
    );
    assert_ne!(shown(&c, &list), before);
    undo(&c, &list, &saved);
    assert_eq!(shown(&c, &list), before);
}

#[test]
fn a_change_made_since_is_not_overwritten() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let review = find(&c, &list, "review", nd(2027, 3, 11, 10, 0));
    let saved = retime(
        &c,
        &list,
        &review,
        Scope::This,
        nd(2027, 3, 12, 11, 0),
        nd(2027, 3, 12, 12, 0),
    );
    // Someone else renames the event.
    let now = find(&c, &list, "review", nd(2027, 3, 12, 11, 0));
    let mut d = draft(
        "Design review (room changed)",
        nd(2027, 3, 12, 11, 0),
        nd(2027, 3, 12, 12, 0),
    );
    d.location = "Lab".into();
    c.modify_event(&source(&list, "Work"), &now, Scope::This, &d)
        .unwrap();
    let after = shown(&c, &list);
    let err = c.restore_event(&source(&list, "Work"), &saved).unwrap_err();
    assert_eq!(err.0, "changed");
    assert_eq!(shown(&c, &list), after);
}

#[test]
fn a_split_whose_new_series_was_edited_since_is_left_alone() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let third = find(&c, &list, "planning@rig", nd(2027, 3, 17, 9, 0));
    let saved = retime(
        &c,
        &list,
        &third,
        Scope::Following,
        nd(2027, 3, 17, 10, 0),
        nd(2027, 3, 17, 10, 45),
    );
    let later = read(&c, &list, "Work", (3, 24), (3, 25))
        .into_iter()
        .find(|e| e.summary == "Planning")
        .unwrap();
    let d = draft(
        "Planning (edited)",
        nd(2027, 3, 24, 10, 0),
        nd(2027, 3, 24, 10, 45),
    );
    c.modify_event(&source(&list, "Work"), &later, Scope::This, &d)
        .unwrap();
    let after = shown(&c, &list);
    let err = c.restore_event(&source(&list, "Work"), &saved).unwrap_err();
    assert_eq!(err.0, "changed");
    assert_eq!(shown(&c, &list), after);
    assert_eq!(
        starts(
            &read(&c, &list, "Work", (3, 24), (3, 25)),
            "Planning (edited)"
        )
        .len(),
        1
    );
}

#[test]
fn an_event_deleted_since_is_not_brought_back() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let review = find(&c, &list, "review", nd(2027, 3, 11, 10, 0));
    let saved = retime(
        &c,
        &list,
        &review,
        Scope::This,
        nd(2027, 3, 12, 11, 0),
        nd(2027, 3, 12, 12, 0),
    );
    let now = find(&c, &list, "review", nd(2027, 3, 12, 11, 0));
    c.remove_event(&source(&list, "Work"), &now, Scope::This)
        .unwrap();
    let err = c.restore_event(&source(&list, "Work"), &saved).unwrap_err();
    assert_eq!(err.0, "changed");
    assert!(
        read(&c, &list, "Work", (3, 1), (3, 20))
            .iter()
            .all(|e| e.uid != "review")
    );
}
