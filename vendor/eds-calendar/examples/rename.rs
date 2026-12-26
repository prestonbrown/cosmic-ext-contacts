//! Gives the events or tasks named `TITLE` another title, for GUI checks (another program changing them
//! while a window is open): `rename LIST TITLE NEW`, where `LIST` is a calendar or a task list.

use std::time::Duration;

use chrono::{TimeZone, Utc};
use eds_calendar::{Client, Draft, Kind, Repeat, Scope};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (list, title, new) = (&a[1], &a[2], &a[3]);
    let client = Client::connect(None, Duration::from_secs(20)).expect("the bus");
    let mut renamed = 0;
    for source in client.sources().expect("sources") {
        if source.name != *list {
            continue;
        }
        if source.kind == Kind::TaskList {
            let line = format!("SUMMARY:{title}");
            for t in client.read_tasks(&source).expect("tasks").todos {
                if t.ics.lines().any(|l| l.trim_end() == line) {
                    let ics = t.ics.replacen(&line, &format!("SUMMARY:{new}"), 1);
                    client.modify_task(&source, &ics).expect("changed");
                    renamed += 1;
                }
            }
            continue;
        }
        let zone = eds_calendar::local_zone();
        let day = |y| Utc.with_ymd_and_hms(y, 1, 1, 0, 0, 0).unwrap();
        let read = client
            .read_calendar(&source, zone, day(2027), day(2028))
            .expect("events");
        for e in read.events.iter().filter(|e| e.summary == *title) {
            let (start, end) = e.local_span(zone);
            let draft = Draft {
                summary: new.clone(),
                location: e.location.clone(),
                description: e.description.clone(),
                all_day: e.all_day,
                start,
                end,
                zone,
                repeat: Repeat::Unchanged,
                alarms: None,
            };
            client
                .modify_event(&source, e, Scope::All, &draft)
                .expect("changed");
            renamed += 1;
        }
    }
    assert!(renamed > 0, "nothing is named {title}");
}
