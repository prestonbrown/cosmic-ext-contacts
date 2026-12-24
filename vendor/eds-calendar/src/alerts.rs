//! What Calendar and Listastic do about the alert service, `cosmic-ext-alerts` (docs/ALERTS.md, "What the
//! apps do"): start it, keep the choice of who alerts, and start Evolution's notifier when it is chosen.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::zvariant::Value;

/// The service's bus name, settings ID and package.
pub const SERVICE_NAME: &str = "io.github.prestonbrown.cosmic_ext_alerts";
pub const PACKAGE: &str = "cosmic-ext-alerts";
/// Evolution Data Server's own notifier: its bus name, the program its autostart entry runs, and that
/// entry's file name.
pub const EVOLUTION_NAME: &str = "org.gnome.Evolution-alarm-notify";
pub const EVOLUTION_PROGRAM: &str = "/usr/libexec/evolution-data-server/evolution-alarm-notify";
pub const EVOLUTION_AUTOSTART: &str = "org.gnome.Evolution-alarm-notify.desktop";
/// The line that marks an autostart override as the alert service's own.
pub const OVERRIDE_MARK: &str = "X-Cosmic-Ext-Alerts-Override=true";
/// The transient unit Evolution's notifier runs in when an app starts it.
const EVOLUTION_UNIT: &str = "cosmic-ext-evolution-reminders.service";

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
        connect(bus_address)?.call_method(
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

fn connect(bus_address: Option<&str>) -> zbus::Result<Connection> {
    match bus_address {
        Some(a) => zbus::blocking::connection::Builder::address(a)?.build(),
        None => Connection::session(),
    }
}

fn owned(connection: &Connection, name: &str) -> bool {
    connection
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "NameHasOwner",
            &(name,),
        )
        .and_then(|reply| reply.body().deserialize::<bool>())
        .unwrap_or(false)
}

/// Whether Evolution's notifier is on the bus.
pub fn evolution_running(bus_address: Option<&str>) -> bool {
    connect(bus_address).is_ok_and(|c| owned(&c, EVOLUTION_NAME))
}

/// Starts `program`, Evolution's notifier, unless it already runs, and waits up to `wait` for it to take its
/// name on the bus. True when it runs. It runs in a unit of the user's systemd, so it outlives the app that
/// asked; without systemd on the bus it is a child in its own process group. A notifier that has not taken
/// its name when the wait runs out is stopped again, so that it does not appear after the caller has given up.
pub fn start_evolution(bus_address: Option<&str>, program: &Path, wait: Duration) -> bool {
    let Ok(connection) = connect(bus_address) else {
        return false;
    };
    if owned(&connection, EVOLUTION_NAME) {
        return true;
    }
    if !program.is_file() {
        return false;
    }
    let mut child = None;
    if start_unit(&connection, program).is_err() {
        let Ok(started) = start_child(program) else {
            return false;
        };
        child = Some(started);
    }
    let end = Instant::now() + wait;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
        if owned(&connection, EVOLUTION_NAME) {
            if let Some(mut child) = child {
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            return true;
        }
    }
    match child {
        Some(mut child) => {
            let _ = child.kill();
            let _ = child.wait();
        }
        None => {
            let _ = stop_unit(&connection);
        }
    }
    false
}

fn stop_unit(connection: &Connection) -> zbus::Result<()> {
    connection.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StopUnit",
        &(EVOLUTION_UNIT, "replace"),
    )?;
    Ok(())
}

fn start_unit(connection: &Connection, program: &Path) -> zbus::Result<()> {
    let program = program.to_string_lossy().into_owned();
    let exec = vec![(program.clone(), vec![program], false)];
    let properties: Vec<(&str, Value)> = vec![
        ("Description", Value::from("Evolution reminders")),
        ("CollectMode", Value::from("inactive-or-failed")),
        ("ExecStart", Value::from(exec)),
    ];
    let aux: Vec<(&str, Vec<(&str, Value)>)> = Vec::new();
    connection.call_method(
        Some("org.freedesktop.systemd1"),
        "/org/freedesktop/systemd1",
        Some("org.freedesktop.systemd1.Manager"),
        "StartTransientUnit",
        &(EVOLUTION_UNIT, "replace", properties, aux),
    )?;
    Ok(())
}

fn start_child(program: &Path) -> std::io::Result<Child> {
    use std::os::unix::process::CommandExt;
    Command::new(program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

/// The user's autostart override for Evolution's notifier, as found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Override {
    Missing,
    /// Written by the alert service.
    Ours,
    /// Someone else's file that keeps the notifier from starting (`Hidden=true` or
    /// `X-GNOME-Autostart-enabled=false`).
    ForeignOff,
    /// Someone else's file that still starts it.
    ForeignOn,
}

pub fn classify_override(text: Option<&str>) -> Override {
    let Some(text) = text else {
        return Override::Missing;
    };
    let has = |line: &str| text.lines().any(|l| l.trim().eq_ignore_ascii_case(line));
    if has(OVERRIDE_MARK) {
        Override::Ours
    } else if has("Hidden=true") || has("X-GNOME-Autostart-enabled=false") {
        Override::ForeignOff
    } else {
        Override::ForeignOn
    }
}

/// What a change of who alerts came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    Saved,
    /// Evolution's notifier did not start, so the choice stayed `kept`.
    NotStarted {
        kept: Alerter,
    },
}

/// Saves who alerts. Choosing Evolution also calls `start` to get its notifier running (see
/// [`start_evolution`]); when that fails the earlier choice is put back, so alerts keep coming from where
/// they did. The choice is saved before `start`, since the alert service stops a notifier that appears
/// while COSMIC is chosen.
pub fn choose(
    files: &Files,
    alerter: Alerter,
    start: impl FnOnce() -> bool,
) -> std::io::Result<Chosen> {
    let kept = files.alerter();
    files.set_alerter(alerter)?;
    if alerter == Alerter::Evolution && !start() {
        files.save(kept)?;
        return Ok(Chosen::NotStarted { kept });
    }
    Ok(Chosen::Saved)
}

