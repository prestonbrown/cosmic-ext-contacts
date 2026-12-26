//! The order in which a series and its changed days are written.
//!
//! EDS takes one component in each call, and each call reaches the server on its own, so any of them can be
//! the last that works. The order keeps every changed day in the calendar at each point between two writes:
//!
//! 1. When a changed day gets a place the series as stored does not have, as with another time for every day,
//!    the series is written with that place as an extra date. A server may leave out or refuse a changed day
//!    without a place. Not for an event with guests, who would get one more mail.
//! 2. The changed days are written, each over the one it replaces or under its new identifier. One whose
//!    place is still taken by a day that has not been written elsewhere waits for it.
//! 3. The days left over are removed.
//! 4. The series is written last: a removal leaves a skipped day on it and raises its SEQUENCE.
//!
//! A component is never written with a lower SEQUENCE than the one it takes the place of, since a guest's
//! calendar ignores an older one.

use std::collections::VecDeque;

use chrono::NaiveDateTime;
use chrono_tz::Tz;
use zbus::blocking::Proxy;

use crate::client::{Error, step, stored_components};
use crate::held::{
    etag, fetch, has_place, is_as_written, is_canceled, pause, same_but_dates, same_names,
    same_said, same_said_without_own, same_version, series_event, with_etag,
};
use crate::ical::{Event, parse_events, to_utc, wall_time};
use crate::log::note;
use crate::past::Trail;
use crate::split::{values_where, with_exdate};
use crate::spread::{Spread, echoes};
use crate::text::split_line;
use crate::write::{self, Patched, blocks_of, name_of, plain, recurrence_value, top_level};

/// A changed day whose identifier changes: the RECURRENCE-ID it has and the one it gets.
pub type Move = (String, String);

/// The error of a change whose days the server does not hold.
pub(crate) const NOT_KEPT: &str = "not-kept";

/// One write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// Store this changed day.
    Day(String),
    /// Remove the changed day with this RECURRENCE-ID.
    Remove(String),
    /// Store the series, or the event that does not repeat.
    Series(String),
}

/// A changed day: its RECURRENCE-ID as written, the time that names in the series' zone, and its text.
pub(crate) struct Day {
    pub rid: String,
    pub slot: Option<NaiveDateTime>,
    pub text: String,
}

/// What is stored, or to be stored, under one UID.
pub(crate) struct Parts {
    pub series: Option<String>,
    pub days: Vec<Day>,
}

impl Parts {
    /// The changed day with the RECURRENCE-ID `rid`, or at the time that names in `tz`, the series' zone.
    pub(crate) fn day_at(&self, rid: &str, tz: Tz) -> Option<&Day> {
        let slot = wall_time(rid, &[], tz);
        let same = |d: &&Day| d.rid == rid;
        let here =
            |d: &&Day| slot.is_some() && d.slot == slot && d.rid.contains('T') == rid.contains('T');
        let mut days = self.days.iter();
        days.find(same).or_else(|| self.days.iter().find(here))
    }
}

pub(crate) fn parts(components: &[String]) -> Parts {
    let texts = write::component_texts(&components.join("\r\n"));
    let series = texts
        .iter()
        .find(|(is_day, _)| !is_day)
        .map(|(_, t)| t.clone());
    let tz = series
        .as_deref()
        .and_then(|t| parse_events(t, Tz::UTC).into_iter().next())
        .map_or(Tz::UTC, |e| e.tz);
    let days = texts
        .into_iter()
        .filter(|(is_day, _)| *is_day)
        .filter_map(|(_, text)| {
            let block = blocks_of(&text).into_iter().next()?;
            let line = block
                .iter()
                .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")?;
            let (_, params, value) = split_line(line)?;
            Some(Day {
                slot: wall_time(value, &params, tz),
                rid: value.to_string(),
                text,
            })
        })
        .collect();
    Parts { series, days }
}

/// The RECURRENCE-IDs of the changed days among `components`.
pub(crate) fn day_ids(components: &[String]) -> Vec<String> {
    parts(components).days.into_iter().map(|d| d.rid).collect()
}

