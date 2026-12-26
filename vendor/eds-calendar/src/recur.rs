//! Recurrence expansion for the RRULE subset calendars actually use:
//! FREQ=DAILY|WEEKLY|MONTHLY|YEARLY with INTERVAL, COUNT, UNTIL, BYDAY (with
//! ordinals such as `1MO` or `-1FR` in monthly and yearly rules), BYMONTHDAY
//! (negative counts from the month's end) and BYMONTH, plus RDATEs, minus EXDATEs and with
//! detached instances (RECURRENCE-ID) replacing the occurrences they name.
//! BYSETPOS and the sub-daily frequencies are not supported: such an event
//! shows only its first occurrence.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc, Weekday};
use chrono_tz::Tz;

use crate::ical::{Event, to_utc};

#[derive(Debug, PartialEq, Clone, Copy)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

#[derive(Debug)]
struct Rule {
    freq: Freq,
    interval: i64,
    count: Option<usize>,
    until: Option<NaiveDateTime>,
    by_day: Vec<(Option<i32>, Weekday)>,
    by_monthday: Vec<i32>,
    by_month: Vec<u32>,
    /// The first day of a week, which decides the weeks an interval skips.
    week_start: Weekday,
}

fn weekday(code: &str) -> Option<Weekday> {
    Some(match code {
        "MO" => Weekday::Mon,
        "TU" => Weekday::Tue,
        "WE" => Weekday::Wed,
        "TH" => Weekday::Thu,
        "FR" => Weekday::Fri,
        "SA" => Weekday::Sat,
        "SU" => Weekday::Sun,
        _ => return None,
    })
}

fn parse_rule(text: &str, ev: &Event) -> Option<Rule> {
    let mut rule = Rule {
        freq: Freq::Daily,
        interval: 1,
        count: None,
        until: None,
        by_day: Vec::new(),
        by_monthday: Vec::new(),
        by_month: Vec::new(),
        week_start: Weekday::Mon,
    };
    let mut have_freq = false;
    for part in text.split(';') {
        let (k, v) = part.split_once('=')?;
        match k.to_uppercase().as_str() {
            "FREQ" => {
                rule.freq = match v.to_uppercase().as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => return None,
                };
                have_freq = true;
            }
            "INTERVAL" => rule.interval = v.parse::<i64>().ok()?.max(1),
            "COUNT" => rule.count = Some(v.parse().ok()?),
            "UNTIL" => rule.until = Some(parse_until(v, ev)?),
            "BYDAY" => {
                for d in v.split(',') {
                    let d = d.trim().to_uppercase();
                    let (num, code) = d.split_at(d.len().checked_sub(2)?);
                    let ord = if num.is_empty() {
                        None
                    } else {
                        Some(num.trim_start_matches('+').parse::<i32>().ok()?)
                    };
                    rule.by_day.push((ord, weekday(code)?));
                }
            }
            "BYMONTHDAY" => {
                for d in v.split(',') {
                    rule.by_monthday.push(d.trim().parse().ok()?);
                }
            }
            "BYMONTH" => {
                for m in v.split(',') {
                    rule.by_month.push(m.trim().parse().ok()?);
                }
            }
            "WKST" => rule.week_start = weekday(&v.trim().to_uppercase())?,
            "BYSETPOS" | "BYHOUR" | "BYMINUTE" | "BYSECOND" | "BYYEARDAY" | "BYWEEKNO" => {
                return None;
            }
            _ => {}
        }
    }
    have_freq.then_some(rule)
}

fn parse_until(v: &str, ev: &Event) -> Option<NaiveDateTime> {
    if v.len() == 8 {
        let d = NaiveDate::parse_from_str(v, "%Y%m%d").ok()?;
        return d.and_hms_opt(23, 59, 59);
    }
    if let Some(body) = v.strip_suffix(['Z', 'z']) {
        let t = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
        return Some(t.and_utc().with_timezone(&ev.tz).naive_local());
    }
    NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%S").ok()
}

