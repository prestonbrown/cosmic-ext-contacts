//! What a calendar holds after a write: read from its server, compared with what was to be written, and told
//! apart from what someone else wrote.
//!
//! Only days count in the comparison: when they are, and that each changed one is there. A server may store any
//! text a little differently.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;
use unicode_normalization::UnicodeNormalization;
use zbus::blocking::Proxy;

use crate::client::{Error, code, stored_components};
use crate::ical::{Event, Status, parse_events, to_utc, wall_time};
use crate::past::Past;
use crate::recur::{self, Ruled};
use crate::spread::{Spread, echoes, without_echoes};
use crate::steps::{Day, Move, Parts, lasting_lines, parts};
use crate::text::split_line;
use crate::write::{self, blocks_of, name_of, plain, top_level};

/// No day has this RECURRENCE-ID.
const NO_DAY: &str = "15000101T000000Z";
/// How far from the start of a series, and from today, its days are compared.
const NEAR: Duration = Duration::days(400);
/// Where EDS keeps a CalDAV object's entity tag.
const ETAG: &str = "X-EVOLUTION-CALDAV-ETAG";

/// The pauses between looks at a server that still holds something else than was written: its reads can be a
/// moment behind its writes.
pub(crate) const PAUSES: [Duration; 4] = [
    Duration::milliseconds(300),
    Duration::seconds(1),
    Duration::seconds(2),
    Duration::seconds(4),
];

pub(crate) fn pause(d: Duration) {
    std::thread::sleep(d.to_std().unwrap_or_default());
}

/// The server's mark of the version these components are from; None on a local calendar. Two equal marks are the
/// same content, whatever a server made of the text it was sent.
pub(crate) fn etag(components: &[String]) -> Option<String> {
    let blocks = components.iter().flat_map(|t| blocks_of(t));
    let mut lines = blocks.flat_map(|b| b.into_iter().filter(|l| top_level(l)));
    let line = lines.find(|l| name_of(l) == ETAG)?;
    split_line(&line).map(|(_, _, v)| v.to_string())
}

/// True when both are the same version on the server.
pub(crate) fn same_version(a: &[String], b: &[String]) -> bool {
    etag(a).is_some_and(|t| etag(b) == Some(t))
}

/// `component` marked as made from the version `etag`, which EDS then asks the server to replace, and no other.
pub(crate) fn with_etag(component: &str, etag: &str) -> String {
    let Some(mut block) = blocks_of(component).into_iter().next() else {
        return component.to_string();
    };
    block.retain(|l| !top_level(l) || name_of(l) != ETAG);
    let end = block.len() - 1;
    block.insert(end, format!("{ETAG}:{etag}"));
    plain(&block)
}

