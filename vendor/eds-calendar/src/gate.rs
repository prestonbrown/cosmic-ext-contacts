//! One open at a time per source, across every thread of this process.
//!
//! EDS answers a second `Open` of a calendar that is still opening by running the backend's open
//! again, and the local file backend then sets the calendar read-only until its source changes
//! (`e_cal_backend_open_finish` releases the queued open before it marks the backend opened). The
//! worker's reads and its watchers open the same calendars at start-up, so their opens wait here.

use std::collections::HashSet;
use std::sync::{Condvar, LazyLock, Mutex};

/// The sources being opened right now, by UID.
#[derive(Default)]
pub(crate) struct Gate {
    busy: Mutex<HashSet<String>>,
    freed: Condvar,
}

/// Held while one source is being opened; dropping it lets the next open of that source go ahead.
pub(crate) struct Held<'a> {
    gate: &'a Gate,
    uid: String,
}

impl Gate {
    /// Waits until no other thread is opening `uid`, then holds it until the result is dropped.
    pub(crate) fn hold(&self, uid: &str) -> Held<'_> {
        let mut busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        while busy.contains(uid) {
            busy = self.freed.wait(busy).unwrap_or_else(|e| e.into_inner());
        }
        busy.insert(uid.to_string());
        Held {
            gate: self,
            uid: uid.to_string(),
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        let mut busy = self.gate.busy.lock().unwrap_or_else(|e| e.into_inner());
        busy.remove(&self.uid);
        self.gate.freed.notify_all();
    }
}

static OPENS: LazyLock<Gate> = LazyLock::new(Gate::default);

/// The process-wide gate for opening sources.
pub(crate) fn opens() -> &'static Gate {
    &OPENS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    const SHORT: Duration = Duration::from_millis(200);
    const LONG: Duration = Duration::from_secs(5);

    #[test]
    fn a_second_open_of_the_same_source_waits_for_the_first() {
        let gate: &'static Gate = Box::leak(Box::default());
        let first = gate.hold("a");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _second = gate.hold("a");
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(SHORT).is_err(),
            "the second open went ahead"
        );
        drop(first);
        assert!(
            rx.recv_timeout(LONG).is_ok(),
            "the second open never went ahead"
        );
    }

    #[test]
    fn opens_of_different_sources_do_not_wait_for_each_other() {
        let gate: &'static Gate = Box::leak(Box::default());
        let _a = gate.hold("a");
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _b = gate.hold("b");
            tx.send(()).unwrap();
        });
        assert!(
            rx.recv_timeout(LONG).is_ok(),
            "another source's open waited"
        );
    }

    #[test]
    fn a_source_can_be_opened_again_after_the_first_open_ends() {
        let gate: &'static Gate = Box::leak(Box::default());
        drop(gate.hold("a"));
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let _again = gate.hold("a");
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(LONG).is_ok(), "the source stayed locked");
    }
}
