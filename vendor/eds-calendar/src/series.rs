//! Changing, removing and restoring events, series among them.
//!
//! A change of a series is several writes ([`crate::steps`]). When one fails, the event is put back as it was,
//! on a calendar opened anew and more than once; when that fails too, the caller gets what was stored, to
//! offer it to the person ([`Failed::kept`]). [`crate::check`] looks whether the server kept the change, and sees to
//! it that nothing is put back over what someone else wrote.

use std::time::{Duration, Instant};

use chrono::Utc;
use zbus::blocking::Proxy;

use crate::check::{
    CHANGED_THERE, Check, Last, Missing, Unfinished, cached, on_server, put_back, reversed,
};
use crate::client::{Client, Error, stored_components};
use crate::held::{PAUSES, etag, fetch, pause, shows};
use crate::ical::{Event, parse_events};
use crate::kept::PARTLY_KEPT;
use crate::past::{Trail, current};
use crate::source::Source;
use crate::split;
use crate::steps::{self, Move, Over, Step, create, day_ids, remove_uid, run};
use crate::write::{self, Draft, Edit, Scope};

/// The waits before each try to put an event back.
const TRIES: [Duration; 4] = [
    Duration::ZERO,
    Duration::from_millis(300),
    Duration::from_secs(1),
    Duration::from_secs(2),
];
/// No try starts later than this after the first.
const TRY_FOR: Duration = Duration::from_secs(10);

/// What an event is stored as, to put it back later.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    /// The texts EDS returned for the UID.
    pub components: Vec<String>,
    /// How it was removed, when it was: set by [`Client::remove_event_saving`].
    pub removed: Option<Removed>,
    /// What it was changed to, when it was: set by [`Client::modify_event_saving`].
    pub modified: Option<Modified>,
    /// What a change that failed half way may have left, when putting the event back failed too.
    pub unfinished: Option<Unfinished>,
    /// Where it went, when it was moved to another calendar: set by [`Client::move_event_saving`].
    pub moved: Option<Box<Moved>>,
    /// The changed days that a change wrote and that are missing on the server, when nobody can tell why. Then
    /// [`Client::restore_event`] adds them to what is there, and nothing else.
    pub missing: Vec<Missing>,
}

/// A move to another calendar, as [`Client::restore_event`] needs to undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    pub to: Source,
    /// What that calendar held under the UID right after the move.
    pub after: Vec<String>,
}

/// A change, as [`Client::restore_event`] needs to undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modified {
    /// What the calendar held under the UID right after the change.
    pub after: Vec<String>,
    /// The series a "this and following" change added, with its UID.
    pub added: Option<(String, Vec<String>)>,
    /// The changed days that got another RECURRENCE-ID: the old one and the new one.
    pub moves: Vec<Move>,
}

/// A removal, as [`Client::restore_event`] needs to undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub scope: Scope,
    /// The occurrence's identifier (see [`write::rid_of`]); empty for an event that does not repeat.
    pub rid: String,
    /// What the calendar held under the UID right after the removal.
    pub after: Vec<String>,
}

/// Why a change failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub error: Error,
    /// None when the calendar holds the event as it was. Else what was stored, which
    /// [`Client::restore_event_saving`] puts back.
    pub kept: Option<Box<Saved>>,
}

impl From<Error> for Failed {
    fn from(error: Error) -> Failed {
        Failed { error, kept: None }
    }
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let half = self.kept.as_ref().is_some_and(|s| s.missing.is_empty());
        let half = if half { "; half written" } else { "" };
        write!(f, "{}{half}", self.error)
    }
}

impl std::error::Error for Failed {}

impl Saved {
    /// The UID of the stored event.
    pub fn uid(&self) -> Option<String> {
        write::event_uid(&self.components.join("\r\n"))
    }

    /// The stored event: a series with its changed occurrences.
    pub fn events(&self) -> Vec<Event> {
        parse_events(&self.components.join("\r\n"), chrono_tz::UTC)
    }
}

