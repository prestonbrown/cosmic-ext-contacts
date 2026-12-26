//! The worker's changes that are answered and not yet found on the server ([`crate::check`]).
//!
//! Most are found with the first look. A server whose reads are behind its writes is asked again after a while, and
//! meanwhile the worker goes on, and reads show the change as it was written.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::check::{Check, Look};
use crate::client::Client;
use crate::series::Failed;
use crate::source::Source;
use crate::worker::{Op, Reply};

/// How often a waiting worker looks for requests.
const TICK: Duration = Duration::from_millis(50);

/// An event as a calendar is to show it: the source, the UID and the components.
type Planned = (String, String, Vec<String>);

/// What reads show in place of what EDS holds.
#[derive(Clone, Default)]
pub(crate) struct Shown(Arc<Mutex<Vec<Planned>>>);

impl Shown {
    fn all(&self) -> MutexGuard<'_, Vec<Planned>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The events of `source` that EDS does not hold yet, by UID.
    pub fn of(&self, source: &str) -> Vec<(String, Vec<String>)> {
        let all = self.all();
        let own = all.iter().filter(|(s, _, _)| s == source);
        own.map(|(_, uid, texts)| (uid.clone(), texts.clone()))
            .collect()
    }
}

struct Waiting {
    /// The write's id.
    id: u64,
    check: Check,
    due: Instant,
}

/// The changes to look for again.
#[derive(Default)]
pub(crate) struct Checks {
    waiting: Vec<Waiting>,
    pub shown: Shown,
}

/// How the look for a change that was answered ended.
pub(crate) struct End {
    /// The write's id.
    pub id: u64,
    check: Check,
    /// Why the change is not there, and what it left; None when it is.
    pub failed: Option<Failed>,
    /// True when the change was taken back, so an edit made on what it showed has nothing to stand on.
    pub taken_back: bool,
}

/// True when `op` changes an event that `check` looks for.
fn is_of(check: &Check, op: &Op) -> bool {
    op.uid()
        .is_some_and(|uid| check.is_of(&op.source().uid, &uid))
}

impl End {
    pub fn is_of(&self, op: &Op) -> bool {
        is_of(&self.check, op)
    }

    pub fn source(&self) -> &Source {
        self.check.calendar()
    }

    /// What there is to say of a change that was answered before.
    pub fn reply(self) -> Reply {
        match self.failed {
            None => Reply::Changed(self.check.source().to_string()),
            Some(f) => Reply::Written {
                id: self.id,
                result: Err(f.error),
                saved: f.kept,
            },
        }
    }
}

impl Checks {
    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    /// Waits a little for the next look or a request.
    pub fn tick(&self) {
        std::thread::sleep(TICK);
    }

    /// Looks for a change that was just written. Returns how it ended, when that is already clear.
    pub fn first_look(&mut self, c: &Client, id: u64, check: Option<Check>) -> Option<End> {
        let due = Instant::now();
        let check = check?;
        let end = self.take_up(Waiting { id, check, due }, |check| c.look(check));
        self.show();
        end
    }

    /// Looks at `w`, which goes on waiting when that shows nothing yet.
    fn take_up(&mut self, mut w: Waiting, look: impl Fn(&mut Check) -> Look) -> Option<End> {
        let asked = Instant::now();
        let (failed, taken_back) = match look(&mut w.check) {
            Look::Again(wait) => {
                // An early look leaves the time of the next one as it is.
                if w.due <= asked {
                    w.due = Instant::now() + wait;
                }
                self.waiting.push(w);
                return None;
            }
            Look::Kept => (None, false),
            Look::Changed(f) => (Some(f), false),
            Look::Lost(f) => (Some(f), true),
        };
        Some(End {
            id: w.id,
            check: w.check,
            failed,
            taken_back,
        })
    }

    fn show(&self) {
        let planned = self.waiting.iter().flat_map(|w| {
            let source = w.check.source().to_string();
            let all = w.check.planned().into_iter();
            all.map(move |(uid, texts)| (source.clone(), uid, texts))
        });
        *self.shown.all() = planned.collect();
    }

    /// Looks again for one change whose time has come, or that a write in `writes` waits for and nobody has looked
    /// at since. Returns how it ended.
    pub fn look<'a>(
        &mut self,
        c: &Client,
        writes: impl Iterator<Item = &'a Op> + Clone,
    ) -> Option<End> {
        let now = Instant::now();
        let mut tries = self.waiting.len();
        while tries > 0 {
            tries -= 1;
            let w = self.waiting.remove(0);
            let due = w.due <= now;
            let early = !w.check.hurried && writes.clone().any(|op| is_of(&w.check, op));
            let end = match (due, early) {
                (_, true) => self.take_up(w, |check| c.look_early(check)),
                (true, false) => self.take_up(w, |check| c.look(check)),
                (false, false) => {
                    self.waiting.push(w);
                    None
                }
            };
            if end.is_some() {
                self.show();
                return end;
            }
        }
        None
    }

    /// True when `op` changes an event that is still looked for: nothing is to be built on an old text of it.
    pub fn holds(&self, op: &Op) -> bool {
        self.waiting.iter().any(|w| is_of(&w.check, op))
    }

    /// Without a connection there is nothing to look at.
    pub fn clear(&mut self) {
        self.waiting.clear();
        self.show();
    }
}
