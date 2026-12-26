//! "This and following" edits and deletes, moving an event to another calendar, and restoring a removed
//! event, on the private EDS of `tools/test-eds.sh`. Run with `tools/test-eds.sh test`.
//!
//! Dates: New York changes to daylight time on 14 March 2027, so a Wednesday series that starts on
//! 3 March has its third occurrence (17 March) on the other side of the change.

mod common;

use common::{Rig, draft, nd, read, source, starts};
use eds_calendar::{Client, Event, Repeat, Scope, Source};

const WEEKLY: &str = "BEGIN:VEVENT\r\nUID:planning@rig\r\nDTSTAMP:20270301T080000Z\r\n\
SUMMARY:Planning\r\nLOCATION:Harbor Room\r\n\
DTSTART;TZID=America/New_York:20270303T090000\r\nDTEND;TZID=America/New_York:20270303T093000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\n\
ORGANIZER;CN=Tomas Reyes:mailto:tomas@example.test\r\n\
ATTENDEE;CN=Priya Nand;PARTSTAT=ACCEPTED:mailto:priya@example.test\r\n\
ATTENDEE;CN=Lena Holt;PARTSTAT=TENTATIVE:mailto:lena@example.test\r\n\
X-APP-NOTE:keep-me\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\n";

fn setup(rig: &Rig) -> (Client, Vec<Source>) {
    let c = rig.client();
    let list = c.sources().unwrap();
    c.create_event_text(&source(&list, "Work"), WEEKLY).unwrap();
    (c, list)
}

fn planning(c: &Client, list: &[Source], day: u32) -> Event {
    read(c, list, "Work", (3, 1), (4, 1))
        .into_iter()
        .find(|e| {
            e.summary == "Planning"
                && e.start.date().format("%d").to_string() == format!("{day:02}")
        })
        .unwrap_or_else(|| panic!("no planning on {day} March"))
}

/// The stored text of every component of `uid`, unfolded.
fn stored(c: &Client, list: &[Source], name: &str, uid: &str) -> String {
    c.snapshot_event(&source(list, name), uid)
        .unwrap()
        .components
        .join("\n")
        .replace("\r\n ", "")
}

fn uids_named(events: &[Event], summary: &str) -> Vec<String> {
    let mut v: Vec<String> = events
        .iter()
        .filter(|e| e.summary == summary)
        .map(|e| e.uid.clone())
        .collect();
    v.sort();
    v.dedup();
    v
}

#[test]
fn editing_this_and_following_cuts_the_old_series_and_starts_a_new_one_with_everything() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let mut d = draft(
        "Planning v2",
        nd(2027, 3, 17, 10, 0),
        nd(2027, 3, 17, 10, 45),
    );
    d.repeat = Repeat::Unchanged;
    d.location = "Harbor Room".into();
    c.modify_event(&work, &third, Scope::Following, &d).unwrap();

    let after = read(&c, &list, "Work", (3, 1), (4, 1));
    assert_eq!(
        starts(&after, "Planning"),
        [nd(2027, 3, 3, 9, 0), nd(2027, 3, 10, 9, 0)]
    );
    assert_eq!(
        starts(&after, "Planning v2"),
        [
            nd(2027, 3, 17, 10, 0),
            nd(2027, 3, 24, 10, 0),
            nd(2027, 3, 31, 10, 0)
        ]
    );
    // 10:00 on the 17th is daylight time: 14:00 UTC.
    let first_new = after.iter().find(|e| e.summary == "Planning v2").unwrap();
    assert_eq!(
        first_new.start_utc().to_rfc3339(),
        "2027-03-17T14:00:00+00:00"
    );
    assert_eq!(first_new.duration, chrono::Duration::minutes(45));

    // The old series ends one second before the split occurrence (09:00 daylight time is 13:00 UTC);
    // EDS stores the rule parts in its own order.
    let old = stored(&c, &list, "Work", "planning@rig");
    assert!(
        old.contains("RRULE:FREQ=WEEKLY;UNTIL=20270317T125959Z;BYDAY=WE"),
        "{old}"
    );
    // The new series has its own UID and keeps people, alert, location and extension property.
    let new_uid = uids_named(&after, "Planning v2").remove(0);
    assert_ne!(new_uid, "planning@rig");
    let new = stored(&c, &list, "Work", &new_uid);
    assert!(
        new.contains("DTSTART;TZID=America/New_York:20270317T100000"),
        "{new}"
    );
    assert!(
        new.contains("RRULE:FREQ=WEEKLY;BYDAY=WE\n")
            || new.contains("RRULE:FREQ=WEEKLY;BYDAY=WE\r"),
        "{new}"
    );
    assert!(new.contains("X-APP-NOTE:keep-me"), "{new}");
    assert!(new.contains("mailto:priya@example.test") && new.contains("mailto:lena@example.test"));
    assert!(new.contains("TRIGGER:-PT10M"), "{new}");
    assert_eq!(first_new.attendees.len(), 2);
    assert_eq!(
        eds_calendar::alarm::editable(&first_new.alarms),
        [chrono::Duration::minutes(10)]
    );
    assert_eq!(first_new.location, "Harbor Room");
}

