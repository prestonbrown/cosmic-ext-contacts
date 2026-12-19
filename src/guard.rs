//! Test mode: the app refuses to run unless its folders and bus belong to a private test rig.

use std::path::Path;

/// The environment the check looks at.
pub struct Env<'a> {
    pub get: &'a dyn Fn(&str) -> Option<String>,
    /// Whether a path is a scratch folder: named `contacts-rig-*` and holding the rig's marker file.
    pub is_scratch: &'a dyn Fn(&Path) -> bool,
}

pub const TEST_MODE: &str = "CONTACTS_TEST_MODE";
pub const MARKER: &str = ".contacts-rig-scratch";

/// Does nothing outside test mode. In test mode, every data folder must sit inside the rig's scratch folder and
/// the bus must not be the live session's.
pub fn check_test_env(env: &Env) -> Result<(), String> {
    if (env.get)(TEST_MODE).as_deref() != Some("1") {
        return Ok(());
    }
    let rig =
        (env.get)("EDS_RIG_DIR").ok_or("test mode needs EDS_RIG_DIR from tools/test-eds.sh")?;
    let rig = Path::new(&rig);
    if !(env.is_scratch)(rig) {
        return Err(format!("{} is not a scratch folder", rig.display()));
    }
    for var in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        let v = (env.get)(var).ok_or_else(|| format!("test mode needs {var}"))?;
        if !Path::new(&v).starts_with(rig) {
            return Err(format!("{var} is outside the scratch folder"));
        }
    }
    let bus = (env.get)("DBUS_SESSION_BUS_ADDRESS").ok_or("test mode needs a private bus")?;
    let expected = format!("unix:path={}/", rig.display());
    if !bus.starts_with(&expected) || bus.contains("/run/user/") {
        return Err("the bus is not the rig's private bus".into());
    }
    Ok(())
}

/// The check against the real environment.
pub fn check_process_env() -> Result<(), String> {
    check_test_env(&Env {
        get: &|k| std::env::var(k).ok(),
        is_scratch: &|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("contacts-rig-") && p.join(MARKER).is_file()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn run(vars: &[(&str, &str)], scratch: bool) -> Result<(), String> {
        let m: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        check_test_env(&Env {
            get: &|k| m.get(k).cloned(),
            is_scratch: &|_| scratch,
        })
    }

    const RIG: &str = "/tmp/contacts-rig-abc123";

    fn good() -> Vec<(&'static str, &'static str)> {
        vec![
            ("CONTACTS_TEST_MODE", "1"),
            ("EDS_RIG_DIR", RIG),
            ("HOME", "/tmp/contacts-rig-abc123/home"),
            ("XDG_CONFIG_HOME", "/tmp/contacts-rig-abc123/config"),
            ("XDG_DATA_HOME", "/tmp/contacts-rig-abc123/data"),
            ("XDG_CACHE_HOME", "/tmp/contacts-rig-abc123/cache"),
            ("XDG_STATE_HOME", "/tmp/contacts-rig-abc123/state"),
            ("XDG_RUNTIME_DIR", "/tmp/contacts-rig-abc123/run"),
            (
                "DBUS_SESSION_BUS_ADDRESS",
                "unix:path=/tmp/contacts-rig-abc123/run/bus",
            ),
        ]
    }

    fn without(var: &str) -> Vec<(&'static str, &'static str)> {
        good().into_iter().filter(|(k, _)| *k != var).collect()
    }

    fn with(var: &'static str, value: &'static str) -> Vec<(&'static str, &'static str)> {
        let mut v = without(var);
        v.push((var, value));
        v
    }

    #[test]
    fn outside_test_mode_nothing_is_checked() {
        assert_eq!(run(&[("HOME", "/home/someone")], false), Ok(()));
    }

    #[test]
    fn a_proper_rig_passes() {
        assert_eq!(run(&good(), true), Ok(()));
    }

    #[test]
    fn test_mode_without_a_rig_fails() {
        assert!(run(&without("EDS_RIG_DIR"), true).is_err());
        assert!(run(&good(), false).is_err());
    }

    #[test]
    fn every_data_folder_must_be_inside_the_rig() {
        for var in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            assert!(
                run(&with(var, "/home/someone/.local"), true).is_err(),
                "{var}"
            );
            assert!(run(&without(var), true).is_err(), "{var} unset");
        }
    }

    #[test]
    fn a_sibling_folder_with_the_same_prefix_is_outside() {
        let v = with("HOME", "/tmp/contacts-rig-abc123-other/home");
        assert!(run(&v, true).is_err());
    }

    #[test]
    fn the_live_bus_is_refused() {
        assert!(
            run(
                &with("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
                true
            )
            .is_err()
        );
        assert!(run(&without("DBUS_SESSION_BUS_ADDRESS"), true).is_err());
        assert!(
            run(
                &with("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/other/bus"),
                true
            )
            .is_err()
        );
    }
}
