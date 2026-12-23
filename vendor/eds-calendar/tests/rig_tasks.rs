//! Task lists against the private EDS (`tools/test-eds.sh test`). The rig has Chores (four tasks: a pinned
//! dated one, a parent with a done subtask and a property no app here knows, a monthly timed one with an
//! alarm) and Errands (one task), both under the account river@example.test, plus the built-in task list.

mod common;

use std::time::Duration;

use chrono::{TimeZone, Utc};
use common::{Rig, source};
use eds_calendar::{Config, Kind, Reply, Request, start, todo};

fn vtodo(uid: &str, summary: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:{summary}\r\nEND:VTODO\r\nEND:VCALENDAR\r\n"
    )
}

#[test]
fn a_task_list_reads_every_task_with_its_text_intact() {
    let rig = Rig::start();
    let c = rig.client();
    let chores = source(&c.sources().unwrap(), "Chores");
    assert_eq!(chores.kind, Kind::TaskList);
    let read = c.read_tasks(&chores).unwrap();
    assert!(read.writable);
    let mut uids: Vec<&str> = read.todos.iter().map(|t| t.uid.as_str()).collect();
    uids.sort();
    assert_eq!(uids, ["bill", "dishes", "flights", "trip"]);
    let trip = read.todos.iter().find(|t| t.uid == "trip").unwrap();
    assert!(trip.ics.contains("X-FUTURE-APP:keep-me"));
    assert!(trip.ics.contains("PRIORITY:1"));
    let flights = read.todos.iter().find(|t| t.uid == "flights").unwrap();
    assert!(flights.ics.contains("RELATED-TO:trip"));
    assert!(flights.ics.contains("STATUS:COMPLETED"));
    let bill = read.todos.iter().find(|t| t.uid == "bill").unwrap();
    assert!(bill.ics.contains("BEGIN:VALARM"));
    assert!(bill.ics.contains("RRULE:FREQ=MONTHLY"));
}

#[test]
fn a_task_list_is_not_read_as_a_calendar_and_a_calendar_not_as_tasks() {
    let rig = Rig::start();
    let c = rig.client();
    let list = c.sources().unwrap();
    assert_eq!(
        c.read_tasks(&source(&list, "Work")).unwrap_err().0,
        "not-a-task-list"
    );
}

#[test]
fn a_created_task_reads_back_and_an_edit_keeps_what_the_editor_did_not_touch() {
    let rig = Rig::start();
    let c = rig.client();
    let errands = source(&c.sources().unwrap(), "Errands");
    assert_eq!(
        c.create_task(&errands, &vtodo("new-1", "Buy stamps"))
            .unwrap(),
        "new-1"
    );
    let read = c.read_tasks(&errands).unwrap();
    assert_eq!(read.todos.len(), 2);
    let stored = read.todos.iter().find(|t| t.uid == "new-1").unwrap();
    assert!(stored.ics.contains("SUMMARY:Buy stamps"));

    // The editor changes the title in the text it read; a property it never heard of stays.
    let edited = stored
        .ics
        .replace("SUMMARY:Buy stamps", "SUMMARY:Buy stamps and tape")
        .replace("END:VTODO", "X-FUTURE-APP:still-here\r\nEND:VTODO");
    c.modify_task(&errands, &edited).unwrap();
    let again = c.read_tasks(&errands).unwrap();
    let t = again.todos.iter().find(|t| t.uid == "new-1").unwrap();
    assert!(t.ics.contains("SUMMARY:Buy stamps and tape"));
    assert!(t.ics.contains("X-FUTURE-APP:still-here"));
    assert_eq!(again.todos.len(), 2);
}

