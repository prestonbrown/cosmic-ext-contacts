//! Starting Evolution's notifier on the rig's private bus, which has no systemd: a stand-in takes the
//! notifier's name.
#![cfg(feature = "rig")]

mod common;

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::Rig;
use eds_calendar::alerts::{evolution_running, start_evolution};

/// A program that takes the notifier's bus name after `delay` seconds and counts its starts in `starts`.
fn stand_in(rig: &Rig, delay: u32) -> (PathBuf, PathBuf) {
    let program = rig.dir.join("tmp/stand-in-notify");
    let starts = rig.dir.join("tmp/starts");
    std::fs::write(
        &program,
        format!(
            "#!/usr/bin/python3\n\
import time\n\
from gi.repository import Gio, GLib\n\
open('{starts}', 'a').write('start\\n')\n\
time.sleep({delay})\n\
flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION\n\
bus = Gio.DBusConnection.new_for_address_sync('{bus}', flags, None, None)\n\
bus.set_exit_on_close(True)\n\
Gio.bus_own_name_on_connection(bus, 'org.gnome.Evolution-alarm-notify', 0, None, None)\n\
GLib.MainLoop().run()\n",
            starts = starts.display(),
            bus = rig.bus,
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, starts)
}

#[test]
fn the_notifier_is_started_once_and_then_found_running() {
    let rig = Rig::start();
    let (program, starts) = stand_in(&rig, 0);
    assert!(!evolution_running(Some(&rig.bus)));
    assert!(start_evolution(
        Some(&rig.bus),
        &program,
        Duration::from_secs(10)
    ));
    assert!(evolution_running(Some(&rig.bus)));
    assert!(start_evolution(
        Some(&rig.bus),
        &program,
        Duration::from_secs(10)
    ));
    assert_eq!(std::fs::read_to_string(starts).unwrap(), "start\n");
}

#[test]
fn a_program_that_is_missing_or_takes_no_name_is_not_running() {
    let rig = Rig::start();
    let asked = Instant::now();
    assert!(!start_evolution(
        Some(&rig.bus),
        &rig.dir.join("no-such-program"),
        Duration::from_secs(30)
    ));
    assert!(asked.elapsed() < Duration::from_secs(5));
    assert!(!start_evolution(
        Some(&rig.bus),
        "/bin/true".as_ref(),
        Duration::from_secs(1)
    ));
}

#[test]
fn a_notifier_too_slow_for_the_wait_is_stopped_and_never_appears() {
    let rig = Rig::start();
    let (program, starts) = stand_in(&rig, 3);
    assert!(!start_evolution(
        Some(&rig.bus),
        &program,
        Duration::from_secs(1)
    ));
    std::thread::sleep(Duration::from_secs(5));
    assert!(!evolution_running(Some(&rig.bus)));
    // It was started, or was about to be: it did not get as far as the bus.
    assert!(std::fs::read_to_string(starts).unwrap_or_default().len() <= "start\n".len());
}

/// A stand-in for systemd that accepts a unit, starts nothing, and writes what it was asked to `calls`.
struct Systemd(std::process::Child);

impl Drop for Systemd {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn systemd(rig: &Rig, calls: &std::path::Path) -> Systemd {
    let script = rig.dir.join("tmp/fake-systemd.py");
    std::fs::write(
        &script,
        r#"import sys
from gi.repository import Gio, GLib
bus_address, calls = sys.argv[1], sys.argv[2]
flags = Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT | Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION
bus = Gio.DBusConnection.new_for_address_sync(bus_address, flags, None, None)
bus.set_exit_on_close(True)
node = Gio.DBusNodeInfo.new_for_xml("""<node><interface name='org.freedesktop.systemd1.Manager'>
<method name='StartTransientUnit'><arg type='s' direction='in'/><arg type='s' direction='in'/>
<arg type='a(sv)' direction='in'/><arg type='a(sa(sv))' direction='in'/><arg type='o' direction='out'/></method>
<method name='StopUnit'><arg type='s' direction='in'/><arg type='s' direction='in'/>
<arg type='o' direction='out'/></method></interface></node>""")
def call(c, sender, path, iface, method, params, invocation):
    with open(calls, 'a') as f:
        f.write(method + ' ' + params[0] + '\n')
    invocation.return_value(GLib.Variant('(o)', ('/org/freedesktop/systemd1/job/1',)))
bus.register_object('/org/freedesktop/systemd1', node.interfaces[0], call, None, None)
Gio.bus_own_name_on_connection(bus, 'org.freedesktop.systemd1', 0, None, None)
GLib.timeout_add_seconds(60, sys.exit)
GLib.MainLoop().run()
"#,
    )
    .unwrap();
    let child = std::process::Command::new("/usr/bin/python3")
        .arg("-I")
        .arg(&script)
        .arg(&rig.bus)
        .arg(calls)
        .spawn()
        .unwrap();
    let guard = Systemd(child);
    let bus = zbus::blocking::connection::Builder::address(rig.bus.as_str())
        .unwrap()
        .build()
        .unwrap();
    let names = zbus::blocking::fdo::DBusProxy::new(&bus).unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while !names
        .name_has_owner("org.freedesktop.systemd1".try_into().unwrap())
        .unwrap()
    {
        assert!(Instant::now() < end, "no stand-in systemd");
        std::thread::sleep(Duration::from_millis(50));
    }
    guard
}

#[test]
fn a_unit_that_brings_no_notifier_in_time_is_stopped() {
    let rig = Rig::start();
    let calls = rig.dir.join("tmp/calls");
    let _systemd = systemd(&rig, &calls);
    assert!(!start_evolution(
        Some(&rig.bus),
        "/bin/true".as_ref(),
        Duration::from_secs(1)
    ));
    assert_eq!(
        std::fs::read_to_string(calls).unwrap(),
        "StartTransientUnit cosmic-ext-evolution-reminders.service\n\
         StopUnit cosmic-ext-evolution-reminders.service\n"
    );
}
