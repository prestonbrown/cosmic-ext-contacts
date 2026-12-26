//! A changed rule for a whole series, and the alarms an edit writes. Dates are of 2027, where March 1
//! is a Monday and New York's clocks go forward on March 14.

use chrono::{Duration, NaiveDateTime, TimeZone, Utc};
use chrono_tz::America::New_York;

use super::*;
use crate::split::split;

fn dt(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
}

/// A block of `stored`'s series or moved instance, with the times of `at` (09:00 to 10:00).
fn series(start: &str, rule: &str, extra: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Gym\r\nDTSTART;TZID=America/New_York:{start}T090000\r\n\
         DTEND;TZID=America/New_York:{start}T100000\r\nRRULE:{rule}\r\n{extra}END:VEVENT\r\n"
    )
}

fn moved(day: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Gym\r\nRECURRENCE-ID;TZID=America/New_York:{day}T090000\r\n\
         DTSTART;TZID=America/New_York:{day}T120000\r\nDTEND;TZID=America/New_York:{day}T130000\r\n\
         END:VEVENT\r\n"
    )
}

/// The occurrence of the series on `day`, and the editor's draft of it with another rule.
fn edit(stored: &str, day: &str, rule: &str) -> (Event, Draft) {
    let mut occ = parse_events(stored, New_York).remove(0);
    occ.start = dt(&format!("{day} 09:00"));
    occ.rrule = None;
    occ.exdates.clear();
    let draft = Draft {
        summary: "Gym".into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start: occ.start,
        end: occ.start + Duration::hours(1),
        zone: New_York,
        repeat: Repeat::Other(rule.into()),
        alarms: None,
    };
    (occ, draft)
}

fn whole(stored: &str, day: &str, rule: &str) -> Patched {
    let (occurrence, draft) = edit(stored, day, rule);
    patched(
        stored,
        &Edit {
            occurrence: &occurrence,
            scope: Scope::All,
            draft: &draft,
        },
    )
    .unwrap()
}

fn line<'a>(component: &'a str, name: &str) -> Vec<&'a str> {
    component.lines().filter(|l| l.starts_with(name)).collect()
}