/// What a change of a stored event is to leave.
pub(crate) struct Change {
    /// Every component of the event's UID.
    pub wanted: Vec<String>,
    moves: Vec<Move>,
    /// A series to add, with its UID.
    added: Option<(String, Vec<String>)>,
    /// What has been written stays when a later write fails.
    stays: bool,
}

impl Change {
    /// The change that leaves `wanted`, each day where it is.
    pub(crate) fn to(wanted: Vec<String>) -> Change {
        Change {
            wanted,
            moves: Vec::new(),
            added: None,
            stays: false,
        }
    }

    /// The same for a change that tells people with each write. Taking it back would tell them again, and the same
    /// change made once more completes it.
    pub(crate) fn told(wanted: Vec<String>) -> Change {
        Change {
            stays: true,
            ..Change::to(wanted)
        }
    }
}

/// The ids in `these` that `those` lack.
pub(crate) fn only_in(these: &[String], those: &[String]) -> Vec<String> {
    let those = day_ids(those);
    let mut ids = day_ids(these);
    ids.retain(|id| !those.contains(id));
    ids
}

/// The edit of `scope` as what the calendar is to hold.
pub(crate) fn edited(
    stored: &[String],
    occurrence: &Event,
    scope: Scope,
    draft: &Draft,
) -> Result<Change, Error> {
    let text = stored.join("\r\n");
    if scope == Scope::Following {
        let now = Utc::now();
        let uid = write::new_uid(now);
        let split = split::split(&text, occurrence, draft, &uid, now);
        let Some(split) = split.map_err(|c| Error(c.into()))? else {
            return edited(stored, occurrence, Scope::All, draft);
        };
        let mut added = vec![split.new_series];
        added.extend(split.moved);
        return Ok(Change {
            added: Some((uid, added)),
            ..Change::to(after_cut(stored, split.cut))
        });
    }
    let edit = Edit {
        occurrence,
        scope,
        draft,
    };
    let patched = write::patched(&text, &edit).ok_or_else(|| Error("no-component".into()))?;
    let (wanted, moves) = steps::after_edit(stored, &patched);
    Ok(Change {
        moves,
        ..Change::to(wanted)
    })
}

/// A series that was cut, with the changed days before the cut.
fn after_cut(stored: &[String], cut: split::Cut) -> Vec<String> {
    let kept = write::component_texts(&stored.join("\r\n"))
        .into_iter()
        .filter(|(is_day, _)| *is_day)
        .map(|(_, text)| text)
        .filter(|text| {
            day_ids(std::slice::from_ref(text))
                .iter()
                .all(|id| !cut.gone.contains(id))
        });
    std::iter::once(cut.old).chain(kept).collect()
}

/// Adds the event `components` with its `uid`, the series before its changed days.
pub(crate) fn add_event(
    cal: &Proxy<'_>,
    uid: &str,
    components: &[String],
    over: Over<'_>,
    trail: &Trail,
) -> Result<(), Error> {
    let texts = write::component_texts(&components.join("\r\n"));
    let Some((_, series)) = texts.iter().find(|(is_day, _)| !is_day) else {
        return Err(Error("no-component".into()));
    };
    if let Err(e) = create(cal, series.clone(), "create") {
        // EDS reads a new event back at once when the server gives no ETag. A server whose reads are behind does not
        // know it yet, and that fails.
        let unknown = e.0.ends_with("Code404") || e.0.ends_with("ObjectNotFound");
        if !unknown || !appears(cal, uid)? {
            return Err(e);
        }
    }
    let days = texts.iter().filter(|(is_day, _)| *is_day);
    let days = days.map(|(_, text)| Step::Day(text.clone())).collect();
    trail
        .version
        .replace(etag(&stored_components(cal, uid)?.components));
    // A day that is not there yet is written over nothing. Someone may only have deleted the new event.
    let own = |held: &[String]| !held.is_empty();
    let over = match over {
        Over::Any => Over::Any,
        Over::Own(_) => Over::Own(&own),
    };
    run(cal, uid, days, over, trail)
}

