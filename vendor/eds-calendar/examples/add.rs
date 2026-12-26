//! Adds one event to the calendar named `NAME`, for the GUI checks in `tools/` (another program
//! changing the calendar while the window is open): `add NAME TITLE 2027-03-10T15:00 60`.

use chrono::NaiveDateTime;
use eds_calendar::{Client, Draft, Repeat};
use std::time::Duration;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let start = NaiveDateTime::parse_from_str(&a[3], "%Y-%m-%dT%H:%M").expect("a start time");
    let minutes: i64 = a[4].parse().expect("minutes");
    let zone = eds_calendar::local_zone();
    let client = Client::connect(None, Duration::from_secs(20)).expect("the bus");
    let source = client
        .sources()
        .expect("sources")
        .into_iter()
        .find(|s| s.name == a[1])
        .expect("a calendar with that name");
    let draft = Draft {
        summary: a[2].clone(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start,
        end: start + chrono::Duration::minutes(minutes),
        zone,
        repeat: Repeat::Never,
        alarms: None,
    };
    client.create_event(&source, &draft).expect("created");
}
