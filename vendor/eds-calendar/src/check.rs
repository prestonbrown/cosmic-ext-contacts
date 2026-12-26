//! Whether a change is on the server, and whose what is there instead is.
//!
//! A server can answer a write and still leave out a changed day whose place its series does not have. So after
//! the last write of a change with changed days the event is read back, and again after a pause while it differs,
//! since a server's reads can be behind its writes. An event without changed days is read back only when EDS, which reads
//! it itself after a write without an ETag, does not hold the change: an ETag says that the server stored what it was
//! sent.
//!
//! A server that is behind shows the event as it was before the change, or as an earlier change from here found it
//! ([`crate::past`]). What it goes on showing so was not kept: the change fails with `not-kept`, also one of a text
//! alone. When the change is there but for some fields ([`crate::kept`]), it stays and fails with `partly-kept`.
//!
//! Nothing is ever written over what someone else wrote. The server's version tells whose work something is: what
//! differs in the end is taken back only in the version the change's last write got. Texts tell it only where no
//! version is known, or the last write was not answered. Changed days that are missing from another version may have
//! been put back to the series by someone: they stay away, and the change fails with `days-missing` and what
//! [`Client::restore_event_saving`] needs to add them. Anything else fails with `changed-there`.

use std::time::Duration;

use zbus::blocking::Proxy;

use crate::client::{Client, Error, stored_components};
use crate::held::{
    PAUSES, as_many_days, etag, fetch, fetch_after, is_as_written, left_out, ours, pause,
    same_days, same_said, same_said_without_own, same_version,
};
use crate::kept::{lost_fields, partly_kept};
use crate::past::{Past, Trail};
use crate::series::{Failed, Saved, add_event};
use crate::source::Source;
use crate::spread::{lost_own, without_echoes};
use crate::steps::{self, CONFLICT, Move, NOT_KEPT, Over, parts, remove_own, run};
use crate::write;

/// The error of a change that found something on the server which nobody here wrote, and left it there.
pub(crate) const CHANGED_THERE: &str = "changed-there";
/// The error of a change that is on the server but for some changed days, which nobody can tell why.
pub(crate) const DAYS_MISSING: &str = "days-missing";

/// How the last write of a change ended, as far as that says what the server holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Last {
    /// It was carried out, or refused.
    #[default]
    Answered,
    /// It failed, and may have been carried out before that.
    Failed,
    /// It was not answered in time, and may still be carried out.
    Unanswered,
}

impl Last {
    pub(crate) fn of(error: &Error) -> Last {
        if error.0.ends_with(": io") {
            Last::Unanswered
        } else if error.0 == CONFLICT || error.0.contains(".Code4") {
            Last::Answered
        } else {
            Last::Failed
        }
    }
}

/// What a change writes besides what was there, for taking it back from any point in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unfinished {
    /// RECURRENCE-IDs the event did not have before.
    pub made: Vec<String>,
    /// The changed days that go back to another RECURRENCE-ID: the one they were moved to and their own.
    pub moves: Vec<Move>,
    /// The series the change adds: its UID and its components.
    pub added: Option<(String, Vec<String>)>,
    /// What the change was to leave under the event's UID; empty when it was to leave nothing.
    pub plan: Vec<String>,
    /// The server's versions of the event and of the added series after the last write that was the change's own.
    pub versions: [Option<String>; 2],
    pub last: Last,
    /// Some of it has been written, or taken back, so the event may be half way.
    pub begun: bool,
}

/// Changed days that an event lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub uid: String,
    pub days: Vec<String>,
}

/// Who wrote what a calendar holds of an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Whose {
    /// It is as it was before the change.
    Saved,
    /// The change: all it was to leave, a state on the way there, or that with days left out.
    Own,
    /// Someone else, or nobody can tell.
    Other,
}

/// True when every component of `some` is one of `all`.
fn part_of(some: &[String], all: &[String]) -> bool {
    write::component_texts(&some.join("\r\n"))
        .iter()
        .all(|(_, t)| {
            let one = std::slice::from_ref(t);
            all.iter().any(|a| same_said(one, std::slice::from_ref(a)))
        })
}

pub(crate) fn reversed(moves: &[Move]) -> Vec<Move> {
    moves.iter().map(|(a, b)| (b.clone(), a.clone())).collect()
}

fn has_days(components: &[String]) -> bool {
    !steps::day_ids(components).is_empty()
}