fn starts_on(component: &str) -> String {
    line(component, "DTSTART")[0]
        .rsplit(':')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_new_rule_starts_the_series_on_one_of_its_own_days() {
    let stored = series("20270301", "FREQ=WEEKLY;BYDAY=MO,WE", "");
    for (day, rule, first) in [
        // Wednesdays only: the Monday the series began on is not one.
        ("2027-03-17", "FREQ=WEEKLY;BYDAY=WE", "20270303T090000"),
        // Every second week, counted from the edited one.
        (
            "2027-03-17",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=WE",
            "20270303T090000",
        ),
        (
            "2027-03-24",
            "FREQ=WEEKLY;INTERVAL=2;BYDAY=WE",
            "20270310T090000",
        ),
        // The end of a counted rule does not move where it starts.
        (
            "2027-03-24",
            "FREQ=WEEKLY;BYDAY=WE;COUNT=2",
            "20270303T090000",
        ),
        ("2027-04-08", "FREQ=MONTHLY;BYDAY=2TH", "20270311T090000"),
        ("2027-04-29", "FREQ=MONTHLY;BYDAY=-1TH", "20270325T090000"),
        ("2027-03-10", "FREQ=DAILY;INTERVAL=4", "20270302T090000"),
    ] {
        let out = whole(&stored, day, rule).component;
        assert_eq!(starts_on(&out), first, "{rule} from {day}");
        assert_eq!(line(&out, "RRULE"), [format!("RRULE:{rule}")]);
    }
}

#[test]
fn month_ends_and_the_leap_day_start_where_they_exist() {
    // Daily from January 15: the 31st comes first on January 31, a leap day first in 2028.
    let stored = series("20270115", "FREQ=DAILY", "");
    let out = whole(&stored, "2027-05-31", "FREQ=MONTHLY").component;
    assert_eq!(starts_on(&out), "20270131T090000");
    let out = whole(&stored, "2028-02-29", "FREQ=YEARLY").component;
    assert_eq!(starts_on(&out), "20280229T090000");
}

#[test]
fn exceptions_stay_for_days_the_new_rule_still_has() {
    let stored = series(
        "20270301",
        "FREQ=WEEKLY;BYDAY=MO,WE",
        "EXDATE;TZID=America/New_York:20270308T090000,20270310T090000\r\n\
         EXDATE;TZID=America/New_York:20270315T090000\r\n",
    ) + &moved("20270322")
        + &moved("20270324");
    let out = whole(&stored, "2027-03-17", "FREQ=WEEKLY;BYDAY=WE");
    // March 10 and 24 are Wednesdays, on either side of the clock change.
    assert_eq!(
        line(&out.component, "EXDATE"),
        ["EXDATE;TZID=America/New_York:20270310T090000"]
    );
    assert_eq!(out.dropped, ["20270322T090000"]);
    assert!(out.detached.is_empty(), "{:?}", out.detached);
}

#[test]
fn a_split_with_a_new_rule_takes_only_the_exceptions_it_has() {
    let stored = series(
        "20270301",
        "FREQ=WEEKLY;BYDAY=MO,WE",
        "EXDATE;TZID=America/New_York:20270322T090000,20270331T090000\r\n",
    ) + &moved("20270329")
        + &moved("20270407");
    let (occurrence, draft) = edit(&stored, "2027-03-17", "FREQ=WEEKLY;BYDAY=WE");
    let now = Utc.with_ymd_and_hms(2027, 3, 1, 12, 0, 0).unwrap();
    let s = split(&stored, &occurrence, &draft, "new", now)
        .unwrap()
        .unwrap();
    assert_eq!(starts_on(&s.new_series), "20270317T090000");
    assert_eq!(
        line(&s.new_series, "EXDATE"),
        ["EXDATE;TZID=America/New_York:20270331T090000"]
    );
    assert_eq!(s.moved.len(), 1);
    assert!(s.moved[0].contains("RECURRENCE-ID;TZID=America/New_York:20270407T090000"));
    assert_eq!(s.cut.gone, ["20270329T090000", "20270407T090000"]);
}

const DISPLAY: &str = "BEGIN:VALARM\r\nX-EVOLUTION-ALARM-UID:kept\r\nACTION:DISPLAY\r\n\
DESCRIPTION:Gym\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n";
const OTHERS: &str = "BEGIN:VALARM\r\nACTION:EMAIL\r\nTRIGGER:-PT30M\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nACTION:AUDIO\r\nTRIGGER:-PT15M\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER;VALUE=DATE-TIME:20270301T120000Z\r\nEND:VALARM\r\n\
BEGIN:VALARM\r\nACTION:DISPLAY\r\nREPEAT:2\r\nDURATION:PT5M\r\nTRIGGER:-PT20M\r\nEND:VALARM\r\n";

fn single() -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Gym\r\nDTSTART:20270310T140000Z\r\nDTEND:20270310T150000Z\r\n\
         {DISPLAY}{OTHERS}END:VEVENT\r\n"
    )
}

fn with_alarms(stored: &str, alarms: Option<Vec<Duration>>) -> String {
    let occ = parse_events(stored, New_York).remove(0);
    let (start, end) = occ.local_span(New_York);
    let draft = Draft {
        summary: "Gym".into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start,
        end,
        zone: New_York,
        repeat: Repeat::Unchanged,
        alarms,
    };
    patched_component(
        stored,
        &Edit {
            occurrence: &occ,
            scope: Scope::This,
            draft: &draft,
        },
    )
    .unwrap()
}

#[test]
fn alarms_left_alone_are_written_back_as_stored() {
    let out = with_alarms(&single(), None);
    assert!(out.contains(&format!("{DISPLAY}{OTHERS}")), "{out}");
}

#[test]
fn only_the_alarms_an_editor_offers_are_replaced() {
    let out = with_alarms(&single(), Some(vec![Duration::hours(1)]));
    assert!(out.contains(OTHERS), "{out}");
    assert!(!out.contains("X-EVOLUTION-ALARM-UID:kept"), "{out}");
    assert_eq!(out.matches("BEGIN:VALARM").count(), 5);
    assert_eq!(
        line(&out, "TRIGGER;VALUE=DURATION"),
        ["TRIGGER;VALUE=DURATION;RELATED=START:-PT1H"]
    );
    // One that is still wanted keeps its lines, and so its identity for the alert service.
    let out = with_alarms(
        &single(),
        Some(vec![Duration::minutes(15), Duration::days(1)]),
    );
    assert!(out.contains(DISPLAY), "{out}");
    assert_eq!(
        line(&out, "TRIGGER;VALUE=DURATION"),
        ["TRIGGER;VALUE=DURATION;RELATED=START:-P1D"]
    );
    let out = with_alarms(&single(), Some(Vec::new()));
    assert!(out.contains(OTHERS), "{out}");
    assert_eq!(out.matches("BEGIN:VALARM").count(), 4);
}

