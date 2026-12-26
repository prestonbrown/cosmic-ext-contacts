//! Changing and removing a task that someone else has changed since it was read (`tools/test-eds.sh test`): another
//! program on the same EDS, and another device whose change is on the server and not yet in EDS.

mod common;

use std::time::Duration;

use common::{Rig, Server, caldav, dav_source, source, wait};
use eds_calendar::{
    Client, Config, Error, Handle, Request, Source, TASK_CHANGED, TASK_GONE, start,
};

const TASK: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//rig//EN\r\nBEGIN:VTODO\r\nUID:todo\r\n\
DTSTAMP:20270301T080000Z\r\nSUMMARY:Old\r\nDUE;VALUE=DATE:20270310\r\nX-OTHER-APP;X-A=\"b:c\":a\\,b\r\n\
STATUS:NEEDS-ACTION\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

struct Place {
    // Dropped before the rig, whose folder it is in.
    server: Server,
    client: Client,
    source: Source,
    /// Keeps the list open, as an app does. EDS asks the server for news when a list is opened anew.
    _watch: Handle,
    _rig: Rig,
}

fn remote() -> Place {
    let rig = Rig::start();
    let (server, port) = caldav(&rig, "todo", TASK, &["--tasks"]);
    let (client, source) = dav_source(&rig, "rig-dav", "Server", "Task List", &port, "");
    wait("task", || {
        let read = client.read_tasks(&source).ok()?;
        (read.todos.len() == 1).then_some(())
    });
    let watch = start(Config {
        bus_address: Some(rig.bus.clone()),
        ..Config::default()
    });
    watch.send(Request::Watch(vec![source.clone()]));
    std::thread::sleep(Duration::from_millis(1500));
    Place {
        server,
        client,
        source,
        _watch: watch,
        _rig: rig,
    }
}

impl Place {
    fn control(&self, name: &str, text: &str) {
        std::fs::write(self.server.dir.join(name), text).unwrap();
    }

    /// Another device puts `new` in place of `old`, just before the next write from here arrives.
    fn elsewhere(&self, old: &str, new: &str) {
        self.control("before", &format!("1|{old}=>{new}"));
    }

    fn on_server(&self) -> Option<String> {
        std::fs::read_to_string(self.server.dir.join("todo.ics")).ok()
    }

    /// The lines of the task on the server that matter here.
    fn says(&self) -> String {
        lines(&self.on_server().expect("the task is on the server"))
    }

    fn requests(&self, method: &str) -> usize {
        let all = std::fs::read_to_string(self.server.dir.join("requests")).unwrap();
        all.lines().filter(|l| l.starts_with(method)).count()
    }
}

fn lines(text: &str) -> String {
    let text = text.replace("\r\n ", "");
    let mut all: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("SUMMARY") || l.starts_with("DUE"))
        .collect();
    all.sort_unstable();
    all.join(" ")
}

fn stored(client: &Client, source: &Source, uid: &str) -> Option<String> {
    let all = client.read_tasks(source).unwrap().todos;
    all.into_iter().find(|t| t.uid == uid).map(|t| t.ics)
}

/// Makes `line`, by its name, the one of the text.
fn with(text: &str, line: &str) -> String {
    let name = &line[..line.find([':', ';']).unwrap()];
    let changed = text.lines().map(|l| {
        let same = l.starts_with(name) && l[name.len()..].starts_with([':', ';']);
        if same { line } else { l }
    });
    changed.map(|l| format!("{}\r\n", l.trim_end())).collect()
}

/// An edit of the title alone, made from a task titled Old.
fn title(client: &Client, source: &Source, uid: &str, new: &str) -> Result<(), Error> {
    client.change_task(source, uid, &mut |now| {
        if !now.contains("SUMMARY:Old") && !now.contains("SUMMARY:Post the parcel") {
            return Err(Error(TASK_CHANGED.into()));
        }
        Ok(Some(with(now, &format!("SUMMARY:{new}"))))
    })
}

#[test]
fn a_change_is_made_from_the_task_as_it_is_now() {
    let rig = Rig::start();
    let c = rig.client();
    let errands = source(&c.sources().unwrap(), "Errands");
    let read = stored(&c, &errands, "post").unwrap();
    // Another program sets a priority after this one has read the task.
    let other = read.replace("STATUS", "PRIORITY:1\r\nSTATUS");
    rig.client().modify_task(&errands, &other).unwrap();
    title(&c, &errands, "post", "New").unwrap();
    let now = stored(&c, &errands, "post").unwrap();
    assert!(now.contains("SUMMARY:New") && now.contains("PRIORITY:1"));

    // It takes the task away.
    rig.client().remove_task(&errands, "post").unwrap();
    let e = title(&c, &errands, "post", "Newer").unwrap_err();
    assert_eq!(e.0, TASK_GONE);
    assert_eq!(stored(&c, &errands, "post"), None);
    c.remove_task_if(&errands, "post", &mut |_| false).unwrap();
}

#[test]
fn a_change_of_another_device_that_eds_has_not_seen_stays() {
    let p = remote();
    p.elsewhere("20270310", "20270320");
    title(&p.client, &p.source, "todo", "New").unwrap();
    assert_eq!(p.says(), "DUE;VALUE=DATE:20270320 SUMMARY:New");
    let held = stored(&p.client, &p.source, "todo").unwrap();
    assert_eq!(lines(&held), "DUE;VALUE=DATE:20270320 SUMMARY:New");
    let on_server = p.on_server().unwrap().replace("\r\n ", "");
    assert!(on_server.contains("X-OTHER-APP;X-A=\"b:c\":a\\,b\r\n"));
}

