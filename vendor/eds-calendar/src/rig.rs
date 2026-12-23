//! A private EDS for tests of this crate and of the apps that use it (feature `rig`): `tools/test-eds.sh` starts
//! its own bus and EDS inside a scratch folder with made-up calendars and task lists, and stops them on drop.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::Client;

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
        let ok = Command::new(script())
            .arg("ctl")
            .arg(&self.dir)
            .args(["attention", if needed { "true" } else { "false" }])
            .status()
            .expect("the rig script runs")
            .success();
        assert!(ok, "the fake account was not changed");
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

    pub fn client(&self) -> Client {
        Client::connect(Some(&self.bus), Duration::from_secs(30)).expect("connects to the rig")
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = Command::new(script()).arg("stop").arg(&self.dir).status();
    }
}