/// The writes that turn `now`, every component stored under a UID, into `wanted`. `moves` says which of the
/// days in `now` go on under another identifier.
pub(crate) fn steps(now: &[String], wanted: &[String], moves: &[Move]) -> Vec<Step> {
    let (now, wanted) = (parts(now), parts(wanted));
    let stored = |rid: &str| now.days.iter().find(|d| d.rid == rid);
    let mut waiting: Vec<Day> = wanted
        .days
        .iter()
        .filter_map(|d| {
            let old = stored(&d.rid).map(|o| o.text.as_str());
            changed(old, &d.text).map(|text| Day {
                rid: d.rid.clone(),
                slot: d.slot,
                text,
            })
        })
        .collect();
    let whole = series_event(&wanted);
    let mut left_over: Vec<&Day> = now
        .days
        .iter()
        .filter(|d| !wanted.days.iter().any(|w| w.rid == d.rid))
        // It shows what the series would.
        .filter(|d| {
            let shown = |s: &Event| wanted.day_at(&d.rid, s.tz).is_none() && echoes(d, s);
            !whole.as_ref().is_some_and(shown)
        })
        .collect();
    // The day in `now` that a waiting one carries on.
    let source = |d: &Day| {
        let (from, _) = moves.iter().find(|(_, to)| *to == d.rid)?;
        stored(from)
    };
    let same_place = |a: &Day, b: &Day| a.rid == b.rid || (a.slot.is_some() && a.slot == b.slot);

    let mut out = Vec::new();
    out.extend(with_places(&now, &waiting).map(Step::Series));
    let bridged = !out.is_empty();
    while !waiting.is_empty() {
        let free = |d: &Day| {
            !waiting
                .iter()
                .any(|w| w.rid != d.rid && source(w).is_some_and(|s| same_place(s, d)))
        };
        // Days that all move by one distance never wait for each other in a ring.
        let next = waiting.iter().position(free).unwrap_or(0);
        let day = waiting.remove(next);
        // One place can be written in two ways, in UTC and in the series' zone; it holds one day. A day without a time
        // and one that starts at midnight are two places: the old one goes when the new one is there.
        left_over.retain(|old| {
            let taken = same_place(old, &day) && all_day(old) == all_day(&day);
            if taken {
                out.push(Step::Remove(old.rid.clone()));
            }
            !taken
        });
        out.push(Step::Day(day.text));
    }
    let removes = left_over.into_iter().map(|d| Step::Remove(d.rid.clone()));
    out.extend(removes);
    if let Some(series) = &wanted.series {
        let removed = out.iter().any(|s| matches!(s, Step::Remove(_)));
        match changed(now.series.as_deref(), series) {
            Some(text) => out.push(Step::Series(text)),
            None if removed || bridged => {
                let least = now.series.as_deref().map_or(0, sequence);
                out.push(Step::Series(at_least(series, least)));
            }
            None => {}
        }
    }
    out
}

fn all_day(day: &Day) -> bool {
    !day.rid.contains('T')
}

/// The stored series with an extra date for each of `days` that has no place in it, and none of them skipped;
/// None when each has one, when it has guests, or when they are all-day and the series is not.
fn with_places(now: &Parts, days: &[Day]) -> Option<String> {
    let text = now.series.as_deref()?;
    let series = series_event(now)?;
    let homeless: Vec<(&Day, NaiveDateTime)> = days
        .iter()
        .filter_map(|d| Some((d, d.slot?)))
        .filter(|(_, slot)| !has_place(&series, *slot))
        .collect();
    let guests = std::iter::once(text)
        .chain(now.days.iter().map(|d| d.text.as_str()))
        .flat_map(blocks_of)
        .flatten()
        .any(|l| top_level(&l) && name_of(&l) == "ATTENDEE");
    if homeless.is_empty() || guests || days.iter().any(|d| all_day(d) != series.all_day) {
        return None;
    }
    let mut block: Vec<String> = blocks_of(text)
        .into_iter()
        .next()?
        .into_iter()
        .filter_map(|l| match top_level(&l) && name_of(&l) == "EXDATE" {
            true => values_where(&l, |v, params| {
                let at = wall_time(v, params, series.tz);
                !homeless.iter().any(|(_, slot)| at == Some(*slot))
            }),
            false => Some(l),
        })
        .collect();
    let end = block.len() - 1;
    // `has_place` is asked again without the skipped days: one of the rule needs no extra date.
    let open = Event {
        exdates: Vec::new(),
        ..series
    };
    let dates = homeless
        .iter()
        .filter(|(_, slot)| !has_place(&open, *slot))
        .filter_map(|(d, _)| extra_date(&d.text));
    block.splice(end..end, dates.collect::<Vec<_>>());
    Some(plain(&block))
}

