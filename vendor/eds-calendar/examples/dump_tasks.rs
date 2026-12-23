//! Prints the tasks of the list named `LIST` as `uid|summary|status` lines, for GUI checks: `dump_tasks LIST`.

use std::time::Duration;

use eds_calendar::{Client, Kind};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let client = Client::connect(None, Duration::from_secs(20)).expect("the bus");
    let source = client
        .sources()
        .expect("sources")
        .into_iter()
        .find(|s| s.kind == Kind::TaskList && s.name == a[1])
        .expect("a task list with that name");
    for t in client.read_tasks(&source).expect("tasks").todos {
        let value = |name: &str| {
            t.ics
                .lines()
                .find_map(|l| l.trim_end().strip_prefix(name))
                .unwrap_or("")
                .to_string()
        };
        println!("{}|{}|{}", t.uid, value("SUMMARY:"), value("STATUS:"));
    }
}