fn days_in_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (NaiveDate::from_ymd_opt(ny, nm, 1).unwrap() - NaiveDate::from_ymd_opt(y, m, 1).unwrap())
        .num_days() as u32
}

/// The days of month `m` of year `y` that the rule selects, ascending.
fn month_days(rule: &Rule, y: i32, m: u32, start_day: u32) -> Vec<NaiveDate> {
    let n = days_in_month(y, m);
    let mut days: Vec<u32> = Vec::new();
    if !rule.by_monthday.is_empty() {
        for &d in &rule.by_monthday {
            let d = if d < 0 { n as i32 + 1 + d } else { d };
            if (1..=n as i32).contains(&d) {
                days.push(d as u32);
            }
        }
        if !rule.by_day.is_empty() {
            days.retain(|&d| {
                let wd = NaiveDate::from_ymd_opt(y, m, d).unwrap().weekday();
                rule.by_day.iter().any(|(_, w)| *w == wd)
            });
        }
    } else if !rule.by_day.is_empty() {
        for d in 1..=n {
            let date = NaiveDate::from_ymd_opt(y, m, d).unwrap();
            let wd = date.weekday();
            let hit = rule.by_day.iter().any(|(ord, w)| {
                *w == wd
                    && match ord {
                        None => true,
                        Some(o) if *o > 0 => (d as i32 - 1) / 7 + 1 == *o,
                        Some(o) => (n as i32 - d as i32) / 7 + 1 == -*o,
                    }
            });
            if hit {
                days.push(d);
            }
        }
    } else if start_day <= n {
        days.push(start_day);
    }
    days.sort_unstable();
    days.dedup();
    days.into_iter()
        .filter_map(|d| NaiveDate::from_ymd_opt(y, m, d))
        .collect()
}

/// Occurrence start times of one rule, ascending, the first being the event's
/// own start, until `stop`.
fn starts(ev: &Event, rule: &Rule, stop: NaiveDateTime) -> Vec<NaiveDateTime> {
    let time = ev.start.time();
    let first = ev.start.date();
    let mut out = vec![ev.start];
    let cap = rule.count.unwrap_or(usize::MAX);
    let month_ok = |d: NaiveDate| rule.by_month.is_empty() || rule.by_month.contains(&d.month());
    let first_week = first - Duration::days(i64::from(first.weekday().days_since(rule.week_start)));
    let mut k: i64 = 0;
    'periods: while out.len() < cap && k < 100_000 {
        let mut days: Vec<NaiveDate> = Vec::new();
        match rule.freq {
            Freq::Daily => {
                let d = first + Duration::days(k * rule.interval);
                let wd_ok =
                    rule.by_day.is_empty() || rule.by_day.iter().any(|(_, w)| *w == d.weekday());
                let md_ok = rule.by_monthday.is_empty()
                    || rule.by_monthday.iter().any(|&x| {
                        let n = days_in_month(d.year(), d.month()) as i32;
                        (if x < 0 { n + 1 + x } else { x }) == d.day() as i32
                    });
                if wd_ok && md_ok && month_ok(d) {
                    days.push(d);
                }
            }
            Freq::Weekly => {
                let week = first_week + Duration::weeks(k * rule.interval);
                let wanted: Vec<Weekday> = if rule.by_day.is_empty() {
                    vec![first.weekday()]
                } else {
                    rule.by_day.iter().map(|(_, w)| *w).collect()
                };
                for i in 0..7 {
                    let d = week + Duration::days(i);
                    if wanted.contains(&d.weekday()) && month_ok(d) {
                        days.push(d);
                    }
                }
            }
            Freq::Monthly => {
                let idx = first.year() as i64 * 12 + first.month0() as i64 + k * rule.interval;
                let (y, m) = ((idx.div_euclid(12)) as i32, idx.rem_euclid(12) as u32 + 1);
                if rule.by_month.is_empty() || rule.by_month.contains(&m) {
                    days = month_days(rule, y, m, first.day());
                }
            }
            Freq::Yearly => {
                let y = first.year() + (k * rule.interval) as i32;
                let months: Vec<u32> = if rule.by_month.is_empty() {
                    vec![first.month()]
                } else {
                    let mut m = rule.by_month.clone();
                    m.sort_unstable();
                    m
                };
                for m in months {
                    days.extend(month_days(rule, y, m, first.day()));
                }
            }
        }
        for d in days {
            let t = d.and_time(time);
            if t <= ev.start {
                continue;
            }
            if rule.until.is_some_and(|u| t > u) || t > stop {
                break 'periods;
            }
            out.push(t);
            if out.len() >= cap {
                break 'periods;
            }
        }
        // The next period starts later than `stop`: nothing more can qualify.
        let next_floor = match rule.freq {
            Freq::Daily => first + Duration::days((k + 1) * rule.interval),
            Freq::Weekly => first_week + Duration::weeks((k + 1) * rule.interval),
            Freq::Monthly => {
                let idx =
                    first.year() as i64 * 12 + first.month0() as i64 + (k + 1) * rule.interval;
                NaiveDate::from_ymd_opt(idx.div_euclid(12) as i32, idx.rem_euclid(12) as u32 + 1, 1)
                    .unwrap_or(NaiveDate::MAX)
            }
            Freq::Yearly => {
                NaiveDate::from_ymd_opt(first.year() + ((k + 1) * rule.interval) as i32, 1, 1)
                    .unwrap_or(NaiveDate::MAX)
            }
        };
        if next_floor.and_time(NaiveTime::MIN) > stop {
            break;
        }
        k += 1;
    }
    out
}

