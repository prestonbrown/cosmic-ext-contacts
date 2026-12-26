//! Changing and removing a task that another program or device may have changed since it was read.
//!
//! EDS replaces a whole task with the text it is given. A text made from an earlier reading would take back what came
//! in between, so each change here is made from the task as EDS holds it at that moment. A server can be ahead of EDS:
//! a CalDAV one is told which version the change was made from, refuses when it holds another, and the change is then
//! made again from that one. The other kinds of server have no such check in EDS.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use zbus::blocking::Proxy;

use crate::client::{Client, Error, step, stored_components};
use crate::held::{PAUSES, fetch, pause};
use crate::log::note;
use crate::source::Source;
use crate::todo::{component_of, value_of};

/// The error of a write that would take back what someone else changed. Nothing was written.
pub const TASK_CHANGED: &str = "changed";
/// The error of a change to a task that is no longer there.
pub const TASK_GONE: &str = "gone";

/// Where EDS keeps a CalDAV object's entity tag.
const VERSION: &str = "X-EVOLUTION-CALDAV-ETAG";
/// EDS's flag for a write that fails when the server holds another version than the one it was made from.
const FAIL_ON_CONFLICT: u32 = 1;
/// EDS's code for that failure.
const OUT_OF_SYNC: &str = "e_2dclient_2derror_2dquark.Code21";
/// How often a change is made again from what the server turned out to have.
const TRIES: usize = 3;
/// How long a version that was replaced is remembered.
const REMEMBERED: Duration = Duration::from_secs(120);
/// How many are.
const MOST: usize = 200;

/// The versions of tasks that writes from here have replaced. A server whose reads are behind its writes still answers
/// with one of them, and EDS then holds it.
#[derive(Debug, Default)]
pub(crate) struct Replaced(VecDeque<(Instant, String)>);

impl Replaced {
    fn add(&mut self, version: String) {
        self.0.push_back((Instant::now(), version));
        while self.0.len() > MOST {
            self.0.pop_front();
        }
    }

    fn has(&mut self, version: &str) -> bool {
        self.0.retain(|(at, _)| at.elapsed() < REMEMBERED);
        self.0.iter().any(|(_, old)| old == version)
    }
}

fn version_of(text: &str) -> Option<String> {
    value_of(text, VERSION)
}

/// The task `uid` among `components`: not one of its single occurrences.
fn whole(components: Vec<String>) -> Option<String> {
    let mut all = components.into_iter();
    all.find(|t| value_of(t, "RECURRENCE-ID").is_none())
}

/// What the server was found to have of a task.
enum Found {
    /// Another one than before; `None` when EDS has dropped it.
    Other(Option<String>),
    /// Nothing else, or no answer.
    Same,
}

/// Asks the server for the task until EDS holds one that `is_new` takes.
fn newer(list: &Proxy<'_>, uid: &str, is_new: impl Fn(&str) -> bool) -> Result<Found, Error> {
    let mut waits = PAUSES[..3].iter();
    loop {
        let now = whole(fetch(list, uid)?);
        if now.as_deref().is_none_or(&is_new) {
            return Ok(Found::Other(now));
        }
        let Some(wait) = waits.next() else {
            return Ok(Found::Same);
        };
        pause(*wait);
    }
}

/// What a write is to do with the task as it is now.
enum Do {
    Modify(String),
    Remove,
    Nothing,
}

impl Client {
    /// Changes the task `uid`: `make` gets its text as EDS holds it now and returns the text to store, or `None` when
    /// there is nothing to write, or fails, with [`TASK_CHANGED`] when someone else's change is in the way. It runs
    /// again when the server turns out to have a newer one. Fails with [`TASK_GONE`] when there is no such task.
    pub fn change_task(
        &self,
        source: &Source,
        uid: &str,
        make: &mut dyn FnMut(&str) -> Result<Option<String>, Error>,
    ) -> Result<(), Error> {
        self.write_task(source, uid, &mut |now| {
            let now = now.ok_or_else(|| Error(TASK_GONE.into()))?;
            let Some(text) = make(now)? else {
                return Ok(Do::Nothing);
            };
            let text = component_of(&text).ok_or_else(|| Error("no-component".into()))?;
            Ok(Do::Modify(text))
        })
    }