/// True once the server has the event `uid`.
fn appears(cal: &Proxy<'_>, uid: &str) -> Result<bool, Error> {
    for wait in PAUSES {
        pause(wait);
        if !fetch(cal, uid)?.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The RECURRENCE-ID of `occurrence` as it is stored: a changed day's can be written in another zone than its
/// series.
fn stored_rid(stored: &[String], occurrence: &Event) -> String {
    let rid = write::rid_of(occurrence);
    let blocks = write::blocks_of(&stored.join("\r\n"));
    write::pick(&blocks, Some(&rid))
        .and_then(|b| write::recurrence_value(b))
        .filter(|_| !rid.is_empty())
        .unwrap_or(rid)
}

/// A change that was written, and is still to be looked at on the server.
struct Begun {
    saved: Saved,
    change: Change,
    check: Option<Check>,
    /// What the calendar held after the last write, with the series that was added; None when it is not what was
    /// written.
    after: Option<(Vec<String>, Vec<String>)>,
}

fn is_final(e: &Error) -> bool {
    e.0 == CHANGED_THERE || e.0.starts_with(PARTLY_KEPT)
}

/// Tries `f` until it works, a few times. What someone else wrote will not go away, and a server that leaves out a field
/// does so each time, so those end the tries.
pub(crate) fn retry(mut f: impl FnMut() -> Result<(), Error>) -> Result<(), Error> {
    let started = Instant::now();
    let mut last = Ok(());
    for wait in TRIES {
        if started.elapsed() + wait > TRY_FOR {
            break;
        }
        std::thread::sleep(wait);
        last = f();
        if last.as_ref().map_or_else(is_final, |()| true) {
            break;
        }
    }
    last
}

impl Client {
    /// Changes `occurrence` (an event read from `source`) to `draft`, for one occurrence, the series, or
    /// the occurrence and every later one (the series is split there; see [`crate::split`]). For a caller
    /// that offers no way back after a failure; see [`Client::modify_event_saving`].
    pub fn modify_event(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
        draft: &Draft,
    ) -> Result<(), Error> {
        self.change(source, &occurrence.uid, |stored| {
            edited(stored, occurrence, scope, draft)
        })
        .map(drop)
        .map_err(|f| f.error)
    }

    /// Changes like [`Client::modify_event`] and returns what [`Client::restore_event`] needs to undo it;
    /// None when the changed event could not be read back.
    pub fn modify_event_saving(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
        draft: &Draft,
    ) -> Result<Option<Saved>, Failed> {
        let (saved, check) = self.begin_modify(source, occurrence, scope, draft)?;
        self.wait_for(check)?;
        Ok(saved)
    }

    /// Writes like [`Client::modify_event_saving`], and leaves the look at the server to the caller; see
    /// [`Client::look`].
    pub fn begin_modify(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
        draft: &Draft,
    ) -> Result<(Option<Saved>, Option<Check>), Failed> {
        let Begun {
            mut saved,
            change,
            check,
            after,
        } = self.begin(source, &occurrence.uid, |stored| {
            edited(stored, occurrence, scope, draft)
        })?;
        // What someone else has changed already is not to be undone with it.
        let Some((after, series)) = after else {
            return Ok((None, check));
        };
        let added = change.added.map(|(uid, _)| (uid, series));
        saved.modified = Some(Modified {
            after,
            added,
            moves: change.moves,
        });
        Ok((Some(saved), check))
    }

    /// Writes the change `build` makes of what is stored under `uid`, and waits until it is clear that the server has
    /// it.
    fn change(
        &self,
        source: &Source,
        uid: &str,
        build: impl FnOnce(&[String]) -> Result<Change, Error>,
    ) -> Result<Saved, Failed> {
        let begun = self.begin(source, uid, build)?;
        self.wait_for(begun.check)?;
        Ok(begun.saved)
    }

    /// Writes the change `build` makes of what is stored under `uid`, and returns what is still to be looked at; see
    /// [`Client::look`].
    pub(crate) fn begin_change(
        &self,
        source: &Source,
        uid: &str,
        build: impl FnOnce(&[String]) -> Result<Change, Error>,
    ) -> Result<Option<Check>, Failed> {
        self.begin(source, uid, build).map(|begun| begun.check)
    }

    /// Writes the change `build` makes of what is stored under `uid`.
    fn begin(
        &self,
        source: &Source,
        uid: &str,
        build: impl FnOnce(&[String]) -> Result<Change, Error>,
    ) -> Result<Begun, Failed> {
        let mut begun = None;
        let trail = self.trail(source, uid);
        let written = self.with_writable_calendar(source, |cal| {
            let saved = Saved {
                components: current(cal, uid, &trail.past)?,
                ..Default::default()
            };
            let change = build(&saved.components)?;
            trail.past.wanted(&change.wanted);
            let left = Unfinished {
                made: only_in(&change.wanted, &saved.components),
                moves: reversed(&change.moves),
                added: change.added.clone(),
                plan: change.wanted.clone(),
                versions: Default::default(),
                last: Last::default(),
                begun: false,
            };
            let (saved, change, left) = begun.insert((saved, change, left));
            if let Some((uid, components)) = &change.added {
                let trail = self.trail(source, uid);
                let done = add_event(cal, uid, components, Over::Any, &trail);
                left.versions[1] = trail.version.into_inner();
                done?;
            }
            let steps = steps::steps(&saved.components, &change.wanted, &change.moves);
            let done = run(cal, uid, steps, Over::Any, &trail);
            left.wrote_version(&trail);
            done?;
            let Ok((now, series)) = cached(cal, uid, left) else {
                return Ok((None, None));
            };
            left.learn(&saved.components, &now, &series);
            let gone = only_in(&saved.components, &change.wanted);
            let look = || on_server(cal, saved, left).ok();
            let past = trail.past.clone();
            let check = Check::of(source, saved, left, gone, past, (&now, &series), look);
            Ok((
                check,
                left.is_written(&now, &series).then_some((now, series)),
            ))
        });
        match (written, begun) {
            (Ok((check, after)), Some((saved, change, _))) => Ok(Begun {
                saved,
                change,
                check,
                after,
            }),
            (Err(error), Some((_, change, _))) if change.stays => Err(error.into()),
            (Err(error), Some((saved, _, mut left))) => {
                left.last = Last::of(&error);
                left.begun = true;
                if let Ok((now, added)) = self.with_calendar(source, |cal| cached(cal, uid, &left))
                {
                    left.learn(&saved.components, &now, &added);
                }
                Err(match self.back_to(source, saved, left) {
                    Ok(()) => error.into(),
                    Err(f) if f.error.0 == CHANGED_THERE => f,
                    Err(f) => Failed {
                        error,
                        kept: f.kept,
                    },
                })
            }
            (written, None) => Err(written.err().unwrap_or(Error("no-component".into())).into()),
        }
    }

    /// Puts `saved` back on the calendar opened anew, more than once if it has to. What someone else wrote stays: then
    /// it fails with `changed-there`, and there is nothing to try again.
    pub(crate) fn back_to(
        &self,
        source: &Source,
        mut saved: Saved,
        mut left: Unfinished,
    ) -> Result<(), Failed> {
        let past = saved.uid().map(|uid| self.trail(source, &uid).past);
        let past = past.unwrap_or_default();
        let done = retry(|| {
            self.with_writable_calendar(source, |cal| put_back(cal, &saved, &mut left, &past))
        });
        done.map_err(|error| {
            if error.0.starts_with(PARTLY_KEPT) {
                return error.into();
            }
            if error.0 == CHANGED_THERE {
                let there = self.with_calendar(source, |cal| on_server(cal, &saved, &left));
                let ours =
                    there.is_ok_and(|(now, added)| left.resume(&saved.components, &now, &added));
                if !ours {
                    let _ = self.refresh(source);
                    return error.into();
                }
                saved.unfinished = Some(left);
                return Failed {
                    error: Error("incomplete".into()),
                    kept: Some(Box::new(saved)),
                };
            }
            saved.unfinished = Some(left);
            Failed {
                error,
                kept: Some(Box::new(saved)),
            }
        })
    }

    /// Removes `occurrence`, its whole series, or it and every later occurrence.
    pub fn remove_event(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<(), Error> {
        self.remove_event_saving(source, occurrence, scope)
            .map(drop)
            .map_err(|f| f.error)
    }

    /// Removes like [`Client::remove_event`] and returns what [`Client::restore_event`] needs to undo it.
    pub fn remove_event_saving(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<Saved, Failed> {
        let (saved, check) = self.begin_remove(source, occurrence, scope)?;
        self.wait_for(check)?;
        Ok(saved)
    }

    /// Removes like [`Client::remove_event_saving`], and leaves the look at the server to the caller; see
    /// [`Client::look`].
    pub fn begin_remove(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<(Saved, Option<Check>), Failed> {
        // Without `after` a following-removal cannot be undone, which `restore_event` reports.
        let (mut saved, check, after) = self.remove(source, occurrence, scope)?;
        saved.removed = Some(Removed {
            scope,
            rid: stored_rid(&saved.components, occurrence),
            after,
        });
        Ok((saved, check))
    }

    /// Removes, and returns what was stored, what is still to be looked at, and what the calendar holds then.
    fn remove(
        &self,
        source: &Source,
        occurrence: &Event,
        scope: Scope,
    ) -> Result<(Saved, Option<Check>, Vec<String>), Failed> {
        let uid = &occurrence.uid;
        if scope == Scope::Following {
            let saved = self.snapshot_event(source, uid)?;
            let cut = split::truncate(&saved.components.join("\r\n"), occurrence)
                .map_err(|c| Error(c.into()))?;
            if cut.is_none() {
                self.with_writable_calendar(source, |cal| remove_uid(cal, uid))?;
                return Ok((saved, None, Vec::new()));
            }
            let begun = self.begin(source, uid, |stored| {
                let cut = split::truncate(&stored.join("\r\n"), occurrence)
                    .map_err(|c| Error(c.into()))?
                    .ok_or_else(|| Error("changed".into()))?;
                Ok(Change::to(after_cut(stored, cut)))
            })?;
            let after = begun.after.unwrap_or_default().0;
            return Ok((begun.saved, begun.check, after));
        }
        let trail = self.trail(source, uid);
        let (saved, after) = self.with_writable_calendar(source, |cal| {
            let saved = Saved {
                components: current(cal, uid, &trail.past)?,
                ..Default::default()
            };
            let rid = stored_rid(&saved.components, occurrence);
            if scope == Scope::This && !rid.is_empty() {
                let (slot, tz) = write::replaced_slot(occurrence);
                let changed = day_ids(&saved.components).contains(&rid);
                let skipped = match changed {
                    true => None,
                    false => steps::skip(&saved.components, slot),
                };
                let one = skipped.unwrap_or_else(|| Step::Remove(rid.clone()));
                run(cal, uid, vec![one], Over::Any, &trail)?;
                let shown = |held: &[String]| shows(held, &rid, tz);
                let mut held = stored_components(cal, uid)?.components;
                if changed && shown(&held) && !day_ids(&held).contains(&rid) {
                    // EDS skipped another time than the day's.
                    let skip = steps::skip(&held, slot).into_iter().collect();
                    run(cal, uid, skip, Over::Any, &trail)?;
                    held = stored_components(cal, uid)?.components;
                }
                if shown(&held) {
                    return Err(Error("not-removed".into()));
                }
            } else {
                remove_uid(cal, uid)?;
            }
            let after = stored_components(cal, uid)?;
            Ok((saved, after.components))
        })?;
        Ok((saved, None, after))
    }
}

#[cfg(test)]
mod tests;