/// A bare series for rule arithmetic: `rule` from `start` in `tz`.
fn series(rule: &str, start: NaiveDateTime, tz: Tz, all_day: bool) -> Event {
    Event {
        source: String::new(),
        uid: String::new(),
        summary: String::new(),
        location: String::new(),
        description: String::new(),
        all_day,
        start,
        tz,
        duration: Duration::zero(),
        rrule: Some(rule.to_string()),
        series_rule: None,
        exdates: Vec::new(),
        rdates: Vec::new(),
        recurrence_id: None,
        recurrence_tz: None,
        repeats: true,
        status: Default::default(),
        organizer: None,
        attendees: Vec::new(),
        alarms: Vec::new(),
        conference: String::new(),
    }
}

/// The starts a series of `rule` from `start` has. A rule that cannot be expanded counts every time as
/// one of them.
pub(crate) struct Ruled {
    event: Event,
    rule: Option<Rule>,
    /// Starts the series has besides the rule's: its extra dates.
    extra: Vec<NaiveDateTime>,
}

impl Ruled {
    pub(crate) fn new(rule: &str, start: NaiveDateTime, tz: Tz, all_day: bool) -> Ruled {
        let event = series(rule, start, tz, all_day);
        let rule = parse_rule(rule, &event);
        Ruled {
            event,
            rule,
            extra: Vec::new(),
        }
    }

    pub(crate) fn with_extra(self, extra: Vec<NaiveDateTime>) -> Ruled {
        Ruled { extra, ..self }
    }

    pub(crate) fn has(&self, at: NaiveDateTime) -> bool {
        self.extra.contains(&at)
            || self
                .rule
                .as_ref()
                .is_none_or(|r| starts(&self.event, r, at).contains(&at))
    }
}

