use super::*;

const NY: &str = "TZID=America/New_York";

fn series(title: &str, hour: u32) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:u\r\nSUMMARY:{title}\r\nDTSTART;{NY}:20270104T{hour}0000\r\n\
DTEND;{NY}:20270104T{}0000\r\nRRULE:FREQ=DAILY;COUNT=9\r\nEND:VEVENT\r\n",
        hour + 1
    )
}

/// The changed day at the 7th: its place, its hours and its title.
fn day(place: u32, from: u32, to: u32, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:u\r\nSUMMARY:{title}\r\nRECURRENCE-ID;{NY}:20270107T{place}0000\r\n\
DTSTART;{NY}:20270107T{from}0000\r\nDTEND;{NY}:20270107T{to}0000\r\nEND:VEVENT\r\n"
    )
}

/// How many days are given back when the series `a` was written as `b`, the day `was` there before and `is` now.
fn given_back(a: &str, b: &str, was: &str, is: &str) -> usize {
    let mut held = parts(&[b.to_string(), is.to_string()]);
    let days = parts(&[a.to_string(), was.to_string()]);
    Spread::between(a, b).give_back(&days, &mut held).len()
}

#[test]
fn a_day_put_back_to_its_place_by_a_new_start_is_the_servers_work() {
    let (a, b) = (series("Gym", 10), series("Gym", 11));
    let was = day(11, 16, 17, "Own");
    assert_eq!(given_back(&a, &b, &was, &day(11, 11, 17, "Own")), 1);
    // Someone else's: another time, another title, or no new start that explains it.
    assert_eq!(given_back(&a, &b, &was, &day(11, 12, 17, "Own")), 0);
    assert_eq!(given_back(&a, &b, &was, &day(11, 11, 15, "Own")), 0);
    assert_eq!(given_back(&a, &b, &was, &day(11, 11, 17, "Other")), 0);
    assert_eq!(given_back(&b, &b, &was, &day(11, 11, 17, "Own")), 0);
}

#[test]
fn a_title_copied_from_the_series_is_the_servers_work_only_when_the_series_got_it() {
    let (a, b) = (series("Gym", 10), series("Swim", 10));
    let was = day(10, 16, 17, "Own");
    assert_eq!(given_back(&a, &b, &was, &day(10, 16, 17, "Swim")), 1);
    assert_eq!(given_back(&a, &b, &was, &day(10, 16, 17, "Else")), 0);
    assert_eq!(given_back(&b, &b, &was, &day(10, 16, 17, "Swim")), 0);
}

#[test]
fn a_length_or_a_place_taken_over_from_the_series_is_the_servers_work() {
    let a = series("Gym", 10);
    let (was, end) = (day(10, 16, 17, "Own"), format!("DTEND;{NY}:20270104T"));
    let longer = a.replace(&format!("{end}110000"), &format!("{end}120000"));
    assert_eq!(given_back(&a, &longer, &was, &day(10, 16, 18, "Own")), 1);
    assert_eq!(given_back(&a, &longer, &was, &day(10, 10, 12, "Own")), 1);
    assert_eq!(given_back(&a, &longer, &was, &day(10, 16, 19, "Own")), 0);
    let at =
        |text: &str, place: &str| text.replace("SUMMARY", &format!("LOCATION:{place}\r\nSUMMARY"));
    let (hall, barn) = (at(&a, "Hall"), at(&a, "Barn"));
    assert_eq!(
        given_back(&hall, &barn, &at(&was, "Roof"), &at(&was, "Barn")),
        1
    );
    assert_eq!(
        given_back(&hall, &barn, &at(&was, "Roof"), &at(&was, "Attic")),
        0
    );
}

#[test]
fn a_day_that_says_what_its_series_does_is_left_out_unless_it_is_wanted() {
    let echo = [series("Gym", 10), day(10, 10, 11, "Gym")];
    let none = parts(&echo[..1]);
    assert_eq!(without_echoes(&none, &echo).len(), 1);
    assert_eq!(without_echoes(&parts(&echo), &echo).len(), 2);
    for other in [
        day(10, 10, 12, "Gym"),
        day(10, 10, 11, "Own"),
        day(11, 11, 12, "Gym"),
    ] {
        assert_eq!(without_echoes(&none, &[series("Gym", 10), other]).len(), 2);
    }
}
