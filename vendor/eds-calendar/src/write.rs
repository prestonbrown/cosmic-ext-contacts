//! Writing events: the iCalendar text for a new event, and edits of an existing one.
//!
//! An edit never rebuilds an event from scratch. EDS returns the stored component, the properties
//! the app edits are replaced in it, and everything else (attendees, alerts, extension properties)
//! is written back as it was.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use chrono_tz::Tz;

use crate::alarm;
use crate::ical::{Event, parse_events, to_utc, wall_time};
use crate::recur;
use crate::split;
use crate::text::{escape, split_line, unescape, unfold};

/// How often an event repeats, as the editor offers it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    Weekdays,
    Weekly,
    Monthly,
    Yearly,
    /// Edits only: leave the rule as it is (the editor does not know it).
    Unchanged,
    /// A rule the editor has no word for; it is written back unchanged.
    Other(String),
}

impl Repeat {
    pub fn from_rrule(rule: Option<&str>) -> Repeat {
        let Some(rule) = rule else {
            return Repeat::Never;
        };
        match rule.to_ascii_uppercase().as_str() {
            "FREQ=DAILY" => Repeat::Daily,
            "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR" => Repeat::Weekdays,
            "FREQ=WEEKLY" => Repeat::Weekly,
            "FREQ=MONTHLY" => Repeat::Monthly,
            "FREQ=YEARLY" => Repeat::Yearly,
            _ => Repeat::Other(rule.to_string()),
        }
    }

    /// The RRULE value, None for an event that does not repeat.
    pub fn rrule(&self) -> Option<String> {
        Some(match self {
            Repeat::Never | Repeat::Unchanged => return None,
            Repeat::Daily => "FREQ=DAILY".into(),
            Repeat::Weekdays => "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR".into(),
            Repeat::Weekly => "FREQ=WEEKLY".into(),
            Repeat::Monthly => "FREQ=MONTHLY".into(),
            Repeat::Yearly => "FREQ=YEARLY".into(),
            Repeat::Other(r) => r.clone(),
        })
    }
}

/// What the editor sets on an event, new or existing.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub summary: String,
    pub location: String,
    pub description: String,
    pub all_day: bool,
    /// Wall-clock start in `zone`; midnight on the first day when `all_day`.
    pub start: NaiveDateTime,
    /// Wall-clock end in `zone`; for `all_day` the exclusive end date at midnight.
    pub end: NaiveDateTime,
    /// The zone `start` and `end` are written in (the viewer's), converted to the event's own zone
    /// when an existing event keeps its zone.
    pub zone: Tz,
    pub repeat: Repeat,
    /// The display alarms to have, each as the time before the start ([`crate::alarm`]); None leaves
    /// the alarms as they are stored. Other alarms stay either way.
    pub alarms: Option<Vec<Duration>>,
}

/// Which occurrences of a repeating event a change reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Only the occurrence that was chosen.
    This,
    /// The whole series.
    All,
    /// The chosen occurrence and every later one: the series is split there. On the first occurrence
    /// this is the same as `All`.
    Following,
}

impl Scope {
    /// The word EDS's `mod_type` argument takes.
    pub fn mod_type(self, has_rid: bool) -> &'static str {
        match (self, has_rid) {
            (Scope::This, true) => "this",
            _ => "all",
        }
    }
}

/// The identifier of an occurrence for EDS: empty for an event that does not repeat, the start of
/// the occurrence (the RECURRENCE-ID value) otherwise.
pub fn rid_of(e: &Event) -> String {
    if !e.repeats {
        return String::new();
    }
    let (at, tz) = replaced_slot(e);
    when_value(tz, at, e.all_day)
}

/// The series' own start that an occurrence stands for, and the zone it is in.
pub(crate) fn replaced_slot(e: &Event) -> (NaiveDateTime, Tz) {
    match e.recurrence_id {
        Some(at) => (at, e.recurrence_tz.unwrap_or(e.tz)),
        None => (e.start, e.tz),
    }
}

pub(crate) fn when_value(tz: Tz, at: NaiveDateTime, all_day: bool) -> String {
    if all_day {
        at.format("%Y%m%d").to_string()
    } else if tz == Tz::UTC {
        at.format("%Y%m%dT%H%M%SZ").to_string()
    } else {
        at.format("%Y%m%dT%H%M%S").to_string()
    }
}

/// A DTSTART-style line: `DTSTART;TZID=Zone:20270310T090000`, `DTSTART:...Z`, or a date.
pub(crate) fn when_line(name: &str, tz: Tz, at: NaiveDateTime, all_day: bool) -> String {
    if all_day {
        format!("{name};VALUE=DATE:{}", when_value(tz, at, true))
    } else if tz == Tz::UTC {
        format!("{name}:{}", when_value(tz, at, false))
    } else {
        format!("{name};TZID={}:{}", tz.name(), when_value(tz, at, false))
    }
}

pub(crate) fn text_line(name: &str, value: &str) -> Option<String> {
    let v = value.trim();
    (!v.is_empty()).then(|| format!("{name}:{}", escape(v)))
}

/// The DESCRIPTION line of `notes`, every line break as typed; None when there is nothing but white space.
pub(crate) fn description_line(notes: &str) -> Option<String> {
    (!notes.trim().is_empty()).then(|| format!("DESCRIPTION:{}", escape(notes)))
}

/// The start and end lines for `draft` written in the zone `tz`.
pub(crate) fn span_lines(draft: &Draft, tz: Tz) -> Vec<String> {
    if draft.all_day {
        let end = if draft.end <= draft.start {
            draft.start + Duration::days(1)
        } else {
            draft.end
        };
        return vec![
            when_line("DTSTART", tz, draft.start, true),
            when_line("DTEND", tz, end, true),
        ];
    }
    let to_zone = |t: NaiveDateTime| to_utc(draft.zone, t).with_timezone(&tz).naive_local();
    let start = to_zone(draft.start);
    let end = to_zone(draft.end.max(draft.start));
    vec![
        when_line("DTSTART", tz, start, false),
        when_line("DTEND", tz, end, false),
    ]
}

/// The VEVENT text of a new event.
pub fn new_component(draft: &Draft, uid: &str, now: DateTime<Utc>) -> String {
    let mut lines = vec![
        "BEGIN:VEVENT".to_string(),
        format!("UID:{uid}"),
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
    ];
    lines.extend(text_line("SUMMARY", &draft.summary));
    lines.extend(text_line("LOCATION", &draft.location));
    lines.extend(description_line(&draft.description));
    lines.extend(span_lines(draft, draft.zone));
    if let Some(r) = draft.repeat.rrule() {
        lines.push(format!("RRULE:{r}"));
    }
    for (n, before) in draft.alarms.iter().flatten().enumerate() {
        lines.extend(alarm::lines(
            *before,
            &draft.summary,
            &format!("{uid}-alarm{n}"),
        ));
    }
    lines.push("END:VEVENT".into());
    join(&lines)
}

pub(crate) fn join(lines: &[String]) -> String {
    let mut s = lines.join("\r\n");
    s.push_str("\r\n");
    s
}

/// Which components of a stored object to edit, and how.
pub struct Edit<'a> {
    /// The occurrence being changed.
    pub occurrence: &'a Event,
    pub scope: Scope,
    pub draft: &'a Draft,
}

/// What to write back for an edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patched {
    /// The component for `ModifyObjects`.
    pub component: String,
    /// Moved instances of a series whose times shifted: the old RECURRENCE-ID and the component that
    /// replaces it. EDS keys an instance by its RECURRENCE-ID, so each is removed and created again.
    pub detached: Vec<(String, String)>,
    /// The RECURRENCE-IDs of moved instances to remove: all of them when the series stops repeating.
    pub dropped: Vec<String>,
}

/// The component to send back to EDS with `edit` applied; see [`patched`].
pub fn patched_component(stored: &str, edit: &Edit) -> Option<String> {
    patched(stored, edit).map(|p| p.component)
}

