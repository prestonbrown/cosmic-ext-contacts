//! A private EDS for tests of this crate and of the apps that use it (feature `rig`): `tools/test-eds.sh` starts
//! its own bus and EDS inside a scratch folder with made-up calendars and task lists, and stops them on drop.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::Client;

/// What happens just before a write; see [`Rig::fail_write`] and [`Rig::kill_before_write`].
#[derive(Clone)]
enum Fault {
    Fail,
    /// SIGKILL to the EDS of the rig in this folder.
    Kill(PathBuf),
}

thread_local! {
    /// How many writes on this thread go through before the fault.
    static BEFORE_FAULT: std::cell::RefCell<Option<(usize, Fault)>> = const { std::cell::RefCell::new(None) };
}

/// Counts a write of this thread, and says when it is the one to fail.
pub(crate) fn fails_now() -> bool {
    let due = BEFORE_FAULT.with_borrow_mut(|before| match before.take() {
        Some((0, fault)) => Some(fault),
        Some((n, fault)) => {
            *before = Some((n - 1, fault));
            None
        }
        None => None,
    });
    match due {
        Some(Fault::Fail) => true,
        Some(Fault::Kill(dir)) => {
            ctl(&dir, &["eds-kill"]);
            false
        }
        None => false,
    }
}

fn ctl(dir: &Path, args: &[&str]) {
    let ok = Command::new(script())
        .arg("ctl")
        .arg(dir)
        .args(args)
        .status()
        .expect("the rig script runs")
        .success();
    assert!(ok, "the rig script failed");
}

pub struct Rig {
    pub dir: PathBuf,
    pub bus: String,
}

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/test-eds.sh")
}

impl Rig {
    pub fn start() -> Rig {
        Rig::start_with(&[])
    }

    /// A rig whose account is one of a fake Online Accounts; see [`Rig::set_attention`].
    pub fn with_account() -> Rig {
        Rig::start_with(&["--account"])
    }

    /// Sets the fake account's `AttentionNeeded`.
    pub fn set_attention(&self, needed: bool) {
        ctl(
            &self.dir,
            &["attention", if needed { "true" } else { "false" }],
        );
    }

    fn start_with(options: &[&str]) -> Rig {
        let out = Command::new(script())
            .arg("start")
            .args(options)
            // The rig has its own bus; the live one is not used.
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .output()
            .expect("the rig script runs");
        assert!(
            out.status.success(),
            "the rig did not start: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8(out.stdout).unwrap();
        let dir = PathBuf::from(text.lines().last().unwrap().trim());
        assert!(dir.join(".calendar-rig-scratch").exists());
        let bus = format!("unix:path={}/run/bus", dir.display());
        Rig { dir, bus }
    }

    /// Makes the `nth` write (from 1) of the next changes to an event on this thread fail, once.
    pub fn fail_write(&self, nth: usize) {
        BEFORE_FAULT.set(Some((nth - 1, Fault::Fail)));
    }

    /// Kills EDS before the `nth` write (from 1) of the next changes to an event on this thread, once. The bus
    /// starts it again at the next call.
    pub fn kill_before_write(&self, nth: usize) {
        BEFORE_FAULT.set(Some((nth - 1, Fault::Kill(self.dir.clone()))));
    }

    /// How many more writes go through before the fault that was asked for.
    pub fn writes_left(&self) -> usize {
        BEFORE_FAULT.with_borrow(|before| before.as_ref().map_or(0, |(n, _)| *n))
    }

    /// Takes back a fault that has not happened; true when there was one.
    pub fn clear_fault(&self) -> bool {
        BEFORE_FAULT.take().is_some()
    }

    pub fn client(&self) -> Client {
        Client::connect(Some(&self.bus), Duration::from_secs(30)).expect("connects to the rig")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = Command::new(script()).arg("stop").arg(&self.dir).status();
    }
}
