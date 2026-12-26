//! Undoing changes and removals of events, moving an event to another calendar, and undoing that.
//!
//! Nothing is written over what someone else has changed since: [`crate::check`] tells whose what is there is.

use zbus::blocking::Proxy;

use crate::check::{CHANGED_THERE, Last, Unfinished, put_back, reversed};
use crate::client::{Client, Error, stored_components};
use crate::held::{
    PAUSES, days_to_add, etag, fetch, fetch_after, pause, same_days, same_said, same_version, shows,
};
use crate::ical::{Event, parse_events};
use crate::past::Trail;
use crate::series::{Failed, Moved, Removed, Saved, add_event, edited, only_in, retry};
use crate::source::Source;
use crate::split;
use crate::spread::own_days;
use crate::steps::{self, NOT_KEPT, Over, Step, day_ids, remove_own, remove_uid, run};
use crate::write::{self, Draft, Scope};

/// The error of a removal whose answer did not come in time; see [`Client::home_again`].
const UNANSWERED_REMOVAL: &str = "remove: io";

/// True when `now` is what a change left as `after`: the same version on the server, or the same texts where versions
/// are not known.
fn is_still(now: &[String], after: &[String]) -> bool {
    match etag(now).zip(etag(after)) {
        Some((a, b)) => a == b,
        None => same_said(now, after),
    }
}

impl Client {
    /// Undoes a change made by [`Client::modify_event_saving`], or a removal made by
    /// [`Client::remove_event_saving`].
    ///
    /// A change is undone only when the calendar still holds what the change left, else the restore fails
    /// with `changed`. A removal is undone by touching only what it changed:
    /// - one occurrence: its skipped day is taken out of the series, and its moved instance comes back;
    /// - a whole event: it is created again, when nothing is stored under its UID;
    /// - an occurrence and every later one: the series and its later moved instances come back, when
    ///   the calendar still holds what the removal left.
    ///
    /// Anything else stored under the UID since, such as an edit of another occurrence, stays; when the
    /// calendar differs from what the removal left, the restore fails with `changed` or `exists`.
    ///
    /// An event that a failed change left half written ([`Saved::unfinished`]) is put back when the calendar
    /// still holds what the change left, else the restore fails with `changed` too.
    pub fn restore_event(&self, source: &Source, saved: &Saved) -> Result<(), Error> {
        self.restore_event_saving(source, saved)
            .map_err(|f| f.error)
    }

    /// Restores like [`Client::restore_event`]. When that fails half way, the error holds what to try again.
    pub fn restore_event_saving(&self, source: &Source, saved: &Saved) -> Result<(), Failed> {
        if let Some(moved) = &saved.moved {
            return self.restore_moved(source, saved, moved);
        }
        if !saved.missing.is_empty() {
            let add = || self.with_writable_calendar(source, |cal| add_days(cal, saved));
            return retry(add).map_err(|error| Failed {
                error,
                kept: Some(Box::new(saved.clone())),
            });
        }
        let changed = || Failed::from(Error("changed".into()));
        let back = |left: Unfinished| {
            let done = self.back_to(source, saved.clone(), left);
            done.map_err(|f| {
                if f.error.0 == CHANGED_THERE {
                    changed()
                } else {
                    f
                }
            })
        };
        if let Some(left) = &saved.unfinished {
            return back(left.clone());
        }
        let uid = saved.uid().ok_or_else(|| Error("no-component".into()))?;
        let read = |uid: &str, old: &[String]| {
            let past = self.trail(source, uid).past;
            self.with_calendar(source, |cal| fetch_after(cal, uid, old, &past))
        };
        let now = read(&uid, &saved.components)?;
        if let Some(modified) = &saved.modified {
            if !is_still(&now, &modified.after) {
                return Err(changed());
            }
            let mut left = Unfinished {
                made: only_in(&modified.after, &saved.components),
                moves: reversed(&modified.moves),
                added: modified.added.clone(),
                plan: modified.after.clone(),
                versions: [etag(&modified.after), None],
                last: Last::default(),
                begun: false,
            };
            if let Some((added, texts)) = &modified.added {
                if !is_still(&read(added, &[])?, texts) {
                    return Err(changed());
                }
                left.versions[1] = etag(texts);
            }
            return back(left);
        }
        match &saved.removed {
            // The removal left something, so what is missing was deleted since.
            Some(r) if now.is_empty() && !r.after.is_empty() => Err(changed()),
            Some(r) if !now.is_empty() && r.scope == Scope::This && !r.rid.is_empty() => {
                self.restore_occurrence(source, &uid, saved, r)
            }
            _ if now.is_empty() => back(Unfinished::default()),
            Some(r) if r.scope == Scope::Following && is_still(&now, &r.after) => {
                back(Unfinished {
                    versions: [etag(&r.after), None],
                    plan: now,
                    ..Default::default()
                })
            }
            _ if same_said(&now, &saved.components) => Ok(()),
            Some(_) => Err(changed()),
            None => Err(Error("exists".into()).into()),
        }
    }