/// The place of a changed day as an extra date, written as its RECURRENCE-ID is.
fn extra_date(day: &str) -> Option<String> {
    let block = blocks_of(day).into_iter().next()?;
    let line = block
        .iter()
        .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")?;
    let (_, params, value) = split_line(line)?;
    let kept: String = params
        .iter()
        .filter(|(k, _)| matches!(k.as_str(), "TZID" | "VALUE"))
        .map(|(k, v)| format!(";{k}={v}"))
        .collect();
    Some(format!("RDATE{kept}:{value}"))
}

/// A component without its extra dates.
fn without_extras(component: &str) -> String {
    let mut block = blocks_of(component).into_iter().next().unwrap_or_default();
    block.retain(|l| !top_level(l) || name_of(l) != "RDATE");
    plain(&block)
}

/// `text` as it is to be stored over `old`; None when that holds the same already.
fn changed(old: Option<&str>, text: &str) -> Option<String> {
    let Some(old) = old else {
        return Some(text.to_string());
    };
    let text = at_least(text, sequence(old));
    (!same_text(old, &text)).then_some(text)
}

/// The SEQUENCE of a component; one without it has 0.
fn sequence(component: &str) -> u32 {
    let block = blocks_of(component).into_iter().next().unwrap_or_default();
    block
        .iter()
        .filter(|l| top_level(l))
        .find_map(|l| split_line(l).filter(|(n, _, _)| n == "SEQUENCE"))
        .and_then(|(_, _, v)| v.trim().parse().ok())
        .unwrap_or(0)
}

/// The write that skips the day at `slot` of the stored series, one that is not changed. None when `now` has no
/// series.
pub(crate) fn skip(now: &[String], slot: NaiveDateTime) -> Option<Step> {
    let series = parts(now).series?;
    let text = with_exdate(&series, slot)?;
    // Guests take the day out only when the SEQUENCE rises.
    Some(Step::Series(at_least(&text, sequence(&series) + 1)))
}

/// `component` with a SEQUENCE of `least` or more.
fn at_least(component: &str, least: u32) -> String {
    if sequence(component) >= least {
        return component.to_string();
    }
    let Some(mut block) = blocks_of(component).into_iter().next() else {
        return component.to_string();
    };
    let line = format!("SEQUENCE:{least}");
    match block
        .iter()
        .position(|l| top_level(l) && name_of(l) == "SEQUENCE")
    {
        Some(at) => block[at] = line,
        None => block.insert(1, line),
    }
    plain(&block)
}

/// The lines of a component that say something about the event: not the ones EDS stamps on every write
/// (DTSTAMP, CREATED, LAST-MODIFIED, the CalDAV entity tag).
pub(crate) fn lasting_lines(text: &str) -> impl Iterator<Item = &str> {
    const STAMPS: [&str; 4] = [
        "DTSTAMP:",
        "CREATED:",
        "LAST-MODIFIED:",
        "X-EVOLUTION-CALDAV-ETAG:",
    ];
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !STAMPS.iter().any(|n| l.starts_with(n)))
}

fn same_text(a: &str, b: &str) -> bool {
    let whole = |t: &str| blocks_of(t).iter().map(|b| plain(b)).collect::<String>();
    lasting_lines(&whole(a)).eq(lasting_lines(&whole(b)))
}