impl Unfinished {
    pub(crate) fn whose(&self, saved: &[String], now: &[String]) -> Whose {
        if same_version(now, saved) || same_said(now, saved) {
            return Whose::Saved;
        }
        let own = match now.is_empty() {
            true => self.plan.is_empty(),
            false => self
                .by_version(0, now)
                .unwrap_or_else(|| self.wrote(saved, now)),
        };
        if own { Whose::Own } else { Whose::Other }
    }

    /// Whether `now` is the version the change's last write got of the event (0) or of the added series (1). None
    /// when versions cannot tell: none is known, or one more write may have been carried out.
    fn by_version(&self, which: usize, now: &[String]) -> Option<bool> {
        let (version, own) = (etag(now)?, self.versions[which].as_ref()?);
        match self.last {
            Last::Answered => Some(version == *own),
            _ => (version == *own).then_some(true),
        }
    }

    /// True when the texts `now` are ones the change writes. An event that is made anew gets its days one by one.
    fn wrote(&self, saved: &[String], now: &[String]) -> bool {
        match self.plan.is_empty() {
            true => ours(now, saved, saved, &[], true),
            false => ours(now, saved, &self.plan, &reversed(&self.moves), false),
        }
    }

    /// True when `now`, which is stored under the UID of the series the change adds, is the change's own.
    pub(crate) fn added_own(&self, now: &[String]) -> bool {
        now.is_empty()
            || self.by_version(1, now).unwrap_or_else(|| {
                let added = self.added.as_ref();
                added.is_some_and(|(_, all)| part_of(now, all))
            })
    }

    /// The changed days that `now` and `added` lack of what the change was to leave, by UID, when they are all that
    /// differs.
    fn missing(&self, saved: &Saved, now: &[String], added: &[String]) -> Vec<Missing> {
        let event = saved.uid().map(|uid| (uid, self.plan.clone()));
        let mut all = Vec::new();
        for ((uid, plan), held) in event
            .into_iter()
            .chain(self.added.clone())
            .zip([now, added])
        {
            match left_out(&plan, held) {
                Some(days) if days.is_empty() => {}
                Some(days) => all.push(Missing { uid, days }),
                None => return Vec::new(),
            }
        }
        all
    }

    /// Notes the version the change's last write left, when it is known.
    pub(crate) fn wrote_version(&mut self, trail: &Trail) {
        self.versions[0] = trail.version.take().or(self.versions[0].take());
    }

    /// Notes the versions of what EDS holds after a write where none is known yet, as far as that is the change's
    /// own.
    pub(crate) fn learn(&mut self, saved: &[String], now: &[String], added: &[String]) {
        // What there was before the change is in no version of its own.
        if self.versions[0].is_none() && !same_said(now, saved) && self.wrote(saved, now) {
            self.versions[0] = etag(now);
        }
        if self.versions[1].is_none() && self.added_own(added) {
            self.versions[1] = etag(added);
        }
    }

    /// True when `now` and `added` are what the change was to leave, as far as a server stores it that way.
    pub(crate) fn is_written(&self, now: &[String], added: &[String]) -> bool {
        let series = self.added.as_ref();
        is_as_written(&self.plan, now) && series.is_none_or(|(_, all)| is_as_written(all, added))
    }

    /// True when the event is a half-way state of the change by all its texts, though its version is one that no write
    /// of ours is known to have got. Restore may then go on from that version.
    pub(crate) fn resume(&mut self, saved: &[String], now: &[String], added: &[String]) -> bool {
        let half = self.begun
            && !self.plan.is_empty()
            && !now.is_empty()
            && self.added_own(added)
            && self.wrote(saved, now)
            && !is_as_written(&self.plan, now)
            && !is_as_written(saved, now);
        if half {
            self.versions[0] = etag(now);
            self.last = Last::Answered;
        }
        half
    }

    /// True when the change is to leave changed days.
    fn has_days(&self) -> bool {
        has_days(&self.plan) || self.added.as_ref().is_some_and(|(_, a)| has_days(a))
    }

    /// True when `now` is a state on the way from `saved` to what the change was to leave.
    fn is_begun(&self, saved: &[String], now: &[String]) -> bool {
        !same_said_without_own(now, saved) && self.wrote(saved, now)
    }