#[test]
fn a_moved_instance_and_a_skipped_day_after_the_split_follow_the_new_series() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    // 24 March becomes its own instance, 31 March is skipped.
    let d24 = planning(&c, &list, 24);
    c.modify_event(
        &work,
        &d24,
        Scope::This,
        &draft("One-off", nd(2027, 3, 24, 9, 0), nd(2027, 3, 24, 9, 30)),
    )
    .unwrap();
    let d31 = planning(&c, &list, 31);
    c.remove_event(&work, &d31, Scope::This).unwrap();
    // Split on the 17th and move the series an hour later.
    let third = planning(&c, &list, 17);
    let mut d = draft("Planning", nd(2027, 3, 17, 10, 0), nd(2027, 3, 17, 10, 30));
    d.repeat = Repeat::Unchanged;
    c.modify_event(&work, &third, Scope::Following, &d).unwrap();

    let after = read(&c, &list, "Work", (3, 1), (4, 15));
    assert_eq!(
        starts(&after, "Planning"),
        [
            nd(2027, 3, 3, 9, 0),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 17, 10, 0),
            nd(2027, 4, 7, 10, 0),
            nd(2027, 4, 14, 10, 0)
        ]
    );
    assert_eq!(starts(&after, "One-off"), [nd(2027, 3, 24, 10, 0)]);
    let one_off = after.iter().find(|e| e.summary == "One-off").unwrap();
    assert_ne!(one_off.uid, "planning@rig");
    // Nothing of the new part is left on the old UID.
    let old = stored(&c, &list, "Work", "planning@rig");
    assert!(!old.contains("RECURRENCE-ID"), "{old}");
    assert!(!old.contains("EXDATE"), "{old}");
}

#[test]
fn a_changed_repeat_and_a_day_change_apply_to_the_new_series_only() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    // The 17th moves to Thursday the 18th and the series becomes daily.
    let mut d = draft("Planning", nd(2027, 3, 18, 9, 0), nd(2027, 3, 18, 9, 30));
    d.repeat = Repeat::Daily;
    c.modify_event(&work, &third, Scope::Following, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 22));
    assert_eq!(
        starts(&after, "Planning"),
        [
            nd(2027, 3, 3, 9, 0),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 18, 9, 0),
            nd(2027, 3, 19, 9, 0),
            nd(2027, 3, 20, 9, 0),
            nd(2027, 3, 21, 9, 0)
        ]
    );
}

#[test]
fn a_weekly_rule_on_a_weekday_follows_a_day_change_of_the_new_series() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let mut d = draft("Planning", nd(2027, 3, 18, 9, 0), nd(2027, 3, 18, 9, 30));
    d.repeat = Repeat::Unchanged;
    c.modify_event(&work, &third, Scope::Following, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (4, 1));
    assert_eq!(
        starts(&after, "Planning"),
        [
            nd(2027, 3, 3, 9, 0),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 18, 9, 0),
            nd(2027, 3, 25, 9, 0)
        ]
    );
}

#[test]
fn this_and_following_on_the_first_occurrence_changes_the_whole_series() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let first = planning(&c, &list, 3);
    let mut d = draft("Planning v2", nd(2027, 3, 3, 9, 0), nd(2027, 3, 3, 9, 30));
    d.repeat = Repeat::Unchanged;
    c.modify_event(&work, &first, Scope::Following, &d).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (3, 20));
    assert!(starts(&after, "Planning").is_empty());
    assert_eq!(uids_named(&after, "Planning v2"), ["planning@rig"]);
    assert_eq!(starts(&after, "Planning v2").len(), 3);
}

