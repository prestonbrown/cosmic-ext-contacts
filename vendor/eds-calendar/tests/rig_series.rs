//! Repeating events with an end, extra dates or instances in another zone, on the private EDS of
//! `tools/test-eds.sh`. Run with `tools/test-eds.sh test`.

mod common;

use chrono::NaiveDateTime;
use common::{Rig, draft, nd, read, source};
use eds_calendar::{Client, Event, Repeat, Scope, Source};

/// Wednesdays at 9:00 from 3 March to 24 March 2027 (New York changes its clocks on 14 March).
const ENDING: &str = "BEGIN:VEVENT\r\nUID:series@rig\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Series\r\n\
DTSTART;TZID=America/New_York:20270303T090000\r\nDTEND;TZID=America/New_York:20270303T093000\r\n\
RRULE:FREQ=WEEKLY;UNTIL=20270324T130000Z\r\nEND:VEVENT\r\n";

fn setup(rig: &Rig, text: &str) -> (Client, Vec<Source>) {
    let c = rig.client();
    let list = c.sources().unwrap();
    c.create_event_text(&source(&list, "Work"), text).unwrap();
    (c, list)
}

fn series(c: &Client, list: &[Source]) -> Vec<Event> {
    let mut v: Vec<Event> = read(c, list, "Work", (3, 1), (4, 15))
        .into_iter()
        .filter(|e| e.summary.starts_with("Series"))
        .collect();
    v.sort_by_key(|e| e.start);
    v
}

fn days(c: &Client, list: &[Source]) -> Vec<NaiveDateTime> {
    series(c, list).iter().map(|e| e.start).collect()
}

fn at(day: u32, h: u32) -> NaiveDateTime {
    nd(2027, 3, day, h, 0)
}

#[test]
fn a_series_with_an_end_keeps_its_last_occurrence_when_moved_and_comes_back() {
    let rig = Rig::start();
    let (c, list) = setup(&rig, ENDING);
    let work = source(&list, "Work");
    let before = days(&c, &list);
    assert_eq!(before, [at(3, 9), at(10, 9), at(17, 9), at(24, 9)]);
    let mut d = draft("Series", at(11, 11), nd(2027, 3, 11, 11, 30));
    d.repeat = Repeat::Unchanged;
    let second = series(&c, &list).remove(1);
    let saved = c
        .modify_event_saving(&work, &second, Scope::All, &d)
        .unwrap()
        .unwrap();
    assert_eq!(
        days(&c, &list),
        [at(4, 11), at(11, 11), at(18, 11), at(25, 11)]
    );
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(days(&c, &list), before);
    // This and following from the third one.
    let mut d = draft("Series", at(18, 11), nd(2027, 3, 18, 11, 30));
    d.repeat = Repeat::Unchanged;
    let third = series(&c, &list).remove(2);
    let saved = c
        .modify_event_saving(&work, &third, Scope::Following, &d)
        .unwrap()
        .unwrap();
    assert_eq!(
        days(&c, &list),
        [at(3, 9), at(10, 9), at(18, 11), at(25, 11)]
    );
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(days(&c, &list), before);
}

#[test]
fn a_series_that_stops_repeating_leaves_the_edited_day_alone_and_comes_back() {
    let rig = Rig::start();
    let (c, list) = setup(&rig, ENDING);
    let work = source(&list, "Work");
    // The first day is deleted and the last one moved to 25 March.
    c.remove_event(&work, &series(&c, &list)[0], Scope::This)
        .unwrap();
    let last = series(&c, &list).remove(2);
    c.modify_event(
        &work,
        &last,
        Scope::This,
        &draft("Series moved", at(25, 15), at(25, 16)),
    )
    .unwrap();
    let before = days(&c, &list);
    assert_eq!(before, [at(10, 9), at(17, 9), at(25, 15)]);
    let mut d = draft("Series", at(17, 9), nd(2027, 3, 17, 9, 30));
    d.repeat = Repeat::Never;
    let shown = series(&c, &list).remove(1);
    let saved = c
        .modify_event_saving(&work, &shown, Scope::All, &d)
        .unwrap()
        .unwrap();
    assert_eq!(days(&c, &list), [at(17, 9)]);
    assert!(!series(&c, &list)[0].repeats);
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(days(&c, &list), before);
}

#[test]
fn an_instance_moved_to_another_zone_is_changed_and_removed_as_itself() {
    let abroad = "BEGIN:VEVENT\r\nUID:series@rig\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Series abroad\r\n\
RECURRENCE-ID;TZID=America/New_York:20270310T090000\r\n\
DTSTART;TZID=America/Los_Angeles:20270310T080000\r\nDTEND;TZID=America/Los_Angeles:20270310T083000\r\nEND:VEVENT\r\n";
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let both = eds_calendar::Saved {
        components: vec![ENDING.into(), abroad.into()],
        ..Default::default()
    };
    c.restore_event(&source(&list, "Work"), &both).unwrap();
    let work = source(&list, "Work");
    let shown = series(&c, &list);
    // 8:00 in Los Angeles is 11:00 in New York; the slot at 9:00 is not shown next to it.
    let utc: Vec<String> = shown
        .iter()
        .map(|e| e.start_utc().format("%d %H:%M").to_string())
        .collect();
    assert_eq!(utc, ["03 14:00", "10 16:00", "17 13:00", "24 13:00"]);
    let saved = c
        .remove_event_saving(&work, &shown[1], Scope::This)
        .unwrap();
    assert_eq!(days(&c, &list), [at(3, 9), at(17, 9), at(24, 9)]);
    c.restore_event(&work, &saved).unwrap();
    assert_eq!(series(&c, &list).len(), 4);
    assert_eq!(series(&c, &list)[1].summary, "Series abroad");
}

#[test]
fn removing_one_extra_date_keeps_the_others() {
    let text = "BEGIN:VEVENT\r\nUID:series@rig\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Series\r\n\
DTSTART;TZID=America/New_York:20270303T090000\r\nDTEND;TZID=America/New_York:20270303T093000\r\n\
RDATE;TZID=America/New_York:20270305T090000,20270309T090000\r\nEND:VEVENT\r\n";
    let rig = Rig::start();
    let (c, list) = setup(&rig, text);
    let work = source(&list, "Work");
    let shown = series(&c, &list);
    assert_eq!(days(&c, &list), [at(3, 9), at(5, 9), at(9, 9)]);
    c.remove_event(&work, &shown[1], Scope::This).unwrap();
    assert_eq!(days(&c, &list), [at(3, 9), at(9, 9)]);
}
