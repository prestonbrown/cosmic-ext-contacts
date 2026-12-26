//! iCalendar (RFC 5545) parsing of VEVENTs.
//!
//! An event keeps its start as a wall-clock time in its own zone, because
//! recurrences repeat at the same wall-clock time across DST changes.
//! Besides the times it reads the organizer, attendees, status, alarms and video link
//! that an event card shows.

use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::alarm::{self, Alarm};
use crate::text::{split_line, unescape, unfold};

/// An attendee's answer (PARTSTAT).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Reply {
    #[default]
    NeedsAction,
    Accepted,
    Declined,
    Tentative,
    Delegated,
}

/// The organizer or an attendee.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Person {
    /// The CN parameter, or empty.
    pub name: String,
    /// The address without its `mailto:`.
    pub email: String,
    pub reply: Reply,
}

/// An event's STATUS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Status {
    #[default]
    Confirmed,
    Tentative,
    Canceled,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Event {
    /// The source (calendar) the event was read from; empty straight from the parser.
    pub source: String,
    pub uid: String,
    pub summary: String,
    pub location: String,
    pub description: String,
    pub all_day: bool,
    /// Wall-clock start in `tz`; midnight for an all-day event.
    pub start: NaiveDateTime,
    pub tz: Tz,
    /// An all-day event's duration is whole days.
    #[cfg_attr(feature = "serde", serde(with = "crate::seconds"))]
    pub duration: Duration,
    pub rrule: Option<String>,
    /// The series' RRULE, kept on each occurrence after expansion clears `rrule`; None for an event
    /// that does not repeat and for a moved instance, which has no rule of its own.
    pub series_rule: Option<String>,
    pub exdates: Vec<NaiveDateTime>,
    /// Extra occurrence starts (RDATE) in the master's zone.
    pub rdates: Vec<NaiveDateTime>,
    /// Set on a detached instance: the start it replaces. After expansion it is in the master's zone,
    /// straight from the parser in the instance's own.
    pub recurrence_id: Option<NaiveDateTime>,
    /// The zone of `recurrence_id`; None when it was written without one, which means the master's.
    pub recurrence_tz: Option<Tz>,
    /// True for a series (a rule or extra dates) and for a detached instance, also after expansion cleared `rrule`.
    pub repeats: bool,
    pub status: Status,
    pub organizer: Option<Person>,
    pub attendees: Vec<Person>,
    /// Its alarms, as stored.
    pub alarms: Vec<Alarm>,
    /// A video call link: X-GOOGLE-CONFERENCE, else the URL property.
    pub conference: String,
}

impl Event {
    pub fn start_utc(&self) -> DateTime<Utc> {
        to_utc(self.tz, self.start)
    }

    /// The end as an instant. A timed event lasts `duration` of real time; an all-day event
    /// ends `duration` of calendar days after its start.
    pub fn end_utc(&self) -> DateTime<Utc> {
        if self.all_day {
            to_utc(self.tz, self.start + self.duration)
        } else {
            self.start_utc() + self.duration
        }
    }

    /// The wall-clock start and end as shown in `zone`. An all-day event has no zone: its dates
    /// stay as written, and its end is exclusive.
    pub fn local_span(&self, zone: Tz) -> (NaiveDateTime, NaiveDateTime) {
        if self.all_day {
            (self.start, self.start + self.duration)
        } else {
            (
                self.start_utc().with_timezone(&zone).naive_local(),
                self.end_utc().with_timezone(&zone).naive_local(),
            )
        }
    }
}

/// A wall-clock time as an instant. A time skipped by a DST jump moves
/// forward by the jump; an ambiguous one takes the earlier reading.
pub fn to_utc(tz: Tz, local: NaiveDateTime) -> DateTime<Utc> {
    match tz.from_local_datetime(&local) {
        chrono::LocalResult::Single(t) => t.with_timezone(&Utc),
        chrono::LocalResult::Ambiguous(a, _) => a.with_timezone(&Utc),
        chrono::LocalResult::None => tz
            .from_local_datetime(&(local + Duration::hours(1)))
            .earliest()
            .map(|t| t.with_timezone(&Utc))
            .unwrap_or_else(|| Utc.from_utc_datetime(&local)),
    }
}

