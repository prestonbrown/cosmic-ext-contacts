//! What Calendar and Listastic do about the alert service, `cosmic-ext-alerts` (docs/ALERTS.md, "What the
//! apps do"): start it, ask who alerts when it cannot decide, and keep that choice.

use std::path::PathBuf;

/// The service's bus name, settings ID and package.
pub const SERVICE_NAME: &str = "io.github.prestonbrown.cosmic_ext_alerts";
pub const PACKAGE: &str = "cosmic-ext-alerts";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alerter {
    #[default]
    Cosmic,
    Evolution,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Running,
    /// It could not be started: the package is not installed, or its unit failed.
    Missing,
    /// It only alerts on COSMIC.
    NotCosmic,
}

/// Starts the service on the bus, unless `desktop` (`XDG_CURRENT_DESKTOP`) is not COSMIC. Blocks until
/// the bus has answered. `bus_address` None means the session bus named by the environment.
pub fn start(bus_address: Option<&str>, desktop: Option<&str>) -> Service {
    if !desktop.is_some_and(is_cosmic) {
        return Service::NotCosmic;
    }
    let call = || -> zbus::Result<()> {
        let connection = match bus_address {
            Some(a) => zbus::blocking::connection::Builder::address(a)?.build()?,
            None => zbus::blocking::Connection::session()?,
        };
        connection.call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "StartServiceByName",
            &(SERVICE_NAME, 0u32),
        )?;
        Ok(())
    };
    match call() {
        Ok(()) => Service::Running,
        Err(_) => Service::Missing,
    }
}

fn is_cosmic(desktop: &str) -> bool {
    desktop.split(':').any(|d| d.eq_ignore_ascii_case("COSMIC"))
}

/// Where the choice and the service's state are kept.
#[derive(Debug, Clone)]
pub struct Files {
    config_home: PathBuf,
    state_home: PathBuf,
}

impl Files {
    pub fn new(config_home: PathBuf, state_home: PathBuf) -> Files {
        Files {
            config_home,
            state_home,
        }
    }

    /// The folders the environment names; None without a home.
    pub fn from_env() -> Option<Files> {
        let dir = |var: &str, fallback: &str| {
            std::env::var_os(var)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)))
        };
        Some(Files::new(
            dir("XDG_CONFIG_HOME", ".config")?,
            dir("XDG_STATE_HOME", ".local/state")?,
        ))
    }

    fn setting(&self) -> PathBuf {
        self.config_home
            .join("cosmic")
            .join(SERVICE_NAME)
            .join("v1/alerter")
    }

    /// Who the user chose; COSMIC when nothing is saved.
    pub fn alerter(&self) -> Alerter {
        match std::fs::read_to_string(self.setting()) {
            Ok(t) if t.trim() == "Evolution" => Alerter::Evolution,
            _ => Alerter::Cosmic,
        }
    }

    /// True while the service wants the "Alerts come from" question shown.
    pub fn ask_pending(&self) -> bool {
        self.state_home.join(PACKAGE).join("ask").exists()
    }

    /// Saves the answer the way `cosmic_config` would, and takes the question down. Choosing COSMIC also
    /// forgets that the service wrote its override before, so it writes it again.
    pub fn set_alerter(&self, alerter: Alerter) -> std::io::Result<()> {
        let path = self.setting();
        let dir = path.parent().expect("a file in a folder");
        std::fs::create_dir_all(dir)?;
        let new = dir.join(".alerter.new");
        std::fs::write(
            &new,
            match alerter {
                Alerter::Cosmic => "Cosmic",
                Alerter::Evolution => "Evolution",
            },
        )?;
        std::fs::rename(&new, &path)?;
        let state = self.state_home.join(PACKAGE);
        let gone = |name: &str| match std::fs::remove_file(state.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
        if alerter == Alerter::Cosmic {
            gone("override-written")?;
        }
        gone("ask")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &std::path::Path) -> Files {
        Files::new(dir.join("config"), dir.join("state"))
    }

    fn state(dir: &std::path::Path, name: &str) -> PathBuf {
        let d = dir.join("state/cosmic-ext-alerts");
        std::fs::create_dir_all(&d).unwrap();
        d.join(name)
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("alerts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn choosing_cosmic_saves_it_and_lets_the_service_write_its_override_again() {
        let dir = scratch("cosmic");
        let f = files(&dir);
        std::fs::write(state(&dir, "ask"), "").unwrap();
        std::fs::write(state(&dir, "override-written"), "").unwrap();
        assert!(f.ask_pending());
        f.set_alerter(Alerter::Cosmic).unwrap();
        assert!(!f.ask_pending());
        assert!(!state(&dir, "override-written").exists());
        let saved = dir.join("config/cosmic/io.github.prestonbrown.cosmic_ext_alerts/v1/alerter");
        assert_eq!(std::fs::read_to_string(saved).unwrap(), "Cosmic");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn choosing_evolution_keeps_the_record_of_the_override() {
        let dir = scratch("evolution");
        let f = files(&dir);
        assert_eq!(f.alerter(), Alerter::Cosmic);
        std::fs::write(state(&dir, "override-written"), "").unwrap();
        f.set_alerter(Alerter::Evolution).unwrap();
        assert_eq!(f.alerter(), Alerter::Evolution);
        assert!(state(&dir, "override-written").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nothing_is_started_outside_cosmic() {
        for desktop in [None, Some("GNOME"), Some("ubuntu:GNOME"), Some("")] {
            assert_eq!(
                start(Some("unix:path=/nonexistent"), desktop),
                Service::NotCosmic
            );
        }
        assert_eq!(
            start(Some("unix:path=/nonexistent"), Some("COSMIC")),
            Service::Missing
        );
    }
}