/// What the calendar is to hold after the edit `patched` of `stored`, and the days that get another identifier.
pub(crate) fn after_edit(stored: &[String], patched: &Patched) -> (Vec<String>, Vec<Move>) {
    let edited = &patched.component;
    let rid = blocks_of(edited).first().and_then(|b| recurrence_value(b));
    let now = parts(stored);
    let Some(rid) = rid else {
        let mut all = vec![edited.clone()];
        let mut moves = Vec::new();
        for day in now.days {
            if patched.dropped.contains(&day.rid) {
                continue;
            }
            match patched.detached.iter().find(|(old, _)| *old == day.rid) {
                Some((old, text)) => {
                    let new = blocks_of(text).first().and_then(|b| recurrence_value(b));
                    moves.extend(new.filter(|n| n != old).map(|n| (old.clone(), n)));
                    all.push(text.clone());
                }
                None => all.push(day.text),
            }
        }
        return (all, moves);
    };
    let others = now.days.into_iter().filter(|d| d.rid != rid);
    let mut all: Vec<String> = now.series.into_iter().collect();
    all.extend(others.map(|d| d.text));
    all.push(edited.clone());
    (all, Vec::new())
}

/// Fails the write it stands before, when a rig test asked for that.
fn fault(_what: &str) -> Result<(), Error> {
    #[cfg(feature = "rig")]
    if crate::rig::fails_now() {
        return Err(Error(format!("{_what}: rig")));
    }
    Ok(())
}

/// EDS's flag for a write that fails when the server holds another version than the one it was made from.
const FAIL_ON_CONFLICT: u32 = 1;
/// The error of a write over something that is not the writer's own.
pub(crate) const CONFLICT: &str = "conflict";

/// The pauses before a refused write is tried again.
const AGAIN: [chrono::Duration; 2] = [
    chrono::Duration::milliseconds(500),
    chrono::Duration::milliseconds(1500),
];

/// True when the server refused a write for the version it was made from, or for another write going on.
fn is_refused(error: &Error) -> bool {
    error.0.ends_with(".Code409") || error.0.ends_with(".Code412")
}

/// What a row of writes may replace.
#[derive(Clone, Copy)]
pub(crate) enum Over<'a> {
    /// Whatever is there: an edit a person makes now.
    Any,
    /// Only what this says is the writer's own, looked at right before each write. The server is told which version
    /// that was, and refuses when it holds another by then.
    Own(&'a dyn Fn(&[String]) -> bool),
}

impl Over<'_> {
    /// EDS's flags for the next write over `now`, and the version it may replace. `mine` when `now` is known to be
    /// what the last write left.
    fn allow(self, now: &[String], mine: bool) -> Result<(u32, Option<String>), Error> {
        match self {
            Over::Any => Ok((0, None)),
            Over::Own(own) if !mine && !own(now) => Err(Error(CONFLICT.into())),
            // Without a version EDS would ask for a new object.
            Over::Own(_) => Ok(match etag(now) {
                Some(tag) => (FAIL_ON_CONFLICT, Some(tag)),
                None => (0, None),
            }),
        }
    }
}

pub(crate) fn create(cal: &Proxy<'_>, text: String, what: &str) -> Result<(), Error> {
    fault(what)?;
    let _: Vec<String> = cal
        .call("CreateObjects", &(vec![text], 0u32))
        .map_err(|e| step(what, e))?;
    Ok(())
}

/// Removes the whole event, whatever is there.
pub(crate) fn remove_uid(cal: &Proxy<'_>, uid: &str) -> Result<(), Error> {
    remove_flagged(cal, uid, 0)
}

/// Removes the whole event when what EDS holds of it is `own`, and the server the same version.
pub(crate) fn remove_own(
    cal: &Proxy<'_>,
    uid: &str,
    own: &dyn Fn(&[String]) -> bool,
) -> Result<(), Error> {
    let (flags, _) = Over::Own(own).allow(&stored_components(cal, uid)?.components, false)?;
    remove_flagged(cal, uid, flags)
}