/// A zone from a TZID: an Olson name, an Evolution
/// `/freeassociation.sourceforge.net/…/Area/City` path or a Windows name such as
/// `Pacific Standard Time`; anything else is None.
pub fn zone_from_tzid(tzid: &str) -> Option<Tz> {
    let tzid = tzid.trim().trim_matches('"');
    if let Ok(tz) = tzid.parse::<Tz>() {
        return Some(tz);
    }
    if let Some(tz) = crate::winzones::windows_zone(tzid) {
        return Some(tz);
    }
    let parts: Vec<&str> = tzid.split('/').filter(|p| !p.is_empty()).collect();
    for take in [3, 2, 1] {
        if parts.len() >= take {
            let name = parts[parts.len() - take..].join("/");
            if let Ok(tz) = name.parse::<Tz>() {
                return Some(tz);
            }
        }
    }
    None
}

/// A parsed DATE or DATE-TIME: the wall-clock time, its zone and whether it is
/// a date.
struct When {
    local: NaiveDateTime,
    tz: Tz,
    date_only: bool,
}

fn parse_when(value: &str, params: &[(String, String)], floating: Tz) -> Option<When> {
    let value = value.trim();
    let date_only = params
        .iter()
        .any(|(k, v)| k == "VALUE" && v.eq_ignore_ascii_case("DATE"))
        || (value.len() == 8 && !value.contains('T'));
    if date_only {
        let d = NaiveDate::parse_from_str(value.get(..8)?, "%Y%m%d").ok()?;
        return Some(When {
            local: d.and_time(NaiveTime::MIN),
            tz: floating,
            date_only: true,
        });
    }
    let (body, utc) = match value.strip_suffix(['Z', 'z']) {
        Some(b) => (b, true),
        None => (value, false),
    };
    let local = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S").ok()?;
    let tz = if utc {
        Tz::UTC
    } else {
        params
            .iter()
            .find(|(k, _)| k == "TZID")
            .and_then(|(_, v)| zone_from_tzid(v))
            .unwrap_or(floating)
    };
    Some(When {
        local,
        tz,
        date_only: false,
    })
}

/// A DATE or DATE-TIME property value as the wall-clock time in the zone `tz`. One written without
/// a zone is a wall-clock time of `tz` already; a date keeps its day.
pub(crate) fn wall_time(value: &str, params: &[(String, String)], tz: Tz) -> Option<NaiveDateTime> {
    let w = parse_when(value, params, tz)?;
    Some(if w.date_only || w.tz == tz {
        w.local
    } else {
        to_utc(w.tz, w.local).with_timezone(&tz).naive_local()
    })
}

/// `P1DT2H30M`, `PT45M`, `P2W`; a leading `-` negates.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (neg, text) = match text.strip_prefix('-') {
        Some(t) => (true, t),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let text = text.strip_prefix('P')?;
    let mut total = Duration::zero();
    let mut num = String::new();
    let mut in_time = false;
    for c in text.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => num.push(c),
            unit => {
                let n: i64 = num.parse().ok()?;
                num.clear();
                total += match (unit, in_time) {
                    ('W', _) => Duration::weeks(n),
                    ('D', _) => Duration::days(n),
                    ('H', true) => Duration::hours(n),
                    ('M', true) => Duration::minutes(n),
                    ('S', true) => Duration::seconds(n),
                    _ => return None,
                };
            }
        }
    }
    if !num.is_empty() {
        return None;
    }
    Some(if neg { -total } else { total })
}