#[test]
fn removing_this_and_following_ends_the_series_and_drops_later_instances() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let d24 = planning(&c, &list, 24);
    c.modify_event(
        &work,
        &d24,
        Scope::This,
        &draft("One-off", nd(2027, 3, 24, 9, 0), nd(2027, 3, 24, 9, 30)),
    )
    .unwrap();
    let third = planning(&c, &list, 17);
    c.remove_event(&work, &third, Scope::Following).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (4, 15));
    assert_eq!(
        starts(&after, "Planning"),
        [nd(2027, 3, 3, 9, 0), nd(2027, 3, 10, 9, 0)]
    );
    assert!(starts(&after, "One-off").is_empty());
    let old = stored(&c, &list, "Work", "planning@rig");
    assert!(old.contains("UNTIL=20270317T125959Z"), "{old}");
    assert!(old.contains("mailto:priya@example.test"));
}

#[test]
fn removing_this_and_following_on_the_first_occurrence_removes_the_series() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let first = planning(&c, &list, 3);
    c.remove_event(&work, &first, Scope::Following).unwrap();
    let after = read(&c, &list, "Work", (3, 1), (4, 15));
    assert!(starts(&after, "Planning").is_empty());
}

#[test]
fn a_rule_that_counts_cannot_be_split() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    c.create_event_text(&work, &WEEKLY.replace("BYDAY=WE", "BYDAY=WE;COUNT=6"))
        .unwrap();
    let third = planning(&c, &list, 17);
    let d = draft("Planning", nd(2027, 3, 17, 9, 0), nd(2027, 3, 17, 9, 30));
    let err = c
        .modify_event(&work, &third, Scope::Following, &d)
        .unwrap_err();
    assert_eq!(err.0, "count-rule");
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (4, 30)), "Planning").len(),
        6
    );
}

#[test]
fn moving_an_event_to_another_calendar_keeps_its_uid_people_and_alerts() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let (work, family) = (source(&list, "Work"), source(&list, "Family"));
    c.move_event(&work, &family, "review").unwrap();
    let in_work = read(&c, &list, "Work", (3, 1), (3, 20));
    assert!(in_work.iter().all(|e| e.uid != "review"));
    let in_family = read(&c, &list, "Family", (3, 1), (3, 20));
    let e = in_family.iter().find(|e| e.uid == "review").expect("moved");
    assert_eq!(e.summary, "Quarterly design review");
    assert_eq!(e.attendees.len(), 4);
    assert_eq!(e.organizer.as_ref().unwrap().email, "tomas@example.test");
    assert_eq!(
        eds_calendar::alarm::editable(&e.alarms),
        [chrono::Duration::minutes(15)]
    );
    assert_eq!(e.conference, "https://meet.example.test/qdr-4821");
    assert_eq!(e.start, nd(2027, 3, 11, 10, 0));
}

#[test]
fn a_repeating_event_moves_with_its_skipped_and_moved_days() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let (work, family) = (source(&list, "Work"), source(&list, "Family"));
    c.move_event(&work, &family, "standup").unwrap();
    assert!(
        read(&c, &list, "Work", (3, 1), (3, 8))
            .iter()
            .all(|e| e.summary != "Standup")
    );
    assert_eq!(
        starts(&read(&c, &list, "Family", (3, 1), (3, 8)), "Standup"),
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 2, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
}

#[test]
fn a_move_into_a_read_only_calendar_changes_nothing() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let err = c
        .move_event(&source(&list, "Work"), &source(&list, "Holidays"), "review")
        .unwrap_err();
    assert_eq!(err.0, "read-only");
    assert!(
        read(&c, &list, "Work", (3, 1), (3, 20))
            .iter()
            .any(|e| e.uid == "review")
    );
}

#[test]
fn a_removed_event_is_restored_whole() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let find = || {
        read(&c, &list, "Work", (3, 11), (3, 12))
            .into_iter()
            .find(|e| e.uid == "review")
    };
    let saved = c
        .remove_event_saving(&work, &find().unwrap(), Scope::This)
        .unwrap();
    assert!(find().is_none());
    c.restore_event(&work, &saved).unwrap();
    let back = find().expect("restored");
    assert_eq!(back.attendees.len(), 4);
    assert_eq!(
        eds_calendar::alarm::editable(&back.alarms),
        [chrono::Duration::minutes(15)]
    );
}