fn remove_flagged(cal: &Proxy<'_>, uid: &str, flags: u32) -> Result<(), Error> {
    fault("remove")?;
    cal.call_method(
        "RemoveObjects",
        &(vec![(uid.to_string(), String::new())], "all", flags),
    )
    .map_err(|e| step("remove", e))?;
    Ok(())
}

/// Carries out one step on `now`, what EDS holds of the event `uid`, with what [`Over::allow`] said.
fn carry_out(
    cal: &Proxy<'_>,
    uid: &str,
    one: &Step,
    now: &[String],
    (flags, version): (u32, Option<String>),
) -> Result<(), Error> {
    let modify = |text: &str, kind: &str, what: &str| {
        fault(what)?;
        let text = version
            .as_deref()
            .map_or(text.to_string(), |v| with_etag(text, v));
        cal.call_method("ModifyObjects", &(vec![text], kind, flags))
            .map(drop)
            .map_err(|e| step(what, e))
    };
    match one {
        Step::Day(text) => {
            // A server can refuse a day with a lower SEQUENCE than the one it holds, also one it made by itself.
            let rid = day_ids(std::slice::from_ref(text)).pop();
            let held = parts(now);
            let zone = series_event(&held).map_or(Tz::UTC, |e| e.tz);
            let there = rid.and_then(|rid| held.day_at(&rid, zone).map(|d| sequence(&d.text)));
            modify(&at_least(text, there.unwrap_or(0)), "this", "changed-day")
        }
        Step::Remove(rid) => {
            fault("remove-moved")?;
            // Not "only-this": on a server's calendar EDS then takes the rule off the series, or
            // shuts out every day before this one.
            cal.call_method(
                "RemoveObjects",
                &(vec![(uid.to_string(), rid.as_str())], "this", flags),
            )
            .map(drop)
            .map_err(|e| step("remove-moved", e))
        }
        Step::Series(text) => {
            // Days written before it can have raised the number of the series as well.
            modify(&at_least(text, series_sequence(now)), "all", "modify")
        }
    }
}

/// Carries out `steps` on the event `uid`, up to the first that fails.
///
/// EDS makes each write from what it holds. A server that answers without an ETag has it read the event back at
/// once, and one whose reads are behind returns the event without the write: the next one waits until it shows.
/// The days that a server changes by itself with the series ([`crate::spread`]) are written once more at the end.
/// `trail` gets the states that the writes replace, and the version they leave.
pub(crate) fn run(
    cal: &Proxy<'_>,
    uid: &str,
    steps: Vec<Step>,
    over: Over<'_>,
    trail: &Trail,
) -> Result<(), Error> {
    let (mut mine, mut others) = (false, false);
    let mut now = stored_components(cal, uid)?.components;
    let mut steps = VecDeque::from(steps);
    let mut nth = 0;
    // A server that has left out one text for the whole time is not waited for with each of the next ones.
    let mut leaves_out = false;
    while let Some(one) = steps.pop_front() {
        let new = match &one {
            Step::Day(text) | Step::Series(text) => News::of(&now, text),
            Step::Remove(_) => News::Days,
        };
        let mut again = AGAIN.iter();
        nth += 1;
        while let Err(refused) = carry_out(cal, uid, &one, &now, over.allow(&now, mine)?) {
            let tried = AGAIN.len() - again.len() + 1;
            let numbers: Vec<_> = parts(&now).days.iter().map(|d| sequence(&d.text)).collect();
            note(&format!(
                "step {nth}, try {tried}: {refused}; held: SEQUENCE {} and {numbers:?}, version {}",
                series_sequence(&now),
                etag(&now).as_deref().unwrap_or("none"),
            ));
            let Some(wait) = again.next().filter(|_| is_refused(&refused)) else {
                return Err(refused);
            };
            pause(*wait);
            let there = fetch(cal, uid)?;
            // The server has another version of the very same event, perhaps with a higher SEQUENCE, or was busy.
            let same = match over {
                Over::Any => same_said_without_own(&there, &now),
                Over::Own(_) => same_said(&there, &now),
            };
            if !same {
                return Err(refused);
            }
            mine = true;
            trail.version.replace(etag(&there));
            now = there;
        }
        let last = steps.is_empty();
        let pauses = match leaves_out && new == News::Text {
            true => &[],
            false => new.pauses(last),
        };
        let (held, shown) = shown_after(cal, uid, (&now, &one), pauses, new, trail)?;
        if !shown {
            leaves_out = !last;
            if !last && trail.past.holds(&held) {
                // The next write would be made from it.
                return Err(Error(NOT_KEPT.into()));
            }
            trail.past.overwritten(&now);
            now = held;
            continue;
        }
        trail.past.replaced(&now, &held);
        let (as_sent, days) = without_spread(&now, &one, &held);
        let least = series_sequence(&held);
        steps.extend(days.iter().map(|d| Step::Day(at_least(d, least))));
        // Once someone else's change is in it, the event is no longer only what was written.
        // A version can cover two states within one second, so an equal one says nothing when the texts differ.
        let unchanged = same_version(&now, &held) && same_said(&now, &held);
        others |= !follows(&now, &one, &as_sent) && !unchanged;
        mine = !others;
        now = held;
        if mine {
            trail.version.replace(etag(&now));
        }
    }
    Ok(())
}