/// `stored` is every component of the event's UID as EDS holds it (the series and its moved
/// instances). None when it holds no matching component.
pub fn patched(stored: &str, edit: &Edit) -> Option<Patched> {
    let occ = edit.occurrence;
    let d = edit.draft;
    let instance = occ.repeats && edit.scope == Scope::This;
    let (slot, slot_tz) = replaced_slot(occ);
    let rid = instance.then(|| when_value(slot_tz, slot, occ.all_day));
    let blocks = blocks_of(stored);
    let mut block = pick(&blocks, rid.as_deref())?.clone();
    let mut detached = Vec::new();
    let mut dropped = Vec::new();
    let master = parse_events(&plain(&block), occ.tz).into_iter().next()?;

    // Properties to drop, and the lines that replace them.
    let mut drop: Vec<&str> = Vec::new();
    // The stored start and end stay as they are when the editor did not change them, so a save
    // that touches only the title never rewrites them through another zone or form.
    let keep_times;
    let mut add: Vec<String> = Vec::new();
    // A text that was not touched keeps its stored line, parameters and all. The event that was opened can be a
    // changed day, whose own texts are not the series'. A series that ends as the one event takes them over.
    let single = !instance && occ.repeats && d.repeat == Repeat::Never;
    if single || d.summary.trim() != occ.summary.trim() {
        drop.push("SUMMARY");
        add.extend(text_line("SUMMARY", &d.summary));
    }
    if single || d.location.trim() != occ.location.trim() {
        drop.push("LOCATION");
        add.extend(text_line("LOCATION", &d.location));
    }
    if single || d.description != occ.description {
        drop.push("DESCRIPTION");
        add.extend(description_line(&d.description));
    }
    if instance {
        // A single occurrence keeps its own times and carries no rule of its own.
        drop.extend(["RRULE", "EXDATE", "RDATE"]);
        keep_times = has_rid(&block) && times_unchanged(occ, d);
        if !keep_times {
            add.extend(span_lines(d, occ.tz));
        }
        if !block.iter().any(|l| name_of(l) == "RECURRENCE-ID") {
            add.push(when_line("RECURRENCE-ID", slot_tz, slot, occ.all_day));
        }
    } else if occ.repeats && d.repeat == Repeat::Never {
        // The one event left is the occurrence that was edited; the series' first day may be skipped.
        let sd = Draft {
            repeat: Repeat::Never,
            ..d.clone()
        };
        add.extend(span_lines(&sd, master.tz));
        keep_times = false;
        drop.extend(["RRULE", "EXDATE", "RDATE"]);
        dropped.extend(blocks.iter().filter_map(|b| recurrence_value(b)));
    } else if occ.repeats {
        let sd = series_draft(&master, occ, d);
        let shift = sd.start - master.start;
        // A series that becomes all-day or timed rewrites its dates to the new value type.
        let retype = master.all_day != sd.all_day;
        let new_rule = (d.repeat != Repeat::Unchanged
            && d.repeat != Repeat::from_rrule(master.rrule.as_deref()))
        .then(|| d.repeat.rrule())
        .flatten();
        // A new rule starts the series on the first of its own days, in the rhythm of the edited one.
        let first = new_rule.as_deref().map_or(sd.start, |rule| {
            recur::first_in_rhythm(rule, occ.start + shift, sd.start, master.tz, sd.all_day)
        });
        let sd = Draft {
            start: first,
            end: first + (sd.end - sd.start),
            ..sd
        };
        keep_times = sd.start == master.start && !retype && sd.end - sd.start == master.duration;
        if !keep_times {
            add.extend(span_lines(&sd, master.tz));
        }
        // The days the new rule has; exceptions for any other day go.
        let ruled = new_rule.as_deref().map(|rule| {
            let extra = block.iter().filter(|l| top_level(l)).map(String::as_str);
            recur::Ruled::new(rule, sd.start, master.tz, sd.all_day)
                .with_extra(split::extra_dates(extra, master.tz))
        });
        let by = line_shift(shift, retype, sd.start.date() - master.start.date());
        let retyped = retype.then_some((sd.all_day, master.tz, sd.start.time()));
        let follow = |l: &str| follow_line(l, by, master.tz, retyped);
        if !by.is_zero() || retype {
            for l in block
                .iter_mut()
                .filter(|l| top_level(l) && matches!(name_of(l).as_str(), "EXDATE" | "RDATE"))
            {
                *l = follow(l);
            }
        }
        if let Some(ruled) = &ruled {
            block = block
                .into_iter()
                .filter_map(|l| {
                    if !top_level(&l) || name_of(&l) != "EXDATE" {
                        return Some(l);
                    }
                    split::values_where(&l, |v, params| {
                        wall_time(v, params, master.tz).is_none_or(|t| ruled.has(t))
                    })
                })
                .collect();
        }
        // A moved instance follows the series' shift and type, and takes the text the edit
        // changed when it still had the text of the occurrence that was edited.
        let text = |name: &str| -> Option<(&str, &str)> {
            match name {
                "SUMMARY" => Some((&occ.summary, &d.summary)),
                "LOCATION" => Some((&occ.location, &d.location)),
                "DESCRIPTION" => Some((&occ.description, &d.description)),
                _ => None,
            }
        };
        for b in blocks.iter().filter(|b| has_rid(b)) {
            let old = b
                .iter()
                .find(|l| name_of(l) == "RECURRENCE-ID")
                .and_then(|l| split_line(l).map(|(_, _, v)| v.to_string()));
            let gone = ruled.as_ref().is_some_and(|ruled| {
                b.iter()
                    .find(|l| name_of(l) == "RECURRENCE-ID")
                    .map(|l| follow(l))
                    .and_then(|l| {
                        let (_, params, v) = split_line(&l)?;
                        wall_time(v, &params, master.tz)
                    })
                    .is_some_and(|t| !ruled.has(t))
            });
            if gone {
                dropped.extend(old);
                continue;
            }
            let mut moved: Vec<String> = b
                .iter()
                .filter_map(|l| {
                    if !top_level(l) {
                        return Some(l.clone());
                    }
                    let name = name_of(l);
                    match name.as_str() {
                        "RECURRENCE-ID" => Some(follow(l)),
                        "DTSTART" | "DTEND" if !by.is_zero() => {
                            Some(shifted_line(l, by, master.tz))
                        }
                        _ => match (text(&name), split_line(l)) {
                            (Some((was, now)), Some((_, _, v)))
                                if was.trim() != now.trim() && unescape(v).trim() == was.trim() =>
                            {
                                if name == "DESCRIPTION" {
                                    description_line(now)
                                } else {
                                    text_line(&name, now)
                                }
                            }
                            _ => Some(l.clone()),
                        },
                    }
                })
                .collect();
            // It has no line for a text that neither of them had.
            for name in ["SUMMARY", "LOCATION", "DESCRIPTION"] {
                let has = b.iter().any(|l| top_level(l) && name_of(l) == name);
                if let Some((was, now)) = text(name)
                    && !has
                    && was.trim().is_empty()
                    && !now.trim().is_empty()
                {
                    let end = moved.len() - 1;
                    let line = match name {
                        "DESCRIPTION" => description_line(now),
                        _ => text_line(name, now),
                    };
                    moved.splice(end..end, line);
                }
            }
            if let Some(wanted) = &d.alarms
                && alarms_of(b) == alarm::editable(&occ.alarms)
            {
                set_alarms(&mut moved, wanted, &d.summary);
            }
            if moved != *b {
                detached.extend(old.map(|o| (o, plain(&moved))));
            }
        }
        if d.repeat != Repeat::Unchanged && d.repeat != Repeat::from_rrule(master.rrule.as_deref())
        {
            drop.push("RRULE");
            add.extend(d.repeat.rrule().map(|r| format!("RRULE:{r}")));
        } else if let Some(rule) = master.rrule.as_deref()
            // Two rules are left as they are stored.
            && !several_rules(&master)
        {
            // A rule that names weekdays follows the series when it moves to another day.
            let rotated = follow_date(rule, master.start.date(), sd.start.date());
            let rotated = follow_until(&rotated, &master, sd.start, sd.all_day);
            if rotated != rule {
                drop.push("RRULE");
                add.push(format!("RRULE:{rotated}"));
            }
        }
    } else {
        keep_times = !has_rid(&block) && times_unchanged(occ, d);
        if !keep_times {
            add.extend(span_lines(d, occ.tz));
        }
        if !matches!(d.repeat, Repeat::Never | Repeat::Unchanged) {
            drop.push("RRULE");
            add.extend(d.repeat.rrule().map(|r| format!("RRULE:{r}")));
        }
    }
    if !keep_times {
        drop.extend(["DTSTART", "DTEND", "DURATION", "DUE"]);
    }
    block.retain(|l| !top_level(l) || !drop.contains(&name_of(l).as_str()));
    // Nested components (alarms) keep their lines; only top-level properties are dropped.
    let end = block.len() - 1;
    block.splice(end..end, add);
    if let Some(wanted) = &d.alarms {
        let title = parse_events(&plain(&block), occ.tz).into_iter().next();
        set_alarms(
            &mut block,
            wanted,
            &title.map_or(String::new(), |e| e.summary),
        );
    }
    float_until(&mut block, occ.tz);
    Some(Patched {
        component: plain(&block),
        detached,
        dropped,
    })
}

