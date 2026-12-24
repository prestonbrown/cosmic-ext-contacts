//! Reads on threads of their own, so a slow calendar or task list holds up nothing but itself.
//!
//! Each [`Lane`] runs one read at a time. While it runs, at most one more waits, the newest asked.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use async_channel::Sender;

use crate::source::Kind;
use crate::worker::Reply;

/// What shares one line of reads: a kind, and a source or, for reads answered together, none.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Lane {
    pub kind: Kind,
    pub source: String,
}

/// One read, which makes its own reply.
pub(crate) type Read = Box<dyn FnOnce() -> Reply + Send>;

/// The lanes with a read running, each with the read that waits behind it.
#[derive(Default)]
struct State {
    running: Mutex<HashMap<Lane, Option<Read>>>,
    writes: AtomicU64,
}

impl State {
    fn running(&self) -> MutexGuard<'_, HashMap<Lane, Option<Read>>> {
        self.running.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Default)]
pub(crate) struct Lanes(Arc<State>);

impl Lanes {
    /// Notes that something was written: a read under way may not have it.
    pub fn wrote(&self) {
        self.0.writes.fetch_add(1, Ordering::SeqCst);
    }

    /// Runs `read` in `lane`, sending its reply to `tx`: now, or once the lane's running read is done, in place
    /// of any that was waiting. A reply from before a write is not sent when a newer read waits.
    pub fn read(&self, lane: Lane, read: Read, tx: &Sender<Reply>) {
        let mut running = self.0.running();
        if let Some(next) = running.get_mut(&lane) {
            *next = Some(read);
            return;
        }
        running.insert(lane.clone(), None);
        drop(running);
        let (state, tx) = (self.0.clone(), tx.clone());
        std::thread::Builder::new()
            .name("eds-calendar-read".into())
            .spawn(move || {
                let mut read = read;
                loop {
                    let writes = state.writes.load(Ordering::SeqCst);
                    let reply = read();
                    // Sent under the lock, so a lane's replies keep the order of its reads.
                    let mut running = state.running();
                    let next = running.get_mut(&lane).and_then(Option::take);
                    if next.is_none() || state.writes.load(Ordering::SeqCst) == writes {
                        let _ = tx.send_blocking(reply);
                    }
                    let Some(next) = next else {
                        running.remove(&lane);
                        return;
                    };
                    read = next;
                }
            })
            .expect("a reading thread starts");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    const SOON: Duration = Duration::from_secs(5);

    fn lane(uid: &str) -> Lane {
        Lane {
            kind: Kind::Calendar,
            source: uid.into(),
        }
    }

    fn named(name: &str) -> Reply {
        Reply::Changed(name.into())
    }

    /// A read that waits until the returned sender is used or dropped.
    fn held(name: &'static str) -> (Read, mpsc::Sender<()>) {
        let (go, wait) = mpsc::channel::<()>();
        let read = Box::new(move || {
            let _ = wait.recv_timeout(SOON);
            named(name)
        });
        (read, go)
    }

    fn quick(name: &'static str) -> Read {
        Box::new(move || named(name))
    }

    fn next(rx: &async_channel::Receiver<Reply>) -> String {
        let end = std::time::Instant::now() + SOON;
        loop {
            if let Ok(Reply::Changed(n)) = rx.try_recv() {
                return n;
            }
            assert!(std::time::Instant::now() < end, "no reply");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_slow_read_holds_up_no_other_lane() {
        let (tx, rx) = async_channel::unbounded();
        let lanes = Lanes::default();
        let (slow, go) = held("slow");
        lanes.read(lane("a"), slow, &tx);
        lanes.read(lane("b"), quick("fast"), &tx);
        assert_eq!(next(&rx), "fast");
        go.send(()).unwrap();
        assert_eq!(next(&rx), "slow");
    }

    #[test]
    fn a_lane_runs_its_running_read_and_then_the_newest_asked() {
        let (tx, rx) = async_channel::unbounded();
        let lanes = Lanes::default();
        let (first, go) = held("first");
        lanes.read(lane("a"), first, &tx);
        lanes.read(lane("a"), quick("second"), &tx);
        lanes.read(lane("a"), quick("third"), &tx);
        std::thread::sleep(Duration::from_millis(100));
        assert!(rx.try_recv().is_err(), "a lane ran two reads at once");
        go.send(()).unwrap();
        assert_eq!([next(&rx), next(&rx)], ["first", "third"]);
        lanes.read(lane("a"), quick("later"), &tx);
        assert_eq!(next(&rx), "later");
    }

    #[test]
    fn a_read_from_before_a_write_is_not_sent_when_a_newer_one_waits() {
        let (tx, rx) = async_channel::unbounded();
        let lanes = Lanes::default();
        let (old, go) = held("old");
        lanes.read(lane("a"), old, &tx);
        std::thread::sleep(Duration::from_millis(100));
        lanes.wrote();
        lanes.read(lane("a"), quick("new"), &tx);
        go.send(()).unwrap();
        assert_eq!(next(&rx), "new");
        // With nothing waiting, a read that a write overtook is still the best there is.
        let (alone, go) = held("alone");
        lanes.read(lane("a"), alone, &tx);
        std::thread::sleep(Duration::from_millis(100));
        lanes.wrote();
        go.send(()).unwrap();
        assert_eq!(next(&rx), "alone");
    }
}