#[test]
fn a_new_event_carries_its_alarms() {
    let (_, mut draft) = edit(
        &series("20270301", "FREQ=DAILY", ""),
        "2027-03-01",
        "FREQ=DAILY",
    );
    draft.alarms = Some(vec![Duration::zero(), Duration::hours(-9)]);
    let out = new_component(
        &draft,
        "u",
        Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap(),
    );
    assert_eq!(
        line(&out, "TRIGGER"),
        [
            "TRIGGER;VALUE=DURATION;RELATED=START:PT0S",
            "TRIGGER;VALUE=DURATION;RELATED=START:PT9H"
        ]
    );
    assert_eq!(line(&out, "ACTION"), ["ACTION:DISPLAY"; 2]);
    let ids = line(&out, "X-EVOLUTION-ALARM-UID");
    assert_ne!(ids[0], ids[1]);
    assert_eq!(
        parse_events(&out, New_York)[0].alarms,
        [Duration::zero(), Duration::hours(-9)].map(crate::alarm::Alarm::display)
    );
}

#[test]
fn moved_instances_that_shared_the_alarm_take_the_new_one() {
    let stored = series("20270301", "FREQ=DAILY", DISPLAY)
        + &moved("20270305").replace("END:VEVENT", &format!("{DISPLAY}END:VEVENT"))
        + &moved("20270306");
    let (occurrence, mut draft) = edit(&stored, "2027-03-03", "FREQ=DAILY");
    let mut occurrence = occurrence;
    occurrence.alarms = vec![crate::alarm::Alarm::display(Duration::minutes(15))];
    draft.repeat = Repeat::Unchanged;
    draft.alarms = Some(vec![Duration::minutes(5)]);
    let out = patched(
        &stored,
        &Edit {
            occurrence: &occurrence,
            scope: Scope::All,
            draft: &draft,
        },
    )
    .unwrap();
    assert!(out.component.contains("RELATED=START:-PT5M"));
    assert!(!out.component.contains("-PT15M"));
    assert_eq!(out.detached.len(), 1);
    assert!(out.detached[0].1.contains("RELATED=START:-PT5M"));
}

#[test]
fn triggers_are_written_as_durations() {
    for (before, written) in [
        (Duration::zero(), "PT0S"),
        (Duration::minutes(90), "-PT1H30M"),
        (Duration::days(1), "-P1D"),
        (Duration::hours(15), "-PT15H"),
        (Duration::hours(-9), "PT9H"),
        (Duration::hours(6 * 24 + 15), "-P6DT15H"),
    ] {
        let out = crate::alarm::lines(before, "", "u");
        assert_eq!(
            out[4],
            format!("TRIGGER;VALUE=DURATION;RELATED=START:{written}")
        );
    }
}

#[test]
fn a_changed_day_of_an_extra_date_stays_with_it() {
    let extra = "RDATE;TZID=America/New_York:20270313T090000,20270320T090000\r\n\
                 EXDATE;TZID=America/New_York:20270320T090000\r\n";
    let stored = series("20270310", "FREQ=WEEKLY", extra) + &moved("20270313");
    let out = whole(&stored, "2027-03-10", "FREQ=WEEKLY;UNTIL=20270401T035959Z");
    assert_eq!(out.dropped, Vec::<String>::new());
    // The skipped extra day stays skipped.
    assert_eq!(line(&out.component, "EXDATE").len(), 1);
    let (occurrence, draft) = edit(&stored, "2027-03-10", "FREQ=WEEKLY;UNTIL=20270401T035959Z");
    let parts = split(&stored, &occurrence, &draft, "new", Utc::now());
    let parts = parts.unwrap();
    assert!(parts.is_none(), "the first occurrence splits nothing");
}

