use super::*;
use crate::check::Whose;

fn part(rid: &str, hour: u32, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:a\r\n{rid}SUMMARY:{title}\r\nDTSTART:20270308T{hour:02}0000Z\r\n\
DURATION:PT1H\r\nEND:VEVENT\r\n"
    )
}

/// Daily, with its day of 11 March changed.
fn event(hour: u32) -> Vec<String> {
    let day = format!("RECURRENCE-ID:20270311T{hour:02}0000Z\r\n");
    vec![
        part("RRULE:FREQ=DAILY\r\n", hour, "Gym"),
        part(&day, hour + 6, "Eleven"),
    ]
}

/// A change from nine to ten that was read back at nine, and whose first write lands after that.
#[test]
fn a_write_that_lands_after_the_last_look_is_still_the_changes_own() {
    let left = Unfinished {
        moves: vec![("20270311T100000Z".into(), "20270311T090000Z".into())],
        plan: event(10),
        ..Default::default()
    };
    let old = event(9);
    let on_the_way = [event(9)[0].clone(), event(10)[1].clone()];
    assert_eq!(left.whose(&old, &event(9)), Whose::Saved);
    assert_eq!(left.whose(&old, &on_the_way), Whose::Own);
    let mut elsewhere = event(9);
    elsewhere[1] = elsewhere[1].replace("Eleven", "Phone 555-0100");
    assert_eq!(left.whose(&old, &elsewhere), Whose::Other);
    assert_eq!(left.whose(&old, &[]), Whose::Other, "deleted elsewhere");
    assert!(left.added_own(&[]));
    assert!(!left.added_own(&event(9)), "a series it did not add");
}
