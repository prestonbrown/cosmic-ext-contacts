//! A source's color against the private EDS: a calendar and a task list on this computer, and a calendar
//! an account's server lists (`tools/fake-caldav.py`), which EDS reads again each time it starts.
#![cfg(feature = "rig")]

mod common;

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use common::{Rig, source};
use eds_calendar::{Client, Config, Op, Reply, Request, Source};

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(40), "no {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn color(c: &Client, name: &str) -> Option<String> {
    source(&c.sources().unwrap(), name).color
}

/// Ends EDS; the bus starts it again on the next call.
fn restart_eds(rig: &Rig) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/test-eds.sh");
    let ok = Command::new(script)
        .arg("ctl")
        .arg(&rig.dir)
        .arg("eds-stop")
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

#[test]
fn a_color_is_kept_by_eds_for_calendars_and_task_lists() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    c.set_color(&source(&list, "Work"), Some("#8E24AA"))
        .unwrap();
    c.set_color(&source(&list, "Chores"), Some("#039be5"))
        .unwrap();
    assert_eq!(color(&c, "Work").as_deref(), Some("#8e24aa"));
    assert_eq!(color(&c, "Chores").as_deref(), Some("#039be5"));
    assert_eq!(color(&c, "Family").as_deref(), Some("#33d17a"));
    restart_eds(&rig);
    let c = rig.client();
    assert_eq!(color(&c, "Work").as_deref(), Some("#8e24aa"));
    assert_eq!(color(&c, "Chores").as_deref(), Some("#039be5"));
}

#[test]
fn the_worker_writes_a_color_and_announces_it() {
    let rig = Rig::start();
    let list = rig.client().sources().unwrap();
    let handle = eds_calendar::start(Config {
        bus_address: Some(rig.bus.clone()),
        ..Config::default()
    });
    let replies = handle.replies().clone();
    handle.send(Request::Sources);
    wait("sources", || {
        matches!(replies.try_recv(), Ok(Reply::Sources(Ok(_)))).then_some(())
    });
    // The registry watcher connects on its own thread.
    std::thread::sleep(Duration::from_millis(500));
    handle.send(Request::Write {
        id: 7,
        op: Box::new(Op::Color {
            source: source(&list, "Family"),
            color: Some("#d50000".into()),
        }),
    });
    let (mut written, mut announced) = (false, false);
    wait("write and announcement", || {
        match replies.try_recv() {
            Ok(Reply::Written { id: 7, result, .. }) => {
                result.unwrap();
                written = true;
            }
            Ok(Reply::SourcesChanged) => announced = true,
            _ => {}
        }
        (written && announced).then_some(())
    });
    assert_eq!(color(&rig.client(), "Family").as_deref(), Some("#d50000"));
}

#[test]
fn a_source_the_registry_does_not_have_is_an_error() {
    let rig = Rig::start();
    let c = rig.client();
    let mut gone = source(&c.sources().unwrap(), "Work");
    gone.uid = "not-there".into();
    assert!(c.set_color(&gone, Some("#000000")).is_err());
}

struct Server {
    dir: PathBuf,
    child: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    /// A server whose one calendar has `color`, and an account on it in the rig.
    fn start(rig: &Rig, color: &str) -> Server {
        let dir = rig.dir.join("caldav");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("color"), color).unwrap();
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/fake-caldav.py");
        let child = Command::new(script).arg(&dir).spawn().unwrap();
        let server = Server { dir, child };
        let port = wait("port", || {
            std::fs::read_to_string(server.dir.join("port")).ok()
        });
        std::fs::write(
            rig.dir.join("config/evolution/sources/rig-server-acct.source"),
            format!(
                "[Data Source]\nDisplayName=server@example.test\nEnabled=true\n\n\
[Collection]\nBackendName=webdav\nCalendarEnabled=true\nCalendarUrl=http://127.0.0.1:{port}/home/\n\n\
[Authentication]\nHost=127.0.0.1\nPort={port}\nMethod=none\n\n[Security]\nMethod=none\n"
            ),
        )
        .unwrap();
        server
    }

    fn set_color(&self, color: &str) {
        std::fs::write(self.dir.join("color"), color).unwrap();
    }
}

/// The key file EDS keeps for the discovered calendar.
fn kept(rig: &Rig, s: &Source) -> String {
    fn find(dir: &Path, name: &str) -> Option<PathBuf> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(found) = find(&p, name) {
                    return Some(found);
                }
            } else if p.file_name().is_some_and(|n| n == name) {
                return Some(p);
            }
        }
        None
    }
    let path = find(&rig.dir.join("cache"), &format!("{}.source", s.uid)).expect("a cached source");
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn a_color_on_an_accounts_calendar_survives_the_servers_and_stays_off_the_server() {
    let rig = Rig::start();
    let server = Server::start(&rig, "#112233");
    let c = rig.client();
    let found = |c: &Client| c.sources().ok()?.into_iter().find(|s| s.name == "Server");
    let s = wait("discovered calendar", || found(&c));
    assert_eq!(s.color.as_deref(), Some("#112233"));
    assert_eq!(s.account, "server@example.test");
    c.set_color(&s, Some("#d50000")).unwrap();

    // The server's color changes, and EDS starts again and asks for the calendars.
    server.set_color("#445566");
    restart_eds(&rig);
    let c = rig.client();
    let s = wait("discovery after a restart", || {
        let s = found(&c)?;
        kept(&rig, &s).contains("Color=#445566").then_some(s)
    });
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(
        found(&c).unwrap().color.as_deref(),
        Some("#d50000"),
        "{}",
        kept(&rig, &s)
    );
    let requests = std::fs::read_to_string(server.dir.join("requests")).unwrap();
    assert!(
        !requests.lines().any(|l| l.starts_with("PROPPATCH")),
        "{requests}"
    );
}
