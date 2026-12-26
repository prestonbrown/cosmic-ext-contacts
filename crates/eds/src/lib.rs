//! Evolution Data Server over D-Bus: address books, live views, account status and card writes.
//!
//! [`start`] runs a worker thread that talks to EDS and sends [`Event`]s over a channel. Writes are
//! requested with [`Handle::save`], [`Handle::delete`] and friends; each returns a receiver for its
//! outcome. The crate never writes a source, and its only card writes always carry the fail-on-conflict
//! flag (`bus.rs`). Reads and views have a time limit; writes wait long (`Config::write_timeout`).
//!
//! Order of events:
//! - [`Event::Available`] comes before any book event on every connection.
//! - A book's [`Event::BookFound`] comes before its cards; its cards come before
//!   [`Event::FirstLoadFinished`] for the initial load; nothing follows [`Event::BookGone`].
//! - A card UID is sent as added once, then as changed or removed. After EDS restarts the books load
//!   again, and only cards that differ from what was sent are delivered, cards that vanished are sent
//!   as removed, then [`Event::FirstLoadFinished`] again.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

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
mod writer;

use std::thread::JoinHandle;
use std::time::Duration;

pub use accounts::{ACCOUNTS_INSTALL_COMMAND, online_accounts_installed, open_online_accounts};
pub use event::{Book, CardBatch, Event, Status, Unavailable};
pub use log::{LogSink, clock, discard};
pub use photo::{PhotoError, PhotoRoots, read_photo, read_photo_in};
pub use steps::{
    Action, DeleteJob, DeleteOutcome, Input, Matcher, RefreshWatch, Refreshed, SaveJob,
    SaveOutcome, etag_of, is_clean, is_permission_denied, is_put_refusal, is_refusal_code,
    is_rejected, is_transient, is_unreachable, same_card, without_etag,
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
    /// The limit for a write call, a refresh and the wait for a book to return after EDS restarted. Long:
    /// a sign-in that fails took up to 110 s.
    pub write_timeout: Duration,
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
            write_timeout: Duration::from_secs(300),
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
    Write(writer::WriteReq),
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

/// A card to save: a new one (`original` is None) or a changed one.
pub struct Save {
    pub book: String,
    /// The card as it was when editing began, exactly as EDS delivered it.
    pub original: Option<String>,
    /// The card to write, with the ETag line unchanged. It must carry a UID.
    pub edited: String,
    /// True when every change of `edited` (first argument) is present in the stored card (second).
    pub matcher: Matcher,
}

impl Handle {
    fn save_with(&self, s: Save, verify: bool) -> Receiver<SaveOutcome> {
        let (reply, rx) = writer::Reply::new();
        let Some(uid) = card_uid(&s.edited) else {
            reply.send(SaveOutcome::NotSaved {
                reason: "no-uid".into(),
            });
            return rx;
        };
        let _ = self
            .commands
            .try_send(Command::Write(writer::WriteReq::Save(writer::SaveReq {
                book: s.book,
                uid,
                original: s.original,
                edited: s.edited,
                matcher: s.matcher,
                verify,
                reply,
            })));
        rx
    }

    /// Saves a card by the design's steps: read, write with the fail-on-conflict flag, read back, and
    /// decide. The reply to the write call is never used. Closing the returned receiver does not cancel it.
    pub fn save(&self, s: Save) -> Receiver<SaveOutcome> {
        self.save_with(s, false)
    }

    /// Reads a card saved earlier back and decides again, for a card that was `WaitingToSync`. Writes
    /// nothing.
    pub fn verify(&self, s: Save) -> Receiver<SaveOutcome> {
        self.save_with(s, true)
    }

    /// Deletes a card the user has seen (`seen`, as EDS delivered it). Never queued: a server book must be
    /// online, is refreshed first, and the card must not have changed since `seen`.
    pub fn delete(&self, book: &str, seen: &str) -> Receiver<DeleteOutcome> {
        let (reply, rx) = writer::Reply::new();
        match card_uid(seen) {
            Some(uid) => {
                let _ = self
                    .commands
                    .try_send(Command::Write(writer::WriteReq::Delete {
                        book: book.to_string(),
                        uid,
                        seen: seen.to_string(),
                        reply,
                    }));
            }
            None => reply.send(DeleteOutcome::Failed {
                reason: "no-uid".into(),
            }),
        }
        rx
    }

    /// Reads one card from EDS. `Ok(None)` means there is no such card.
    pub fn read_card(&self, book: &str, uid: &str) -> Receiver<Result<Option<String>, String>> {
        let (reply, rx) = writer::Reply::new();
        let _ = self
            .commands
            .try_send(Command::Write(writer::WriteReq::Read {
                book: book.to_string(),
                uid: uid.to_string(),
                reply,
            }));
        rx
    }

    /// Syncs one book with its server now and reports whether the refresh was clean.
    pub fn refresh_book(&self, book: &str) -> Receiver<Refreshed> {
        let (reply, rx) = writer::Reply::new();
        let _ = self
            .commands
            .try_send(Command::Write(writer::WriteReq::Refresh {
                book: book.to_string(),
                reply,
            }));
        rx
    }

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
