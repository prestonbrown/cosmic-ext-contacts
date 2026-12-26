//! Calendars and task lists from Evolution Data Server (EDS) over D-Bus.
//!
//! - [`source`]: the registry's sources as [`Source`]s with colors, enabled state and account.
//! - [`Client`]: a blocking connection that lists sources and reads one calendar's events for a time
//!   range, recurrences expanded ([`recur`]).
//! - [`start`]: a worker thread around a `Client` for a UI: send [`Request`]s, read [`Reply`]s.
//!
//! Task lists (VTODO) are sources of [`Kind::TaskList`]; their tasks travel as whole VTODO texts ([`todo`]),
//! read with [`Client::read_tasks`] and written with [`Client::create_task`], [`Client::change_task`] and
//! [`Client::remove_task_if`]. Task lists themselves are created, renamed, recolored and removed through the
//! registry ([`Client::create_task_list`] and friends).
//!
//! Whether each online account works is followed by [`health`].
//!
//! For an app that draws before EDS has answered: [`cache`] keeps what was last shown, and [`loading`] says
//! when to show that a read is under way.
//!
//! Events are written with [`Client::create_event`], [`Client::modify_event`] and [`Client::remove_event`]
//! (see [`write`]); [`Request::Watch`] reports changes other programs make.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

mod accounts;
pub mod alarm;
pub mod alerts;
pub mod cache;
mod check;
mod client;
pub mod clock;
mod gate;
mod half;
pub mod health;
mod held;
pub mod ical;
mod inbox;
pub mod invite;
mod kept;
mod lanes;
mod lists;
pub mod loading;
mod log;
pub mod lost;
mod past;
mod pending;
pub mod recur;
mod restore;
#[cfg(feature = "rig")]
pub mod rig;
#[cfg(feature = "serde")]
mod seconds;
mod series;
pub mod sign_in;
pub mod source;
pub mod split;
mod spread;
mod steps;
mod task_write;
pub mod text;
pub mod todo;
mod watch;
mod winzones;
mod worker;
pub mod write;

pub use accounts::{ACCOUNTS_INSTALL_COMMAND, online_accounts_installed, open_online_accounts};
pub use async_channel::Receiver;
pub use check::{Check, Look, Missing, Unfinished};
pub use chrono_tz::Tz;
pub use client::{CalendarRead, Client, Error};
pub use ical::{Event, Person, Reply as Answer, Status};
pub use log::{LogSink, clock, discard};
pub use series::{Failed, Modified, Moved, Removed, Saved};
pub use source::{Kind, RawSource, Source};
pub use task_write::{TASK_CHANGED, TASK_GONE};
pub use todo::{RawTodo, TaskRead};
pub use worker::{
    Config, EventsReply, Handle, Op, Reply, Request, Requester, read_all_tasks, start,
};
pub use write::{Draft, Repeat, Scope, follow_date};

/// The computer's time zone: `TZ` when it names a zone, else the system's, else UTC.
pub fn local_zone() -> Tz {
    let from_env = std::env::var("TZ")
        .ok()
        .and_then(|v| v.trim_start_matches(':').parse::<Tz>().ok());
    from_env
        .or_else(|| {
            iana_time_zone::get_timezone()
                .ok()
                .and_then(|n| n.parse().ok())
        })
        .unwrap_or(Tz::UTC)
}