    /// Removes the task `uid` when `same` says its text as EDS holds it now is the one to remove, else fails with
    /// [`TASK_CHANGED`]. One that is gone already is fine.
    pub fn remove_task_if(
        &self,
        source: &Source,
        uid: &str,
        same: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(), Error> {
        self.write_task(source, uid, &mut |now| match now {
            None => Ok(Do::Nothing),
            Some(now) if same(now) => Ok(Do::Remove),
            Some(_) => Err(Error(TASK_CHANGED.into())),
        })
    }

    fn write_task(
        &self,
        source: &Source,
        uid: &str,
        make: &mut dyn FnMut(Option<&str>) -> Result<Do, Error>,
    ) -> Result<(), Error> {
        let replaced = || self.replaced.lock().unwrap_or_else(|e| e.into_inner());
        self.with_writable_task_list(source, |list| {
            let mut now = whole(stored_components(list, uid)?.components);
            let behind = |text: &str| version_of(text).is_some_and(|v| replaced().has(&v));
            if now.as_deref().is_some_and(behind) {
                note("a task is behind its server");
                // One that stays with it has it: someone put the task back.
                if let Found::Other(other) = newer(list, uid, |t| !behind(t))? {
                    now = other;
                }
            }
            for left in (0..TRIES).rev() {
                let what = make(now.as_deref())?;
                let version = now.as_deref().and_then(version_of);
                let flags = version.as_ref().map_or(0, |_| FAIL_ON_CONFLICT);
                let Err(e) = carry_out(list, uid, what, flags) else {
                    if let Some(version) = version {
                        replaced().add(version);
                    }
                    return Ok(());
                };
                if !e.0.ends_with(OUT_OF_SYNC) {
                    return Err(e);
                }
                note(&format!("the server has a newer task, {left} tries left"));
                let is_new = |t: &str| version_of(t) != version;
                // EDS often has the newer one by now.
                let held = whole(stored_components(list, uid)?.components);
                now = match held {
                    Some(held) if !is_new(&held) => {
                        // Only this tells EDS of a task that was removed there.
                        let _ = list.call_method("Refresh", &());
                        match newer(list, uid, is_new)? {
                            Found::Other(other) => other,
                            Found::Same => break,
                        }
                    }
                    other => other,
                };
            }
            Err(Error(TASK_CHANGED.into()))
        })
    }
}

fn carry_out(list: &Proxy<'_>, uid: &str, what: Do, flags: u32) -> Result<(), Error> {
    match what {
        Do::Nothing => Ok(()),
        Do::Modify(text) => list
            .call_method("ModifyObjects", &(vec![text], "all", flags))
            .map(drop)
            .map_err(|e| step("modify", e)),
        Do::Remove => list
            .call_method(
                "RemoveObjects",
                &(vec![(uid.to_string(), String::new())], "all", flags),
            )
            .map(drop)
            .map_err(|e| step("remove", e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_is_told_from_its_single_occurrences() {
        let day = "BEGIN:VTODO\r\nUID:a\r\nRECURRENCE-ID;VALUE=DATE:20270310\r\nEND:VTODO\r\n";
        let all = "BEGIN:VTODO\r\nUID:a\r\nRRULE:FREQ=DAILY\r\nEND:VTODO\r\n";
        assert_eq!(whole(vec![day.into(), all.into()]).as_deref(), Some(all));
        assert_eq!(whole(vec![day.into()]), None);
    }

    #[test]
    fn a_version_is_known_as_replaced_only_once_it_was() {
        let mut r = Replaced::default();
        assert!(!r.has("1"));
        r.add("1".into());
        assert!(r.has("1") && !r.has("2"));
    }
}
