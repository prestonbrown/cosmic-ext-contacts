//! Prints the events of every calendar for a range of days, one per line, for the GUI checks in
//! `tools/`: `dump FROM TO [--detail]` with dates as `2027-03-01`; `--detail` adds the UID and the number of
//! attendees and alerts to each line. Reads the bus named by the environment.

use chrono::{NaiveDate, TimeZone, Utc};
use eds_calendar::{Client, Kind};
use std::time::Duration;

fn day(s: &str) -> chrono::DateTime<Utc> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("a date like 2027-03-01");
    Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).expect("midnight"))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (from, to) = (day(&args[1]), day(&args[2]));
    let detail = args.iter().any(|a| a == "--detail");
    let zone = eds_calendar::local_zone();
    let client = Client::connect(None, Duration::from_secs(20)).expect("the bus");
    let mut lines = Vec::new();
    for s in client.sources().expect("sources") {
        if s.kind != Kind::Calendar {
            continue;
        }
        let Ok(read) = client.read_calendar(&s, zone, from, to) else {
            continue;
        };
        for e in read.events {
            let (a, b) = e.local_span(zone);
            let mut line = format!(
                "{}|{}|{}|{}",
                s.name,
                e.summary,
                a.format("%Y-%m-%d %H:%M"),
                b.format("%Y-%m-%d %H:%M")
            );
            if detail {
                line.push_str(&format!(
                    "|uid={}|attendees={}|alarms={}",
                    e.uid,
                    e.attendees.len(),
                    e.alarms.len()
                ));
            }
            lines.push(line);
        }
    }
    lines.sort();
    for l in lines {
        println!("{l}");
    }
}