/// True for a series with more than one RRULE, whose `series_rule` has one a line.
pub(crate) fn several_rules(event: &Event) -> bool {
    event
        .series_rule
        .as_deref()
        .is_some_and(|r| r.contains('\n'))
}

/// A series whose start has no zone ends at a time without one, as the format wants: the wall time in `tz`
/// of an end given in UTC.
pub(crate) fn float_until(block: &mut [String], tz: Tz) {
    let floating = block.iter().any(|l| {
        top_level(l)
            && name_of(l) == "DTSTART"
            && split_line(l).is_some_and(|(_, params, value)| {
                !value.ends_with('Z')
                    && value.contains('T')
                    && !params.iter().any(|(k, _)| k.eq_ignore_ascii_case("TZID"))
            })
    });
    if !floating {
        return;
    }
    for line in block
        .iter_mut()
        .filter(|l| top_level(l) && name_of(l) == "RRULE")
    {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let parts: Vec<String> = value
            .split(';')
            .map(|part| {
                let utc = part
                    .strip_prefix("UNTIL=")
                    .and_then(|v| NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%SZ").ok());
                match utc {
                    Some(utc) => {
                        let wall = utc.and_utc().with_timezone(&tz).naive_local();
                        format!("UNTIL={}", wall.format("%Y%m%dT%H%M%S"))
                    }
                    None => part.to_string(),
                }
            })
            .collect();
        *line = format!("{name}:{}", parts.join(";"));
    }
}

/// The VALARMs of a block: where each starts and ends in it, and what it says.
fn alarm_blocks(block: &[String]) -> Vec<(std::ops::Range<usize>, Option<alarm::Alarm>)> {
    let mut found = Vec::new();
    let mut from = None;
    for (at, line) in block.iter().enumerate() {
        let bare = line.trim_start_matches('\u{1}');
        if bare.eq_ignore_ascii_case("BEGIN:VALARM") {
            from = Some(at);
        } else if bare.eq_ignore_ascii_case("END:VALARM")
            && let Some(start) = from.take()
        {
            let lines = block[start + 1..at].iter().map(|l| &l[l.len().min(1)..]);
            found.push((start..at + 1, alarm::read(lines)));
        }
    }
    found
}

pub(crate) fn alarms_of(block: &[String]) -> Vec<Duration> {
    let all: Vec<_> = alarm_blocks(block).iter().filter_map(|(_, a)| *a).collect();
    alarm::editable(&all)
}

/// Gives a block the display alarms `wanted`: one it has already stays as stored, one that is not
/// wanted goes, and the rest are added. Alarms an editor does not offer stay.
pub(crate) fn set_alarms(block: &mut Vec<String>, wanted: &[Duration], summary: &str) {
    let mut missing = wanted.to_vec();
    let mut gone = Vec::new();
    for (range, alarm) in alarm_blocks(block) {
        let Some(before) = alarm.and_then(|a| a.editable()) else {
            continue;
        };
        match missing.iter().position(|w| *w == before) {
            Some(at) => {
                missing.remove(at);
            }
            None => gone.push(range),
        }
    }
    for range in gone.into_iter().rev() {
        block.drain(range);
    }
    let uid = new_uid(Utc::now());
    let added: Vec<String> = missing
        .iter()
        .enumerate()
        .flat_map(|(n, before)| alarm::lines(*before, summary, &format!("{uid}-alarm{n}")))
        .map(|l| format!("\u{1}{l}"))
        .collect();
    let end = block.len().saturating_sub(1);
    block.splice(end..end, added);
}

/// True when the draft's times, as the editor shows them, are the occurrence's own.
fn times_unchanged(occ: &Event, d: &Draft) -> bool {
    d.all_day == occ.all_day && (d.start, d.end) == occ.local_span(d.zone)
}

/// The draft for a whole series: the shift of the edited occurrence applied to the series' start, so
/// the series stays on the same rhythm. Times are in the series' own zone.
fn series_draft(master: &Event, occ: &Event, d: &Draft) -> Draft {
    if times_unchanged(occ, d) {
        // A moved instance can have another length than its series.
        return Draft {
            all_day: master.all_day,
            start: master.start,
            end: master.start + master.duration,
            zone: master.tz,
            ..d.clone()
        };
    }
    let (new_start, span) = if d.all_day {
        (d.start, d.end - d.start)
    } else {
        (
            in_zone(d.zone, d.start, master.tz),
            to_utc(d.zone, d.end.max(d.start)) - to_utc(d.zone, d.start),
        )
    };
    let shift = new_start - occ.start;
    let start = master.start + shift;
    let start = if d.all_day {
        start.date().and_time(NaiveTime::MIN)
    } else {
        start
    };
    // A changed day that only moves keeps its own length to itself.
    let span = match d.all_day == occ.all_day && span == occ.duration {
        true if master.all_day == d.all_day => master.duration,
        _ => span,
    };
    Draft {
        start,
        end: start + span,
        // `span_lines` converts from `zone` to the series' zone, which is the identity here.
        zone: master.tz,
        ..d.clone()
    }
}

/// The wall-clock time `at` in `from` as it reads in `to`.
pub(crate) fn in_zone(from: Tz, at: NaiveDateTime, to: Tz) -> NaiveDateTime {
    to_utc(from, at).with_timezone(&to).naive_local()
}

/// The key, as written, and the value of a rule part named `name` in any case.
fn part_named<'a>(part: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    part.split_once('=')
        .filter(|(k, _)| k.eq_ignore_ascii_case(name))
}