    /// The fields the change set that `now` and `added` lack.
    fn lost_fields(&self, saved: &[String], now: &[String], added: &[String]) -> Vec<&'static str> {
        let mut all = lost_fields(saved, &self.plan, &self.moves, now);
        if let Some((_, plan)) = &self.added {
            let more = lost_fields(&[], plan, &[], added);
            all.extend(
                more.into_iter()
                    .filter(|f| !all.contains(f))
                    .collect::<Vec<_>>(),
            );
        }
        all
    }

    fn added_uid(&self) -> Option<&str> {
        self.added.as_ref().map(|(uid, _)| uid.as_str())
    }
}

/// What a calendar holds of an event, and of the series that a change of it added.
type Held = (Vec<String>, Vec<String>);

/// A change that was written and answered, and is still to be found on the server.
#[derive(Debug, Clone)]
pub struct Check {
    source: Source,
    saved: Saved,
    left: Unfinished,
    /// RECURRENCE-IDs the change takes away.
    gone: Vec<String>,
    looks: usize,
    /// Somebody waits for the end.
    pub(crate) hurried: bool,
    /// What earlier changes replaced.
    past: Past,
    /// The version of the event right after the last write, when that showed the write.
    first: Option<String>,
    /// The versions of the event and of the added series that hold the whole change.
    whole: [Option<String>; 2],
    /// What the first look showed. It is made by the write itself: once EDS has fetched the calendar's list again, it
    /// takes the version it knows to be what it sent, and does not ask for the event.
    seen: Option<Held>,
}

/// What a look at the server showed.
#[derive(Debug)]
pub enum Look {
    /// The change is there.
    Kept,
    /// It is not there yet: look again after this long.
    Again(Duration),
    /// It is not there as it was written, but nobody took it back: someone else has changed the event.
    Changed(Failed),
    /// It is not there. What was left of it has been taken back, as far as that worked.
    Lost(Failed),
}

impl Check {
    /// None when the change is known to be there, or there is no server: `now` and `added` are what EDS holds after the
    /// last write. `look` asks the server, for a change with changed days; when that does not answer, nobody can tell,
    /// and the answers to the writes count.
    pub(crate) fn of(
        source: &Source,
        saved: &Saved,
        left: &Unfinished,
        gone: Vec<String>,
        past: Past,
        (now, added): (&[String], &[String]),
        look: impl FnOnce() -> Option<Held>,
    ) -> Option<Check> {
        let days = left.has_days();
        let behind = is_behind(&past, &saved.components, &left.plan, now);
        let seen = match etag(now) {
            None => None,
            Some(_) if days => look(),
            Some(_) => {
                let lost = left.lost_fields(&saved.components, now, added);
                (behind || !lost.is_empty()).then(|| (now.to_vec(), added.to_vec()))
            }
        }?;
        Some(Check {
            past,
            first: etag(now).filter(|_| !behind),
            source: source.clone(),
            saved: saved.clone(),
            left: left.clone(),
            gone,
            looks: 0,
            hurried: false,
            whole: match left.is_written(now, added) {
                true => [etag(now), etag(added)],
                false => [None, None],
            },
            seen: Some(seen),
        })
    }

    /// True when the change wrote the event `uid` of the calendar `source`.
    pub fn is_of(&self, source: &str, uid: &str) -> bool {
        self.source.uid == source
            && (self.saved.uid().as_deref() == Some(uid) || self.left.added_uid() == Some(uid))
    }

    pub fn source(&self) -> &str {
        &self.source.uid
    }

    pub(crate) fn calendar(&self) -> &Source {
        &self.source
    }

    /// What the calendar is to hold under each UID, for showing it while EDS has only what the server still answers.
    pub fn planned(&self) -> Vec<(String, Vec<String>)> {
        let event = self.saved.uid().map(|uid| (uid, self.left.plan.clone()));
        event.into_iter().chain(self.left.added.clone()).collect()
    }

    /// True when the server holds the days of the change.
    fn kept(&self, now: &[String], added: &[String]) -> bool {
        let one = |plan: &[String], held: &[String], gone: &[String], version: &Option<String>| {
            // A server that writes times in its own way has not changed them.
            let own = version.is_some() && etag(held) == *version;
            same_days(plan, held, gone) || (own && as_many_days(plan, held))
        };
        let last = &self.left.versions[0];
        let version = if self.whole[0].is_some() {
            &self.whole[0]
        } else {
            last
        };
        one(&self.left.plan, now, &self.gone, version)
            && self
                .left
                .added
                .as_ref()
                .is_none_or(|(_, all)| one(all, added, &[], &self.whole[1]))
    }