/// Like [`fetch`], once the server's reads have caught up with what EDS knows of its own writes: `old` is what was
/// stored before them, and a server that is behind still answers with that or with a state in `past`.
pub(crate) fn fetch_after(
    cal: &Proxy<'_>,
    uid: &str,
    old: &[String],
    past: &Past,
) -> Result<Vec<String>, Error> {
    let is_old =
        |held: &[String]| same_version(held, old) || same_said(held, old) || past.holds(held);
    let known = stored_components(cal, uid)?.components;
    let mut now = fetch(cal, uid)?;
    if is_old(&known) {
        return Ok(now);
    }
    for wait in PAUSES {
        if !is_old(&now) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    Ok(now)
}

/// Every component of `uid`, as the calendar's server holds it.
///
/// After a save EDS keeps the text it sent when the server answered with an ETag, so what it returns says
/// nothing about the server. A day it does not know makes it load the whole event from the server into its
/// cache first; the answer to that is always an error, and the cache is what counts. When the server cannot be
/// reached, or names the event's file otherwise than by its UID, this is what EDS has. A local calendar has only
/// that.
///
/// Fails when EDS does not answer in time, as when a server asks for a password: the next call would wait as long.
pub(crate) fn fetch(cal: &Proxy<'_>, uid: &str) -> Result<Vec<String>, Error> {
    if let Err(e @ zbus::Error::InputOutput(_)) = cal.call_method("GetObject", &(uid, NO_DAY)) {
        return Err(code(e));
    }
    Ok(stored_components(cal, uid)?.components)
}

/// A series' own event.
pub(crate) fn series_event(parts: &Parts) -> Option<Event> {
    parse_events(parts.series.as_deref()?, Tz::UTC)
        .into_iter()
        .next()
}

/// True when the series, or the single event, has a start of its own at `slot`, the wall time in its zone.
pub(crate) fn has_place(series: &Event, slot: NaiveDateTime) -> bool {
    if series.exdates.contains(&slot) {
        return false;
    }
    let rules = series.series_rule.as_deref().or(series.rrule.as_deref());
    slot == series.start
        || series.rdates.contains(&slot)
        || rules.is_some_and(|rules| {
            rules
                .lines()
                .any(|rule| Ruled::new(rule, series.start, series.tz, series.all_day).has(slot))
        })
}

/// True for a series written without a zone.
fn floating(series: &str) -> bool {
    let block = blocks_of(series).into_iter().next().unwrap_or_default();
    block.iter().filter(|l| top_level(l)).any(|l| {
        split_line(l).is_some_and(|(name, params, value)| {
            name == "DTSTART"
                && value.contains('T')
                && !value.ends_with(['Z', 'z'])
                && !params.iter().any(|(k, _)| k.eq_ignore_ascii_case("TZID"))
        })
    })
}

/// When something is, and its length.
type Shown = (DateTime<Utc>, Duration);

/// True when a changed day says something its series does not, besides its time.
pub(crate) fn has_own(day: &Event, series: &Event) -> bool {
    let guests = |e: &Event| {
        let mut all: Vec<String> = e.attendees.iter().map(|p| format!("{p:?}")).collect();
        all.sort_unstable();
        all
    };
    day.summary != series.summary
        || day.location != series.location
        || day.description != series.description
        || day.alarms != series.alarms
        || day.status != series.status
        || day.conference != series.conference
        || guests(day) != guests(series)
}

/// The days of one event: the ones its rule gives, and the changed ones (None: canceled) by the time each
/// takes the place of; `own` are the places of those that say something of their own. `walls` compares clock times, for an event that has no zone in one of two texts.
struct Days {
    ruled: BTreeMap<DateTime<Utc>, Shown>,
    changed: BTreeMap<DateTime<Utc>, Option<Shown>>,
    own: Vec<DateTime<Utc>>,
    all_day: bool,
}

fn days(
    parts: &Parts,
    series: &Event,
    walls: bool,
    windows: &[(DateTime<Utc>, DateTime<Utc>)],
) -> Days {
    let instant = |tz: Tz, at: NaiveDateTime| match walls || series.all_day {
        true => at.and_utc(),
        false => to_utc(tz, at),
    };
    let shown = |e: &Event| -> Shown { (instant(e.tz, e.start), e.duration) };
    let ruled = windows
        .iter()
        .flat_map(|(from, to)| recur::expand(std::slice::from_ref(series), *from, *to))
        .map(|e| (instant(e.tz, e.start), shown(&e)))
        .collect();
    let mut own = Vec::new();
    let changed = parts
        .days
        .iter()
        .filter_map(|d| {
            let e = parse_events(&d.text, series.tz).into_iter().next()?;
            let at = instant(series.tz, d.slot?);
            let shown = (e.status != Status::Canceled).then(|| shown(&e));
            if shown.is_some() && has_own(&e, series) {
                own.push(at);
            }
            Some((at, shown))
        })
        .collect();
    Days {
        ruled,
        changed,
        own,
        all_day: series.all_day,
    }
}

/// True when `held` shows the same days as `wanted`: starts and lengths, with every changed day, and none at the
/// RECURRENCE-IDs `gone`. How a server writes them, its texts, and what it adds do not count.
pub(crate) fn same_days(wanted: &[String], held: &[String], gone: &[String]) -> bool {
    let wanted = parts(wanted);
    let held = parts(&without_echoes(&wanted, held));
    let Some(ours) = series_event(&wanted) else {
        return true;
    };
    let Some(theirs) = series_event(&held) else {
        return false;
    };
    let no_zone = [&wanted, &held]
        .iter()
        .any(|p| p.series.as_deref().is_some_and(floating));
    let left = gone
        .iter()
        .any(|rid| held.day_at(rid, ours.tz).is_some() && wanted.day_at(rid, ours.tz).is_none());
    // A server can name the zone in a way nobody else knows; then the clock times are all there is to compare.
    let walls = [no_zone, true];
    let tries = if ours.tz == theirs.tz { 1 } else { 2 };
    let shown = |walls: bool| shown_same((&wanted, &ours), (&held, &theirs), walls);
    !left && walls[..tries].iter().any(|w| shown(*w))
}

/// True when `held` has as many changed days as `wanted`. A canceled one is a skipped one.
pub(crate) fn as_many_days(wanted: &[String], held: &[String]) -> bool {
    let count = |c: &[String]| {
        let days = parts(c).days;
        days.iter().filter(|d| !is_canceled(&d.text)).count()
    };
    count(wanted) == count(&without_echoes(&parts(wanted), held))
}

fn shown_same(wanted: (&Parts, &Event), held: (&Parts, &Event), walls: bool) -> bool {
    let ((wanted, ours), (held, theirs)) = (wanted, held);
    let around = |t: DateTime<Utc>| (t - Duration::days(2), t + NEAR);
    let windows = [
        around(ours.start_utc()),
        around(Utc::now() - Duration::days(30)),
    ];
    let a = days(wanted, ours, walls, &windows);
    let b = days(held, theirs, walls, &windows);
    if a.all_day != b.all_day {
        return false;
    }
    // A server can keep a skipped day as a canceled one.
    let left = |at: &DateTime<Utc>| b.changed.get(at) == Some(&None);
    let ruled_same = a
        .ruled
        .iter()
        .filter(|(at, _)| !a.changed.contains_key(at))
        .eq(b
            .ruled
            .iter()
            .filter(|(at, _)| !a.changed.contains_key(at) && !left(at)));
    // A server can keep a canceled day as a skipped one, and leave out one that says what the series does.
    let changed_same = a.changed.iter().all(|(at, shown)| match b.changed.get(at) {
        Some(held) => held == shown,
        None => b.ruled.get(at) == shown.as_ref() && !a.own.contains(at),
    });
    ruled_same && changed_same
}

/// True when the event shows something at the place `rid`: a changed day that is not canceled, or one of its rule.
/// `zone` is the one an event without a zone is shown in.
pub(crate) fn shows(held: &[String], rid: &str, zone: Tz) -> bool {
    let held = parts(held);
    let series = held.series.as_deref();
    let Some(series) = series.and_then(|t| parse_events(t, zone).into_iter().next()) else {
        return false;
    };
    match held.day_at(rid, series.tz) {
        Some(day) => parse_events(&day.text, series.tz)
            .iter()
            .any(|e| e.status != Status::Canceled),
        None => wall_time(rid, &[], series.tz).is_some_and(|slot| has_place(&series, slot)),
    }
}

/// What stands for a character in HTML.
const CODED: [(&str, &str); 5] = [
    ("&lt;", "<"),
    ("&gt;", ">"),
    ("&quot;", "\""),
    ("&#39;", "'"),
    ("&amp;", "&"),
];

/// `line` as it is compared: a title, place or note without the ways a server writes the same one differently.
/// None when it says nothing.
fn said(line: &str) -> Option<String> {
    let Some((name, _, value)) = split_line(line) else {
        return Some(line.to_string());
    };
    if !matches!(name.as_str(), "SUMMARY" | "LOCATION" | "DESCRIPTION") {
        return Some(line.to_string());
    }
    let mut text = value
        .replace("\\n", " ")
        .replace("\\N", " ")
        .replace("<br>", " ")
        .replace("\\;", ";")
        .replace("\\,", ",");
    // Each write can code it once more.
    loop {
        let mut plain = text.clone();
        for (coded, char) in CODED {
            plain = plain.replace(coded, char);
        }
        if plain == text {
            break;
        }
        text = plain;
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let text: String = text.nfc().collect();
    let nothing = text.is_empty() || (name == "SUMMARY" && text.eq_ignore_ascii_case("(no title)"));
    (!nothing).then(|| format!("{name}:{text}"))
}

/// For [`lines_but`]: every line that is not of the standard. A server can stamp all of an event with each write.
pub(crate) const OWN_LINES: &str = "X-";

/// The lines of a component in any order, without the ones named in `but`.
pub(crate) fn lines_but(text: &str, but: &[&str]) -> Vec<String> {
    let block = blocks_of(text).into_iter().next().unwrap_or_default();
    let mut lines: Vec<String> = block
        .into_iter()
        .filter(|l| !top_level(l) || !but.contains(&name_of(l).as_str()))
        .filter(|l| !top_level(l) || !but.contains(&OWN_LINES) || !l.starts_with(OWN_LINES))
        // EDS gives an alarm another one each time it reads the event from the server.
        .filter(|l| top_level(l) || !l.contains("X-EVOLUTION-ALARM-UID"))
        .filter_map(|l| if top_level(&l) { said(&l) } else { Some(l) })
        .collect();
    let kept = lines.join("\n");
    lines = lasting_lines(&kept).map(str::to_string).collect();
    lines.sort_unstable();
    lines
}

pub(crate) fn is_canceled(component: &str) -> bool {
    parse_events(component, Tz::UTC)
        .iter()
        .any(|e| e.status == Status::Canceled)
}

/// True when `held` is `written` as a server stored it: the same days with the same titles, places and notes. What a
/// server adds does not count.
pub(crate) fn is_as_written(written: &[String], held: &[String]) -> bool {
    let texts = |components: &[String]| {
        let mut all: Vec<Vec<String>> = write::component_texts(&components.join("\r\n"))
            .iter()
            .filter(|(_, t)| !is_canceled(t))
            .map(|(_, t)| texts_of(t))
            .collect();
        all.sort();
        all
    };
    let held = without_echoes(&parts(written), held);
    texts(written) == texts(&held) && same_days(written, &held, &[])
}

/// The text `name` of a component, as it is compared.
pub(crate) fn text_of(component: &str, name: &str) -> Option<String> {
    let block = blocks_of(component).into_iter().next().unwrap_or_default();
    let line = block.iter().find(|l| top_level(l) && name_of(l) == name)?;
    said(line)
}

/// The title, place and notes of a component.
fn texts_of(component: &str) -> Vec<String> {
    let block = blocks_of(component).into_iter().next().unwrap_or_default();
    let mut lines: Vec<String> = block
        .iter()
        .filter(|l| {
            let name = name_of(l);
            top_level(l) && matches!(name.as_str(), "SUMMARY" | "LOCATION" | "DESCRIPTION")
        })
        .filter_map(|l| said(l))
        .collect();
    lines.sort();
    lines
}

/// True when two components have the same title and place. Notes come back from some servers in another form.
pub(crate) fn same_names(a: &str, b: &str) -> bool {
    let names = |t: &str| {
        let mut all = texts_of(t);
        all.retain(|l| !l.starts_with("DESCRIPTION"));
        all
    };
    names(a) == names(b)
}

/// True when two states of a series differ in nothing but its skipped and extra dates.
pub(crate) fn same_but_dates([a, b]: &[String; 2]) -> bool {
    let but = ["SEQUENCE", "EXDATE", "RDATE", OWN_LINES];
    lines_but(a, &but) == lines_but(b, &but)
}

/// True when both say the same, in any order, not counting EDS's stamps and the ways a server writes a text.
pub(crate) fn same_said(a: &[String], b: &[String]) -> bool {
    same_said_but(a, b, &[])
}

/// The same without the lines that a server adds, and the SEQUENCE, which one can raise in all of an event.
pub(crate) fn same_said_without_own(a: &[String], b: &[String]) -> bool {
    same_said_but(a, b, &["SEQUENCE", OWN_LINES])
}

fn same_said_but(a: &[String], b: &[String], but: &[&str]) -> bool {
    all_said(a, but) == all_said(b, but)
}

/// What components say, by component; equal for two that are [`same_said`].
pub(crate) type Said = Vec<Vec<String>>;

pub(crate) fn all_said(components: &[String], but: &[&str]) -> Said {
    let mut all: Said = write::component_texts(&components.join("\r\n"))
        .iter()
        .map(|(_, t)| lines_but(t, but))
        .collect();
    all.sort();
    all
}

/// The changed days of `plan` that `held` lacks, when there is no other difference and it does not skip them.
pub(crate) fn left_out(plan: &[String], held: &[String]) -> Option<Vec<String>> {
    let mut rest = parts(plan);
    let texts = |days: &[Day]| -> Vec<String> { days.iter().map(|d| d.text.clone()).collect() };
    let gone = days_to_add(held, &texts(&rest.days))?;
    rest.days.retain(|d| !gone.contains(&d.text));
    let rest: Vec<String> = rest
        .series
        .iter()
        .cloned()
        .chain(texts(&rest.days))
        .collect();
    is_as_written(&rest, held).then_some(gone)
}

/// Those of the changed days `days` that `held` lacks; None when its series has no place for one of them.
pub(crate) fn days_to_add(held: &[String], days: &[String]) -> Option<Vec<String>> {
    let held = parts(held);
    let series = series_event(&held)?;
    let all: Vec<String> = held.series.iter().chain(days).cloned().collect();
    let mut new = parts(&all).days;
    new.retain(|d| held.day_at(&d.rid, series.tz).is_none());
    let place = |d: &Day| d.slot.is_some_and(|at| has_place(&series, at));
    let homes = new.iter().all(place);
    homes.then(|| new.into_iter().map(|d| d.text).collect())
}

/// True when `now` is a state that turning `saved` into `plan` goes through, or a part of either one: every
/// component is one of theirs, and the series skips or adds nothing but days that change moves (`moves`, from
/// `saved` to `plan`). A changed day may be missing from both its places only with `dropped`, as a server leaves
/// one out, and when the series does not skip it: a day that a person deletes is skipped.
pub(crate) fn ours(
    now: &[String],
    saved: &[String],
    plan: &[String],
    moves: &[Move],
    dropped: bool,
) -> bool {
    let (mut now, saved, plan) = (parts(now), parts(saved), parts(plan));
    let same = |a: &str, b: &str| lines_but(a, &["SEQUENCE"]) == lines_but(b, &["SEQUENCE"]);
    let holds = |p: &Parts, rid: &str, text: &str| {
        p.days.iter().any(|d| d.rid == rid && same(&d.text, text))
    };
    let (Some(text), Some(mut event)) = (now.series.clone(), series_event(&now)) else {
        return false;
    };
    // What a server makes of the changed days when it gets the one series or the other, and brings back by itself.
    if let Some((a, b)) = saved.series.as_deref().zip(plan.series.as_deref()) {
        let spread = Spread::between(a, b);
        for side in [&saved, &plan] {
            spread.give_back(side, &mut now);
        }
        now.days.retain(|d| {
            holds(&saved, &d.rid, &d.text) || holds(&plan, &d.rid, &d.text) || !echoes(d, &event)
        });
    }
    // A day the change skips is skipped too when a server keeps it as a canceled one. A canceled day of the event's
    // own can stand where the other state skips one.
    let skips: Vec<NaiveDateTime> = [&saved, &plan]
        .iter()
        .filter_map(|p| series_event(p))
        .flat_map(|e| e.exdates)
        .collect();
    now.days.retain(|d| {
        let slot = d
            .slot
            .filter(|at| skips.contains(at) && is_canceled(&d.text))
            .filter(|_| !holds(&saved, &d.rid, &d.text) && !holds(&plan, &d.rid, &d.text));
        event.exdates.extend(slot);
        slot.is_none()
    });
    let known = now
        .days
        .iter()
        .all(|d| holds(&saved, &d.rid, &d.text) || holds(&plan, &d.rid, &d.text));
    let skipped = |d: &Day| d.slot.is_some_and(|at| event.exdates.contains(&at));
    let all_there = saved.days.iter().all(|d| {
        let to = moves.iter().find(|(from, _)| *from == d.rid);
        let to = to.map_or(&d.rid, |(_, to)| to);
        match plan.days.iter().find(|p| p.rid == *to) {
            // The change takes this day away.
            None => true,
            Some(planned) => {
                holds(&now, &d.rid, &d.text)
                    || holds(&now, &planned.rid, &planned.text)
                    || (dropped && !skipped(d) && !skipped(planned))
            }
        }
    });
    let touched: Vec<NaiveDateTime> = saved
        .days
        .iter()
        .chain(&plan.days)
        .filter_map(|d| d.slot)
        .collect();
    let dates = ["SEQUENCE", "EXDATE", "RDATE"];
    let differ = |a: &[NaiveDateTime], b: &[NaiveDateTime]| {
        a.iter()
            .filter(|t| !b.contains(t))
            .chain(b.iter().filter(|t| !a.contains(t)))
            .any(|t| !touched.contains(t))
    };
    let series = [&saved, &plan].iter().any(|p| {
        p.series
            .as_deref()
            .is_some_and(|t| lines_but(t, &dates) == lines_but(&text, &dates))
            && series_event(p).is_some_and(|e| {
                !differ(&e.exdates, &event.exdates) && !differ(&e.rdates, &event.rdates)
            })
    });
    known && all_there && series
}

#[cfg(test)]
mod tests;