#[derive(Default)]
struct Raw {
    uid: String,
    summary: String,
    location: String,
    description: String,
    dtstart: Option<(String, Vec<(String, String)>)>,
    dtend: Option<(String, Vec<(String, String)>)>,
    duration: Option<String>,
    rrule: Option<String>,
    /// Every RRULE line's value.
    rules: Vec<String>,
    exdates: Vec<(String, Vec<(String, String)>)>,
    rdates: Vec<(String, Vec<(String, String)>)>,
    recurrence_id: Option<(String, Vec<(String, String)>)>,
    status: Status,
    organizer: Option<Person>,
    attendees: Vec<Person>,
    alarms: Vec<Alarm>,
    url: String,
    conference: String,
}

fn person(value: &str, params: &[(String, String)]) -> Person {
    let email = value
        .trim()
        .strip_prefix("mailto:")
        .or_else(|| value.trim().strip_prefix("MAILTO:"))
        .unwrap_or(value.trim())
        .to_string();
    let param = |k: &str| {
        params
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or("")
    };
    let reply = match param("PARTSTAT").to_uppercase().as_str() {
        "ACCEPTED" => Reply::Accepted,
        "DECLINED" => Reply::Declined,
        "TENTATIVE" => Reply::Tentative,
        "DELEGATED" => Reply::Delegated,
        _ => Reply::NeedsAction,
    };
    Person {
        name: param("CN").to_string(),
        email,
        reply,
    }
}

/// Every VEVENT in `text`, which may be a whole VCALENDAR with several events
/// (a master and its detached instances). `floating` is the zone for times
/// written without one.
pub fn parse_events(text: &str, floating: Tz) -> Vec<Event> {
    let mut events = Vec::new();
    // A bare VEVENT and one wrapped in a VCALENDAR both parse.
    let mut stack: Vec<String> = Vec::new();
    let mut cur: Option<Raw> = None;
    let mut alarm: Vec<String> = Vec::new();
    for line in unfold(text) {
        let Some((name, params, value)) = split_line(&line) else {
            continue;
        };
        match name.as_str() {
            "BEGIN" => {
                let component = value.trim().to_uppercase();
                if component == "VEVENT" && cur.is_none() {
                    cur = Some(Raw::default());
                }
                stack.push(component);
            }
            "END" => {
                let done = stack.pop();
                if done.as_deref() == Some("VALARM") {
                    let read = alarm::read(alarm.iter().map(String::as_str));
                    if let (Some(r), Some(a)) = (cur.as_mut(), read) {
                        r.alarms.push(a);
                    }
                    alarm.clear();
                }
                if done.as_deref() == Some("VEVENT")
                    && stack.last().map(String::as_str) != Some("VEVENT")
                    && let Some(e) = cur.take().and_then(|r| build(r, floating))
                {
                    events.push(e);
                }
            }
            // The lines of an event's alarm, read when it ends.
            _ if stack.last().map(String::as_str) == Some("VALARM")
                && stack.iter().rev().nth(1).map(String::as_str) == Some("VEVENT") =>
            {
                alarm.push(line.to_string());
            }
            // Only properties of the VEVENT itself, not of a nested VALARM.
            _ if stack.last().map(String::as_str) != Some("VEVENT") => {}
            _ => {
                let Some(r) = cur.as_mut() else { continue };
                match name.as_str() {
                    "UID" => r.uid = unescape(value),
                    "SUMMARY" => r.summary = unescape(value),
                    "LOCATION" => r.location = unescape(value),
                    "DESCRIPTION" => r.description = unescape(value),
                    "DTSTART" => r.dtstart = Some((value.to_string(), params)),
                    "DTEND" | "DUE" => r.dtend = Some((value.to_string(), params)),
                    "DURATION" => r.duration = Some(value.to_string()),
                    "RRULE" => {
                        r.rrule = Some(value.to_string());
                        r.rules.push(value.to_string());
                    }
                    "EXDATE" => {
                        for v in value.split(',') {
                            r.exdates.push((v.to_string(), params.clone()));
                        }
                    }
                    "RDATE" => {
                        for v in value.split(',') {
                            // A PERIOD (`start/end`) adds an occurrence at its start.
                            let start = v.split_once('/').map_or(v, |(s, _)| s);
                            r.rdates.push((start.to_string(), params.clone()));
                        }
                    }
                    "RECURRENCE-ID" => r.recurrence_id = Some((value.to_string(), params)),
                    "STATUS" => {
                        r.status = match value.trim().to_uppercase().as_str() {
                            "TENTATIVE" => Status::Tentative,
                            "CANCELLED" => Status::Canceled,
                            _ => Status::Confirmed,
                        }
                    }
                    "ORGANIZER" => r.organizer = Some(person(value, &params)),
                    "ATTENDEE" => r.attendees.push(person(value, &params)),
                    "URL" => r.url = value.trim().to_string(),
                    "X-GOOGLE-CONFERENCE" => r.conference = value.trim().to_string(),
                    _ => {}
                }
            }
        }
    }
    events
}