#[test]
fn a_change_that_another_device_got_ahead_of_is_not_written() {
    let p = remote();
    p.elsewhere("SUMMARY:Old", "SUMMARY:Theirs");
    let e = title(&p.client, &p.source, "todo", "Mine").unwrap_err();
    assert_eq!(e.0, TASK_CHANGED);
    assert_eq!(p.says(), "DUE;VALUE=DATE:20270310 SUMMARY:Theirs");
    // The list shows it from then on, so the next edit is made from it.
    let held = stored(&p.client, &p.source, "todo").unwrap();
    assert!(held.contains("SUMMARY:Theirs"));
}

#[test]
fn a_task_removed_by_another_device_is_not_brought_back() {
    let p = remote();
    std::fs::remove_file(p.server.dir.join("todo.ics")).unwrap();
    let e = title(&p.client, &p.source, "todo", "New").unwrap_err();
    assert_eq!(e.0, TASK_GONE);
    assert_eq!(p.on_server(), None);
    wait("the list without it", || {
        stored(&p.client, &p.source, "todo").is_none().then_some(())
    });
}

#[test]
fn a_removal_leaves_a_task_that_another_device_changed() {
    let p = remote();
    p.control("todo.ics", &with(TASK, "SUMMARY:Theirs"));
    let mut same = |now: &str| now.contains("SUMMARY:Old");
    let e = p.client.remove_task_if(&p.source, "todo", &mut same);
    assert_eq!(e.unwrap_err().0, TASK_CHANGED);
    assert_eq!(p.says(), "DUE;VALUE=DATE:20270310 SUMMARY:Theirs");
}

#[test]
fn a_removal_takes_a_task_whose_change_it_does_not_mind() {
    let p = remote();
    let mut same = |now: &str| now.contains("SUMMARY:Old");
    p.control("todo.ics", &with(TASK, "DUE;VALUE=DATE:20270320"));
    p.client
        .remove_task_if(&p.source, "todo", &mut same)
        .unwrap();
    assert_eq!(p.on_server(), None);
    assert_eq!(stored(&p.client, &p.source, "todo"), None);
}

#[test]
fn a_task_that_both_removed_is_gone() {
    let p = remote();
    std::fs::remove_file(p.server.dir.join("todo.ics")).unwrap();
    let removed = p.client.remove_task_if(&p.source, "todo", &mut |_| true);
    assert_eq!(removed, Ok(()));
    assert_eq!(stored(&p.client, &p.source, "todo"), None);
}

#[test]
fn a_write_asks_the_server_for_nothing_but_the_write() {
    let p = remote();
    let settled = || {
        std::thread::sleep(Duration::from_secs(2));
        ["PUT", "GET", "PROPFIND", "REPORT"].map(|m| p.requests(m))
    };
    // What EDS asks by itself when a list is opened counts for both.
    let asks = |write: &dyn Fn()| {
        let before = settled();
        write();
        let after = settled();
        [0, 1, 2, 3].map(|i| after[i] - before[i])
    };
    let text = stored(&p.client, &p.source, "todo").unwrap();
    let blind = asks(&|| p.client.modify_task(&p.source, &text).unwrap());
    let looked = asks(&|| title(&p.client, &p.source, "todo", "New").unwrap());
    assert_eq!(looked, blind);
    assert_eq!(looked[..2], [1, 0]);
    // Nothing to write is no request at all.
    p.client
        .change_task(&p.source, "todo", &mut |_| Ok(None))
        .unwrap();
    assert_eq!(settled()[0], 2);
}

#[test]
fn an_edit_right_after_another_stays_on_a_server_whose_reads_are_behind() {
    let p = remote();
    p.control("noetag", "");
    p.control("lag", "2");
    title(&p.client, &p.source, "todo", "New").unwrap();
    let due = "DUE;VALUE=DATE:20270320";
    let mut make = |now: &str| Ok(Some(with(now, due)));
    p.client.change_task(&p.source, "todo", &mut make).unwrap();
    assert_eq!(p.says(), format!("{due} SUMMARY:New"));
    // What the server had before is not taken for someone else's change.
    let mut again = |now: &str| match now.contains(due) {
        true => Ok(Some(with(now, "SUMMARY:Newer"))),
        false => Err(Error(TASK_CHANGED.into())),
    };
    p.client.change_task(&p.source, "todo", &mut again).unwrap();
    assert_eq!(p.says(), format!("{due} SUMMARY:Newer"));
}

/// How long the look before a write takes in a long list: `cargo test ... -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement"]
fn the_look_before_a_write_in_a_long_list() {
    let rig = Rig::start();
    let c = rig.client();
    let errands = source(&c.sources().unwrap(), "Errands");
    for n in 0..3000 {
        let text = with(TASK, &format!("UID:n{n}"));
        c.create_task(&errands, &text).unwrap();
    }
    let median = |f: &mut dyn FnMut()| {
        let mut all: Vec<_> = (0..41)
            .map(|_| {
                let at = std::time::Instant::now();
                f();
                at.elapsed()
            })
            .collect();
        all.sort();
        all[20]
    };
    let text = stored(&c, &errands, "n1500").unwrap();
    let blind = median(&mut || c.modify_task(&errands, &text).unwrap());
    let looked = median(&mut || {
        let mut same = |now: &str| Ok(Some(now.to_string()));
        c.change_task(&errands, "n1500", &mut same).unwrap()
    });
    eprintln!("3000 tasks: {blind:?} without the look, {looked:?} with it");
}