#[test]
fn restoring_a_removed_occurrence_puts_the_day_back_and_leaves_other_edits_alone() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let saved = c.remove_event_saving(&work, &third, Scope::This).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 25)), "Planning").len(),
        3
    );
    // Another occurrence is renamed while the undo bar is up.
    let fourth = planning(&c, &list, 24);
    let d = draft(
        "Planning (hand edit)",
        nd(2027, 3, 24, 9, 0),
        nd(2027, 3, 24, 9, 30),
    );
    c.modify_event(&work, &fourth, Scope::This, &d).unwrap();
    c.restore_event(&work, &saved).unwrap();
    let all = read(&c, &list, "Work", (3, 1), (3, 25));
    assert_eq!(
        starts(&all, "Planning"),
        [
            nd(2027, 3, 3, 9, 0),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 17, 9, 0)
        ]
    );
    assert_eq!(
        starts(&all, "Planning (hand edit)"),
        [nd(2027, 3, 24, 9, 0)]
    );
    // A second restore changes nothing.
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 25)), "Planning").len(),
        3
    );
}

#[test]
fn restoring_a_removed_moved_instance_brings_it_back_where_it_was() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let moved = read(&c, &list, "Work", (3, 4), (3, 5))
        .into_iter()
        .find(|e| e.summary == "Standup")
        .unwrap();
    assert_eq!(moved.start, nd(2027, 3, 4, 10, 0));
    let saved = c.remove_event_saving(&work, &moved, Scope::This).unwrap();
    assert!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 8)), "Standup")
            .iter()
            .all(|s| s.date() != nd(2027, 3, 4, 0, 0).date())
    );
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 8)), "Standup"),
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 2, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
}

#[test]
fn restoring_a_whole_removed_series_brings_back_its_moved_instances() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let mon = read(&c, &list, "Work", (3, 1), (3, 2)).remove(0);
    let saved = c.remove_event_saving(&work, &mon, Scope::All).unwrap();
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 8)), "Standup"),
        [
            nd(2027, 3, 1, 9, 0),
            nd(2027, 3, 2, 9, 0),
            nd(2027, 3, 4, 10, 0),
            nd(2027, 3, 5, 9, 0)
        ]
    );
    // Restored twice it stays one series.
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 8)), "Standup").len(),
        4
    );
}

#[test]
fn restoring_this_and_following_puts_the_cut_series_back() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let saved = c
        .remove_event_saving(&work, &third, Scope::Following)
        .unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 25)), "Planning").len(),
        2
    );
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(
        starts(&read(&c, &list, "Work", (3, 1), (3, 25)), "Planning"),
        [
            nd(2027, 3, 3, 9, 0),
            nd(2027, 3, 10, 9, 0),
            nd(2027, 3, 17, 9, 0),
            nd(2027, 3, 24, 9, 0)
        ]
    );
}

#[test]
fn an_undo_refuses_to_overwrite_a_series_that_changed_since() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let saved = c
        .remove_event_saving(&work, &third, Scope::Following)
        .unwrap();
    let first = planning(&c, &list, 3);
    let mut d = draft(
        "Planning (renamed)",
        nd(2027, 3, 3, 9, 0),
        nd(2027, 3, 3, 9, 30),
    );
    d.repeat = Repeat::Unchanged;
    c.modify_event(&work, &first, Scope::All, &d).unwrap();
    assert_eq!(c.restore_event(&work, &saved).unwrap_err().0, "changed");
    let all = read(&c, &list, "Work", (3, 1), (3, 25));
    assert_eq!(starts(&all, "Planning (renamed)").len(), 2);
    assert!(starts(&all, "Planning").is_empty());
}

#[test]
fn an_occurrence_of_a_series_deleted_since_does_not_bring_the_series_back() {
    let rig = Rig::start();
    let (c, list) = setup(&rig);
    let work = source(&list, "Work");
    let third = planning(&c, &list, 17);
    let saved = c.remove_event_saving(&work, &third, Scope::This).unwrap();
    let first = planning(&c, &list, 3);
    c.remove_event(&work, &first, Scope::All).unwrap();
    assert_eq!(c.restore_event(&work, &saved).unwrap_err().0, "changed");
    assert!(starts(&read(&c, &list, "Work", (3, 1), (3, 25)), "Planning").is_empty());
}
