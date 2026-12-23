//! Live updates against the private EDS (`tools/test-eds.sh test`): they survive EDS restarting, and their
//! threads end when the worker stops.

mod common;

use std::time::{Duration, Instant};

use common::{Rig, source};
use eds_calendar::{Config, Reply, Request, start};

fn vtodo(uid: &str, summary: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:{summary}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    )
}

/// Every test here starts watcher threads and two of them count threads, so they run one at a time.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// Waits up to `secs` for a `Changed` reply.
fn changed_within(h: &eds_calendar::Handle, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Ok(Reply::Changed(_)) = h.replies().try_recv() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Threads of this process whose name starts with `prefix`.
fn threads(prefix: &str) -> usize {
    std::fs::read_dir("/proc/self/task")
        .unwrap()
        .filter_map(|t| std::fs::read_to_string(t.unwrap().path().join("comm")).ok())
        .filter(|name| name.starts_with(prefix))
        .count()
}

#[test]
fn a_watcher_keeps_reporting_after_eds_is_killed_and_starts_again() {
    let _serial = one_at_a_time();
    let rig = Rig::start();
    let chores = source(&rig.client().sources().unwrap(), "Chores");
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![chores]));
    std::thread::sleep(Duration::from_secs(3));
    while handle.replies().try_recv().is_ok() {}

    let ctl = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/test-eds.sh");
    let status = std::process::Command::new(ctl)
        .args(["ctl", rig.dir.to_str().unwrap(), "eds-kill"])
        .status()
        .unwrap();
    assert!(status.success());
    std::thread::sleep(Duration::from_secs(2));

    // Another program writes; EDS starts again to serve it.
    let c = rig.client();
    let chores = source(&c.sources().unwrap(), "Chores");
    c.create_task(
        &chores,
        &vtodo("after-restart", "Written after the restart"),
    )
    .unwrap();
    assert!(
        changed_within(&handle, 30),
        "no change was reported after EDS came back"
    );
}

fn vevent(uid: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20270301T000000Z\r\nSUMMARY:Watched\r\nDTSTART:20270305T150000Z\r\nDTEND:20270305T160000Z\r\nEND:VEVENT\r\n"
    )
}

#[test]
fn an_event_watcher_keeps_reporting_after_the_calendar_process_is_killed() {
    let _serial = one_at_a_time();
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    let work = source(&list, "Work");
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![work.clone()]));
    std::thread::sleep(Duration::from_secs(3));
    while handle.replies().try_recv().is_ok() {}
    c.create_event_text(&work, &vevent("before@rig")).unwrap();
    assert!(changed_within(&handle, 10), "no change before the restart");

    let ctl = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/test-eds.sh");
    let status = std::process::Command::new(ctl)
        .args(["ctl", rig.dir.to_str().unwrap(), "eds-kill"])
        .status()
        .unwrap();
    assert!(status.success());
    std::thread::sleep(Duration::from_secs(2));
    while handle.replies().try_recv().is_ok() {}

    let c = rig.client();
    let work = source(&c.sources().unwrap(), "Work");
    c.create_event_text(&work, &vevent("after@rig")).unwrap();
    assert!(
        changed_within(&handle, 30),
        "no change was reported after the calendar process came back"
    );
}

#[test]
fn the_watcher_of_a_calendar_that_is_no_longer_listed_ends() {
    let _serial = one_at_a_time();
    let rig = Rig::start();
    let work = source(&rig.client().sources().unwrap(), "Work");
    let count = || threads("eds-calendar-wa");
    let before = count();
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![work]));
    std::thread::sleep(Duration::from_secs(3));
    assert!(count() > before, "the watcher started");
    handle.send(Request::Watch(Vec::new()));
    let end = Instant::now() + Duration::from_secs(15);
    while Instant::now() < end && count() > before {
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(
        count(),
        before,
        "the watcher of an unlisted calendar kept running"
    );
}

#[test]
fn watcher_threads_end_when_the_worker_stops() {
    let _serial = one_at_a_time();
    let rig = Rig::start();
    let chores = source(&rig.client().sources().unwrap(), "Chores");
    let before =
        threads("eds-calendar-wa") + threads("eds-calendar-re") + threads("eds-calendar-ti");
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    handle.send(Request::Watch(vec![chores]));
    std::thread::sleep(Duration::from_secs(3));
    let running =
        threads("eds-calendar-wa") + threads("eds-calendar-re") + threads("eds-calendar-ti");
    assert!(running > before, "the watchers started");
    drop(handle);
    let end = Instant::now() + Duration::from_secs(15);
    let mut left = running;
    while Instant::now() < end && left > before {
        std::thread::sleep(Duration::from_millis(200));
        left = threads("eds-calendar-wa") + threads("eds-calendar-re") + threads("eds-calendar-ti");
    }
    assert_eq!(left, before, "watcher threads were left running");
}