/// The first start on or after `from`, at its time of day, of the series of `rule` that has a start at
/// `anchor` in the same rhythm (every second week counts from the anchor's week). The anchor's day when
/// there is none before it, or the rule cannot be expanded.
pub(crate) fn first_in_rhythm(
    rule: &str,
    anchor: NaiveDateTime,
    from: NaiveDateTime,
    tz: Tz,
    all_day: bool,
) -> NaiveDateTime {
    let fallback = anchor.date().and_time(from.time());
    let mut event = series(rule, anchor, tz, all_day);
    let Some(mut parsed) = parse_rule(rule, &event) else {
        return fallback;
    };
    // The end does not move the days of the rhythm.
    parsed.count = None;
    parsed.until = None;
    let day = anchor.date();
    let interval = parsed.interval;
    // A start long enough before `from`, whole periods back from the anchor.
    let back = |k: i64| -> Option<NaiveDate> {
        match parsed.freq {
            Freq::Daily => Some(day - Duration::days(k * interval)),
            Freq::Weekly => Some(day - Duration::weeks(k * interval)),
            Freq::Monthly => {
                let month = i64::from(day.year()) * 12 + i64::from(day.month0()) - k * interval;
                let named = !parsed.by_day.is_empty() || !parsed.by_monthday.is_empty();
                NaiveDate::from_ymd_opt(
                    month.div_euclid(12) as i32,
                    month.rem_euclid(12) as u32 + 1,
                    if named { day.day().min(28) } else { day.day() },
                )
            }
            Freq::Yearly => day.with_year(day.year() - (k * interval) as i32),
        }
    };
    let Some(early) = (1..10_000).find_map(|k| back(k).filter(|d| *d < from.date())) else {
        return fallback;
    };
    event.start = early.and_time(from.time());
    let stop = day.and_time(from.time());
    starts(&event, &parsed, stop)
        .into_iter()
        .skip(1)
        .find(|t| t.date() >= from.date())
        .unwrap_or(fallback)
}

fn overlaps(ev: &Event, from: DateTime<Utc>, to: DateTime<Utc>) -> bool {
    let (s, e) = (ev.start_utc(), ev.end_utc());
    if e > s {
        s < to && e > from
    } else {
        s >= from && s < to
    }
}

/// The start a detached instance replaces, as a wall-clock time in its series' zone `tz`. The instance
/// may have been moved to another zone.
fn replaced_start(o: &Event, tz: Tz) -> Option<NaiveDateTime> {
    let at = o.recurrence_id?;
    Some(match o.recurrence_tz {
        Some(own) if own != tz => to_utc(own, at).with_timezone(&tz).naive_local(),
        _ => at,
    })
}