/// `rule` with every weekday of its BYDAY part moved `days` later (earlier when negative).
pub(crate) fn rotate_byday(rule: &str, days: i64) -> String {
    const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    rule.split(';')
        .map(|part| {
            let Some((key, list)) = part_named(part, "BYDAY") else {
                return part.to_string();
            };
            let moved: Vec<String> = list
                .split(',')
                .map(|d| {
                    let (n, code) = d.split_at(d.len().saturating_sub(2));
                    match CODES.iter().position(|c| c.eq_ignore_ascii_case(code)) {
                        Some(i) => {
                            format!("{n}{}", CODES[(i as i64 + days).rem_euclid(7) as usize])
                        }
                        None => d.to_string(),
                    }
                })
                .collect();
            format!("{key}={}", moved.join(","))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// How far the date lines of a series move when its start moves by `shift`: by the whole days between
/// the old and new start (`days`) when the series changes between all-day and timed, else by `shift`.
pub(crate) fn line_shift(shift: Duration, retype: bool, days: Duration) -> Duration {
    if retype { days } else { shift }
}

/// A date or date-time property line moved by `by`, then rewritten to the series' new value type when
/// it has one (see [`retyped_line`]).
pub(crate) fn follow_line(
    line: &str,
    by: Duration,
    tz: Tz,
    retyped: Option<(bool, Tz, NaiveTime)>,
) -> String {
    let moved = if by.is_zero() {
        line.to_string()
    } else {
        shifted_line(line, by, tz)
    };
    match retyped {
        Some((all_day, tz, time)) => retyped_line(&moved, all_day, tz, time),
        None => moved,
    }
}

/// `rule` for a series whose start moved from `from` to `to`: its weekdays move by the same number of
/// days, and a day of the month or month that was the start's moves with it. A day counted from the
/// month's end, and a list of days, stay as they are.
pub fn follow_date(rule: &str, from: NaiveDate, to: NaiveDate) -> String {
    let rotated = match nth_weekday(rule, from, to) {
        Some(rule) => rule,
        None => rotate_byday(rule, (to - from).num_days()),
    };
    rotated
        .split(';')
        .map(|part| match part.split_once('=') {
            Some((k, v)) if k.eq_ignore_ascii_case("BYMONTHDAY") && v == from.day().to_string() => {
                format!("{k}={}", to.day())
            }
            Some((k, v)) if k.eq_ignore_ascii_case("BYMONTH") && v == from.month().to_string() => {
                format!("{k}={}", to.month())
            }
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// `rule` with a single "nth weekday" (`2TU`, `-1FR`, or `TU` with `BYSETPOS=2`) that `from` is, named
/// again for `to`: a fifth one becomes the last. None when the rule has no such part or `from` is another day.
fn nth_weekday(rule: &str, from: NaiveDate, to: NaiveDate) -> Option<String> {
    let named = |name| rule.split(';').find_map(|p| part_named(p, name));
    let (key, old) = named("BYDAY")?;
    let (prefix, code) = old.split_at_checked(old.len().checked_sub(2)?)?;
    let position = match prefix {
        "" => named("BYSETPOS"),
        _ => None,
    };
    let n: i64 = position.map_or(prefix, |(_, v)| v).parse().ok()?;
    let code_of = |d: NaiveDate| d.weekday().to_string()[..2].to_uppercase();
    let nth = |d: NaiveDate| i64::from((d.day() - 1) / 7 + 1);
    let from_end = |d: NaiveDate| {
        let days = i64::from(d.num_days_in_month());
        -((days - i64::from(d.day())) / 7 + 1)
    };
    let is_from = code.eq_ignore_ascii_case(&code_of(from))
        && n == if n > 0 { nth(from) } else { from_end(from) };
    if !is_from {
        return None;
    }
    let n = match n > 0 {
        true if nth(to) > 4 => -1,
        true => nth(to),
        false => from_end(to),
    };
    let day = format!("{key}={old}");
    Some(match position {
        Some((set, was)) => rule
            .replace(&day, &format!("{key}={}", code_of(to)))
            .replace(&format!("{set}={was}"), &format!("{set}={n}")),
        None => rule.replace(&day, &format!("{key}={n}{}", code_of(to))),
    })
}

/// `rule` with its UNTIL moved as far as the series' start moves from `master`'s to `start`, so the series
/// keeps its number of occurrences, and written as a date or a date-time like the series is.
pub(crate) fn follow_until(
    rule: &str,
    master: &Event,
    start: NaiveDateTime,
    all_day: bool,
) -> String {
    let tz = master.tz;
    let days = start.date() - master.start.date();
    let utc = |wall: NaiveDateTime| when_value(Tz::UTC, in_zone(tz, wall, Tz::UTC), false);
    let moved = |v: &str| -> Option<String> {
        if v.len() == 8 {
            let last = NaiveDate::parse_from_str(v, "%Y%m%d").ok()? + days;
            return Some(if master.all_day && !all_day {
                utc(last.and_time(start.time()))
            } else {
                last.format("%Y%m%d").to_string()
            });
        }
        let wall = wall_time(v, &[], tz)?;
        Some(if all_day {
            (wall.date() + days).format("%Y%m%d").to_string()
        } else if v.ends_with(['Z', 'z']) {
            utc(wall + (start - master.start))
        } else {
            when_value(tz, wall + (start - master.start), false)
        })
    };
    rule.split(';')
        .map(|part| match part.split_once('=') {
            Some((k, v)) if k.eq_ignore_ascii_case("UNTIL") => {
                moved(v).map_or_else(|| part.to_string(), |v| format!("UNTIL={v}"))
            }
            _ => part.to_string(),
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// A date or date-time property line (EXDATE, RDATE, RECURRENCE-ID) rewritten for a series that is now
/// all-day (`all_day`) or timed: a date gains `time` in `tz`, a date-time becomes the date of its
/// wall-clock time in `tz`.
pub(crate) fn retyped_line(line: &str, all_day: bool, tz: Tz, time: NaiveTime) -> String {
    let Some((name, params, value)) = split_line(line) else {
        return line.to_string();
    };
    let values: Vec<String> = value
        .split(',')
        .filter_map(|v| {
            let v = v.trim();
            let at = if v.len() == 8 {
                NaiveDate::parse_from_str(v, "%Y%m%d")
                    .ok()?
                    .and_time(NaiveTime::MIN)
            } else {
                let utc = v.ends_with(['Z', 'z']);
                let t =
                    NaiveDateTime::parse_from_str(v.trim_end_matches(['Z', 'z']), "%Y%m%dT%H%M%S")
                        .ok()?;
                if utc { in_zone(Tz::UTC, t, tz) } else { t }
            };
            Some(if all_day {
                at.format("%Y%m%d").to_string()
            } else if v.len() == 8 {
                when_value(tz, at.date().and_time(time), false)
            } else {
                when_value(tz, at, false)
            })
        })
        .collect();
    let mut out = name;
    for (k, v) in params {
        if k != "VALUE" && k != "TZID" {
            out.push_str(&format!(";{k}={v}"));
        }
    }
    if all_day {
        out.push_str(";VALUE=DATE");
    } else if tz != Tz::UTC {
        out.push_str(&format!(";TZID={}", tz.name()));
    }
    out.push(':');
    out.push_str(&values.join(","));
    out
}

pub(crate) fn name_of(line: &str) -> String {
    split_line(line).map(|(n, _, _)| n).unwrap_or_default()
}

/// True for a property of the VEVENT itself, false for lines of a nested component such as an alarm
/// and for the BEGIN/END lines. Decided by position, so it needs the whole block: see `find_component`.
pub(crate) fn top_level(line: &str) -> bool {
    !line.starts_with('\u{1}')
}

/// Every VEVENT in `text` as lines. Lines inside nested components are marked with a leading `\u{1}`
/// so callers do not touch them; `plain` strips the marker.
pub(crate) fn blocks_of(text: &str) -> Vec<Vec<String>> {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    let mut cur: Option<Vec<String>> = None;
    let mut depth = 0usize;
    for line in unfold(text) {
        let up = line.trim().to_ascii_uppercase();
        if up == "BEGIN:VEVENT" && cur.is_none() {
            cur = Some(vec![line.trim().to_string()]);
            depth = 0;
            continue;
        }
        let Some(c) = cur.as_mut() else { continue };
        if up == "END:VEVENT" && depth == 0 {
            c.push(line.trim().to_string());
            blocks.push(cur.take().expect("inside a component"));
            continue;
        }
        if up.starts_with("BEGIN:") {
            depth += 1;
        }
        if depth > 0 {
            c.push(format!("\u{1}{}", line.trim()));
        } else {
            c.push(line.trim().to_string());
        }
        if up.starts_with("END:") {
            depth = depth.saturating_sub(1);
        }
    }
    blocks
}

pub(crate) fn has_rid(block: &[String]) -> bool {
    block
        .iter()
        .any(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")
}

/// The block with RECURRENCE-ID `rid`; for an occurrence that was never moved (no such block) the
/// series' own block, which the caller turns into an instance. With `rid` None, the series.
pub(crate) fn pick<'a>(blocks: &'a [Vec<String>], rid: Option<&str>) -> Option<&'a Vec<String>> {
    let series = blocks.iter().find(|b| !has_rid(b));
    let Some(rid) = rid else { return series };
    // An instance can name its slot in UTC or another zone than the series; both are read in the series'.
    let tz = series
        .and_then(|b| parse_events(&plain(b), Tz::UTC).into_iter().next())
        .map_or(Tz::UTC, |e| e.tz);
    let wanted = wall_time(rid, &[], tz);
    let slot = |b: &Vec<String>| {
        b.iter()
            .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")
            .and_then(|l| split_line(l).and_then(|(_, params, v)| wall_time(v, &params, tz)))
    };
    blocks
        .iter()
        .filter(|b| has_rid(b))
        .find(|b| recurrence_digits(b).as_deref() == Some(digits(rid).as_str()))
        .or_else(|| {
            blocks
                .iter()
                .find(|b| wanted.is_some() && slot(b) == wanted)
        })
        .or(series)
}

/// A date or date-time property line with its value moved by `by`; the parameters stay as they were. One in
/// UTC keeps its time of day in `tz`, the series' zone, on both sides of a clock change.
pub(crate) fn shifted_line(line: &str, by: Duration, tz: Tz) -> String {
    let Some((name, params, value)) = split_line(line) else {
        return line.to_string();
    };
    let moved: Vec<String> = value
        .split(',')
        .map(|v| shifted_value(v.trim(), by, tz))
        .collect();
    let mut out = name;
    for (k, v) in params {
        out.push_str(&format!(";{k}={v}"));
    }
    out.push(':');
    out.push_str(&moved.join(","));
    out
}

fn shifted_value(v: &str, by: Duration, tz: Tz) -> String {
    if v.len() == 8 {
        return NaiveDate::parse_from_str(v, "%Y%m%d")
            .map(|d| {
                (d + Duration::days(by.num_days()))
                    .format("%Y%m%d")
                    .to_string()
            })
            .unwrap_or_else(|_| v.to_string());
    }
    let (body, utc) = match v.strip_suffix(['Z', 'z']) {
        Some(body) => (body, true),
        None => (v, false),
    };
    let Ok(at) = NaiveDateTime::parse_from_str(body, "%Y%m%dT%H%M%S") else {
        return v.to_string();
    };
    if utc {
        let wall = in_zone(Tz::UTC, at, tz) + by;
        return when_value(Tz::UTC, in_zone(tz, wall, Tz::UTC), false);
    }
    (at + by).format("%Y%m%dT%H%M%S").to_string()
}

/// A date-time value without separators or a trailing Z, to compare RECURRENCE-IDs.
pub(crate) fn digits(v: &str) -> String {
    v.chars()
        .filter(|c| c.is_ascii_digit() || *c == 'T')
        .collect()
}

/// The RECURRENCE-ID value of a block as written; None for a series or a single event.
pub(crate) fn recurrence_value(block: &[String]) -> Option<String> {
    block
        .iter()
        .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")
        .and_then(|l| split_line(l).map(|(_, _, v)| v.to_string()))
}

/// The RECURRENCE-ID of a block as digits (see [`digits`]); None for a series or a single event.
pub(crate) fn recurrence_digits(block: &[String]) -> Option<String> {
    recurrence_value(block).map(|v| digits(&v))
}

/// The text of a component's lines, markers removed.
pub(crate) fn plain(lines: &[String]) -> String {
    let mut s = String::new();
    for l in lines {
        s.push_str(l.trim_start_matches('\u{1}'));
        s.push_str("\r\n");
    }
    s
}

/// The VEVENTs of `text` each as bare component text, with whether it is a moved instance (it has a
/// RECURRENCE-ID).
pub(crate) fn component_texts(text: &str) -> Vec<(bool, String)> {
    blocks_of(text)
        .iter()
        .map(|b| (has_rid(b), plain(b)))
        .collect()
}

/// The UID of the first VEVENT in `text`.
pub(crate) fn event_uid(text: &str) -> Option<String> {
    blocks_of(text).iter().find_map(|b| {
        b.iter().filter(|l| top_level(l)).find_map(|l| {
            split_line(l)
                .filter(|(n, _, _)| n == "UID")
                .map(|(_, _, v)| v.to_string())
        })
    })
}

/// A UID for a new event, unique enough across computers: time, process and a counter, hashed.
pub fn new_uid(now: DateTime<Utc>) -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut h = RandomState::new().build_hasher();
    h.write_i64(now.timestamp_nanos_opt().unwrap_or_default());
    h.write_u32(std::process::id());
    format!(
        "{:016x}-{}@cosmic-ext-calendar",
        h.finish(),
        now.timestamp()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono_tz::America::{Los_Angeles, New_York};

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn draft() -> Draft {
        Draft {
            summary: "Lunch, with Ann".into(),
            location: "Cafe".into(),
            description: "Line one\nLine two".into(),
            all_day: false,
            start: dt("2027-03-12 12:00"),
            end: dt("2027-03-12 13:30"),
            zone: New_York,
            repeat: Repeat::Never,
            alarms: None,
        }
    }

    fn occurrence(text: &str) -> Event {
        let mut v = parse_events(text, New_York);
        v.remove(0)
    }

    #[test]
    fn a_new_event_is_written_with_zone_escapes_and_stamp() {
        let now = Utc.with_ymd_and_hms(2027, 3, 10, 14, 41, 0).unwrap();
        let text = new_component(&draft(), "u1@x", now);
        assert_eq!(
            text,
            "BEGIN:VEVENT\r\nUID:u1@x\r\nDTSTAMP:20270310T144100Z\r\nSUMMARY:Lunch\\, with Ann\r\n\
             LOCATION:Cafe\r\nDESCRIPTION:Line one\\nLine two\r\n\
             DTSTART;TZID=America/New_York:20270312T120000\r\n\
             DTEND;TZID=America/New_York:20270312T133000\r\nEND:VEVENT\r\n"
        );
    }

    #[test]
    fn an_all_day_event_is_written_as_dates_with_an_exclusive_end() {
        let mut d = draft();
        d.all_day = true;
        d.start = dt("2027-03-12 00:00");
        d.end = dt("2027-03-14 00:00");
        d.repeat = Repeat::Weekly;
        let text = new_component(&d, "u", Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap());
        assert!(text.contains("DTSTART;VALUE=DATE:20270312\r\nDTEND;VALUE=DATE:20270314\r\n"));
        assert!(text.contains("RRULE:FREQ=WEEKLY\r\n"));
    }

    #[test]
    fn a_new_event_in_utc_ends_its_times_with_z() {
        let mut d = draft();
        d.zone = Tz::UTC;
        let text = new_component(&d, "u", Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap());
        assert!(text.contains("DTSTART:20270312T120000Z\r\nDTEND:20270312T133000Z\r\n"));
    }

    // Leading and trailing breaks, HTML and a parameter, as a server may send them.
    const NOTES: &str = "DESCRIPTION;LANGUAGE=en:\\n  Bring the card.\\n\\n<b>Room\\, 2</b>\\n";
    const NOTES_TEXT: &str = "\n  Bring the card.\n\n<b>Room, 2</b>\n";

    fn with_notes() -> String {
        format!(
            "BEGIN:VEVENT\r\nUID:n\r\nSUMMARY:S\r\n{NOTES}\r\nDTSTART:20270310T150000Z\r\n\
             DTEND:20270310T160000Z\r\nEND:VEVENT\r\n"
        )
    }

    #[test]
    fn notes_that_were_not_touched_are_written_back_as_stored() {
        let stored = with_notes();
        let occ = occurrence(&stored);
        assert_eq!(occ.description, NOTES_TEXT);
        let d = Draft {
            summary: "Renamed".into(),
            ..same_draft(&occ)
        };
        let out = edit_all(&stored, &occ, &d).component;
        assert!(out.contains(&format!("\r\n{NOTES}\r\n")), "{out}");
        assert_eq!(out.matches("DESCRIPTION").count(), 1);
    }

    #[test]
    fn a_rule_that_was_not_touched_stays_as_stored() {
        let rule = "RRULE:FREQ=WEEKLY;wkst=SU;BYDAY=TH";
        let stored = format!(
            "BEGIN:VEVENT\r\nUID:r\r\nDTSTART:20270311T140000Z\r\nDTEND:20270311T150000Z\r\n{rule}\r\nSUMMARY:Chess\r\nEND:VEVENT\r\n"
        );
        let occ = occurrence(&stored);
        let d = Draft {
            summary: "Renamed".into(),
            repeat: Repeat::from_rrule(occ.series_rule.as_deref().or(occ.rrule.as_deref())),
            alarms: None,
            ..same_draft(&occ)
        };
        let out = edit_all(&stored, &occ, &d).component;
        assert!(out.contains(&format!("\r\n{rule}\r\n")), "{out}");
        assert_eq!(out.matches("RRULE").count(), 1);
    }

    #[test]
    fn changed_notes_keep_every_line_break() {
        let stored = with_notes();
        let occ = occurrence(&stored);
        let d = Draft {
            description: "\nfirst\n\n  second; third\n".into(),
            ..same_draft(&occ)
        };
        let out = edit_all(&stored, &occ, &d).component;
        assert!(
            out.contains("\r\nDESCRIPTION:\\nfirst\\n\\n  second\\; third\\n\r\n"),
            "{out}"
        );
        assert!(!out.contains("LANGUAGE"));
        let emptied = Draft {
            description: " \n".into(),
            ..same_draft(&occ)
        };
        assert!(
            !edit_all(&stored, &occ, &emptied)
                .component
                .contains("DESCRIPTION")
        );
    }

    #[test]
    fn repeat_words_map_to_rules_and_back() {
        assert_eq!(Repeat::from_rrule(None), Repeat::Never);
        assert_eq!(Repeat::from_rrule(Some("FREQ=DAILY")), Repeat::Daily);
        assert_eq!(
            Repeat::from_rrule(Some("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR")),
            Repeat::Weekdays
        );
        assert_eq!(
            Repeat::from_rrule(Some("FREQ=WEEKLY;COUNT=3")),
            Repeat::Other("FREQ=WEEKLY;COUNT=3".into())
        );
        assert_eq!(Repeat::Monthly.rrule().as_deref(), Some("FREQ=MONTHLY"));
        assert_eq!(Repeat::Never.rrule(), None);
    }

    const STORED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Old\r\n\
        DTSTART;TZID=America/New_York:20270310T090000\r\nDTEND;TZID=America/New_York:20270310T100000\r\n\
        ATTENDEE;CN=Pat:mailto:pat@example.test\r\nBEGIN:VALARM\r\nTRIGGER:-PT15M\r\nSUMMARY:alarm\r\n\
        ACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn an_edit_replaces_what_the_editor_sets_and_keeps_the_rest() {
        let occ = occurrence(STORED);
        let d = draft();
        let out = patched_component(
            STORED,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        let e = occurrence(&out);
        assert_eq!(e.summary, "Lunch, with Ann");
        assert_eq!(e.start, dt("2027-03-12 12:00"));
        assert_eq!(e.duration, Duration::minutes(90));
        assert_eq!(e.attendees.len(), 1);
        assert_eq!(alarm::editable(&e.alarms), [Duration::minutes(15)]);
        // The alarm's own SUMMARY is untouched and the old event SUMMARY is gone.
        assert_eq!(out.matches("SUMMARY:").count(), 2, "{out}");
        assert!(!out.contains("SUMMARY:Old"));
        assert!(out.starts_with("BEGIN:VEVENT\r\n") && out.ends_with("END:VEVENT\r\n"));
    }

    #[test]
    fn an_edit_keeps_the_events_own_zone_when_the_viewer_is_elsewhere() {
        let occ = occurrence(STORED);
        let mut d = draft();
        d.zone = Los_Angeles;
        d.start = dt("2027-03-12 09:00");
        d.end = dt("2027-03-12 10:00");
        let out = patched_component(
            STORED,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        assert!(
            out.contains("DTSTART;TZID=America/New_York:20270312T120000\r\n"),
            "{out}"
        );
        assert!(out.contains("DTEND;TZID=America/New_York:20270312T130000\r\n"));
    }

    const SERIES: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Standup\r\n\
        DTSTART;TZID=America/New_York:20270301T090000\r\nDTEND;TZID=America/New_York:20270301T091500\r\n\
        RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR\r\nEXDATE;TZID=America/New_York:20270303T090000\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270304T090000\r\nSUMMARY:Standup\r\n\
        DTSTART;TZID=America/New_York:20270304T100000\r\nDTEND;TZID=America/New_York:20270304T101500\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn series_occurrence(start: &str) -> Event {
        let mut e = parse_events(SERIES, New_York).remove(0);
        e.start = dt(start);
        e.rrule = None;
        e.exdates.clear();
        e
    }

    #[test]
    fn editing_one_occurrence_writes_a_detached_instance_without_the_rule() {
        let occ = series_occurrence("2027-03-02 09:00");
        let instance = "BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270302T090000\r\n\
            SUMMARY:Standup\r\nDTSTART;TZID=America/New_York:20270302T090000\r\nDTEND;TZID=America/New_York:20270302T091500\r\n\
            RRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
        let mut d = draft();
        d.summary = "Standup (moved)".into();
        d.start = dt("2027-03-02 14:00");
        d.end = dt("2027-03-02 14:15");
        let out = patched_component(
            instance,
            &Edit {
                occurrence: &occ,
                scope: Scope::This,
                draft: &d,
            },
        )
        .unwrap();
        assert!(out.contains("RECURRENCE-ID;TZID=America/New_York:20270302T090000"));
        assert!(out.contains("DTSTART;TZID=America/New_York:20270302T140000"));
        assert!(!out.contains("RRULE"));
        assert_eq!(out.matches("RECURRENCE-ID").count(), 1);
    }

    #[test]
    fn a_stored_instance_without_recurrence_id_gets_one() {
        let occ = series_occurrence("2027-03-02 09:00");
        let instance = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Standup\r\n\
            DTSTART;TZID=America/New_York:20270302T090000\r\nDTEND;TZID=America/New_York:20270302T091500\r\nEND:VEVENT\r\n";
        let mut d = draft();
        d.start = dt("2027-03-02 14:00");
        d.end = dt("2027-03-02 14:15");
        let out = patched_component(
            instance,
            &Edit {
                occurrence: &occ,
                scope: Scope::This,
                draft: &d,
            },
        )
        .unwrap();
        assert!(
            out.contains("RECURRENCE-ID;TZID=America/New_York:20270302T090000\r\n"),
            "{out}"
        );
    }

    #[test]
    fn editing_all_events_shifts_the_series_by_the_occurrences_shift() {
        // Wednesday 3 March's slot is skipped; the user dragged Tuesday 2 March 09:00 to Wednesday 3 March 11:00.
        let occ = series_occurrence("2027-03-02 09:00");
        let mut d = draft();
        d.summary = "Standup".into();
        d.start = dt("2027-03-03 11:00");
        d.end = dt("2027-03-03 11:15");
        d.repeat = Repeat::Weekdays;
        let out = patched_component(
            SERIES,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        // The series started Monday 1 March 09:00; one day and two hours later:
        assert!(
            out.contains("DTSTART;TZID=America/New_York:20270302T110000\r\n"),
            "{out}"
        );
        assert!(out.contains("DTEND;TZID=America/New_York:20270302T111500\r\n"));
        assert!(out.contains("RRULE:FREQ=WEEKLY;BYDAY=TU,WE,TH,FR,SA\r\n"));
        // Only the series itself goes back, not the detached instance.
        assert_eq!(out.matches("BEGIN:VEVENT").count(), 1);
        assert!(!out.contains("RECURRENCE-ID"));
    }

    #[test]
    fn a_time_shift_of_the_series_moves_its_exceptions_with_it() {
        let occ = series_occurrence("2027-03-02 09:00");
        let mut d = draft();
        d.summary = "Standup".into();
        d.start = dt("2027-03-02 09:30");
        d.end = dt("2027-03-02 09:45");
        d.repeat = Repeat::Weekdays;
        let p = patched(
            SERIES,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        assert!(
            p.component
                .contains("EXDATE;TZID=America/New_York:20270303T093000\r\n"),
            "{}",
            p.component
        );
        assert_eq!(p.detached.len(), 1);
        let (old, moved) = &p.detached[0];
        assert_eq!(old, "20270304T090000");
        assert!(
            moved.contains("RECURRENCE-ID;TZID=America/New_York:20270304T093000\r\n"),
            "{moved}"
        );
        assert!(
            moved.contains(
                "DTSTART;TZID=America/New_York:20270304T100000\r\n"
                    .replace("100000", "103000")
                    .as_str()
            )
        );
        assert!(moved.contains("DTEND;TZID=America/New_York:20270304T104500\r\n"));
    }

    #[test]
    fn weekdays_of_a_rule_move_with_a_series_that_moves_to_another_day() {
        assert_eq!(
            rotate_byday("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR", 1),
            "FREQ=WEEKLY;BYDAY=TU,WE,TH,FR,SA"
        );
        assert_eq!(
            rotate_byday("FREQ=WEEKLY;BYDAY=SU,MO", -1),
            "FREQ=WEEKLY;BYDAY=SA,SU"
        );
        assert_eq!(
            rotate_byday("FREQ=MONTHLY;BYDAY=2TU;COUNT=3", 2),
            "FREQ=MONTHLY;BYDAY=2TH;COUNT=3"
        );
        assert_eq!(rotate_byday("FREQ=DAILY", 3), "FREQ=DAILY");
        let occ = series_occurrence("2027-03-02 09:00");
        let mut d = draft();
        d.summary = "Standup".into();
        d.start = dt("2027-03-03 09:00");
        d.end = dt("2027-03-03 09:15");
        d.repeat = Repeat::Weekdays;
        let out = patched_component(
            SERIES,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        assert!(
            out.contains("RRULE:FREQ=WEEKLY;BYDAY=TU,WE,TH,FR,SA\r\n"),
            "{out}"
        );
        assert!(out.contains("DTSTART;TZID=America/New_York:20270302T090000\r\n"));
    }

    #[test]
    fn changing_the_repeat_of_a_series_replaces_its_rule() {
        let occ = series_occurrence("2027-03-01 09:00");
        let mut d = draft();
        d.start = dt("2027-03-01 09:00");
        d.end = dt("2027-03-01 09:15");
        d.repeat = Repeat::Daily;
        let out = patched_component(
            SERIES,
            &Edit {
                occurrence: &occ,
                scope: Scope::All,
                draft: &d,
            },
        )
        .unwrap();
        assert!(out.contains("RRULE:FREQ=DAILY\r\n"));
        assert!(!out.contains("BYDAY"));
    }

    #[test]
    fn an_occurrence_identifier_is_its_start_in_the_series_zone() {
        let mut e = series_occurrence("2027-03-02 09:00");
        assert_eq!(rid_of(&e), "20270302T090000");
        e.recurrence_id = Some(dt("2027-03-04 09:00"));
        e.start = dt("2027-03-04 10:00");
        assert_eq!(rid_of(&e), "20270304T090000");
        e.repeats = false;
        assert_eq!(rid_of(&e), "");
        e.repeats = true;
        e.tz = Tz::UTC;
        assert_eq!(rid_of(&e), "20270304T090000Z");
    }

    #[test]
    fn scope_maps_to_eds_words() {
        assert_eq!(Scope::This.mod_type(true), "this");
        assert_eq!(Scope::This.mod_type(false), "all");
        assert_eq!(Scope::All.mod_type(true), "all");
    }

    #[test]
    fn plain_text_drops_nested_markers() {
        assert_eq!(plain(&["A".into(), "\u{1}B".into()]), "A\r\nB\r\n");
    }

    fn edit_all(stored: &str, occ: &Event, d: &Draft) -> Patched {
        patched(
            stored,
            &Edit {
                occurrence: occ,
                scope: Scope::All,
                draft: d,
            },
        )
        .unwrap()
    }

    fn same_draft(occ: &Event) -> Draft {
        let (start, end) = occ.local_span(occ.tz);
        Draft {
            summary: occ.summary.clone(),
            location: occ.location.clone(),
            description: occ.description.clone(),
            all_day: occ.all_day,
            start,
            end,
            zone: occ.tz,
            repeat: Repeat::Unchanged,
            alarms: None,
        }
    }

    const ALL_DAY_SERIES: &str = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:S\r\nDTSTART;VALUE=DATE:20270301\r\n\
        DTEND;VALUE=DATE:20270302\r\nRRULE:FREQ=DAILY\r\nEXDATE;VALUE=DATE:20270303\r\nRDATE;VALUE=DATE:20270310\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;VALUE=DATE:20270304\r\nSUMMARY:S\r\n\
        DTSTART;VALUE=DATE:20270304\r\nDTEND;VALUE=DATE:20270305\r\nEND:VEVENT\r\n";

    #[test]
    fn making_an_all_day_series_timed_retypes_its_skipped_days_and_moved_instances() {
        let mut occ = occurrence(ALL_DAY_SERIES);
        occ.start = dt("2027-03-02 00:00");
        let mut d = same_draft(&occ);
        d.all_day = false;
        d.start = dt("2027-03-02 09:00");
        d.end = dt("2027-03-02 10:00");
        let p = edit_all(ALL_DAY_SERIES, &occ, &d);
        for line in [
            "DTSTART;TZID=America/New_York:20270301T090000\r\n",
            "DTEND;TZID=America/New_York:20270301T100000\r\n",
            "EXDATE;TZID=America/New_York:20270303T090000\r\n",
            "RDATE;TZID=America/New_York:20270310T090000\r\n",
        ] {
            assert!(p.component.contains(line), "{line} in {}", p.component);
        }
        assert!(!p.component.contains("VALUE=DATE"), "{}", p.component);
        assert_eq!(p.detached.len(), 1);
        assert_eq!(p.detached[0].0, "20270304");
        assert!(
            p.detached[0]
                .1
                .contains("RECURRENCE-ID;TZID=America/New_York:20270304T090000\r\n"),
            "{}",
            p.detached[0].1
        );
    }

    #[test]
    fn making_a_timed_series_all_day_retypes_its_skipped_days_and_moved_instances() {
        let mut occ = parse_events(SERIES, New_York).remove(0);
        occ.start = dt("2027-03-02 09:00");
        let mut d = same_draft(&occ);
        d.all_day = true;
        d.start = dt("2027-03-02 00:00");
        d.end = dt("2027-03-03 00:00");
        let p = edit_all(SERIES, &occ, &d);
        for line in [
            "DTSTART;VALUE=DATE:20270301\r\n",
            "DTEND;VALUE=DATE:20270302\r\n",
            "EXDATE;VALUE=DATE:20270303\r\n",
        ] {
            assert!(p.component.contains(line), "{line} in {}", p.component);
        }
        assert!(!p.component.contains("TZID"), "{}", p.component);
        assert_eq!(p.detached.len(), 1);
        assert_eq!(p.detached[0].0, "20270304T090000");
        assert!(
            p.detached[0]
                .1
                .contains("RECURRENCE-ID;VALUE=DATE:20270304\r\n"),
            "{}",
            p.detached[0].1
        );
    }

    const MOVED: &str = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Old\r\nDTSTART;TZID=America/New_York:20270301T090000\r\n\
        DTEND;TZID=America/New_York:20270301T100000\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270303T090000\r\nSUMMARY:Old\r\n\
        DTSTART;TZID=America/New_York:20270303T150000\r\nDTEND;TZID=America/New_York:20270303T160000\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID;TZID=America/New_York:20270305T090000\r\nSUMMARY:Special\r\n\
        DTSTART;TZID=America/New_York:20270305T090000\r\nDTEND;TZID=America/New_York:20270305T100000\r\nEND:VEVENT\r\n";

    #[test]
    fn a_title_changed_for_all_events_reaches_the_moved_instance_it_was_edited_from() {
        let moved = parse_events(MOVED, New_York)
            .into_iter()
            .find(|e| e.recurrence_id == Some(dt("2027-03-03 09:00")))
            .unwrap();
        let mut d = same_draft(&moved);
        d.summary = "New".into();
        let p = edit_all(MOVED, &moved, &d);
        assert!(p.component.contains("SUMMARY:New\r\n"));
        // The instance with a title of its own keeps it; the edited one follows.
        assert_eq!(p.detached.len(), 1, "{:?}", p.detached);
        assert_eq!(p.detached[0].0, "20270303T090000");
        assert!(p.detached[0].1.contains("SUMMARY:New\r\n"));
        assert!(
            p.detached[0]
                .1
                .contains("DTSTART;TZID=America/New_York:20270303T150000\r\n")
        );
    }

    #[test]
    fn unchanged_times_keep_the_stored_lines() {
        let stored = "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Night\r\nDTSTART;TZID=America/New_York:20270313T220000\r\nDURATION:PT8H\r\nEND:VEVENT\r\n";
        let occ = occurrence(stored);
        let mut d = same_draft(&occ);
        d.summary = "Night shift".into();
        d.zone = Los_Angeles;
        let (s, e) = occ.local_span(Los_Angeles);
        d.start = s;
        d.end = e;
        let p = edit_all(stored, &occ, &d);
        assert_eq!(
            p.component,
            "BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=America/New_York:20270313T220000\r\nDURATION:PT8H\r\nSUMMARY:Night shift\r\nEND:VEVENT\r\n"
        );
    }

    #[test]
    fn moving_a_monthly_series_by_days_moves_its_day_of_month() {
        let stored = "BEGIN:VEVENT\r\nUID:m\r\nSUMMARY:Rent\r\nDTSTART;TZID=America/New_York:20270315T090000\r\nDTEND;TZID=America/New_York:20270315T100000\r\nRRULE:FREQ=MONTHLY;BYMONTHDAY=15\r\nEND:VEVENT\r\n";
        let mut occ = occurrence(stored);
        occ.start = dt("2027-04-15 09:00");
        let mut d = same_draft(&occ);
        d.start = dt("2027-04-16 09:00");
        d.end = dt("2027-04-16 10:00");
        let p = edit_all(stored, &occ, &d);
        assert!(
            p.component
                .contains("DTSTART;TZID=America/New_York:20270316T090000\r\n")
        );
        assert!(
            p.component.contains("RRULE:FREQ=MONTHLY;BYMONTHDAY=16\r\n"),
            "{}",
            p.component
        );
        assert_eq!(
            follow_date(
                "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=15",
                d_ymd(2027, 3, 15),
                d_ymd(2027, 4, 2)
            ),
            "FREQ=YEARLY;BYMONTH=4;BYMONTHDAY=2"
        );
        // Days counted from the end and lists are left alone.
        assert_eq!(
            follow_date(
                "FREQ=MONTHLY;BYMONTHDAY=-1",
                d_ymd(2027, 3, 31),
                d_ymd(2027, 4, 1)
            ),
            "FREQ=MONTHLY;BYMONTHDAY=-1"
        );
        assert_eq!(
            follow_date(
                "FREQ=MONTHLY;BYMONTHDAY=1,15",
                d_ymd(2027, 3, 15),
                d_ymd(2027, 3, 16)
            ),
            "FREQ=MONTHLY;BYMONTHDAY=1,15"
        );
    }

    /// Weekly on Wednesdays at 9:00 from 3 March to 24 March 2027, the end written as the last start.
    const ENDING: &str = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:S\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
        DTEND;TZID=America/New_York:20270303T100000\r\nRRULE:FREQ=WEEKLY;UNTIL=20270324T130000Z\r\nEND:VEVENT\r\n";

    #[test]
    fn a_series_moved_later_moves_its_end_so_the_last_occurrence_stays() {
        let mut occ = occurrence(ENDING);
        occ.start = dt("2027-03-10 09:00");
        let mut d = same_draft(&occ);
        // Two hours later: the last one is 24 March 11:00 in New York, 15:00 UTC in summer time.
        d.start = dt("2027-03-10 11:00");
        d.end = dt("2027-03-10 12:00");
        let p = edit_all(ENDING, &occ, &d);
        assert!(
            p.component
                .contains("RRULE:FREQ=WEEKLY;UNTIL=20270324T150000Z\r\n"),
            "{}",
            p.component
        );
        // A day earlier, across the clock change of 14 March: 23 March 9:00 is 13:00 UTC.
        d.start = dt("2027-03-09 09:00");
        d.end = dt("2027-03-09 10:00");
        let p = edit_all(ENDING, &occ, &d);
        assert!(
            p.component
                .contains("RRULE:FREQ=WEEKLY;UNTIL=20270323T130000Z\r\n"),
            "{}",
            p.component
        );
    }

    #[test]
    fn the_end_of_a_series_takes_the_type_the_series_has() {
        let mut occ = occurrence(ENDING);
        occ.start = dt("2027-03-10 09:00");
        let mut d = same_draft(&occ);
        d.all_day = true;
        d.start = dt("2027-03-10 00:00");
        d.end = dt("2027-03-11 00:00");
        let p = edit_all(ENDING, &occ, &d);
        assert!(
            p.component.contains("RRULE:FREQ=WEEKLY;UNTIL=20270324\r\n"),
            "{}",
            p.component
        );
        let dates = "BEGIN:VEVENT\r\nUID:s\r\nDTSTART;VALUE=DATE:20270303\r\nDTEND;VALUE=DATE:20270304\r\n\
            RRULE:FREQ=WEEKLY;UNTIL=20270324\r\nEND:VEVENT\r\n";
        let occ = occurrence(dates);
        let mut d = same_draft(&occ);
        d.all_day = false;
        d.start = dt("2027-03-04 09:00");
        d.end = dt("2027-03-04 10:00");
        let p = edit_all(dates, &occ, &d);
        // 25 March 9:00 in New York.
        assert!(
            p.component
                .contains("RRULE:FREQ=WEEKLY;UNTIL=20270325T130000Z\r\n"),
            "{}",
            p.component
        );
    }

    #[test]
    fn renaming_all_events_from_a_longer_moved_instance_keeps_the_series_length() {
        let stored = MOVED.replace("20270303T160000", "20270303T180000");
        let moved = parse_events(&stored, New_York)
            .into_iter()
            .find(|e| e.recurrence_id == Some(dt("2027-03-03 09:00")))
            .unwrap();
        let mut d = same_draft(&moved);
        d.summary = "New".into();
        let p = edit_all(&stored, &moved, &d);
        assert!(
            p.component.contains(
                "DTSTART;TZID=America/New_York:20270301T090000\r\nDTEND;TZID=America/New_York:20270301T100000\r\n"
            ),
            "{}",
            p.component
        );
        assert!(p.component.contains("RRULE:FREQ=DAILY\r\n"));
    }

    #[test]
    fn a_series_that_stops_repeating_is_one_plain_event() {
        // The first day is skipped, and 4 March was moved.
        let stored = SERIES.replace(
            "EXDATE;TZID=America/New_York:20270303",
            "EXDATE;TZID=America/New_York:20270301",
        );
        let occ = series_occurrence("2027-03-02 09:00");
        let mut d = same_draft(&occ);
        d.repeat = Repeat::Never;
        let p = edit_all(&stored, &occ, &d);
        // It stays on the day that was edited, with no skipped day that would hide it.
        assert!(
            p.component
                .contains("DTSTART;TZID=America/New_York:20270302T090000\r\n"),
            "{}",
            p.component
        );
        assert!(!p.component.contains("RRULE") && !p.component.contains("EXDATE"));
        assert_eq!(p.dropped, ["20270304T090000"]);
        assert!(p.detached.is_empty());
    }

    #[test]
    fn an_instance_named_in_utc_or_moved_to_another_zone_is_found() {
        let abroad = "BEGIN:VEVENT\r\nUID:s\r\nSUMMARY:Old\r\nDTSTART;TZID=America/New_York:20270301T090000\r\n\
            DTEND;TZID=America/New_York:20270301T100000\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:s\r\nRECURRENCE-ID:20270303T140000Z\r\nSUMMARY:Abroad\r\n\
            DTSTART;TZID=America/Los_Angeles:20270303T080000\r\nDTEND;TZID=America/Los_Angeles:20270303T090000\r\nEND:VEVENT\r\n";
        let all = parse_events(abroad, New_York);
        let from = Utc.with_ymd_and_hms(2027, 3, 3, 5, 0, 0).unwrap();
        let day = crate::recur::expand(&all, from, from + Duration::days(1));
        assert_eq!(day.len(), 1, "{day:?}");
        assert_eq!(rid_of(&day[0]), "20270303T090000");
        let mut d = same_draft(&day[0]);
        d.summary = "Abroad again".into();
        let out = patched_component(
            abroad,
            &Edit {
                occurrence: &day[0],
                scope: Scope::This,
                draft: &d,
            },
        )
        .unwrap();
        assert!(
            out.contains("DTSTART;TZID=America/Los_Angeles:20270303T080000\r\n"),
            "{out}"
        );
        assert!(out.contains("RECURRENCE-ID:20270303T140000Z\r\n"), "{out}");
    }

    #[test]
    fn a_position_named_apart_from_its_weekday_follows_too() {
        let day = |d| NaiveDate::from_ymd_opt(2027, 3, d).unwrap();
        // The second Tuesday of March 2027 to the third Wednesday.
        assert_eq!(
            follow_date("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2", day(9), day(17)),
            "FREQ=MONTHLY;BYDAY=WE;BYSETPOS=3"
        );
        // A position that is not the start's says something else, and only the weekday moves.
        assert_eq!(
            follow_date("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=1", day(9), day(17)),
            "FREQ=MONTHLY;BYDAY=WE;BYSETPOS=1"
        );
    }

    #[test]
    fn a_rule_in_lower_case_follows_the_series_too() {
        let day = |d| NaiveDate::from_ymd_opt(2027, 3, d).unwrap();
        assert_eq!(
            follow_date("freq=weekly;byday=th", day(11), day(12)),
            "freq=weekly;byday=FR"
        );
        assert_eq!(
            follow_date("freq=monthly;bymonthday=11", day(11), day(12)),
            "freq=monthly;bymonthday=12"
        );
        assert_eq!(
            follow_date("freq=monthly;byday=2th", day(11), day(12)),
            "freq=monthly;byday=2FR"
        );
    }

    #[test]
    fn the_nth_weekday_follows_the_day_the_series_moves_to() {
        // September 2027 starts on a Wednesday: the 14th is the second Tuesday, the 15th the third Wednesday.
        assert_eq!(
            follow_date(
                "FREQ=MONTHLY;BYDAY=2TU",
                d_ymd(2027, 9, 14),
                d_ymd(2027, 9, 15)
            ),
            "FREQ=MONTHLY;BYDAY=3WE"
        );
        // A week later is the next one of its kind.
        assert_eq!(
            follow_date(
                "FREQ=MONTHLY;BYDAY=2TU",
                d_ymd(2027, 9, 14),
                d_ymd(2027, 9, 21)
            ),
            "FREQ=MONTHLY;BYDAY=3TU"
        );
        // From the end of the month it is counted from the end again.
        assert_eq!(
            follow_date(
                "FREQ=MONTHLY;BYDAY=-1TU",
                d_ymd(2027, 9, 28),
                d_ymd(2027, 9, 30)
            ),
            "FREQ=MONTHLY;BYDAY=-1TH"
        );
    }

    fn d_ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }
}

#[cfg(test)]
mod field_tests;
#[cfg(test)]
mod rule_tests;
