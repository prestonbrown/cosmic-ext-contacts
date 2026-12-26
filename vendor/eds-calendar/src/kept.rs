//! What of an edit a server took and did not keep.
//!
//! A server may write any text in its own way, and other people may write after an edit, so a field that says something
//! new is no loss. One is lost when it says what it said before the edit, or nothing.

use chrono_tz::Tz;

use crate::alarm;
use crate::client::Error;
use crate::held::{series_event, text_of};
use crate::ical::parse_events;
use crate::steps::{Move, parts, same_dates};

/// The start of the error of a change that is on the server but for some of its fields; their names follow.
pub(crate) const PARTLY_KEPT: &str = "partly-kept: ";

/// The fields of an edit: the property, and its name in the error.
const TEXTS: [(&str, &str); 3] = [
    ("SUMMARY", "title"),
    ("LOCATION", "place"),
    ("DESCRIPTION", "notes"),
];

/// The error that names `fields`; None when there are none.
pub(crate) fn partly_kept(fields: &[&str]) -> Option<Error> {
    (!fields.is_empty()).then(|| Error(format!("{PARTLY_KEPT}{}", fields.join(","))))
}

impl Error {
    /// The fields that the server did not keep of a change that is saved otherwise: `title`, `place`, `notes`, `alerts`
    /// and `time`. Empty for any other error.
    pub fn not_kept_fields(&self) -> Vec<&str> {
        let fields = self.0.strip_prefix(PARTLY_KEPT);
        fields.map_or(Vec::new(), |f| f.split(',').collect())
    }
}

/// The names of the fields that turning `before` into `plan` changes and `held` lacks. `back` leads from the
/// RECURRENCE-IDs of `plan` to those of `before`. Days that are missing do not count.
pub(crate) fn lost_fields(
    before: &[String],
    plan: &[String],
    back: &[Move],
    held: &[String],
) -> Vec<&'static str> {
    let (before, plan, held) = (parts(before), parts(plan), parts(held));
    let zone = series_event(&held).map_or(Tz::UTC, |e| e.tz);
    let mut trios: Vec<(Option<&str>, &str, &str)> = Vec::new();
    if let Some((plan, held)) = plan.series.as_deref().zip(held.series.as_deref()) {
        trios.push((before.series.as_deref(), plan, held));
    }
    for day in &plan.days {
        let from = back.iter().find(|(to, _)| *to == day.rid);
        let from = from.map_or(&day.rid, |(_, from)| from);
        let was = before.days.iter().find(|d| d.rid == *from);
        if let Some(held) = held.day_at(&day.rid, zone) {
            trios.push((was.map(|d| d.text.as_str()), &day.text, &held.text));
        }
    }
    let lost = |f: &dyn Fn(Option<&str>, &str, &str) -> bool| {
        trios.iter().any(|(was, plan, held)| f(*was, plan, held))
    };
    let mut names = Vec::new();
    for (property, name) in TEXTS {
        if lost(&|was, plan, held| {
            let was = was.and_then(|t| text_of(t, property));
            let (plan, held) = (text_of(plan, property), text_of(held, property));
            was != plan && held != plan && (held == was || held.is_none())
        }) {
            names.push(name);
        }
    }
    if lost(&|was, plan, held| {
        let was = was.map_or(Vec::new(), alerts);
        let (plan, left) = (alerts(plan), alerts(held));
        // A server can write an alert in a way that an editor leaves alone.
        let none = !held.contains("BEGIN:VALARM");
        was != plan && left != plan && (none || (left == was && !was.is_empty()))
    }) {
        names.push("alerts");
    }
    if lost(&|was, plan, held| {
        was.is_some_and(|was| {
            !same_dates(was, plan) && !same_dates(plan, held) && same_dates(was, held)
        })
    }) {
        names.push("time");
    }
    names
}

/// The times of a component's alerts before its start.
fn alerts(component: &str) -> Vec<chrono::Duration> {
    let event = parse_events(component, Tz::UTC).into_iter().next();
    event.map_or(Vec::new(), |e| alarm::editable(&e.alarms))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(lines: &str) -> Vec<String> {
        vec![format!(
            "BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270308T090000Z\r\n{lines}END:VEVENT\r\n"
        )]
    }

    fn lost(before: &str, plan: &str, held: &str) -> Vec<&'static str> {
        lost_fields(&event(before), &event(plan), &[], &event(held))
    }

    #[test]
    fn a_field_that_is_gone_or_as_before_is_lost() {
        let (old, new) = ("DESCRIPTION:Old\r\n", "DESCRIPTION:New\r\n");
        assert_eq!(lost(old, new, ""), ["notes"]);
        assert_eq!(lost(old, new, old), ["notes"]);
        assert_eq!(lost(old, "", old), ["notes"]);
        assert_eq!(lost("", new, new), [""; 0]);
        // The edit did not touch it.
        assert_eq!(lost(old, old, ""), [""; 0]);
        let both = "SUMMARY:B\r\nLOCATION:Hall\r\n";
        assert_eq!(
            lost("SUMMARY:A\r\n", both, "SUMMARY:A\r\n"),
            ["title", "place"]
        );
    }

    #[test]
    fn a_text_the_server_writes_its_own_way_is_not_lost() {
        let new = "DESCRIPTION:Bring two\\ntowels & soap  \r\n";
        for held in [
            "DESCRIPTION:Bring two\\n towels &amp\\; soap\r\n",
            "DESCRIPTION:Bring two\r\n  towels & soap\r\nX-MARK:1\r\n",
            "DESCRIPTION:<p>Bring two towels</p>\r\n",
        ] {
            assert_eq!(lost("DESCRIPTION:Old\r\n", new, held), [""; 0], "{held}");
        }
        assert_eq!(lost("SUMMARY:A\r\n", "", "SUMMARY:(No title)\r\n"), [""; 0]);
        // Only blanks were typed.
        assert_eq!(lost("", "DESCRIPTION:  \r\n", ""), [""; 0]);
    }

    #[test]
    fn alerts_and_times_count_too() {
        let alert = "BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\n";
        assert_eq!(lost("", alert, ""), ["alerts"]);
        assert_eq!(lost(alert, "", alert), ["alerts"]);
        let marked = alert.replace("TRIGGER", "X-MARK:1\r\nTRIGGER");
        assert_eq!(lost("", alert, &marked), [""; 0]);
        let absolute = alert.replace(":-PT10M", ";VALUE=DATE-TIME:20270308T085000Z");
        assert_eq!(lost("", alert, &absolute), [""; 0]);
        let at = |hour: &str| {
            vec![format!(
                "BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270308T{hour}0000Z\r\nEND:VEVENT\r\n"
            )]
        };
        let times = |held: &str| lost_fields(&at("09"), &at("10"), &[], &at(held));
        assert_eq!(times("09"), ["time"]);
        assert_eq!(times("10"), [""; 0]);
        assert_eq!(times("11"), [""; 0]);
    }
}