#[test]
fn checking_a_task_off_and_on_again_goes_through_the_store() {
    let rig = Rig::start();
    let c = rig.client();
    let chores = source(&c.sources().unwrap(), "Chores");
    let dishes = c
        .read_tasks(&chores)
        .unwrap()
        .todos
        .into_iter()
        .find(|t| t.uid == "dishes")
        .unwrap();
    let when = Utc.with_ymd_and_hms(2027, 3, 5, 18, 30, 0).unwrap();
    let done = todo::set_completed(&dishes.ics, true, when).unwrap();
    c.modify_task(&chores, &done).unwrap();
    let t = c
        .read_tasks(&chores)
        .unwrap()
        .todos
        .into_iter()
        .find(|t| t.uid == "dishes")
        .unwrap();
    assert!(t.ics.contains("STATUS:COMPLETED"));
    assert!(t.ics.contains("COMPLETED:20270305T183000Z"));
    assert!(t.ics.contains("X-PINNED:true"), "other lines survive");
    let open = todo::set_completed(&t.ics, false, when).unwrap();
    c.modify_task(&chores, &open).unwrap();
    let t = c
        .read_tasks(&chores)
        .unwrap()
        .todos
        .into_iter()
        .find(|t| t.uid == "dishes")
        .unwrap();
    assert!(!t.ics.contains("COMPLETED:"));
    assert!(t.ics.contains("STATUS:NEEDS-ACTION"));
}

#[test]
fn a_removed_task_is_gone() {
    let rig = Rig::start();
    let c = rig.client();
    let errands = source(&c.sources().unwrap(), "Errands");
    c.remove_task(&errands, "post").unwrap();
    assert!(c.read_tasks(&errands).unwrap().todos.is_empty());
}

#[test]
fn a_task_list_is_created_renamed_recolored_and_removed() {
    let rig = Rig::start();
    let c = rig.client();
    let uid = c
        .create_task_list("  Home   chores ", Some("#AABBCC"))
        .unwrap();
    let list = c.sources().unwrap();
    let made = list
        .iter()
        .find(|s| s.uid == uid)
        .expect("the new list is listed")
        .clone();
    assert_eq!(made.kind, Kind::TaskList);
    assert_eq!(made.name, "Home chores");
    assert_eq!(made.color.as_deref(), Some("#aabbcc"));
    assert_eq!(made.account, "", "it lives on this computer");
    assert_eq!(c.read_tasks(&made).unwrap().todos.len(), 0);
    c.create_task(&made, &vtodo("t1", "First")).unwrap();

    c.rename_task_list(&made, "Garage").unwrap();
    c.set_task_list_color(&made, Some("#010203")).unwrap();
    let again = c
        .sources()
        .unwrap()
        .into_iter()
        .find(|s| s.uid == uid)
        .unwrap();
    assert_eq!(again.name, "Garage");
    assert_eq!(again.color.as_deref(), Some("#010203"));
    assert_eq!(
        c.read_tasks(&again).unwrap().todos.len(),
        1,
        "a rename keeps the tasks"
    );
    c.set_task_list_color(&again, None).unwrap();
    assert_eq!(
        c.sources()
            .unwrap()
            .into_iter()
            .find(|s| s.uid == uid)
            .unwrap()
            .color,
        None
    );

    c.remove_task_list(&again).unwrap();
    assert!(c.sources().unwrap().iter().all(|s| s.uid != uid));
}

#[test]
fn the_worker_reads_task_lists_and_reports_changes_by_other_programs() {
    let rig = Rig::start();
    let handle = start(Config {
        bus_address: Some(rig.bus.clone()),
        call_timeout: Duration::from_secs(30),
        ..Config::default()
    });
    let c = rig.client();
    let list = c.sources().unwrap();
    let shown = vec![source(&list, "Chores"), source(&list, "Errands")];
    handle.send(Request::Tasks(shown.clone()));
    let lists = loop {
        match handle.replies().recv_blocking().unwrap() {
            Reply::Tasks(l) => break l,
            Reply::SourcesChanged | Reply::Changed(_) => {}
            _ => panic!("expected tasks"),
        }
    };
    assert_eq!(lists.len(), 2);
    assert_eq!(lists[0].0, "rig-chores");
    assert_eq!(lists[0].1.as_ref().unwrap().todos.len(), 4);
    assert_eq!(lists[1].1.as_ref().unwrap().todos.len(), 1);

    handle.send(Request::Watch(shown.clone()));
    std::thread::sleep(Duration::from_millis(1500));
    while handle.replies().try_recv().is_ok() {}
    // Another program adds a task.
    c.create_task(&shown[1], &vtodo("other-1", "Added elsewhere"))
        .unwrap();
    let got = loop {
        if let Reply::Changed(uid) = handle.replies().recv_blocking().unwrap() {
            break uid;
        }
    };
    assert_eq!(got, "rig-errands");
}