/// Who alerts, for the settings to say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// COSMIC is chosen.
    Cosmic,
    /// Evolution is chosen and its notifier runs; `at_login` is false when the user's startup entries keep it
    /// from starting at the next login.
    Evolution { at_login: bool },
    /// Evolution is chosen and its notifier does not run: nothing alerts.
    EvolutionOff,
    /// COSMIC is chosen, but Evolution's notifier runs and alerts, and the alert service leaves it: the startup
    /// entry was changed by hand, or the notifier came back after being stopped.
    EvolutionInstead,
}

/// `running`: whether Evolution's notifier is on the bus ([`evolution_running`]).
pub fn status(files: &Files, running: bool) -> Status {
    match files.alerter() {
        Alerter::Evolution if running => Status::Evolution {
            at_login: files.autostart() != Override::ForeignOff,
        },
        Alerter::Evolution => Status::EvolutionOff,
        Alerter::Cosmic if running && files.ask_pending() => Status::EvolutionInstead,
        Alerter::Cosmic => Status::Cosmic,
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

    /// Whether an app goes on asking whether alerts work: while its settings show, while they are off, and
    /// whenever Evolution is the saved choice, which another app may have made and whose notifier may end.
    pub fn keeps_checking(&self, settings_shown: bool, status: Option<Status>) -> bool {
        settings_shown
            || status == Some(Status::EvolutionOff)
            || self.alerter() == Alerter::Evolution
    }

    /// True while the service is quiet, or would be, beside a startup entry or notifier it leaves alone.
    pub fn ask_pending(&self) -> bool {
        self.state_home.join(PACKAGE).join("ask").exists()
    }

    fn autostart(&self) -> Override {
        let path = self.config_home.join("autostart").join(EVOLUTION_AUTOSTART);
        classify_override(std::fs::read_to_string(path).ok().as_deref())
    }

    /// Writes the choice the way `cosmic_config` would.
    fn save(&self, alerter: Alerter) -> std::io::Result<()> {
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
        std::fs::rename(&new, &path)
    }

    /// Saves the choice and takes the service's question down. Choosing COSMIC also forgets that the service
    /// wrote its override before, so it writes it again. [`choose`] also gets Evolution's notifier running.
    pub fn set_alerter(&self, alerter: Alerter) -> std::io::Result<()> {
        self.save(alerter)?;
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
    fn evolution_is_saved_before_it_is_started_and_stays_when_it_runs() {
        let dir = scratch("starts");
        let f = files(&dir);
        let mut seen = None;
        let got = choose(&f, Alerter::Evolution, || {
            seen = Some(f.alerter());
            true
        });
        assert_eq!(got.unwrap(), Chosen::Saved);
        assert_eq!(seen, Some(Alerter::Evolution));
        assert_eq!(f.alerter(), Alerter::Evolution);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_notifier_that_does_not_start_leaves_the_earlier_choice() {
        let dir = scratch("fails");
        let f = files(&dir);
        let got = choose(&f, Alerter::Evolution, || false).unwrap();
        assert_eq!(
            got,
            Chosen::NotStarted {
                kept: Alerter::Cosmic
            }
        );
        assert_eq!(f.alerter(), Alerter::Cosmic);
        f.set_alerter(Alerter::Evolution).unwrap();
        let got = choose(&f, Alerter::Evolution, || false).unwrap();
        assert_eq!(
            got,
            Chosen::NotStarted {
                kept: Alerter::Evolution
            }
        );
        assert_eq!(f.alerter(), Alerter::Evolution);
        let got = choose(&f, Alerter::Cosmic, || panic!("nothing to start")).unwrap();
        assert_eq!(got, Chosen::Saved);
        assert_eq!(f.alerter(), Alerter::Cosmic);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn alerts_are_checked_again_whenever_evolution_is_the_saved_choice() {
        let dir = scratch("checking");
        let f = files(&dir);
        assert!(!f.keeps_checking(false, Some(Status::Cosmic)));
        assert!(!f.keeps_checking(false, None));
        assert!(f.keeps_checking(true, Some(Status::Cosmic)));
        assert!(f.keeps_checking(false, Some(Status::EvolutionOff)));
        // Chosen elsewhere since the last answer.
        f.set_alerter(Alerter::Evolution).unwrap();
        assert!(f.keeps_checking(false, Some(Status::Cosmic)));
        assert!(f.keeps_checking(false, Some(Status::Evolution { at_login: true })));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_status_says_who_alerts() {
        let dir = scratch("status");
        let f = files(&dir);
        assert_eq!(status(&f, false), Status::Cosmic);
        // A notifier the service is about to stop is no reason to say anything.
        assert_eq!(status(&f, true), Status::Cosmic);
        std::fs::write(state(&dir, "ask"), "").unwrap();
        assert_eq!(status(&f, true), Status::EvolutionInstead);
        assert_eq!(status(&f, false), Status::Cosmic);
        f.set_alerter(Alerter::Evolution).unwrap();
        assert_eq!(status(&f, false), Status::EvolutionOff);
        assert_eq!(status(&f, true), Status::Evolution { at_login: true });
        let autostart = dir.join("config/autostart");
        std::fs::create_dir_all(&autostart).unwrap();
        std::fs::write(
            autostart.join(EVOLUTION_AUTOSTART),
            "[Desktop Entry]\nHidden=true\n",
        )
        .unwrap();
        assert_eq!(status(&f, true), Status::Evolution { at_login: false });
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