/// The events (single and recurring, detached instances included) that
/// overlap [from, to), recurring ones expanded into one event per occurrence.
pub fn expand(events: &[Event], from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<Event> {
    let mut overrides: HashMap<&str, Vec<&Event>> = HashMap::new();
    for e in events.iter().filter(|e| e.recurrence_id.is_some()) {
        overrides.entry(e.uid.as_str()).or_default().push(e);
    }
    let masters: HashSet<&str> = events
        .iter()
        .filter(|e| e.recurrence_id.is_none())
        .map(|e| e.uid.as_str())
        .collect();
    let mut out = Vec::new();
    for e in events {
        if e.recurrence_id.is_some() {
            // An override whose master is absent still lists on its own.
            if (!masters.contains(e.uid.as_str()) || e.uid.is_empty()) && overlaps(e, from, to) {
                out.push(e.clone());
            }
            continue;
        }
        let rule = e.rrule.as_deref().and_then(|r| parse_rule(r, e));
        if rule.is_none() && e.rdates.is_empty() {
            if overlaps(e, from, to) {
                out.push(e.clone());
            }
            continue;
        }
        // Wall-clock stop: the window end in the event's zone, a day to spare.
        let stop = to.with_timezone(&e.tz).naive_local() + Duration::days(1);
        let replaced: HashSet<NaiveDateTime> = overrides
            .get(e.uid.as_str())
            .map(|v| v.iter().filter_map(|o| replaced_start(o, e.tz)).collect())
            .unwrap_or_default();
        let mut all = match &rule {
            Some(rule) => starts(e, rule, stop),
            None => vec![e.start],
        };
        all.extend(&e.rdates);
        all.sort_unstable();
        all.dedup();
        for s in all {
            if e.exdates.contains(&s) || replaced.contains(&s) {
                continue;
            }
            let mut occ = e.clone();
            occ.start = s;
            occ.rrule = None;
            occ.exdates.clear();
            occ.rdates.clear();
            if overlaps(&occ, from, to) {
                out.push(occ);
            }
        }
        for o in overrides.get(e.uid.as_str()).into_iter().flatten() {
            if overlaps(o, from, to) {
                let mut o = (*o).clone();
                o.recurrence_id = replaced_start(&o, e.tz);
                o.recurrence_tz = Some(e.tz);
                out.push(o);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical::parse_events;
    use chrono::TimeZone;
    use chrono_tz::America::New_York;

    fn events(body: &str) -> Vec<Event> {
        let text = format!("BEGIN:VCALENDAR\r\n{body}END:VCALENDAR\r\n");
        parse_events(&text, New_York)
    }

    fn vevent(props: &str) -> String {
        format!("BEGIN:VEVENT\r\n{props}END:VEVENT\r\n")
    }

    fn day(y: i32, m: u32, d: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, 0, 0, 0).unwrap()
    }

    /// Local start times as `MM-DD HH:MM`.
    fn starts_of(out: &[Event]) -> Vec<String> {
        let mut v: Vec<_> = out.iter().map(|e| e.start).collect();
        v.sort();
        v.iter()
            .map(|t| t.format("%m-%d %H:%M").to_string())
            .collect()
    }

    #[test]
    fn a_daily_rule_expands_inside_the_window_only() {
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20261215T090000\r\nDTEND;TZID=America/New_York:20261215T093000\r\nRRULE:FREQ=DAILY\r\n",
        ));
        let out = expand(&ev, day(2026, 12, 20), day(2026, 12, 23));
        assert_eq!(
            starts_of(&out),
            ["12-20 09:00", "12-21 09:00", "12-22 09:00"]
        );
        assert!(
            out.iter()
                .all(|e| e.rrule.is_none() && e.duration == Duration::minutes(30))
        );
    }

    #[test]
    fn interval_count_and_until_end_a_series() {
        let rule = |r: &str| {
            let ev = events(&vevent(&format!(
                "UID:a\r\nDTSTART;TZID=America/New_York:20261201T100000\r\nRRULE:{r}\r\n"
            )));
            starts_of(&expand(&ev, day(2026, 11, 1), day(2027, 6, 1)))
        };
        assert_eq!(
            rule("FREQ=DAILY;INTERVAL=3;COUNT=4"),
            ["12-01 10:00", "12-04 10:00", "12-07 10:00", "12-10 10:00"]
        );
        assert_eq!(
            rule("FREQ=DAILY;UNTIL=20261203"),
            ["12-01 10:00", "12-02 10:00", "12-03 10:00"]
        );
        // UNTIL in UTC: 15:00Z is 10:00 in New York, still included.
        assert_eq!(
            rule("FREQ=DAILY;UNTIL=20261202T150000Z"),
            ["12-01 10:00", "12-02 10:00"]
        );
    }

    #[test]
    fn weekly_byday_repeats_on_those_weekdays_every_interval() {
        // 2026-12-01 is a Tuesday.
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20261201T100000\r\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH;COUNT=5\r\n",
        ));
        let out = expand(&ev, day(2026, 11, 1), day(2027, 6, 1));
        assert_eq!(
            starts_of(&out),
            [
                "12-01 10:00",
                "12-03 10:00",
                "12-15 10:00",
                "12-17 10:00",
                "12-29 10:00"
            ]
        );
    }

    #[test]
    fn a_week_that_starts_on_sunday_decides_which_weeks_an_interval_skips() {
        // Every other week on Sunday and Monday from Monday 1 March 2027. With weeks from Sunday the
        // first one is 28 February to 6 March, the next 14 to 20 March.
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20270301T100000\r\nRRULE:FREQ=WEEKLY;WKST=SU;INTERVAL=2;BYDAY=SU,MO;COUNT=4\r\n",
        ));
        let out = expand(&ev, day(2027, 2, 1), day(2027, 6, 1));
        assert_eq!(
            starts_of(&out),
            ["03-01 10:00", "03-14 10:00", "03-15 10:00", "03-28 10:00"]
        );
    }

    #[test]
    fn an_event_with_extra_dates_repeats() {
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20270301T100000\r\nRDATE;TZID=America/New_York:20270304T100000\r\n",
        ));
        let out = expand(&ev, day(2027, 2, 1), day(2027, 6, 1));
        assert_eq!(starts_of(&out), ["03-01 10:00", "03-04 10:00"]);
        assert!(out.iter().all(|e| e.repeats));
    }

    #[test]
    fn monthly_by_ordinal_weekday_and_from_the_end() {
        let rule = |r: &str| {
            let ev = events(&vevent(&format!(
                "UID:a\r\nDTSTART;TZID=America/New_York:20261203T180000\r\nRRULE:{r};COUNT=3\r\n"
            )));
            starts_of(&expand(&ev, day(2026, 11, 1), day(2028, 1, 1)))
        };
        // First Thursday: Dec 3, Jan 7, Feb 4.
        assert_eq!(
            rule("FREQ=MONTHLY;BYDAY=1TH"),
            ["12-03 18:00", "01-07 18:00", "02-04 18:00"]
        );
        // Last Friday: the event's own start (a Thursday) leads, then Dec 25, Jan 29.
        assert_eq!(
            rule("FREQ=MONTHLY;BYDAY=-1FR"),
            ["12-03 18:00", "12-25 18:00", "01-29 18:00"]
        );
        // Last day of the month.
        assert_eq!(
            rule("FREQ=MONTHLY;BYMONTHDAY=-1"),
            ["12-03 18:00", "12-31 18:00", "01-31 18:00"]
        );
    }

    #[test]
    fn monthly_on_the_31st_skips_short_months() {
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20260131T080000\r\nRRULE:FREQ=MONTHLY;COUNT=4\r\n",
        ));
        let out = expand(&ev, day(2026, 1, 1), day(2027, 1, 1));
        assert_eq!(
            starts_of(&out),
            ["01-31 08:00", "03-31 08:00", "05-31 08:00", "07-31 08:00"]
        );
    }

    #[test]
    fn yearly_repeats_on_the_date_and_honors_bymonth() {
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;VALUE=DATE:20250614\r\nRRULE:FREQ=YEARLY\r\n",
        ));
        let out = expand(&ev, day(2026, 6, 1), day(2028, 6, 20));
        assert_eq!(
            out.iter()
                .map(|e| e.start.date().to_string())
                .collect::<Vec<_>>(),
            ["2026-06-14", "2027-06-14", "2028-06-14"]
        );
        assert!(out.iter().all(|e| e.all_day));
    }

    #[test]
    fn wall_clock_time_holds_across_a_dst_change() {
        // New York leaves DST on 2027-03-14: 09:00 is 14:00Z before, 13:00Z after.
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;TZID=America/New_York:20270312T090000\r\nRRULE:FREQ=DAILY;COUNT=4\r\n",
        ));
        let out = expand(&ev, day(2027, 3, 1), day(2027, 4, 1));
        let utc: Vec<String> = out
            .iter()
            .map(|e| e.start_utc().format("%d %H:%M").to_string())
            .collect();
        assert_eq!(utc, ["12 14:00", "13 14:00", "14 13:00", "15 13:00"]);
    }

    #[test]
    fn exdates_remove_occurrences_and_detached_instances_replace_them() {
        let ev = events(&format!(
            "{}{}",
            vevent(
                "UID:a\r\nSUMMARY:Series\r\nDTSTART;TZID=America/New_York:20261220T090000\r\nRRULE:FREQ=DAILY;COUNT=5\r\nEXDATE;TZID=America/New_York:20261221T090000\r\n"
            ),
            vevent(
                "UID:a\r\nSUMMARY:Moved\r\nRECURRENCE-ID;TZID=America/New_York:20261222T090000\r\nDTSTART;TZID=America/New_York:20261222T160000\r\n"
            ),
        ));
        let out = expand(&ev, day(2026, 12, 19), day(2026, 12, 26));
        let mut got: Vec<(String, String)> = out
            .iter()
            .map(|e| (e.start.format("%d %H:%M").to_string(), e.summary.clone()))
            .collect();
        got.sort();
        assert_eq!(
            got,
            [
                ("20 09:00".into(), "Series".into()),
                ("22 16:00".into(), "Moved".into()),
                ("23 09:00".into(), "Series".into()),
                ("24 09:00".into(), "Series".into()),
            ]
        );
    }

    #[test]
    fn single_events_filter_by_overlap_and_unsupported_rules_keep_the_first_occurrence() {
        let ev = events(&format!(
            "{}{}{}",
            vevent("UID:in\r\nDTSTART:20261222T200000Z\r\nDTEND:20261222T210000Z\r\n"),
            vevent("UID:out\r\nDTSTART:20270222T200000Z\r\nDTEND:20270222T210000Z\r\n"),
            vevent(
                "UID:odd\r\nDTSTART:20261222T200000Z\r\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1\r\n"
            ),
        ));
        let out = expand(&ev, day(2026, 12, 1), day(2027, 1, 1));
        let mut uids: Vec<_> = out.iter().map(|e| e.uid.as_str()).collect();
        uids.sort();
        assert_eq!(uids, ["in", "odd"]);
    }

    #[test]
    fn an_all_day_event_that_began_before_the_window_still_overlaps_it() {
        let ev = events(&vevent(
            "UID:a\r\nDTSTART;VALUE=DATE:20261230\r\nDTEND;VALUE=DATE:20270103\r\n",
        ));
        assert_eq!(expand(&ev, day(2027, 1, 1), day(2027, 1, 2)).len(), 1);
        // The event ends at 2027-01-03 00:00 New York, 05:00 UTC.
        let later = Utc.with_ymd_and_hms(2027, 1, 3, 6, 0, 0).unwrap();
        assert_eq!(expand(&ev, later, day(2027, 1, 4)).len(), 0);
    }

    #[test]
    fn rdates_add_occurrences_to_a_rule_and_to_a_single_event() {
        let ev = events(&vevent(
            "UID:r\r\nDTSTART;TZID=America/New_York:20270301T090000\r\nDTEND;TZID=America/New_York:20270301T100000\r\nRRULE:FREQ=WEEKLY;COUNT=2\r\nRDATE;TZID=America/New_York:20270304T090000\r\nEXDATE;TZID=America/New_York:20270308T090000\r\n",
        ));
        let from = Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap();
        let to = Utc.with_ymd_and_hms(2027, 3, 20, 0, 0, 0).unwrap();
        let got: Vec<String> = expand(&ev, from, to)
            .iter()
            .map(|e| e.start.format("%m-%d %H:%M").to_string())
            .collect();
        assert_eq!(got, ["03-01 09:00", "03-04 09:00"]);
        let ev = events(&vevent(
            "UID:s\r\nDTSTART;TZID=America/New_York:20270301T090000\r\nRDATE;TZID=America/New_York:20270303T090000\r\n",
        ));
        let got: Vec<String> = expand(&ev, from, to)
            .iter()
            .map(|e| e.start.format("%m-%d %H:%M").to_string())
            .collect();
        assert_eq!(got, ["03-01 09:00", "03-03 09:00"]);
    }
}