    /// Moves the event with `uid` (all of a series, changed days included) from one calendar to another as it is
    /// stored, so its UID, people, alerts and extension properties stay.
    pub fn move_event(&self, from: &Source, to: &Source, uid: &str) -> Result<(), Error> {
        self.transfer(from, to, uid, |stored| Ok(stored.to_vec()))
            .map(drop)
            .map_err(|f| f.error)
    }

    /// Moves the event of `occurrence` to another calendar with the edit `draft`, which reaches every occurrence
    /// of a series. Returns what [`Client::restore_event`] needs to undo it; None when the event could not be read
    /// back. `without_guests` refuses with the code `guests` when any day of the event has some.
    pub fn move_event_saving(
        &self,
        from: &Source,
        to: &Source,
        occurrence: &Event,
        draft: &Draft,
        without_guests: bool,
    ) -> Result<Option<Saved>, Failed> {
        let scope = if occurrence.repeats {
            Scope::All
        } else {
            Scope::This
        };
        let uid = &occurrence.uid;
        let mut saved = self.transfer(from, to, uid, |stored| {
            let events = parse_events(&stored.join("\r\n"), chrono_tz::UTC);
            if without_guests && events.iter().any(|e| !e.attendees.is_empty()) {
                return Err(Error("guests".into()));
            }
            edited(stored, occurrence, scope, draft).map(|c| c.wanted)
        })?;
        let Ok(after) = self.snapshot_event(to, uid) else {
            return Ok(None);
        };
        if let Some(moved) = &mut saved.moved {
            moved.after = after.components;
        }
        Ok(Some(saved))
    }

    /// Writes what `build` makes of the event to `to`, whole, and then removes it from `from`: one of the two
    /// calendars has all of it at any time.
    fn transfer(
        &self,
        from: &Source,
        to: &Source,
        uid: &str,
        build: impl FnOnce(&[String]) -> Result<Vec<String>, Error>,
    ) -> Result<Saved, Failed> {
        let mut saved = self.with_writable_calendar(from, |cal| stored_components(cal, uid))?;
        if saved.components.is_empty() {
            return Err(Error("not-found".into()).into());
        }
        let wanted = build(&saved.components)?;
        self.with_writable_calendar(to, |cal| {
            match stored_components(cal, uid)?.components.is_empty() {
                true => Ok(()),
                false => Err(Error("exists".into())),
            }
        })?;
        let moved = |after: Vec<String>| {
            Some(Box::new(Moved {
                to: to.clone(),
                after,
            }))
        };
        saved.moved = moved(wanted.clone());
        let copied = self.with_writable_calendar(to, |cal| {
            add_event(cal, uid, &wanted, Over::Any, &Trail::default())?;
            copy_there(cal, uid, &wanted)
        });
        // Its version tells the copy from what someone else makes of it.
        let copy = self.snapshot_event(to, uid).map(|s| s.components);
        if let Ok(copy) = copy
            && is_copy(&copy, &wanted)
            && !copy.is_empty()
        {
            saved.moved = moved(copy);
        }
        let done = copied.and_then(|()| {
            self.with_writable_calendar(from, |cal| {
                match stored_components(cal, uid)?.components.is_empty() {
                    true => Ok(()),
                    false => remove_uid(cal, uid),
                }
            })
        });
        done.map_err(|error| self.home_again(from, to, &saved, error))?;
        Ok(saved)
    }