#[test]
fn a_split_keeps_the_changed_day_of_a_later_extra_date() {
    let extra = "RDATE;TZID=America/New_York:20270320T090000\r\n";
    let stored = series("20270303", "FREQ=WEEKLY", extra) + &moved("20270320");
    let (occurrence, draft) = edit(&stored, "2027-03-10", "FREQ=WEEKLY;COUNT=3");
    let parts = split(&stored, &occurrence, &draft, "new", Utc::now())
        .unwrap()
        .unwrap();
    assert_eq!(parts.moved.len(), 1);
}

#[test]
fn an_event_with_two_rules_keeps_both_when_moved_to_another_day() {
    let stored = series("20270301", "FREQ=MONTHLY", "RRULE:FREQ=WEEKLY;BYDAY=MO\r\n");
    let event = parse_events(&stored, New_York).remove(0);
    assert_eq!(
        event.series_rule.as_deref(),
        Some("FREQ=MONTHLY\nFREQ=WEEKLY;BYDAY=MO")
    );
    let (occurrence, mut draft) = edit(&stored, "2027-03-01", "FREQ=DAILY");
    draft.repeat = Repeat::Unchanged;
    draft.start += Duration::days(1);
    draft.end += Duration::days(1);
    let out = patched(
        &stored,
        &Edit {
            occurrence: &occurrence,
            scope: Scope::All,
            draft: &draft,
        },
    )
    .unwrap();
    assert_eq!(
        line(&out.component, "RRULE"),
        ["RRULE:FREQ=MONTHLY", "RRULE:FREQ=WEEKLY;BYDAY=MO"]
    );
}

#[test]
fn a_floating_series_ends_at_a_floating_time() {
    let stored = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Gym\r\nDTSTART:20270301T090000\r\n\
                  DTEND:20270301T100000\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
    let out = whole(stored, "2027-03-01", "FREQ=DAILY;UNTIL=20270311T045959Z");
    assert_eq!(
        line(&out.component, "RRULE"),
        ["RRULE:FREQ=DAILY;UNTIL=20270310T235959"]
    );
    // A series with a zone keeps the time in UTC.
    let zoned = series("20270301", "FREQ=DAILY", "");
    let out = whole(&zoned, "2027-03-01", "FREQ=DAILY;UNTIL=20270311T045959Z");
    assert_eq!(
        line(&out.component, "RRULE"),
        ["RRULE:FREQ=DAILY;UNTIL=20270311T045959Z"]
    );
}

#[test]
fn a_changed_day_named_in_utc_keeps_its_hour_across_a_clock_change() {
    // The clocks go forward on March 14: 9:00 is 14:00 UTC the day before and 13:00 UTC from then on.
    let day = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Thirteen\r\nRECURRENCE-ID:20270313T140000Z\r\n\
               DTSTART:20270313T200000Z\r\nDTEND:20270313T210000Z\r\nEND:VEVENT\r\n";
    let stored = series(
        "20270308",
        "FREQ=DAILY",
        "EXDATE:20270312T140000Z,20270313T140000Z\r\n",
    ) + day;
    let mut occurrence = parse_events(&stored, New_York).remove(0);
    occurrence.repeats = true;
    let mut draft = Draft {
        summary: occurrence.summary.clone(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start: occurrence.start + chrono::Duration::days(1),
        end: occurrence.start + chrono::Duration::days(1) + occurrence.duration,
        zone: New_York,
        repeat: Repeat::Unchanged,
        alarms: None,
    };
    for repeat in [
        Repeat::Unchanged,
        Repeat::Other("FREQ=DAILY;COUNT=30".into()),
    ] {
        draft.repeat = repeat;
        let edit = Edit {
            occurrence: &occurrence,
            scope: Scope::All,
            draft: &draft,
        };
        let out = patched(&stored, &edit).unwrap();
        assert_eq!(out.dropped, [""; 0]);
        assert_eq!(
            line(&out.component, "EXDATE"),
            ["EXDATE:20270313T140000Z,20270314T130000Z"]
        );
        let (was, now) = &out.detached[0];
        assert_eq!(was, "20270313T140000Z");
        assert_eq!(
            line(now, "RECURRENCE-ID"),
            ["RECURRENCE-ID:20270314T130000Z"]
        );
        assert_eq!(line(now, "DTSTART"), ["DTSTART:20270314T190000Z"]);
    }
}
