//! What an event was before the last changes made here.
//!
//! A server can answer a read with a state that a later write has replaced, also one from several writes ago. EDS
//! then holds that state, and an edit made from it would take the later ones away. Such a state is not someone
//! else's change: it is waited out.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use zbus::blocking::Proxy;

use crate::client::{Error, stored_components};
use crate::held::{PAUSES, Said, all_said, etag, fetch, pause};

/// How long a state that was replaced is remembered.
const REMEMBERED: Duration = Duration::from_secs(120);
/// How many of one event are.
const MOST: usize = 24;

#[derive(Debug)]
struct State {
    replaced: Instant,
    version: Option<String>,
    said: Said,
}

/// The states of one event that writes from here have replaced.
#[derive(Clone, Debug, Default)]
pub(crate) struct Past(Arc<Mutex<Vec<State>>>);

impl Past {
    fn all(&self) -> MutexGuard<'_, Vec<State>> {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|s| s.replaced.elapsed() < REMEMBERED);
        all
    }

    /// True when it holds nothing and no change that is going on will add to it.
    pub fn is_idle(&self) -> bool {
        Arc::strong_count(&self.0) == 1 && self.all().is_empty()
    }

    /// `before` has been replaced by `now`.
    pub fn replaced(&self, before: &[String], now: &[String]) {
        let said = all_said(before, &[]);
        if said != self.wanted(now) {
            self.add(before, said);
        }
    }

    /// `before` has been written over, and by what is not seen yet.
    pub fn overwritten(&self, before: &[String]) {
        self.add(before, all_said(before, &[]));
    }

    fn add(&self, state: &[String], said: Said) {
        if state.is_empty() {
            return;
        }
        let mut all = self.all();
        all.push(State {
            replaced: Instant::now(),
            version: etag(state),
            said,
        });
        let over = all.len().saturating_sub(MOST);
        all.drain(..over);
    }

    /// `state` is what a change is to leave, or what a server was found to have in the end: one that shows it is not
    /// behind.
    pub fn wanted(&self, state: &[String]) -> Said {
        let said = all_said(state, &[]);
        self.all().retain(|old| old.said != said);
        said
    }

    /// True when `now` is a replaced state in the version it had. The same text in another version has been written
    /// again, by someone or by the server itself. A local calendar has no reads that are behind.
    pub fn holds(&self, now: &[String]) -> bool {
        let Some(version) = etag(now) else {
            return false;
        };
        let all = self.all();
        let mut same = all
            .iter()
            .filter(|old| old.version.as_ref() == Some(&version));
        same.next().is_some_and(|first| {
            let said = all_said(now, &[]);
            first.said == said || same.any(|old| old.said == said)
        })
    }
}

/// What the writes of one change leave behind them.
#[derive(Default)]
pub(crate) struct Trail {
    /// The server's version of the event after the last write that left just what it wrote.
    pub version: RefCell<Option<String>>,
    pub past: Past,
}

/// What EDS holds of the event `uid`, for a change to be made from. When that is a state which was replaced, the server
/// is asked until it has caught up. One that stays with it has it: someone may have put the event back.
pub(crate) fn current(cal: &Proxy<'_>, uid: &str, past: &Past) -> Result<Vec<String>, Error> {
    let mut now = stored_components(cal, uid)?.components;
    for wait in PAUSES {
        if !past.holds(&now) {
            break;
        }
        pause(wait);
        now = fetch(cal, uid)?;
    }
    past.wanted(&now);
    Ok(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(title: &str, version: &str) -> Vec<String> {
        vec![format!(
            "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:{title}\r\nX-EVOLUTION-CALDAV-ETAG:{version}\r\nEND:VEVENT\r\n"
        )]
    }

    #[test]
    fn a_state_from_two_writes_ago_is_known_and_the_latest_is_not_in_the_past() {
        let past = Past::default();
        past.replaced(&event("One", "1"), &event("Two", "2"));
        past.replaced(&event("Two", "2"), &event("Three", "3"));
        assert!(past.holds(&event("One", "1")) && past.holds(&event("Two", "2")));
        assert!(!past.holds(&event("Three", "3")));
        // Back to the first one, as with an Undo.
        past.replaced(&event("Three", "3"), &event("One", "4"));
        assert!(!past.holds(&event("One", "4")));
        assert!(past.holds(&event("Three", "3")));
    }

    #[test]
    fn the_same_text_in_a_new_version_was_written_by_someone() {
        let past = Past::default();
        past.replaced(&event("One", "1"), &event("Two", "2"));
        assert!(past.holds(&event("One", "1")));
        assert!(!past.holds(&event("One", "9")));
    }
}
