//! Dates are of 2026, where January 7 is a Wednesday.

use chrono::Duration;
use chrono_tz::America::New_York;

use super::*;
use crate::write::Repeat;

fn series(extra: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Gym\r\nDTSTART;TZID=America/New_York:20260107T090000\r\n\
         DTEND;TZID=America/New_York:20260107T100000\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\n{extra}"
    )
}

fn changed(day: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Gym\r\nRECURRENCE-ID;TZID=America/New_York:{day}T090000\r\n\
         DTSTART;TZID=America/New_York:{day}T120000\r\nDTEND;TZID=America/New_York:{day}T130000\r\n\
         END:VEVENT\r\n"
    )
}

fn asked(stored: &str, day: NaiveDate, scope: Scope, rule: &str) -> Lost {
    let mut occurrence = parse_events(stored, New_York).remove(0);
    occurrence.start = day.and_hms_opt(9, 0, 0).unwrap();
    occurrence.rrule = None;
    occurrence.repeats = true;
    let draft = Draft {
        summary: "Gym".into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start: occurrence.start,
        end: occurrence.start + Duration::hours(1),
        zone: New_York,
        repeat: Repeat::Other(rule.into()),
        alarms: None,
    };
    lost(stored, &occurrence, scope, &draft)
}

fn date(month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, month, day).unwrap()
}

#[test]
fn a_count_that_ends_before_the_edited_day_names_the_last_one() {
    let out = asked(
        &series(""),
        date(12, 30),
        Scope::All,
        "FREQ=WEEKLY;COUNT=10",
    );
    assert_eq!(out.last, Some(date(3, 11)));
    assert_eq!(out.changed, 0);
    // Counted from the edited one, it stays; so does one the count reaches.
    let out = asked(
        &series(""),
        date(12, 30),
        Scope::Following,
        "FREQ=WEEKLY;COUNT=10",
    );
    assert_eq!(out, Lost::default());
    let out = asked(&series(""), date(3, 11), Scope::All, "FREQ=WEEKLY;COUNT=10");
    assert_eq!(out, Lost::default());
    // One occurrence takes nothing else.
    let out = asked(
        &series(""),
        date(12, 30),
        Scope::This,
        "FREQ=WEEKLY;COUNT=10",
    );
    assert_eq!(out, Lost::default());
}

#[test]
fn changed_days_the_new_rule_does_not_have_are_counted() {
    let stored = series(&(changed("20260121") + &changed("20260128") + &changed("20260304")));
    // Every second week from January 7 has January 21 and March 4, and not January 28.
    let out = asked(&stored, date(1, 7), Scope::All, "FREQ=WEEKLY;INTERVAL=2");
    assert_eq!(out.changed, 1);
    // Thursdays have none of them.
    let out = asked(&stored, date(1, 7), Scope::All, "FREQ=WEEKLY;BYDAY=TH");
    assert_eq!(out.changed, 3);
    // From January 28 on, the one before stays with the old series.
    let out = asked(
        &stored,
        date(1, 28),
        Scope::Following,
        "FREQ=WEEKLY;BYDAY=WE;COUNT=2",
    );
    assert_eq!(out.changed, 1);
}

#[test]
fn a_changed_event_that_stays_past_the_end_is_no_last_one() {
    // The last one of a series that ends on February 4 is moved to February 5, and only its title changes.
    let until = "FREQ=WEEKLY;UNTIL=20260205T045959Z";
    let stored = series(&changed("20260204")).replace("FREQ=WEEKLY", until);
    let mut occurrence = parse_events(&stored, New_York).remove(1);
    occurrence.start += Duration::days(1);
    occurrence.repeats = true;
    let stored = stored.replace(
        "DTSTART;TZID=America/New_York:20260204",
        "DTSTART;TZID=America/New_York:20260205",
    );
    let mut draft = Draft {
        summary: "Yoga".into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start: occurrence.start,
        end: occurrence.start + Duration::hours(1),
        zone: New_York,
        repeat: Repeat::Unchanged,
        alarms: None,
    };
    assert_eq!(
        lost(&stored, &occurrence, Scope::All, &draft),
        Lost::default()
    );
    // Two times end before it: it goes, and the second is the last.
    draft.repeat = Repeat::Other("FREQ=WEEKLY;COUNT=2".into());
    assert_eq!(
        lost(&stored, &occurrence, Scope::All, &draft),
        Lost {
            changed: 1,
            last: Some(date(1, 15))
        }
    );
}

#[test]
fn an_extra_date_after_the_edited_event_does_not_hide_that_it_goes() {
    let extra = "RRULE:FREQ=WEEKLY\r\nRDATE;TZID=America/New_York:20260313T090000";
    let stored = series("").replace("RRULE:FREQ=WEEKLY", extra);
    let out = asked(&stored, date(2, 4), Scope::All, "FREQ=WEEKLY;COUNT=2");
    assert_eq!(out.last, Some(date(1, 14)));
    // The extra date itself stays.
    let out = asked(&stored, date(3, 13), Scope::All, "FREQ=WEEKLY;COUNT=2");
    assert_eq!(out.last, None);
}