    /// After a move that failed with `error`: the event is whole in `from`, and then its copy in `to` goes.
    fn home_again(&self, from: &Source, to: &Source, saved: &Saved, error: Error) -> Failed {
        // A removal that was not answered in time can still happen, so the copy may soon be all there is. A copy
        // someone changed stays, and the event too.
        if error.0 == UNANSWERED_REMOVAL || error.0 == CHANGED_THERE {
            // Both calendars are fetched, so the app shows where the event ended up.
            for one in [from, to] {
                let _ = self.refresh(one);
            }
            return Error(format!("{error}; copy-left")).into();
        }
        let after = saved.moved.as_ref().map_or(&[][..], |m| &m.after);
        match self.home(from, to, saved, after) {
            Ok(()) => error.into(),
            Err(f) if f.error.0 == CHANGED_THERE => f,
            Err(f) => Failed {
                error,
                kept: f.kept,
            },
        }
    }

    /// Puts `saved` back in `from`, then takes the event out of `to`, where it is still `copy`. Fails with
    /// `changed-there` when either calendar holds something else, which stays.
    fn home(
        &self,
        from: &Source,
        to: &Source,
        saved: &Saved,
        copy: &[String],
    ) -> Result<(), Failed> {
        let uid = saved.uid().unwrap_or_default();
        let own = |held: &[String]| {
            held.is_empty()
                || match etag(held).zip(etag(copy)) {
                    Some((a, b)) => a == b,
                    None => is_copy(held, copy),
                }
        };
        let there = |cal: &Proxy<'_>| match fetch(cal, &uid)? {
            held if own(&held) => Ok(!held.is_empty()),
            _ => Err(Error(CHANGED_THERE.into())),
        };
        let mut left = Unfinished::default();
        let past = self.trail(from, &uid).past;
        let done = retry(|| {
            self.with_calendar(to, there)?;
            self.with_writable_calendar(from, |cal| put_back(cal, saved, &mut left, &past))?;
            self.with_writable_calendar(to, |cal| match there(cal)? {
                true => remove_own(cal, &uid, &own),
                false => Ok(()),
            })
        });
        done.map_err(|error| {
            if error.0 == CHANGED_THERE {
                for one in [from, to] {
                    let _ = self.refresh(one);
                }
                return error.into();
            }
            let mut kept = Box::new(saved.clone());
            kept.unfinished = Some(left);
            Failed {
                error,
                kept: Some(kept),
            }
        })
    }

    /// Undoes a move to another calendar.
    fn restore_moved(&self, from: &Source, saved: &Saved, moved: &Moved) -> Result<(), Failed> {
        let changed = || Failed::from(Error("changed".into()));
        let uid = saved.uid().ok_or_else(|| Error("no-component".into()))?;
        if saved.unfinished.is_none() {
            let there = self.with_calendar(&moved.to, |cal| fetch(cal, &uid))?;
            let past = self.trail(from, &uid).past;
            let here =
                self.with_calendar(from, |cal| fetch_after(cal, &uid, &saved.components, &past))?;
            if !is_still(&there, &moved.after) || !here.is_empty() {
                return Err(changed());
            }
        }
        self.home(from, &moved.to, saved, &moved.after)
            .map_err(|f| match f.error.0 == CHANGED_THERE {
                true => changed(),
                false => Failed {
                    error: Error("half-moved".into()),
                    kept: f.kept,
                },
            })
    }

    /// Gives back one removed occurrence: its moved instance, when it had one, is created again, and its
    /// skipped day leaves the series.
    fn restore_occurrence(
        &self,
        source: &Source,
        uid: &str,
        saved: &Saved,
        removed: &Removed,
    ) -> Result<(), Failed> {
        let trail = self.trail(source, uid);
        let put = |cal: &Proxy<'_>| {
            let now = fetch_after(cal, uid, &saved.components, &trail.past)?;
            let wanted = with_occurrence(&now, &saved.components, &removed.rid);
            // What others changed meanwhile is in `now`, and so in what is written.
            let series = |c: &[String]| steps::parts(c).series.map(|t| vec![t]);
            let own = |held: &[String]| {
                same_version(held, &now)
                    || series(held)
                        .zip(series(&now))
                        .is_some_and(|(a, b)| same_said(&a, &b))
            };
            let steps = steps::steps(&now, &wanted, &[]);
            trail.past.wanted(&wanted);
            run(cal, uid, steps, Over::Own(&own), &trail)?;
            // A canceled day shows nothing, and is back all the same.
            let shown = |held: &[String]| shows_day(held, &removed.rid);
            let own = own_days(&saved.components);
            let own = own.iter().find(|d| same_place(&d.rid, &removed.rid));
            let there = match own {
                // Its server can have made another day of it.
                Some(_) => fetch_after(cal, uid, &now, &trail.past)?,
                None => stored_components(cal, uid)?.components,
            };
            let back = own.is_none_or(|_| {
                own_days(&there)
                    .iter()
                    .any(|d| same_place(&d.rid, &removed.rid))
            });
            match back && shown(&there) || !shown(&saved.components) {
                true => Ok(()),
                false => Err(Error("incomplete".into())),
            }
        };
        retry(|| self.with_writable_calendar(source, put)).map_err(|error| Failed {
            error,
            kept: Some(Box::new(saved.clone())),
        })
    }
}

