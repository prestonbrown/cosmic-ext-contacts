//! What a server makes of the changed days of a series by itself, when the series is written.
//!
//! Google Calendar does this. A series with another start puts every changed day back to the time of its place, and
//! leaves the end; another length gives each one that length; another title, place or notes can go over a day's own. A
//! changed day that was taken away comes back, saying what the series says, once the series has its place again. None
//! of it is someone else's change: the days are written once more, and a day that says what its series does is none.

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;

use crate::held::{OWN_LINES, has_own, has_place, is_canceled, lines_but, series_event, text_of};
use crate::ical::{Event, parse_events, to_utc};
use crate::steps::{Day, Parts, parts};

/// The texts a server copies from a series to its changed days.
const TEXTS: [&str; 3] = ["SUMMARY", "LOCATION", "DESCRIPTION"];

/// What a write of a series changes in it that a server can carry over to the changed days.
pub(crate) struct Spread {
    start: bool,
    length: bool,
    texts: Vec<&'static str>,
    /// The places that the one state skips and the other does not.
    opened: Vec<NaiveDateTime>,
}

/// When a changed day would be if its series had it.
fn place(day: &Event) -> Option<DateTime<Utc>> {
    let at = day.recurrence_id?;
    Some(match day.all_day {
        true => at.and_utc(),
        false => to_utc(day.recurrence_tz.unwrap_or(day.tz), at),
    })
}

fn start(day: &Event) -> DateTime<Utc> {
    match day.all_day {
        true => day.start.and_utc(),
        false => day.start_utc(),
    }
}

/// True when the changed day is one its series has, and says nothing that the series does not.
pub(crate) fn echoes(day: &Day, series: &Event) -> bool {
    let event = parse_events(&day.text, series.tz).into_iter().next();
    event.is_some_and(|e| {
        day.slot.is_some_and(|at| has_place(series, at))
            && e.all_day == series.all_day
            && place(&e) == Some(start(&e))
            && e.duration == series.duration
            && !has_own(&e, series)
    })
}

/// Drops the changed days that only say what their series does, but for those that `known` has too.
fn drop_echoes(known: &Parts, held: &mut Parts) {
    let Some(series) = series_event(held) else {
        return;
    };
    held.days
        .retain(|d| known.day_at(&d.rid, series.tz).is_some() || !echoes(d, &series));
}

/// [`drop_echoes`] for components.
pub(crate) fn without_echoes(wanted: &Parts, held: &[String]) -> Vec<String> {
    let mut held = parts(held);
    drop_echoes(wanted, &mut held);
    texts(held)
}

/// True when a changed day of `wanted` that says something of its own only says what the series does in `held`.
pub(crate) fn lost_own(wanted: &[String], held: &[String]) -> bool {
    let (wanted, held) = (parts(wanted), parts(held));
    let (Some(ours), Some(theirs)) = (series_event(&wanted), series_event(&held)) else {
        return false;
    };
    let own = wanted
        .days
        .iter()
        .filter(|d| !is_canceled(&d.text) && !echoes(d, &ours));
    let mut there = own.filter_map(|d| held.day_at(&d.rid, theirs.tz));
    there.any(|d| echoes(d, &theirs))
}

/// The changed days that say something of their own, among `components`.
pub(crate) fn own_days(components: &[String]) -> Vec<Day> {
    let mut all = parts(components);
    drop_echoes(&parts(&[]), &mut all);
    all.days
}

fn texts(all: Parts) -> Vec<String> {
    let days = all.days.into_iter().map(|d| d.text);
    all.series.into_iter().chain(days).collect()
}

impl Spread {
    /// What differs between two states of a series.
    pub(crate) fn between(a: &str, b: &str) -> Spread {
        let read = |t: &str| parse_events(t, Tz::UTC).into_iter().next();
        let (start, length) = read(a).zip(read(b)).map_or((false, false), |(a, b)| {
            (
                start(&a) != start(&b) || a.all_day != b.all_day,
                a.duration != b.duration,
            )
        });
        let differs = |name: &&str| text_of(a, name) != text_of(b, name);
        let skips = |t: &str| read(t).map_or(Vec::new(), |e| e.exdates);
        let (one, other) = (skips(a), skips(b));
        let opened = one.iter().filter(|t| !other.contains(t));
        let opened = opened.chain(other.iter().filter(|t| !one.contains(t)));
        Spread {
            opened: opened.copied().collect(),
            start,
            length,
            texts: TEXTS.into_iter().filter(differs).collect(),
        }
    }

    /// True when `held` is the changed day `day` with nothing but what a server takes over from its series.
    fn made(&self, day: &str, held: &str, series: &str) -> bool {
        let read = |t: &str| parse_events(t, Tz::UTC).into_iter().next();
        let (Some(was), Some(is), Some(whole)) = (read(day), read(held), read(series)) else {
            return false;
        };
        let end = |e: &Event| start(e) + e.duration;
        let back = (self.start || self.length) && place(&is) == Some(start(&is));
        let given = self.length && is.duration == whole.duration;
        // An end before the new start cannot stay.
        let over = is.duration <= Duration::zero() || end(&was) <= start(&is);
        let times = is.all_day == was.all_day
            && ((start(&is) == start(&was) && (is.duration == was.duration || given))
                || (back && (end(&is) == end(&was) || given || over)));
        let texts = TEXTS.iter().all(|name| {
            let now = text_of(held, name);
            now == text_of(day, name) || (self.texts.contains(name) && now == text_of(series, name))
        });
        let but = [
            &TEXTS[..],
            &["DTSTART", "DTEND", "DURATION", "SEQUENCE", OWN_LINES],
        ]
        .concat();
        times && texts && lines_but(day, &but) == lines_but(held, &but)
    }

    /// Gives the days in `held` that a server changed by itself the texts they have in `days`, and returns those.
    pub(crate) fn give_back(&self, days: &Parts, held: &mut Parts) -> Vec<String> {
        let (Some(series), Some(event)) = (held.series.clone(), series_event(held)) else {
            return Vec::new();
        };
        let mut changed = Vec::new();
        for day in &mut held.days {
            let Some(was) = days.day_at(&day.rid, event.tz) else {
                continue;
            };
            let brought_back =
                day.slot.is_some_and(|at| self.opened.contains(&at)) && echoes(day, &event);
            if !says_the_same(&was.text, &day.text)
                && (brought_back || self.made(&was.text, &day.text, &series))
            {
                day.text.clone_from(&was.text);
                changed.push(was.text.clone());
            }
        }
        changed
    }

    /// `held` as it would be without the server's own changes, when `days` are the changed days there were; and those
    /// of them that it changed.
    pub(crate) fn taken_out(&self, days: &Parts, held: &[String]) -> (Vec<String>, Vec<String>) {
        let mut held = parts(held);
        drop_echoes(days, &mut held);
        let changed = self.give_back(days, &mut held);
        (texts(held), changed)
    }
}

/// True when two changed days have the same times and texts.
fn says_the_same(a: &str, b: &str) -> bool {
    let times = |t: &str| {
        let event = parse_events(t, Tz::UTC).into_iter().next();
        event.map(|e| (start(&e), e.duration))
    };
    times(a) == times(b) && TEXTS.iter().all(|n| text_of(a, n) == text_of(b, n))
}

#[cfg(test)]
mod tests;