/// `held` without what a server changed in the days of `before` by itself when `step` was written, and those days as
/// they were.
fn without_spread(before: &[String], step: &Step, held: &[String]) -> (Vec<String>, Vec<String>) {
    let Step::Series(text) = step else {
        return (held.to_vec(), Vec::new());
    };
    let before = parts(before);
    let spread = Spread::between(before.series.as_deref().unwrap_or_default(), text);
    spread.taken_out(&before, held)
}

/// True when `now` is `before` with `step` carried out, and nothing else in it has changed. What a server adds to the
/// component it was sent does not count.
fn follows(before: &[String], step: &Step, now: &[String]) -> bool {
    let (before, now) = (parts(before), parts(now));
    let Some(tz) = series_event(&now).map(|e| e.tz) else {
        return false;
    };
    let rid = match step {
        Step::Day(text) => day_ids(std::slice::from_ref(text)).pop(),
        Step::Remove(rid) => Some(rid.clone()),
        Step::Series(_) => None,
    };
    // A server can keep the days a series skips as canceled ones.
    let written = match step {
        Step::Series(text) => parts(std::slice::from_ref(text)),
        _ => parts(&[]),
    };
    let skipped = [&before, &written].into_iter().filter_map(series_event);
    let mut skipped: Vec<_> = skipped.flat_map(|e| e.exdates).collect();
    let canceled = |d: &&Day| is_canceled(&d.text);
    skipped.extend(before.days.iter().filter(canceled).filter_map(|d| d.slot));
    let skips = |d: &&Day| canceled(d) && d.slot.is_some_and(|at| skipped.contains(&at));
    let others = |p: &Parts| -> Vec<String> {
        let touched = rid.as_deref().and_then(|r| p.day_at(r, tz));
        let days = p
            .days
            .iter()
            .filter(|d| touched.is_none_or(|t| t.rid != d.rid))
            .filter(|d| !skips(d));
        days.map(|d| d.text.clone()).collect()
    };
    let day = rid.as_deref().and_then(|r| now.day_at(r, tz));
    let series = [&before, &now].map(|p| p.series.clone().unwrap_or_default());
    let touched = match step {
        Step::Series(text) => {
            let with_skipped = |series: &str, p: &Parts| -> Vec<String> {
                let off = p.days.iter().filter(skips).map(|d| d.text.clone());
                std::iter::once(series.to_string()).chain(off).collect()
            };
            // Some servers leave extra dates out.
            [text.clone(), without_extras(text)].iter().any(|text| {
                is_as_written(
                    &with_skipped(text, &before),
                    &with_skipped(&series[1], &now),
                )
            })
        }
        Step::Day(text) => day.is_some_and(|d| says(text, &d.text)) && same_but_dates(&series),
        Step::Remove(_) => day.as_ref().is_none_or(canceled) && same_but_dates(&series),
    };
    touched && same_said_without_own(&others(&before), &others(&now))
}

