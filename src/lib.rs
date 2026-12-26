//! Contacts for the COSMIC desktop: a viewer over Evolution Data Server.

#![cfg_attr(not(test), warn(clippy::print_stderr, clippy::print_stdout))]

#[macro_use]
mod say;
pub mod accounts;
pub mod actions;
pub mod app;
pub mod card;
pub mod decide;
pub mod draft_io;
pub mod edit_app;
pub mod edit_host;
pub mod edit_ops;
pub mod edit_view;
pub mod editor;
pub mod fl;
pub mod focus;
pub mod form_row;
pub mod guard;
pub mod help;
pub mod import;
pub mod import_app;
pub mod layers;
pub mod layout;
pub mod leave;
pub mod list;
mod menus;
mod named;
pub mod names;
pub mod perf;
pub mod photos;
pub mod picture;
pub mod picture_ui;
pub mod probe;
pub mod settings;
pub mod share;
pub mod share_app;
pub mod state;
mod undo_toast;
pub mod view;

/// The application id, also the cosmic-config id and the D-Bus name of the single running window. libcosmic turns the
/// id into an object path by replacing dots with slashes and does not replace hyphens, which a path may not hold,
/// so the id uses underscores.
pub const APP_ID: &str = "io.github.prestonbrown.cosmic_ext_contacts";

/// UTC time of day with milliseconds, for log lines.
pub use eds::clock;

/// The log line for a panic: time, file and line. The message is left out because it can quote contact text.
pub fn panic_line(location: Option<(&str, u32)>) -> String {
    match location {
        Some((file, line)) => format!("{} panic at {file}:{line}", clock()),
        None => format!("{} panic at an unknown place", clock()),
    }
}

/// Replaces the default panic output, which prints the message.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let at = info.location().map(|l| (l.file(), l.line()));
        say!("{}", panic_line(at));
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_line_names_the_place_and_nothing_else() {
        let line = panic_line(Some(("src/x.rs", 42)));
        let (time, rest) = line.split_once(' ').unwrap();
        assert_eq!(time.len(), 12);
        assert_eq!(rest, "panic at src/x.rs:42");
        assert!(panic_line(None).ends_with("panic at an unknown place"));
    }

    #[test]
    fn the_hook_prints_no_message() {
        // Runs in a child so the hook does not leak into other tests.
        if std::env::var_os("CONTACTS_HOOK_CHILD").is_some() {
            install_panic_hook();
            panic!("SECRET-CONTACT-TEXT");
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::the_hook_prints_no_message",
                "--nocapture",
            ])
            .env("CONTACTS_HOOK_CHILD", "1")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("panic at src/lib.rs:"), "{err}");
        assert!(!err.contains("SECRET-CONTACT-TEXT"), "{err}");
    }
}