/// True when every component of `held` is one of the event `copy`: all of it, or the part that was written.
fn is_copy(held: &[String], copy: &[String]) -> bool {
    let left = Unfinished {
        added: Some((String::new(), copy.to_vec())),
        ..Default::default()
    };
    left.added_own(held)
}

/// Fails when the copy of an event that is about to leave its calendar is not whole: with `not-kept` when the server
/// left something out, with `changed-there` when someone changed it already.
fn copy_there(cal: &Proxy<'_>, uid: &str, wanted: &[String]) -> Result<(), Error> {
    let written = stored_components(cal, uid)?.components;
    if day_ids(wanted).is_empty() || etag(&written).is_none() {
        return Ok(());
    }
    let mut now = fetch(cal, uid)?;
    for wait in PAUSES {
        if same_days(wanted, &now, &[]) || same_version(&now, &written) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    let whole = same_version(&now, &written) && day_ids(&now).len() >= day_ids(wanted).len();
    if whole || same_days(wanted, &now, &[]) {
        return Ok(());
    }
    let own = same_version(&now, &written) || is_copy(&now, wanted);
    Err(Error(if own { NOT_KEPT } else { CHANGED_THERE }.into()))
}

/// Adds the days that `saved` says are missing. Fails with `changed` when the event has no place for them any more, and
/// with `incomplete` when they are not there afterwards.
fn add_days(cal: &Proxy<'_>, saved: &Saved) -> Result<(), Error> {
    for missing in &saved.missing {
        let now = fetch(cal, &missing.uid)?;
        let Some(new) = days_to_add(&now, &missing.days) else {
            return Err(Error("changed".into()));
        };
        let own = |held: &[String]| is_still(held, &now);
        let steps = new.into_iter().map(Step::Day).collect();
        run(cal, &missing.uid, steps, Over::Own(&own), &Trail::default())?;
        let after = fetch(cal, &missing.uid)?;
        if days_to_add(&after, &missing.days).is_none_or(|d| !d.is_empty()) {
            return Err(Error("incomplete".into()));
        }
    }
    Ok(())
}

/// True when the event shows something at the place `rid` of its series.
fn shows_day(held: &[String], rid: &str) -> bool {
    shows(held, rid, chrono_tz::Tz::UTC)
}

fn same_place(a: &str, b: &str) -> bool {
    write::digits(a) == write::digits(b)
}

/// `now` with the occurrence `rid` as `saved` has it.
fn with_occurrence(now: &[String], saved: &[String], rid: &str) -> Vec<String> {
    let has_day = own_days(saved).iter().any(|d| same_place(&d.rid, rid));
    // The changed days there are. One that a server brought back by itself is none when the event had a day there.
    let here: Vec<String> = match has_day {
        true => own_days(now).into_iter().map(|d| d.rid).collect(),
        false => day_ids(now),
    };
    let series = split::without_exdate(&now.join("\r\n"), rid);
    // A day that a server brought back by itself says what the series says.
    let brought_back = |text: &String| {
        has_day
            && day_ids(std::slice::from_ref(text))
                .iter()
                .any(|id| same_place(id, rid) && !here.contains(id))
    };
    let mut wanted: Vec<String> = Vec::new();
    for (is_day, text) in write::component_texts(&now.join("\r\n")) {
        match &series {
            Some(series) if !is_day => wanted.push(series.clone()),
            _ if is_day && brought_back(&text) => {}
            _ => wanted.push(text),
        }
    }
    let days = write::component_texts(&saved.join("\r\n"))
        .into_iter()
        .filter(|(is_day, _)| *is_day);
    for (_, text) in days {
        let ids = day_ids(std::slice::from_ref(&text));
        if ids
            .iter()
            .any(|id| same_place(id, rid) && !here.contains(id))
        {
            wanted.push(text);
        }
    }
    wanted
}
