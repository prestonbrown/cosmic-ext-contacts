//! Tasks (VTODO) as the text EDS stores. The crate does not interpret a task's fields: a task app
//! reads and writes whole VTODO texts, so properties it does not know travel through unchanged. What lives
//! here is what every caller needs without a task model: finding a task's UID, cutting the VTODO out of a
//! calendar wrapper, and checking a task off or on without touching any other line.

use chrono::{DateTime, Utc};

use crate::text::{split_line, unfold};

/// One task as EDS holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RawTodo {
    pub uid: String,
    /// The text EDS returned: a VTODO, possibly inside a VCALENDAR with its time zones.
    pub ics: String,
}

/// One task list's tasks.
#[derive(Debug, Clone, Default)]
pub struct TaskRead {
    pub todos: Vec<RawTodo>,
    /// False for a task list EDS says cannot be changed.
    pub writable: bool,
}

/// The lines of the first VTODO, from its BEGIN to its END, unfolded.
fn todo_lines(ics: &str) -> Option<Vec<String>> {
    let mut depth = 0usize;
    let mut out: Vec<String> = Vec::new();
    for line in unfold(ics) {
        let upper = line.to_ascii_uppercase();
        if depth == 0 {
            if upper == "BEGIN:VTODO" {
                depth = 1;
                out.push(line);
            }
            continue;
        }
        out.push(line);
        if upper.starts_with("BEGIN:") {
            depth += 1;
        } else if upper.starts_with("END:") {
            depth -= 1;
            if depth == 0 {
                return Some(out);
            }
        }
    }
    None
}

/// The value of the first property `name` (upper case) of the first VTODO in `ics`, as written. One of an alarm does not
/// count.
pub(crate) fn value_of(ics: &str, name: &str) -> Option<String> {
    let mut depth = 0usize;
    for line in todo_lines(ics)? {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
        } else if upper.starts_with("END:") {
            depth -= 1;
        } else if depth == 1
            && let Some(rest) = upper.strip_prefix(name)
            && rest.starts_with([':', ';'])
        {
            let (_, _, value) = split_line(&line)?;
            return Some(value.trim().to_string());
        }
    }
    None
}

/// The UID of the first VTODO in `ics`.
pub fn uid_of(ics: &str) -> Option<String> {
    value_of(ics, "UID")
}

/// The UID a new task is stored under: the one EDS answered with, else the one that was sent.
pub(crate) fn stored_uid(sent: String, given: Vec<String>) -> String {
    given
        .into_iter()
        .next()
        .filter(|uid| !uid.is_empty())
        .unwrap_or(sent)
}

/// The first VTODO alone, with CRLF line ends, as `CreateObjects` and `ModifyObjects` take it.
pub fn component_of(ics: &str) -> Option<String> {
    let lines = todo_lines(ics)?;
    let mut s = lines.join("\r\n");
    s.push_str("\r\n");
    Some(s)
}

fn stamp(t: DateTime<Utc>) -> String {
    t.format("%Y%m%dT%H%M%SZ").to_string()
}