fn build(r: Raw, floating: Tz) -> Option<Event> {
    let (sv, sp) = r.dtstart.as_ref()?;
    let start = parse_when(sv, sp, floating)?;
    let duration = if let Some((ev, ep)) = &r.dtend {
        let end = parse_when(ev, ep, floating)?;
        if start.date_only {
            end.local - start.local
        } else {
            to_utc(end.tz, end.local) - to_utc(start.tz, start.local)
        }
    } else if let Some(d) = r.duration.as_deref().and_then(parse_duration) {
        d
    } else if start.date_only {
        Duration::days(1)
    } else {
        Duration::zero()
    };
    // A start-to-end span cannot run backwards.
    let duration = duration.max(Duration::zero());
    // Exceptions, extra dates and replaced instances compare in the event's own zone; one
    // written without a zone is a wall-clock time of the series.
    let in_zone = |(v, p): &(String, Vec<(String, String)>)| wall_time(v, p, start.tz);
    let repeats = r.rrule.is_some() || r.recurrence_id.is_some() || !r.rdates.is_empty();
    let named_zone = |(v, p): &(String, Vec<(String, String)>)| {
        !start.date_only && (v.trim().ends_with(['Z', 'z']) || p.iter().any(|(k, _)| k == "TZID"))
    };
    let recurrence_tz = r
        .recurrence_id
        .as_ref()
        .filter(|w| named_zone(w))
        .map(|_| start.tz);
    let conference = if r.conference.is_empty() {
        r.url.clone()
    } else {
        r.conference.clone()
    };
    Some(Event {
        source: String::new(),
        uid: r.uid,
        summary: r.summary,
        location: r.location,
        description: r.description,
        all_day: start.date_only,
        start: start.local,
        tz: start.tz,
        duration,
        // One rule a line when there are several, which no editor can say.
        series_rule: (!r.rules.is_empty()).then(|| r.rules.join("\n")),
        rrule: r.rrule,
        exdates: r.exdates.iter().filter_map(in_zone).collect(),
        rdates: r.rdates.iter().filter_map(in_zone).collect(),
        recurrence_id: r.recurrence_id.as_ref().and_then(in_zone),
        recurrence_tz,
        repeats,
        status: r.status,
        organizer: r.organizer,
        attendees: r.attendees,
        alarms: r.alarms,
        conference,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alarm::Trigger;

    fn wrap(body: &str) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\n{body}END:VEVENT\r\nEND:VCALENDAR\r\n"
        )
    }

    fn one(body: &str) -> Event {
        let mut v = parse_events(&wrap(body), chrono_tz::America::New_York);
        assert_eq!(v.len(), 1);
        v.remove(0)
    }

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn a_tzid_start_keeps_its_zone_and_converts_to_the_right_instant() {
        let e = one(
            "UID:a\r\nSUMMARY:Standup\r\nDTSTART;TZID=America/Los_Angeles:20261222T090000\r\nDTEND;TZID=America/Los_Angeles:20261222T093000\r\n",
        );
        assert_eq!(e.tz, chrono_tz::America::Los_Angeles);
        assert_eq!(e.start, dt("2026-12-22 09:00"));
        assert_eq!(e.duration, Duration::minutes(30));
        // 09:00 PST is 17:00 UTC.
        assert_eq!(e.start_utc().to_rfc3339(), "2026-12-22T17:00:00+00:00");
    }

    #[test]
    fn a_utc_start_is_in_utc() {
        let e = one("UID:a\r\nDTSTART:20261222T200000Z\r\nDTEND:20261222T210000Z\r\n");
        assert_eq!(e.tz, Tz::UTC);
        assert_eq!(e.end_utc().to_rfc3339(), "2026-12-22T21:00:00+00:00");
    }

    #[test]
    fn a_floating_start_uses_the_given_zone() {
        let e = one("UID:a\r\nDTSTART:20261222T150000\r\n");
        assert_eq!(e.tz, chrono_tz::America::New_York);
        assert_eq!(e.start_utc().to_rfc3339(), "2026-12-22T20:00:00+00:00");
        assert_eq!(e.duration, Duration::zero());
    }

    #[test]
    fn an_evolution_style_tzid_path_resolves() {
        let e = one(
            "UID:a\r\nDTSTART;TZID=/freeassociation.sourceforge.net/Tzfile/Europe/Berlin:20261222T100000\r\n",
        );
        assert_eq!(e.tz, chrono_tz::Europe::Berlin);
    }

    #[test]
    fn a_date_value_is_an_all_day_event_with_an_exclusive_end() {
        let e = one("UID:a\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261227\r\n");
        assert!(e.all_day);
        assert_eq!(e.start, dt("2026-12-24 00:00"));
        assert_eq!(e.duration, Duration::days(3));
        let e = one("UID:a\r\nDTSTART;VALUE=DATE:20261224\r\n");
        assert_eq!(e.duration, Duration::days(1));
    }

    #[test]
    fn duration_replaces_dtend() {
        let e = one("UID:a\r\nDTSTART:20261222T200000Z\r\nDURATION:PT1H30M\r\n");
        assert_eq!(e.duration, Duration::minutes(90));
        assert_eq!(parse_duration("P1DT2H"), Some(Duration::hours(26)));
        assert_eq!(parse_duration("P2W"), Some(Duration::weeks(2)));
        assert_eq!(parse_duration("-PT15M"), Some(Duration::minutes(-15)));
        assert_eq!(parse_duration("PT"), Some(Duration::zero()));
        assert_eq!(parse_duration("garbage"), None);
        assert_eq!(parse_duration("P5"), None);
    }

    #[test]
    fn folded_and_escaped_text_is_unfolded_and_unescaped() {
        let e = one(
            "UID:a\r\nSUMMARY:Lunch\\, with\\; Ann and a very long\r\n  title\r\nLOCATION:Room 4\\nFloor 2\r\nDESCRIPTION:Bring\\\\bag\r\nDTSTART:20261222T200000Z\r\n",
        );
        assert_eq!(e.summary, "Lunch, with; Ann and a very long title");
        assert_eq!(e.location, "Room 4\nFloor 2");
        assert_eq!(e.description, "Bring\\bag");
    }

    #[test]
    fn alarms_and_timezone_blocks_do_not_leak_into_the_event() {
        let text = "BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nBEGIN:STANDARD\r\nDTSTART:19701101T020000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Real\r\nDTSTART:20261222T200000Z\r\nBEGIN:VALARM\r\nSUMMARY:Alarm text\r\nDESCRIPTION:ring\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = parse_events(text, Tz::UTC);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].summary, "Real");
        assert_eq!(v[0].description, "");
    }

    #[test]
    fn exdates_and_recurrence_ids_convert_into_the_masters_zone() {
        let e = one(
            "UID:a\r\nDTSTART;TZID=America/New_York:20261222T090000\r\nRRULE:FREQ=DAILY\r\nEXDATE:20261223T140000Z,20261224T140000Z\r\nEXDATE;TZID=America/New_York:20261225T090000\r\n",
        );
        assert_eq!(
            e.exdates,
            [
                dt("2026-12-23 09:00"),
                dt("2026-12-24 09:00"),
                dt("2026-12-25 09:00")
            ]
        );
        assert_eq!(e.rrule.as_deref(), Some("FREQ=DAILY"));
    }

    #[test]
    fn people_status_link_and_alarms_are_read() {
        let e = one(
            "UID:a\r\nDTSTART:20261222T200000Z\r\nSTATUS:TENTATIVE\r\nURL:https://example.test/join\r\nORGANIZER;CN=Ann Placeholder:mailto:ann@example.test\r\nATTENDEE;CN=Bo;PARTSTAT=DECLINED:MAILTO:bo@example.test\r\nATTENDEE:mailto:cy@example.test\r\nBEGIN:VALARM\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER;RELATED=END:PT5M\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER;VALUE=DATE-TIME:20261222T190000Z\r\nEND:VALARM\r\nBEGIN:VALARM\r\nTRIGGER:-P1D\r\nEND:VALARM\r\n",
        );
        assert_eq!(e.status, Status::Tentative);
        // The URL stands in for a missing conference link.
        assert_eq!(e.conference, "https://example.test/join");
        assert_eq!(e.organizer.as_ref().unwrap().name, "Ann Placeholder");
        assert_eq!(e.attendees[0].email, "bo@example.test");
        assert_eq!(e.attendees[0].reply, Reply::Declined);
        assert_eq!(e.attendees[1].reply, Reply::NeedsAction);
        let alarm = |trigger| Alarm {
            action: alarm::Action::Other,
            trigger,
            repeats: false,
        };
        let evening = NaiveDateTime::parse_from_str("2026-12-22 19:00", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(
            e.alarms,
            [
                alarm(Trigger::Start(Duration::minutes(10))),
                alarm(Trigger::End(Duration::minutes(-5))),
                alarm(Trigger::At(evening)),
                alarm(Trigger::Start(Duration::days(1))),
            ]
        );
        assert!(!e.repeats);
    }

    #[test]
    fn a_google_conference_link_wins_over_the_url() {
        let e = one(
            "UID:a\r\nDTSTART:20261222T200000Z\r\nURL:https://example.test/page\r\nX-GOOGLE-CONFERENCE:https://meet.example.test/x\r\n",
        );
        assert_eq!(e.conference, "https://meet.example.test/x");
    }

    #[test]
    fn a_series_and_a_detached_instance_both_repeat() {
        let e = one("UID:a\r\nDTSTART:20261222T200000Z\r\nRRULE:FREQ=DAILY\r\n");
        assert!(e.repeats);
        let e = one("UID:a\r\nDTSTART:20261222T200000Z\r\nRECURRENCE-ID:20261223T200000Z\r\n");
        assert!(e.repeats);
    }

    #[test]
    fn a_timed_event_is_shown_in_the_zone_asked_for_and_an_all_day_one_is_not_moved() {
        let e = one("UID:a\r\nDTSTART:20261222T200000Z\r\nDTEND:20261222T210000Z\r\n");
        let (s, t) = e.local_span(chrono_tz::Asia::Tokyo);
        assert_eq!((s, t), (dt("2026-12-23 05:00"), dt("2026-12-23 06:00")));
        let d = one("UID:a\r\nDTSTART;VALUE=DATE:20261224\r\n");
        let (s, t) = d.local_span(chrono_tz::Asia::Tokyo);
        assert_eq!((s, t), (dt("2026-12-24 00:00"), dt("2026-12-25 00:00")));
    }

    #[test]
    fn a_bare_vevent_without_a_calendar_wrapper_parses() {
        let v = parse_events(
            "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Bare\r\nDTSTART:20261222T200000Z\r\nEND:VEVENT\r\n",
            Tz::UTC,
        );
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].summary, "Bare");
    }

    #[test]
    fn an_event_without_a_start_is_skipped_and_several_events_parse() {
        let text = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:bad\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:one\r\nDTSTART:20261222T200000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:one\r\nRECURRENCE-ID:20261223T200000Z\r\nDTSTART:20261223T220000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let v = parse_events(text, Tz::UTC);
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].recurrence_id, Some(dt("2026-12-23 20:00")));
    }
    #[test]
    fn a_floating_exdate_and_recurrence_id_read_in_the_series_zone() {
        let e = one(
            "UID:a\r\nDTSTART;TZID=America/Los_Angeles:20270301T090000\r\nRRULE:FREQ=DAILY\r\nEXDATE:20270302T090000\r\nRDATE:20270305T090000\r\nRECURRENCE-ID:20270303T090000\r\n",
        );
        assert_eq!(e.exdates, [dt("2027-03-02 09:00")]);
        assert_eq!(e.rdates, [dt("2027-03-05 09:00")]);
        assert_eq!(e.recurrence_id, Some(dt("2027-03-03 09:00")));
    }

    #[test]
    fn rdate_accepts_dates_lists_and_periods() {
        let e = one(
            "UID:a\r\nDTSTART;TZID=America/New_York:20270301T090000\r\nRDATE;TZID=America/New_York:20270304T090000,20270306T090000\r\nRDATE;VALUE=PERIOD:20270308T140000Z/PT1H\r\nRDATE;VALUE=DATE:20270310\r\n",
        );
        assert_eq!(
            e.rdates,
            [
                dt("2027-03-04 09:00"),
                dt("2027-03-06 09:00"),
                dt("2027-03-08 09:00"),
                dt("2027-03-10 00:00")
            ]
        );
    }

    #[test]
    fn a_timed_event_across_the_spring_forward_ends_at_its_dtend() {
        let e = one(
            "UID:n\r\nDTSTART;TZID=America/New_York:20270313T220000\r\nDTEND;TZID=America/New_York:20270314T060000\r\n",
        );
        assert_eq!(e.duration, Duration::hours(7));
        let (s, t) = e.local_span(chrono_tz::America::New_York);
        assert_eq!((s, t), (dt("2027-03-13 22:00"), dt("2027-03-14 06:00")));
    }

    #[test]
    fn a_timed_event_across_the_fall_back_ends_at_its_dtend() {
        let e = one(
            "UID:n\r\nDTSTART;TZID=America/New_York:20271106T220000\r\nDTEND;TZID=America/New_York:20271107T060000\r\n",
        );
        assert_eq!(e.duration, Duration::hours(9));
        let (_, t) = e.local_span(chrono_tz::America::New_York);
        assert_eq!(t, dt("2027-11-07 06:00"));
    }

    #[test]
    fn windows_zone_names_resolve() {
        let e = one(
            "UID:w\r\nDTSTART;TZID=Pacific Standard Time:20270310T090000\r\nDTEND;TZID=Pacific Standard Time:20270310T100000\r\n",
        );
        assert_eq!(e.tz, chrono_tz::America::Los_Angeles);
        let (s, _) = e.local_span(chrono_tz::America::New_York);
        assert_eq!(s, dt("2027-03-10 12:00"));
        assert_eq!(
            zone_from_tzid("\"W. Europe Standard Time\""),
            Some(chrono_tz::Europe::Berlin)
        );
        assert_eq!(
            zone_from_tzid("India Standard Time"),
            Some(chrono_tz::Asia::Kolkata)
        );
        assert_eq!(zone_from_tzid("Not A Zone"), None);
    }
}
