//! The private EDS every rig test starts (`tools/test-eds.sh`).
#![allow(dead_code)]

use chrono::{NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::America::New_York;
pub use eds_calendar::rig::Rig;
use eds_calendar::{Client, Draft, Repeat, Source};

pub fn source(list: &[Source], name: &str) -> Source {
    list.iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("no source named {name}"))
        .clone()
}

pub fn utc(y: i32, m: u32, d: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
}

pub fn nd(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(y, m, d)
        .unwrap()
        .and_hms_opt(h, min, 0)
        .unwrap()
}

pub fn draft(summary: &str, start: NaiveDateTime, end: NaiveDateTime) -> Draft {
    Draft {
        summary: summary.into(),
        location: String::new(),
        description: String::new(),
        all_day: false,
        start,
        end,
        zone: New_York,
        repeat: Repeat::Never,
    }
}

/// The events of `name` from `from` to `to` (UTC midnights), sorted by start.
pub fn read(
    c: &Client,
    list: &[Source],
    name: &str,
    from: (u32, u32),
    to: (u32, u32),
) -> Vec<eds_calendar::Event> {
    let mut v = c
        .read_calendar(
            &source(list, name),
            New_York,
            utc(2027, from.0, from.1),
            utc(2027, to.0, to.1),
        )
        .unwrap()
        .events;
    v.sort_by_key(|e| (e.start_utc(), e.summary.clone()));
    v
}

pub fn starts(events: &[eds_calendar::Event], summary: &str) -> Vec<NaiveDateTime> {
    events
        .iter()
        .filter(|e| e.summary == summary)
        .map(|e| e.start)
        .collect()
}