/// True when a server stored the changed day `text` as `held`.
fn says(text: &str, held: &str) -> bool {
    same_dates(text, held) && same_names(text, held)
}

/// The pauses between looks at a server that does not show a write of several yet: the next one waits for it.
const LOOKS: [chrono::Duration; 8] = [
    chrono::Duration::milliseconds(200),
    chrono::Duration::milliseconds(200),
    chrono::Duration::milliseconds(200),
    chrono::Duration::milliseconds(400),
    chrono::Duration::milliseconds(500),
    chrono::Duration::seconds(1),
    chrono::Duration::seconds(2),
    chrono::Duration::seconds(3),
];

/// What a write says that the event did not say before.
#[derive(Clone, Copy, PartialEq)]
enum News {
    Nothing,
    /// Titles, notes, alerts, extra dates: a server may leave some of it out.
    Text,
    Days,
}

impl News {
    fn of(before: &[String], text: &str) -> News {
        let one = |c: &String| std::slice::from_ref(c).to_vec();
        let text = text.to_string();
        if before.iter().any(|c| same_said(&one(c), &one(&text))) {
            return News::Nothing;
        }
        match before.iter().any(|c| same_dates(c, &text)) {
            true => News::Text,
            false => News::Days,
        }
    }

    /// How long a server may go on without showing it. After the `last` write nothing is made from what it answers.
    fn pauses(self, last: bool) -> &'static [chrono::Duration] {
        match self {
            News::Nothing => &[],
            News::Text if last => &LOOKS[..4],
            News::Text | News::Days => &LOOKS,
        }
    }
}

/// True when two components are at the same time: their place in the series, start, length, rule and skipped dates. A
/// server can name a zone in its own way, so the same clock times will do. Extra dates do not count: they are there
/// for the time between two writes, and a server that leaves them out keeps the rest.
pub(crate) fn same_dates(a: &str, b: &str) -> bool {
    let dates = |component: &str, walls: bool| {
        let event = parse_events(component, Tz::UTC).into_iter().next();
        event.map(|e| {
            let at = |tz: Tz, t: NaiveDateTime| if walls { t.and_utc() } else { to_utc(tz, t) };
            let mut skipped: Vec<_> = e.exdates.iter().map(|t| at(e.tz, *t)).collect();
            skipped.sort_unstable();
            let place = e
                .recurrence_id
                .map(|t| at(e.recurrence_tz.unwrap_or(e.tz), t));
            let rule = e.rrule.clone();
            (
                at(e.tz, e.start),
                e.duration,
                e.all_day,
                rule,
                place,
                skipped,
            )
        })
    };
    [false, true]
        .iter()
        .any(|walls| dates(a, *walls) == dates(b, *walls))
}

/// What EDS holds after the write `one` with `news`, and whether that shows the write. It does once it is neither
/// `before` nor a state that was replaced earlier; a server that is behind is asked for a while. Fails with `not-kept`
/// when it goes on answering without the write's days.
fn shown_after(
    cal: &Proxy<'_>,
    uid: &str,
    (before, one): (&[String], &Step),
    pauses: &[chrono::Duration],
    news: News,
    trail: &Trail,
) -> Result<(Vec<String>, bool), Error> {
    // The same change made again after its Undo can leave a state that there was before, also in the same version.
    let shows = |now: &[String]| follows(before, one, &without_spread(before, one, now).0);
    let same = |now: &[String]| {
        news != News::Nothing && (same_said(now, before) || (trail.past.holds(now) && !shows(now)))
    };
    let mut now = stored_components(cal, uid)?.components;
    for wait in pauses {
        if !same(&now) {
            return Ok((now, true));
        }
        pause(*wait);
        now = fetch(cal, uid)?;
    }
    match !same(&now) {
        false if news == News::Days => Err(Error(NOT_KEPT.into())),
        shown => Ok((now, shown)),
    }
}

fn series_sequence(components: &[String]) -> u32 {
    parts(components).series.as_deref().map_or(0, sequence)
}

#[cfg(test)]
mod tests;