/// The first VTODO with its completion set to `done` at `when`: STATUS, COMPLETED and PERCENT-COMPLETE are
/// replaced and every other line, alarms included, is kept. Done writes STATUS:COMPLETED, the COMPLETED time
/// and PERCENT-COMPLETE:100; not done writes STATUS:NEEDS-ACTION and nothing else.
pub fn set_completed(ics: &str, done: bool, when: DateTime<Utc>) -> Option<String> {
    let lines = todo_lines(ics)?;
    let mut out: Vec<String> = Vec::new();
    let mut depth = 0usize;
    let last = lines.len() - 1;
    for (i, line) in lines.into_iter().enumerate() {
        let upper = line.to_ascii_uppercase();
        if upper.starts_with("BEGIN:") {
            depth += 1;
        } else if upper.starts_with("END:") {
            depth -= 1;
        } else if depth == 1 {
            let name = upper.split([':', ';']).next().unwrap_or("");
            if matches!(name, "STATUS" | "COMPLETED" | "PERCENT-COMPLETE") {
                continue;
            }
        }
        if i == last {
            if done {
                out.push("STATUS:COMPLETED".into());
                out.push(format!("COMPLETED:{}", stamp(when)));
                out.push("PERCENT-COMPLETE:100".into());
            } else {
                out.push("STATUS:NEEDS-ACTION".into());
            }
        }
        out.push(line);
    }
    let mut s = out.join("\r\n");
    s.push_str("\r\n");
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const WRAPPED: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\nTZID:X\r\nEND:VTIMEZONE\r\nBEGIN:VTODO\r\nUID:abc@x\r\nSUMMARY:Pay the\r\n  bill\r\nSTATUS:NEEDS-ACTION\r\nX-KEEP;A=b:yes\r\nBEGIN:VALARM\r\nUID:alarm-1\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

    #[test]
    fn the_uid_is_the_tasks_not_an_alarms_or_a_calendars() {
        assert_eq!(uid_of(WRAPPED).as_deref(), Some("abc@x"));
        assert_eq!(uid_of("BEGIN:VEVENT\r\nUID:e\r\nEND:VEVENT\r\n"), None);
        assert_eq!(
            uid_of("BEGIN:VTODO\r\nuid:Low@x\r\nEND:VTODO\r\n").as_deref(),
            Some("Low@x")
        );
    }

    #[test]
    fn a_new_task_has_the_uid_the_server_gave_it() {
        let uid = |given: &[&str]| {
            stored_uid("mine".into(), given.iter().map(|s| s.to_string()).collect())
        };
        assert_eq!(uid(&["servers-own"]), "servers-own");
        assert_eq!(uid(&[""]), "mine");
        assert_eq!(uid(&[]), "mine");
    }

    #[test]
    fn the_component_is_cut_out_whole_with_its_alarm() {
        let c = component_of(WRAPPED).unwrap();
        assert!(c.starts_with("BEGIN:VTODO\r\nUID:abc@x\r\nSUMMARY:Pay the bill\r\n"));
        assert!(c.ends_with("END:VALARM\r\nEND:VTODO\r\n"));
        assert!(!c.contains("VTIMEZONE") && !c.contains("VCALENDAR"));
    }

    #[test]
    fn checking_off_replaces_the_completion_lines_and_keeps_the_rest() {
        let when = Utc.with_ymd_and_hms(2027, 3, 2, 12, 0, 0).unwrap();
        let c = set_completed(WRAPPED, true, when).unwrap();
        assert_eq!(
            c,
            "BEGIN:VTODO\r\nUID:abc@x\r\nSUMMARY:Pay the bill\r\nX-KEEP;A=b:yes\r\nBEGIN:VALARM\r\nUID:alarm-1\r\nACTION:DISPLAY\r\nEND:VALARM\r\nSTATUS:COMPLETED\r\nCOMPLETED:20270302T120000Z\r\nPERCENT-COMPLETE:100\r\nEND:VTODO\r\n"
        );
    }

    #[test]
    fn checking_on_again_drops_completed_and_percent() {
        let done = "BEGIN:VTODO\r\nUID:u\r\nSTATUS:COMPLETED\r\nCOMPLETED:20270302T120000Z\r\nPERCENT-COMPLETE:100\r\nEND:VTODO\r\n";
        let c = set_completed(done, false, Utc::now()).unwrap();
        assert_eq!(
            c,
            "BEGIN:VTODO\r\nUID:u\r\nSTATUS:NEEDS-ACTION\r\nEND:VTODO\r\n"
        );
    }

    #[test]
    fn a_status_inside_an_alarm_is_not_touched() {
        let t =
            "BEGIN:VTODO\r\nUID:u\r\nBEGIN:VALARM\r\nSTATUS:KEEP\r\nEND:VALARM\r\nEND:VTODO\r\n";
        let c = set_completed(t, false, Utc::now()).unwrap();
        assert!(c.contains("BEGIN:VALARM\r\nSTATUS:KEEP\r\nEND:VALARM"));
    }
}
