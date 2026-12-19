//! Contacts for the COSMIC desktop: a viewer over Evolution Data Server.

pub mod actions;
pub mod card;
pub mod fl;
pub mod guard;
pub mod layout;
pub mod list;
pub mod names;
pub mod photos;
pub mod settings;
pub mod state;

/// The application id, also the cosmic-config id and the D-Bus name of the single running window.
pub const APP_ID: &str = "io.github.prestonbrown.cosmic-ext-contacts";

/// UTC time of day with milliseconds, for log lines.
pub fn clock() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let s = d.as_secs() % 86_400;
    format!("{:02}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, d.subsec_millis())
}
