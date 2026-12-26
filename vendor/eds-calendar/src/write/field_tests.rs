//! What an edit of all days writes when the day that was opened has its own title, place and length.

use chrono::{Duration, NaiveDateTime};
use chrono_tz::America::New_York;

use super::*;

const SERIES: &str = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY;LANGUAGE=en:Gym\r\nLOCATION:Hall\r\nDESCRIPTION:Shoes\r\n\
DTSTART;TZID=America/New_York:20270308T090000\r\nDTEND;TZID=America/New_York:20270308T100000\r\n\
RRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
const DENTIST: &str = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Dentist\r\nLOCATION:Room 4\r\n\
RECURRENCE-ID;TZID=America/New_York:20270310T090000\r\nDTSTART;TZID=America/New_York:20270310T140000\r\n\
DTEND;TZID=America/New_York:20270310T160000\r\nEND:VEVENT\r\n";

fn dt(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
}

/// The dentist's day, opened and changed by `change`, saved for all days.
fn all(change: impl Fn(&mut Draft)) -> Patched {
    let stored = format!("{SERIES}{DENTIST}");
    let mut occurrence = parse_events(&stored, New_York).remove(1);
    occurrence.recurrence_id = Some(dt("2027-03-10 09:00"));
    let mut draft = Draft {
        summary: "Dentist".into(),
        location: "Room 4".into(),
        description: String::new(),
        all_day: false,
        start: dt("2027-03-10 14:00"),
        end: dt("2027-03-10 16:00"),
        zone: New_York,
        repeat: Repeat::Unchanged,
        alarms: None,
    };
    change(&mut draft);
    let edit = Edit {
        occurrence: &occurrence,
        scope: Scope::All,
        draft: &draft,
    };
    patched(&stored, &edit).unwrap()
}

fn lines(text: &str, names: &[&str]) -> Vec<String> {
    let mut found: Vec<String> = text
        .lines()
        .filter(|l| names.iter().any(|n| l.starts_with(n)))
        .map(str::to_string)
        .collect();
    found.sort();
    found
}

#[test]
fn moving_a_changed_day_for_all_leaves_the_series_its_title_place_and_length() {
    let p = all(|d| {
        d.start += Duration::hours(1);
        d.end += Duration::hours(1);
    });
    assert_eq!(
        lines(&p.component, &["SUMMARY", "LOCATION", "DTSTART", "DTEND"]),
        [
            "DTEND;TZID=America/New_York:20270308T110000",
            "DTSTART;TZID=America/New_York:20270308T100000",
            "LOCATION:Hall",
            "SUMMARY;LANGUAGE=en:Gym"
        ]
    );
    assert_eq!(p.detached.len(), 1);
    assert_eq!(
        lines(
            &p.detached[0].1,
            &["SUMMARY", "LOCATION", "DTSTART", "DTEND"]
        ),
        [
            "DTEND;TZID=America/New_York:20270310T170000",
            "DTSTART;TZID=America/New_York:20270310T150000",
            "LOCATION:Room 4",
            "SUMMARY:Dentist"
        ]
    );
}

#[test]
fn a_field_changed_on_a_changed_day_reaches_all_and_the_others_do_not() {
    let p = all(|d| d.summary = "Swim".into());
    let both = ["SUMMARY", "LOCATION"];
    assert_eq!(
        lines(&p.component, &both),
        ["LOCATION:Hall", "SUMMARY:Swim"]
    );
    assert_eq!(
        lines(&p.detached[0].1, &both),
        ["LOCATION:Room 4", "SUMMARY:Swim"]
    );
    let p = all(|d| d.location = String::new());
    assert_eq!(lines(&p.component, &both), ["SUMMARY;LANGUAGE=en:Gym"]);
}

/// The series and its changed day have no notes.
#[test]
fn new_notes_for_all_reach_a_changed_day_without_notes() {
    let p = all(|d| d.description = "Towel".into());
    let notes = ["DESCRIPTION"];
    assert_eq!(lines(&p.component, &notes), ["DESCRIPTION:Towel"]);
    assert_eq!(lines(&p.detached[0].1, &notes), ["DESCRIPTION:Towel"]);
}

#[test]
fn another_length_for_all_is_the_one_that_was_set() {
    let p = all(|d| d.end += Duration::minutes(30));
    assert_eq!(
        lines(&p.component, &["DTSTART", "DTEND"]),
        [
            "DTEND;TZID=America/New_York:20270308T113000",
            "DTSTART;TZID=America/New_York:20270308T090000"
        ]
    );
}

#[test]
fn a_series_that_ends_as_the_one_event_takes_its_texts() {
    let p = all(|d| d.repeat = Repeat::Never);
    assert_eq!(
        lines(&p.component, &["SUMMARY", "LOCATION", "DESCRIPTION"]),
        ["LOCATION:Room 4", "SUMMARY:Dentist"]
    );
}
