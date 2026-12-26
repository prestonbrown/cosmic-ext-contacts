//! Invitations as iCalendar text: the user's own answer on an event, and the guests of an event the user
//! organizes. A calendar whose server does the scheduling (CalDAV `calendar-auto-schedule`, which EDS
//! reports as the capability `save-schedules`) mails the other side when such a change is stored.

use crate::ical::Reply;
use crate::text::{split_line, unfold};
use crate::write::{self, top_level};

/// True for an address that can be written into ORGANIZER or ATTENDEE as it is.
pub fn is_address(text: &str) -> bool {
    let Some((name, domain)) = text.split_once('@') else {
        return false;
    };
    !name.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !text
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || ";:,\"<>".contains(c))
}

fn partstat(answer: Reply) -> &'static str {
    match answer {
        Reply::Accepted => "ACCEPTED",
        Reply::Declined => "DECLINED",
        Reply::Tentative => "TENTATIVE",
        Reply::Delegated => "DELEGATED",
        Reply::NeedsAction => "NEEDS-ACTION",
    }
}

/// The address of a top-level ORGANIZER or ATTENDEE line, without `mailto:`.
fn address_of<'a>(line: &'a str, property: &str) -> Option<&'a str> {
    if !top_level(line) {
        return None;
    }
    let (name, _, value) = split_line(line)?;
    let value = value.trim();
    let value = match value.get(..7) {
        Some(p) if p.eq_ignore_ascii_case("mailto:") => &value[7..],
        _ => value,
    };
    (name == property).then_some(value)
}

/// `line` with its PARTSTAT set and RSVP dropped; every other parameter stays as written.
fn answered(line: &str, answer: Reply) -> String {
    let Some((_, _, value)) = split_line(line) else {
        return line.to_string();
    };
    let head = &line[..line.len() - value.len() - 1];
    let mut parts: Vec<String> = vec![String::new()];
    let mut quoted = false;
    for c in head.chars() {
        quoted ^= c == '"';
        if c == ';' && !quoted {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("never empty").push(c);
        }
    }
    let named = |p: &str, n: &str| {
        p.split_once('=')
            .is_some_and(|(k, _)| k.eq_ignore_ascii_case(n))
    };
    let mut first = true;
    parts.retain(|p| {
        let keep = first || (!named(p, "PARTSTAT") && !named(p, "RSVP"));
        first = false;
        keep
    });
    parts.push(format!("PARTSTAT={}", partstat(answer)));
    format!("{}:{value}", parts.join(";"))
}

/// The components of `stored` (every component of one UID) that name `me` as a guest, each with that
/// answer set, and whether it is a moved instance. Empty when `me` is not invited.
pub fn with_answer(stored: &str, me: &str, answer: Reply) -> Vec<(bool, String)> {
    write::blocks_of(stored)
        .into_iter()
        .filter_map(|block| {
            let mut mine = false;
            let lines: Vec<String> = block
                .iter()
                .map(|l| {
                    if address_of(l, "ATTENDEE").is_some_and(|a| a.eq_ignore_ascii_case(me)) {
                        mine = true;
                        answered(l, answer)
                    } else {
                        l.clone()
                    }
                })
                .collect();
            mine.then(|| (write::has_rid(&block), write::plain(&lines)))
        })
        .collect()
}

/// Every component of `stored` with the answer of `me` where they are a guest; None when they are not invited.
pub(crate) fn answered_all(stored: &[String], me: &str, answer: Reply) -> Option<Vec<String>> {
    let mut invited = false;
    let all = write::component_texts(&stored.join("\r\n"));
    let all = all.into_iter().map(|(_, text)| {
        let mine = with_answer(&text, me, answer).pop();
        invited |= mine.is_some();
        mine.map_or(text, |(_, answered)| answered)
    });
    let all = all.collect();
    invited.then_some(all)
}

/// `component` (one VEVENT) with `guests` invited by `me`. Guests it has already keep their lines and
/// answers, the ones not listed go, and new ones are asked. With no guests left the event has no
/// organizer either. Alarms and everything else stay.
pub fn with_guests(component: &str, me: &str, guests: &[String]) -> Option<String> {
    let block = write::blocks_of(component).into_iter().next()?;
    let mut wanted: Vec<&str> = Vec::new();
    for g in guests {
        if !g.eq_ignore_ascii_case(me) && !wanted.iter().any(|w| w.eq_ignore_ascii_case(g)) {
            wanted.push(g);
        }
    }
    let mut kept: Vec<String> = Vec::new();
    let mut organizer = None;
    let mut mine = None;
    let mut lines: Vec<String> = Vec::new();
    for l in &block {
        if address_of(l, "ORGANIZER").is_some() {
            organizer = Some(l.clone());
        } else if let Some(address) = address_of(l, "ATTENDEE") {
            if address.eq_ignore_ascii_case(me) {
                mine = Some(l.clone());
            } else if let Some(i) = wanted.iter().position(|w| w.eq_ignore_ascii_case(address)) {
                wanted.remove(i);
                kept.push(l.clone());
            }
        } else {
            lines.push(l.clone());
        }
    }
    let mut people: Vec<String> = Vec::new();
    if !kept.is_empty() || !wanted.is_empty() {
        people.push(organizer.unwrap_or_else(|| format!("ORGANIZER:mailto:{me}")));
        people.push(mine.unwrap_or_else(|| {
            format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED:mailto:{me}")
        }));
        people.extend(kept);
        people.extend(wanted.iter().map(|w| {
            format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{w}")
        }));
    }
    let end = lines.len().checked_sub(1)?;
    lines.splice(end..end, people);
    Some(write::plain(&lines))
}

