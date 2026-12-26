//! A changed repeat rule and changed alarms, written to the private EDS and read back. Run with
//! `tools/test-eds.sh test`.

mod common;

use chrono::{Duration, NaiveDateTime};
use common::{Rig, draft, nd, read, source};
use eds_calendar::alarm::{Action, Alarm, Trigger, editable};
use eds_calendar::{Client, Event, Repeat, Scope, Source};

/// Mondays and Wednesdays at 9:00 from 1 March 2027, with a display alarm and one by mail.
const GYM: &str = "BEGIN:VEVENT\r\nUID:gym@rig\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:Gym\r\n\
DTSTART;TZID=America/New_York:20270301T090000\r\nDTEND;TZID=America/New_York:20270301T100000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=8\r\n\
BEGIN:VALARM\r\nX-EVOLUTION-ALARM-UID:shown\r\nACTION:DISPLAY\r\nDESCRIPTION:Gym\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nX-EVOLUTION-ALARM-UID:mailed\r\nACTION:EMAIL\r\nSUMMARY:Gym\r\nDESCRIPTION:Gym\r\n\
ATTENDEE:mailto:river@example.test\r\nTRIGGER:-PT30M\r\nEND:VALARM\r\nEND:VEVENT\r\n";

fn setup(rig: &Rig) -> (Client, Vec<Source>, Source) {
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    c.create_event_text(&work, GYM).unwrap();
    (c, list, work)
}

fn events(c: &Client, list: &[Source]) -> Vec<Event> {
    let mut v: Vec<Event> = read(c, list, "Work", (3, 1), (5, 1))
        .into_iter()
        .filter(|e| e.summary.starts_with("Gym"))
        .collect();
    v.sort_by_key(|e| e.start);
    v
}

fn days(c: &Client, list: &[Source]) -> Vec<NaiveDateTime> {
    events(c, list).iter().map(|e| e.start).collect()
}

fn at(month: u32, day: u32, h: u32) -> NaiveDateTime {
    nd(2027, month, day, h, 0)
}

/// The draft of `e` as it stands, one hour long.
fn same(e: &Event) -> eds_calendar::Draft {
    let mut d = draft(&e.summary, e.start, e.start + Duration::hours(1));
    d.repeat = Repeat::Unchanged;
    d
}

fn mail(event: &Event) -> Vec<&Alarm> {
    event
        .alarms
        .iter()
        .filter(|a| a.action == Action::Email)
        .collect()
}

#[test]
fn a_new_rule_for_the_series_keeps_the_exceptions_it_still_has() {
    let rig = Rig::start();
    let (c, list, work) = setup(&rig);
    // Monday the 8th is skipped, Wednesday the 10th moved to the afternoon, Monday the 15th renamed.
    let all = events(&c, &list);
    c.remove_event(&work, &all[2], Scope::This).unwrap();
    let wednesday = events(&c, &list).remove(2);
    assert_eq!(wednesday.start, at(3, 10, 9));
    c.modify_event(
        &work,
        &wednesday,
        Scope::This,
        &draft("Gym late", at(3, 10, 14), at(3, 10, 15)),
    )
    .unwrap();
    let monday = events(&c, &list)
        .into_iter()
        .find(|e| e.start == at(3, 15, 9))
        .unwrap();
    c.modify_event(
        &work,
        &monday,
        Scope::This,
        &draft("Gym swim", at(3, 15, 9), at(3, 15, 10)),
    )
    .unwrap();
    let chosen = events(&c, &list)
        .into_iter()
        .find(|e| e.start == at(3, 17, 9))
        .unwrap();
    let mut d = same(&chosen);
    d.repeat = Repeat::Other("FREQ=WEEKLY;BYDAY=WE;COUNT=4".into());
    let saved = c
        .modify_event_saving(&work, &chosen, Scope::All, &d)
        .unwrap()
        .unwrap();
    // Four Wednesdays from the 3rd; the moved one stays moved, the Monday one is gone.
    assert_eq!(
        days(&c, &list),
        [at(3, 3, 9), at(3, 10, 14), at(3, 17, 9), at(3, 24, 9)]
    );
    c.restore_event(&work, &saved).unwrap();
    assert!(days(&c, &list).contains(&at(3, 15, 9)));
}

#[test]
fn a_counted_and_an_ending_rule_give_their_days() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    // The second Thursday, three times; March 11 is one.
    let mut d = draft("Gym", at(3, 11, 9), at(3, 11, 10));
    d.repeat = Repeat::Other("FREQ=MONTHLY;BYDAY=2TH;COUNT=3".into());
    c.create_event(&work, &d).unwrap();
    assert_eq!(days(&c, &list), [at(3, 11, 9), at(4, 8, 9)]);
    // Every second day until the end of March 16 in New York, which is 03:59:59 UTC the next day.
    let mut d = draft("Gym swim", at(3, 12, 23), at(3, 12, 23));
    d.repeat = Repeat::Other("FREQ=DAILY;INTERVAL=2;UNTIL=20270317T035959Z".into());
    c.create_event(&work, &d).unwrap();
    let swim: Vec<NaiveDateTime> = events(&c, &list)
        .iter()
        .filter(|e| e.summary == "Gym swim")
        .map(|e| e.start)
        .collect();
    assert_eq!(swim, [at(3, 12, 23), at(3, 14, 23), at(3, 16, 23)]);
}

#[test]
fn alarms_are_stored_and_the_others_kept() {
    let rig = Rig::start();
    let (c, list, work) = setup(&rig);
    let first = events(&c, &list).remove(0);
    assert_eq!(editable(&first.alarms), [Duration::minutes(15)]);
    assert_eq!(mail(&first).len(), 1);
    // A save that does not touch them leaves both.
    let mut d = same(&first);
    d.summary = "Gym hall".into();
    c.modify_event(&work, &first, Scope::All, &d).unwrap();
    let first = events(&c, &list).remove(0);
    assert_eq!(editable(&first.alarms), [Duration::minutes(15)]);
    assert_eq!(mail(&first).len(), 1);
    let mut d = same(&first);
    d.alarms = Some(vec![Duration::hours(1), Duration::days(1)]);
    c.modify_event(&work, &first, Scope::All, &d).unwrap();
    let first = events(&c, &list).remove(0);
    assert_eq!(
        editable(&first.alarms),
        [Duration::days(1), Duration::hours(1)]
    );
    assert_eq!(
        mail(&first)[0].trigger,
        Trigger::Start(Duration::minutes(30))
    );
    // All day: 9 in the morning of the day is nine hours after its start.
    let mut d = draft("Gym day", at(3, 20, 0), at(3, 21, 0));
    d.all_day = true;
    d.alarms = Some(vec![Duration::hours(-9), Duration::hours(15)]);
    c.create_event(&work, &d).unwrap();
    let day = events(&c, &list)
        .into_iter()
        .find(|e| e.summary == "Gym day")
        .unwrap();
    assert_eq!(
        editable(&day.alarms),
        [Duration::hours(15), Duration::hours(-9)]
    );
}
