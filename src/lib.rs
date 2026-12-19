//! Contacts for the COSMIC desktop: a viewer over Evolution Data Server.

pub mod actions;
pub mod app;
pub mod card;
pub mod fl;
pub mod focus;
pub mod guard;
pub mod layout;
pub mod list;
pub mod names;
pub mod perf;
pub mod photos;
pub mod probe;
pub mod settings;
pub mod state;
pub mod view;

/// The application id, also the cosmic-config id and the D-Bus name of the single running window. libcosmic turns the
/// id into an object path by replacing dots with slashes and does not replace hyphens, which a path may not hold,
/// so the id uses underscores.
pub const APP_ID: &str = "io.github.prestonbrown.cosmic_ext_contacts";

/// UTC time of day with milliseconds, for log lines.
pub fn clock() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let s = d.as_secs() % 86_400;
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        s / 3600,
        s / 60 % 60,
        s % 60,
        d.subsec_millis()
    )
}