/// The folded text as one line per property, for comparing.
pub fn lines_of(component: &str) -> Vec<String> {
    unfold(component)
        .into_iter()
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENT: &str = "BEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Review\r\n\
ORGANIZER;CN=\"Reyes; Tomas\":mailto:tomas@example.test\r\n\
ATTENDEE;CN=\"Reyes; Tomas\";PARTSTAT=ACCEPTED:mailto:tomas@example.test\r\n\
ATTENDEE;CN=River;RSVP=TRUE;PARTSTAT=NEEDS-ACTION;ROLE=REQ-PARTICIPANT:MAILTO:River@Example.test\r\n\
BEGIN:VALARM\r\nACTION:EMAIL\r\nATTENDEE:mailto:river@example.test\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\n\
END:VEVENT\r\n";

    #[test]
    fn only_the_users_own_line_takes_the_answer() {
        let out = with_answer(EVENT, "river@example.test", Reply::Tentative);
        assert_eq!(out.len(), 1);
        assert!(!out[0].0);
        let lines = lines_of(&out[0].1);
        assert!(lines.contains(
            &"ATTENDEE;CN=River;ROLE=REQ-PARTICIPANT;PARTSTAT=TENTATIVE:MAILTO:River@Example.test"
                .to_string()
        ), "{lines:?}");
        assert!(lines.contains(
            &"ATTENDEE;CN=\"Reyes; Tomas\";PARTSTAT=ACCEPTED:mailto:tomas@example.test".to_string()
        ));
        // The alarm's own recipient is not a guest.
        assert!(lines.contains(&"ATTENDEE:mailto:river@example.test".to_string()));
    }

    #[test]
    fn an_event_that_does_not_invite_the_user_is_left_out() {
        assert!(with_answer(EVENT, "lena@example.test", Reply::Accepted).is_empty());
    }

    #[test]
    fn guests_are_added_and_removed_around_the_answers_already_given() {
        let out = with_guests(
            EVENT,
            "tomas@example.test",
            &[
                "lena@example.test".into(),
                "Lena@example.test".into(),
                "tomas@example.test".into(),
            ],
        )
        .unwrap();
        let lines = lines_of(&out);
        let people: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("ATTENDEE") || l.starts_with("ORGANIZER"))
            .collect();
        assert_eq!(
            people,
            [
                "ATTENDEE:mailto:river@example.test",
                "ORGANIZER;CN=\"Reyes; Tomas\":mailto:tomas@example.test",
                "ATTENDEE;CN=\"Reyes; Tomas\";PARTSTAT=ACCEPTED:mailto:tomas@example.test",
                "ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:lena@example.test",
            ]
        );
    }

    #[test]
    fn a_first_guest_makes_the_user_the_organizer_and_the_last_one_leaving_ends_it() {
        let plain = "BEGIN:VEVENT\r\nUID:a\r\nEND:VEVENT\r\n";
        let invited = with_guests(plain, "me@example.test", &["bo@example.test".into()]).unwrap();
        assert_eq!(
            lines_of(&invited),
            [
                "BEGIN:VEVENT",
                "UID:a",
                "ORGANIZER:mailto:me@example.test",
                "ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=ACCEPTED:mailto:me@example.test",
                "ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:bo@example.test",
                "END:VEVENT",
            ]
        );
        let none = with_guests(&invited, "me@example.test", &[]).unwrap();
        assert_eq!(lines_of(&none), ["BEGIN:VEVENT", "UID:a", "END:VEVENT"]);
    }

    #[test]
    fn an_address_cannot_carry_line_breaks_or_parameters() {
        assert!(is_address("bo@example.test"));
        for bad in [
            "bo",
            "@x",
            "bo@",
            "a@b@c",
            "a b@c",
            "a@c\r\nX:1",
            "a;b@c",
            "a:b@c",
            "<a@c>",
        ] {
            assert!(!is_address(bad), "{bad:?}");
        }
    }
}