    /// True when what is there cannot be an earlier state from a server that is behind: it is another version than the
    /// change left, says something the change never wrote, and does not just lack changed days.
    fn elsewhere(&self, now: &[String], added: &[String]) -> bool {
        let (left, saved) = (&self.left, &self.saved);
        left.by_version(0, now) == Some(false)
            && left.whose(&saved.components, now) == Whose::Other
            && !left.wrote(&saved.components, now)
            && left.missing(saved, now, added).is_empty()
    }

    /// True when `now` is what a change from here replaced, this one or an earlier one.
    fn is_behind(&self, now: &[String]) -> bool {
        is_behind(&self.past, &self.saved.components, &self.left.plan, now)
    }

    /// The fields of the change that the server left out. None when someone may have written after it.
    fn lost_fields(&self, now: &[String], added: &[String]) -> Vec<&'static str> {
        match self.first.is_none() || etag(now) == self.first {
            true => self.left.lost_fields(&self.saved.components, now, added),
            false => Vec::new(),
        }
    }

    /// True when nobody wrote after the change, so another look shows nothing new.
    fn final_state(&self, now: &[String], added: &[String]) -> bool {
        let own =
            |held: &[String], version: &Option<String>| version.is_some() && etag(held) == *version;
        own(now, &self.whole[0]) && (self.left.added.is_none() || own(added, &self.whole[1]))
    }
}

impl Client {
    /// Looks whether a change is on the server. A change that is not, after the last look, is taken back when what
    /// is there is the change's own work, and else left alone.
    pub fn look(&self, check: &mut Check) -> Look {
        let looked = self.look_at(check);
        if matches!(looked, Look::Again(_)) {
            check.looks += 1;
        }
        looked
    }

    /// The same for a look before the next one is due, since somebody waits for the end. It takes nothing from the
    /// time a server has, and ends at once when someone else has clearly written after the change.
    pub(crate) fn look_early(&self, check: &mut Check) -> Look {
        check.hurried = true;
        self.look_at(check)
    }

    fn look_at(&self, check: &mut Check) -> Look {
        let seen = match check.seen.take() {
            Some(seen) => Ok(seen),
            None => self.with_calendar(&check.source, |cal| {
                on_server(cal, &check.saved, &check.left)
            }),
        };
        let Ok((now, added)) = seen else {
            // The writes were answered; there is nothing to hold against them.
            return Look::Kept;
        };
        let behind = check.is_behind(&now);
        if behind && let Some(wait) = PAUSES.get(check.looks) {
            return Look::Again(wait.to_std().unwrap_or_default());
        }
        // It will not become another one any more.
        check.past.wanted(&now);
        // From before the change, not a state on the way there.
        let before = behind && !check.left.is_begun(&check.saved.components, &now);
        // Without changed days there is nothing to take back: a time that someone else set is theirs.
        if !before && (!check.left.has_days() || check.kept(&now, &added)) {
            return match partly_kept(&check.lost_fields(&now, &added)) {
                None => Look::Kept,
                Some(error) => Look::Changed(error.into()),
            };
        }
        let clear =
            check.final_state(&now, &added) || check.hurried && check.elsewhere(&now, &added);
        if !clear && let Some(wait) = PAUSES.get(check.looks) {
            return Look::Again(wait.to_std().unwrap_or_default());
        }
        let not_kept = || Error(NOT_KEPT.into());
        let whose = check.left.whose(&check.saved.components, &now);
        // There is nothing of the change to take back.
        if (before || whose == Whose::Saved) && added.is_empty() {
            return Look::Lost(not_kept().into());
        }
        if whose == Whose::Other || !check.left.added_own(&added) {
            let _ = self.refresh(&check.source);
            let missing = check.left.missing(&check.saved, &now, &added);
            if missing.is_empty() {
                return Look::Changed(Error(CHANGED_THERE.into()).into());
            }
            return Look::Changed(Failed {
                error: Error(DAYS_MISSING.into()),
                kept: Some(Box::new(Saved {
                    missing,
                    ..check.saved.clone()
                })),
            });
        }
        Look::Lost(
            match self.back_to(&check.source, check.saved.clone(), check.left.clone()) {
                Ok(()) => not_kept().into(),
                Err(f) if f.error.0 == CHANGED_THERE => f,
                Err(f) => Failed {
                    error: not_kept(),
                    kept: f.kept,
                },
            },
        )
    }

