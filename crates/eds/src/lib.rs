//! Evolution Data Server over D-Bus: address books, live views and account status.
//!
//! [`start`] runs a worker thread that talks to EDS and sends [`Event`]s over a channel. The crate
//! never creates, modifies or removes a card and never writes a source: every D-Bus call it can make
//! is on the read-only list in `bus.rs`, and every call has a time limit.
//!
//! Order of events:
//! - [`Event::Available`] comes before any book event on every connection.
//! - A book's [`Event::BookFound`] comes before its cards; its cards come before
//!   [`Event::FirstLoadFinished`] for the initial load; nothing follows [`Event::BookGone`].
//! - A card UID is sent as added once, then as changed or removed. After EDS restarts the books load
//!   again, and only cards that differ from what was sent are delivered, cards that vanished are sent
//!   as removed, then [`Event::FirstLoadFinished`] again.

mod accounts;
mod bus;
mod event;
mod log;
mod mirror;
mod photo;
mod source;
mod steps;
mod vcard;
mod worker;

use std::thread::JoinHandle;
use std::time::Duration;

pub use accounts::{online_accounts_installed, open_online_accounts};
pub use event::{Book, CardBatch, Event, Status, Unavailable};
pub use log::{LogSink, clock, discard};
pub use photo::{PhotoError, PhotoRoots, read_photo, read_photo_in};
pub use steps::{
    Action, DeleteJob, DeleteOutcome, Input, Matcher, RefreshWatch, Refreshed, SaveJob, SaveOutcome, etag_of,
    is_clean,
};
pub use vcard::card_uid;

pub use async_channel::Receiver;

#[derive(Clone)]
pub struct Config {
    /// The bus to use; None means the session bus named by the environment.
    pub bus_address: Option<String>,
    /// Receives one timestamped line per call: counts, timings and error codes only.
    pub log: LogSink,
    /// The limit for each D-Bus call.
    pub call_timeout: Duration,
    /// The limit for opening a book, which may wait for its server.
    pub open_timeout: Duration,
    /// The most cards in one event.
    pub batch_size: usize,
    /// First retry delay after a failure; it doubles up to `retry_max`.
    pub retry_min: Duration,
    pub retry_max: Duration,
    /// How often to look again while EDS is not installed.
    pub poll_missing: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bus_address: None,
            log: discard(),
            call_timeout: Duration::from_secs(15),
            open_timeout: Duration::from_secs(30),
            batch_size: 500,
            retry_min: Duration::from_secs(1),
            retry_max: Duration::from_secs(30),
            poll_missing: Duration::from_secs(30),
        }
    }
}

pub(crate) enum Command {
    Refresh,
    Retry,
}

/// The running worker. Dropping it stops the thread.
pub struct Handle {
    events: Receiver<Event>,
    commands: async_channel::Sender<Command>,
    stop: async_channel::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

/// Starts the worker thread.
pub fn start(config: Config) -> Handle {
    let (tx, events) = async_channel::unbounded();
    let (commands, cmd_rx) = async_channel::unbounded();
    let (stop, stop_rx) = async_channel::bounded::<()>(1);
    let thread = std::thread::Builder::new()
        .name("eds".into())
        .spawn(move || {
            let ex = async_executor::LocalExecutor::new();
            async_io::block_on(ex.run(futures_lite::future::or(
                worker::run(config, tx, cmd_rx, &ex),
                async {
                    let _ = stop_rx.recv().await;
                },
            )));
        })
        .expect("the eds thread starts");
    Handle {
        events,
        commands,
        stop,
        thread: Some(thread),
    }
}

impl Handle {
    /// The events, oldest first. Works from async code (`recv().await`) and blocking code
    /// (`recv_blocking()`, `try_recv()`).
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// Asks every book to sync with its server now.
    pub fn refresh(&self) {
        let _ = self.commands.try_send(Command::Refresh);
    }

    /// Tries again now instead of waiting for the next scheduled attempt.
    pub fn retry(&self) {
        let _ = self.commands.try_send(Command::Retry);
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
