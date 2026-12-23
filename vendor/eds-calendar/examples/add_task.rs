//! Adds one task to the task list named `LIST`, for GUI checks (another program changing the list while a
//! window is open): `add_task LIST TITLE`.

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
    let uid = format!("added-{}", std::process::id());
    let ics = format!(
        "BEGIN:VTODO\r\nUID:{uid}\r\nDTSTAMP:20270301T080000Z\r\nSUMMARY:{}\r\nEND:VTODO\r\n",
        a[2]
    );
    client.create_task(&source, &ics).expect("created");
}