    /// Looks until it is clear.
    pub(crate) fn wait_for(&self, check: Option<Check>) -> Result<(), Failed> {
        let Some(mut check) = check else {
            return Ok(());
        };
        loop {
            match self.look(&mut check) {
                Look::Kept => return Ok(()),
                Look::Again(wait) => std::thread::sleep(wait),
                Look::Changed(failed) | Look::Lost(failed) => return Err(failed),
            }
        }
    }
}

/// What the server holds under the UID of `saved`, and under that of the series a change of it added.
pub(crate) fn on_server(cal: &Proxy<'_>, saved: &Saved, left: &Unfinished) -> Result<Held, Error> {
    let uid = saved.uid().ok_or_else(|| Error("no-component".into()))?;
    let added = left.added_uid().map_or(Ok(Vec::new()), |a| fetch(cal, a))?;
    Ok((fetch(cal, &uid)?, added))
}

/// What EDS holds under the UID of `saved` and of the added series, for [`Unfinished::learn`].
pub(crate) fn cached(cal: &Proxy<'_>, uid: &str, left: &Unfinished) -> Result<Held, Error> {
    let read = |uid: &str| stored_components(cal, uid).map(|s| s.components);
    let added = left.added_uid().map_or(Ok(Vec::new()), read)?;
    Ok((read(uid)?, added))
}

/// Makes the calendar hold `saved` again, when what it holds is the change's own work. Fails with `changed-there`,
/// and writes nothing, when it is not.
pub(crate) fn put_back(
    cal: &Proxy<'_>,
    saved: &Saved,
    left: &mut Unfinished,
    past: &Past,
) -> Result<(), Error> {
    let uid = saved.uid().ok_or_else(|| Error("no-component".into()))?;
    let trail = Trail {
        past: past.clone(),
        ..Default::default()
    };
    let done = put_back_event(cal, &uid, saved, left, &trail);
    left.begun |= trail.version.borrow().is_some();
    left.wrote_version(&trail);
    if let Err(e) = &done
        && e.0 != CHANGED_THERE
    {
        left.last = Last::of(e);
    }
    if let Ok((now, added)) = cached(cal, &uid, left) {
        left.learn(&saved.components, &now, &added);
    }
    done
}

fn put_back_event(
    cal: &Proxy<'_>,
    uid: &str,
    saved: &Saved,
    left: &mut Unfinished,
    trail: &Trail,
) -> Result<(), Error> {
    let old = &saved.components;
    let mut now = fetch_after(cal, uid, old, &trail.past)?;
    for wait in PAUSES {
        // A server that is behind answers with what an earlier write left.
        if left.whose(old, &now) != Whose::Other || !left.wrote(old, &now) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    let added = left.added_uid().map_or(Ok(Vec::new()), |a| fetch(cal, a))?;
    let whose = left.whose(old, &now);
    if whose == Whose::Other || !left.added_own(&added) {
        return Err(Error(CHANGED_THERE.into()));
    }
    trail.past.wanted(old);
    if whose == Whose::Own {
        if left.last == Last::Failed {
            // What there is to find of the write that failed is here.
            left.last = Last::Answered;
            left.versions[0] = etag(&now).or(left.versions[0].take());
        }
        let left = &*left;
        let own = |held: &[String]| left.whose(old, held) != Whose::Other;
        match now.is_empty() {
            true => add_event(cal, uid, old, Over::Own(&own), trail)?,
            false => run(
                cal,
                uid,
                steps::steps(&now, old, &left.moves),
                Over::Own(&own),
                trail,
            )?,
        }
        texts_back(cal, uid, (&now, old), &left.moves, &trail.past)?;
        if has_days(old) {
            all_back(cal, uid, old, &left.made)?;
        }
    }
    match left.added_uid() {
        Some(series) if !added.is_empty() => remove_own(cal, series, &|held| left.added_own(held)),
        _ => Ok(()),
    }
}

/// True when `now` is the event from before a change to `plan`: `saved`, or what an earlier change replaced. A server
/// that brings a removed day back as the series has it is not behind.
fn is_behind(past: &Past, saved: &[String], plan: &[String], now: &[String]) -> bool {
    etag(now).is_some()
        && (same_said_without_own(now, saved) || past.holds(now))
        && !same_said_without_own(&without_echoes(&parts(plan), now), plan)
}

/// Fails with `incomplete` when a server goes on showing what there was before `wanted` was written over `before`, and
/// with `partly-kept` when it leaves out some of its fields.
fn texts_back(
    cal: &Proxy<'_>,
    uid: &str,
    (before, wanted): (&[String], &[String]),
    moves: &[Move],
    past: &Past,
) -> Result<(), Error> {
    let mut now = stored_components(cal, uid)?.components;
    for wait in PAUSES {
        if !is_behind(past, before, wanted, &now) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    if etag(&now).is_none() {
        return Ok(());
    }
    if is_behind(past, before, wanted, &now) {
        return Err(Error("incomplete".into()));
    }
    let lost = lost_fields(before, wanted, &reversed(moves), &now);
    partly_kept(&lost).map_or(Ok(()), Err)
}

/// Fails with `incomplete` when the event does not have the days of `wanted`, or has one of `gone`.
fn all_back(cal: &Proxy<'_>, uid: &str, wanted: &[String], gone: &[String]) -> Result<(), Error> {
    let written = stored_components(cal, uid)?.components;
    // In the version the last write got no day has changed, however the server writes it: one can only be missing.
    let there = |now: &[String]| {
        !lost_own(wanted, now)
            && (same_days(wanted, now, gone)
                || (same_version(now, &written) && as_many_days(wanted, now)))
    };
    let mut now = match etag(&written) {
        Some(_) => fetch(cal, uid)?,
        None => written.clone(),
    };
    for wait in PAUSES {
        // The version the last write got, or a local calendar: it will not change.
        if there(&now) || etag(&now) == etag(&written) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    match there(&now) {
        true => Ok(()),
        false => Err(Error("incomplete".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Daily from 8 March at `hour`, with the changed days `days`, as the version `tag`.
    fn event(hour: u32, days: &[u32], tag: &str) -> Vec<String> {
        let mark = format!("X-EVOLUTION-CALDAV-ETAG:{tag}\r\nEND:VEVENT\r\n");
        let mark = if tag.is_empty() {
            "END:VEVENT\r\n"
        } else {
            &mark
        };
        let series = format!(
            "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Gym\r\nDTSTART:20270308T{hour:02}0000Z\r\nRRULE:FREQ=DAILY;COUNT=9\r\n{mark}"
        );
        let day = |d: &u32| {
            format!(
                "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Own\r\nRECURRENCE-ID:202703{d:02}T{hour:02}0000Z\r\n\
DTSTART:202703{d:02}T150000Z\r\n{mark}"
            )
        };
        std::iter::once(series)
            .chain(days.iter().map(day))
            .collect()
    }

    fn left(version: Option<&str>, last: Last) -> Unfinished {
        Unfinished {
            plan: event(10, &[11, 12], ""),
            moves: [11, 12]
                .map(|d| (format!("202703{d}T100000Z"), format!("202703{d}T090000Z")))
                .to_vec(),
            versions: [version.map(str::to_string), None],
            last,
            ..Default::default()
        }
    }

    #[test]
    fn the_version_tells_whose_a_state_is_and_the_texts_only_without_one() {
        let saved = event(9, &[11, 12], "1");
        let whose = |left: &Unfinished, now: &[String]| left.whose(&saved, now);
        let (all, one) = (event(10, &[11, 12], "3"), event(10, &[11], "3"));
        for (version, last, whole, short) in [
            (Some("3"), Last::Answered, Whose::Own, Whose::Own),
            (Some("2"), Last::Answered, Whose::Other, Whose::Other),
            (Some("2"), Last::Failed, Whose::Own, Whose::Other),
            (Some("2"), Last::Unanswered, Whose::Own, Whose::Other),
            (None, Last::Answered, Whose::Own, Whose::Other),
        ] {
            let left = left(version, last);
            assert_eq!(whose(&left, &all), whole, "{version:?} {last:?}, all days");
            assert_eq!(
                whose(&left, &one),
                short,
                "{version:?} {last:?}, one missing"
            );
        }
        // It is as it was, whatever version that is.
        let as_it_was = event(9, &[11, 12], "4");
        assert_eq!(
            whose(&left(Some("2"), Last::Answered), &as_it_was),
            Whose::Saved
        );
    }

    #[test]
    fn a_refused_write_was_not_carried_out_and_others_may_have_been() {
        let of = |code: &str| Last::of(&Error(format!("modify: {code}")));
        let quark = "org.gtk.GDBus.UnmappedGError.Quark._e_2dsoup_2dsession_2derror_2dquark";
        assert_eq!(of(&format!("{quark}.Code412")), Last::Answered);
        assert_eq!(of(&format!("{quark}.Code503")), Last::Failed);
        assert_eq!(of("io"), Last::Unanswered);
    }
}
