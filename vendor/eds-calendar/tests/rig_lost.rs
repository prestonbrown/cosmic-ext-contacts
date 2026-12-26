//! Edits that a server answers and then does not show, or keeps only in part, on the private EDS of
//! `tools/test-eds.sh`: none is called saved and is gone. Run with `tools/test-eds.sh test --test rig_lost`.

mod common;

use std::time::Duration;

use common::ME;
use common::edits::{KINDS, Kind::*};
use common::edits::{
    Kind, answer, answers_within, edit, put, saved_as, send, shown, stored, title_and_hour, worker,
};
use common::gym::{Place, guests, gym, plain, remote};
use eds_calendar::ical::Reply;
use eds_calendar::{Handle, Op, Saved};

/// Runs `f` for a kind of event on a server that answers with an ETag, or one that does not, for each of `cases`.
fn each(cases: &[(Kind, bool)], f: impl Fn(&Place, Kind, &str)) {
    let at = remote();
    for (kind, etag) in cases {
        if !etag {
            at.control("noetag", Some(""));
        }
        put(&at, stored(*kind));
        f(&at, *kind, &format!("{kind:?}, ETag {etag}"));
        at.remove("gym");
        if !etag {
            at.control("noetag", None);
        }
    }
}

/// Where a save has to be found on the server. EDS keeps what it sent of an event without changed days when it gets an
/// ETag, and a plain series is written like a single event.
const LOOKED_FOR: [(Kind, bool); 3] = [(WithDays, true), (Single, false), (WithDays, false)];

fn ok(ids: &[u64]) -> Vec<String> {
    ids.iter().map(|id| format!("{id}: ok")).collect()
}

/// The answers until the write `last` has one.
fn answers_to(worker: &Handle, last: u64) -> Vec<String> {
    let mut all = Vec::new();
    loop {
        let a = answer(worker);
        all.push(format!("{}: {}", a.id, saved_as(&a.result)));
        if a.id == last {
            return all;
        }
    }
}

/// EDS has what the server has, and the made-up server is an ordinary one again.
fn settle(at: &Place) {
    at.control("lag", None);
    common::wait("reads", || {
        at.client.refresh(&at.source).unwrap();
        (at.stored("gym") == at.held("gym")).then_some(())
    });
}

/// The reads and lists stay behind for a while after a save. The second edit is sent with the first, or made from what
/// the window shows then.
#[test]
fn a_title_stays_when_the_hour_is_changed_right_after_it() {
    each(&LOOKED_FOR, |at, kind, what| {
        let worker = worker(at);
        let from = shown(at, &worker);
        at.control("lag", Some("1.5 first"));
        send(&worker, 1, edit(at, &from, 0, "New", ""));
        assert_eq!(answers_to(&worker, 1), ok(&[1]), "{what}");
        let now = shown(at, &worker);
        assert_eq!(now.summary, "New", "{what}");
        send(&worker, 2, edit(at, &now, 1, "New", ""));
        assert_eq!(answers_to(&worker, 2), ok(&[2]), "{what}");
        // Made from what the window showed before that.
        send(&worker, 3, edit(at, &now, 0, "Newer", ""));
        assert_eq!(answers_to(&worker, 3), ok(&[3]), "{what}");
        assert_eq!(at.held("gym"), title_and_hour(kind, "Newer", 1), "{what}");
        let later = answers_within(&worker, Duration::from_secs(2));
        assert_eq!(later, [""; 0], "{what}");
        settle(at);
    });
}

/// After each write the server shows the event from before the first one for a while.
#[test]
fn edits_that_wait_together_stay_on_a_server_that_goes_back() {
    each(&LOOKED_FOR, |at, kind, what| {
        let worker = worker(at);
        let from = shown(at, &worker);
        at.control("lag", Some("1.5 base"));
        send(&worker, 1, edit(at, &from, 1, "Gym", ""));
        assert_eq!(answers_to(&worker, 1), ok(&[1]), "{what}");
        let now = shown(at, &worker);
        send(&worker, 2, edit(at, &now, 0, "New", ""));
        send(&worker, 3, edit(at, &now, 1, "Gym", ""));
        assert_eq!(answers_to(&worker, 3), ok(&[2, 3]), "{what}");
        let later = answers_within(&worker, Duration::from_secs(2));
        assert_eq!(later, [""; 0], "{what}");
        assert_eq!(at.held("gym"), title_and_hour(kind, "New", 2), "{what}");
        settle(at);
    });
}

/// The same server for longer than anyone looks: both edits are said to be gone, and nothing is made from the old event.
#[test]
fn edits_on_a_server_that_stays_with_an_old_event_are_not_called_saved() {
    let at = remote();
    put(&at, stored(WithDays));
    let worker = worker(&at);
    let from = shown(&at, &worker);
    send(&worker, 1, edit(&at, &from, 1, "Gym", ""));
    assert_eq!(answers_to(&worker, 1), ok(&[1]));
    at.control("lag", Some("60 base"));
    let now = shown(&at, &worker);
    send(&worker, 2, edit(&at, &now, 0, "New", ""));
    assert_eq!(answers_to(&worker, 2), ok(&[2]));
    let puts = at.puts().len();
    send(&worker, 3, edit(&at, &now, 1, "Gym", ""));
    assert_eq!(answers_to(&worker, 3), ["2: not-kept", "3: not-kept"]);
    assert_eq!(at.puts().len(), puts);
}

/// The server leaves the notes out and then refuses, so the event is as it was. The next edit is made at once.
#[test]
fn a_failed_save_that_left_nothing_does_not_hold_up_the_next_one() {
    let at = remote();
    at.control("noetag", Some(""));
    put(&at, stored(WithDays));
    let worker = worker(&at);
    let from = shown(&at, &worker);
    at.control("drop", Some("DESCRIPTION"));
    at.control("allow", Some("1"));
    send(&worker, 1, edit(&at, &from, 0, "Gym", "Bring a towel"));
    assert!(answer(&worker).result.is_err());
    at.control("allow", None);
    at.control("drop", None);
    assert_eq!(at.held("gym"), plain(&stored(WithDays)));
    let asked = std::time::Instant::now();
    send(&worker, 2, edit(&at, &from, 0, "New", ""));
    assert_eq!(answers_to(&worker, 2), ok(&[2]));
    let took = asked.elapsed();
    assert!(took < Duration::from_secs(3), "after {took:?}");
    assert_eq!(at.held("gym"), title_and_hour(WithDays, "New", 0));
}

#[test]
fn what_the_server_leaves_out_of_a_save_is_said_and_the_rest_stays() {
    each(&LOOKED_FOR, |at, kind, what| {
        let worker = worker(at);
        let from = shown(at, &worker);
        at.control("drop", Some("DESCRIPTION"));
        send(&worker, 1, edit(at, &from, 1, "New", "Bring a towel"));
        let said = answers_within(&worker, Duration::from_secs(9));
        assert_eq!(said, ["1: partly-kept: notes"], "{what}");
        assert_eq!(at.held("gym"), title_and_hour(kind, "New", 1), "{what}");
        // Nothing else was in this one.
        let now = shown(at, &worker);
        send(&worker, 2, edit(at, &now, 0, "New", "Bring a towel"));
        let said = answers_within(&worker, Duration::from_secs(18));
        assert_eq!(said.last().unwrap(), "2: not-kept", "{what}");
        at.control("drop", None);
        // The next edit is made from what is there, at once.
        send(&worker, 3, edit(at, &now, 0, "Newer", ""));
        let said = answers_within(&worker, Duration::from_secs(3));
        assert_eq!(said, ok(&[3]), "{what}");
        assert_eq!(at.held("gym"), title_and_hour(kind, "Newer", 1), "{what}");
    });
}

#[test]
fn an_alert_the_server_leaves_out_is_said() {
    let at = remote();
    at.control("noetag", Some(""));
    put(&at, stored(Single));
    let worker = worker(&at);
    let from = shown(&at, &worker);
    at.control("drop", Some("VALARM"));
    let mut op = edit(&at, &from, 1, "Gym", "");
    let Op::Modify { draft, .. } = &mut op else {
        panic!("an edit")
    };
    draft.alarms = Some(vec![chrono::Duration::minutes(10)]);
    send(&worker, 1, op);
    let said = answers_within(&worker, Duration::from_secs(3));
    assert_eq!(said, ["1: partly-kept: alerts"]);
}

#[test]
fn what_the_server_leaves_out_of_a_new_event_is_said() {
    let at = remote();
    at.control("noetag", Some(""));
    let worker = worker(&at);
    let start = common::nd(2027, 3, 12, 12, 0);
    let mut lunch = common::draft("Lunch", start, start + chrono::Duration::hours(1));
    lunch.description = "Bring a towel".into();
    let create = || Op::Create {
        source: at.source.clone(),
        draft: lunch.clone(),
    };
    send(&worker, 1, create());
    assert_eq!(answers_to(&worker, 1), ok(&[1]));
    at.control("drop", Some("DESCRIPTION"));
    send(&worker, 2, create());
    assert_eq!(answers_to(&worker, 2), ["2: partly-kept: notes"]);
}

/// Line breaks, blanks, composed letters, coded characters and lines of the server's own.
#[test]
fn a_server_that_writes_texts_its_own_way_is_not_reported() {
    let all = KINDS.map(|kind| [(kind, true), (kind, false)]);
    each(all.as_flattened(), |at, _, what| {
        let worker = worker(at);
        let from = shown(at, &worker);
        at.control("titles", Some("nfc amp mark trim"));
        let long = "a long line that has to be folded, with a comma; ".repeat(4);
        let notes = format!("Bring a towel  \n\n{long}\nCafe\u{301} & bar ");
        send(&worker, 1, edit(at, &from, 1, "Cafe\u{301} & bar ", &notes));
        assert_eq!(answers_to(&worker, 1), ok(&[1]), "{what}");
        let now = shown(at, &worker);
        send(&worker, 2, edit(at, &now, 0, &now.summary, ""));
        assert_eq!(answers_to(&worker, 2), ok(&[2]), "{what}");
        let later = answers_within(&worker, Duration::from_secs(2));
        assert_eq!(later, [""; 0], "{what}");
        assert!(!at.held("gym").join("").contains("towel"), "{what}");
        at.control("titles", None);
    });
}

/// Another device writes right after the save: that is no field the server left out.
#[test]
fn a_text_another_device_takes_away_is_not_reported() {
    let at = remote();
    put(&at, stored(Single));
    let worker = worker(&at);
    let from = shown(&at, &worker);
    at.control("after", Some("1|DESCRIPTION:Bring a towel\r\n=>"));
    send(&worker, 1, edit(&at, &from, 1, "New", "Bring a towel"));
    let said = answers_within(&worker, Duration::from_secs(3));
    assert_eq!(said, ok(&[1]));
}

fn undo(at: &Place, saved: Option<Box<Saved>>) -> Op {
    Op::Restore {
        source: at.source.clone(),
        saved: *saved.expect("something to undo"),
    }
}

#[test]
fn an_undo_is_done_only_when_the_server_shows_it() {
    each(&[(Single, false), (WithDays, false)], |at, kind, what| {
        let worker = worker(at);
        let from = shown(at, &worker);
        send(&worker, 1, edit(at, &from, 0, "New", ""));
        let saved = answer(&worker).saved;
        at.control("lag", Some("2 first"));
        send(&worker, 2, undo(at, saved));
        // Made from the event as it is after the Undo.
        send(&worker, 3, edit(at, &from, 1, "Gym", ""));
        assert_eq!(answers_to(&worker, 3), ok(&[2, 3]), "{what}");
        assert_eq!(at.held("gym"), title_and_hour(kind, "Gym", 1), "{what}");
        settle(at);

        let from = shown(at, &worker);
        send(&worker, 4, edit(at, &from, 0, "New", ""));
        let saved = answer(&worker).saved;
        at.control("lag", Some("60 first"));
        send(&worker, 5, undo(at, saved));
        let undone = answer(&worker);
        assert!(undone.result.is_err(), "{what}: said to be undone");
        assert!(undone.saved.is_some(), "{what}: nothing to try again");
        settle(at);
    });
}

/// The connection ends in the moment of the Undo. EDS keeps it, and writes it when the server is there again.
#[test]
fn an_undo_called_done_without_the_server_gets_there_later() {
    for kind in KINDS {
        let mut at = remote();
        put(&at, stored(kind));
        let worker = worker(&at);
        let from = shown(&at, &worker);
        send(&worker, 1, edit(&at, &from, 0, "New", ""));
        let saved = answer(&worker).saved;
        at.control("end", Some(""));
        send(&worker, 2, undo(&at, saved));
        assert_eq!(answers_to(&worker, 2), ok(&[2]), "{kind:?}");
        assert_ne!(at.held("gym"), plain(&stored(kind)), "{kind:?}");
        at.server.as_mut().unwrap().again();
        common::wait("the Undo", || {
            at.client.refresh(&at.source).unwrap();
            (at.held("gym") == plain(&stored(kind))).then_some(())
        });
        assert_eq!(at.stored("gym"), plain(&stored(kind)), "{kind:?}");
    }
}

/// Lines that make the user a guest of the event.
fn invited() -> String {
    format!(
        "ORGANIZER:mailto:tomas@example.test\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:tomas@example.test\r\n\
ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{ME}\r\n"
    )
}

fn accepted(who: &str) -> Vec<String> {
    let old = format!("ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:{ME}");
    let new = format!("ATTENDEE;PARTSTAT=ACCEPTED:mailto:{ME}");
    let all = gym("gym", who).join("\r\n");
    plain(&[all.replace(&old, &new)])
}

/// Every PUT makes the server write to the others, so there are no more than before.
#[test]
fn an_answer_and_a_new_guest_are_written_again_after_a_refusal() {
    let at = remote();
    at.add("gym", &invited());
    let puts = at.puts().len();
    at.control("busy", Some("1 409 1"));
    let answered = at
        .client
        .answer_event(&at.source, "gym", ME, Reply::Accepted);
    assert_eq!(answered, Ok(()));
    assert_eq!(at.held("gym"), accepted(&invited()));
    assert_eq!(at.puts().len(), puts + 4);
    at.remove("gym");

    at.add("gym", &guests());
    let puts = at.puts().len();
    at.control("busy", Some("1 409 0"));
    let everyone = ["lena@example.test".into(), "bo@example.test".into()];
    let set = at.client.set_guests(&at.source, "gym", ME, &everyone);
    assert_eq!(set, Ok(()));
    assert_eq!(at.held("gym").join("").matches("mailto:bo@").count(), 1);
    assert_eq!(at.puts().len(), puts + 1);
}

/// The server raises the numbers of all parts of the event with each write, and refuses a lower one.
#[test]
fn an_answer_has_the_sequence_the_server_holds_by_then() {
    let at = remote();
    let mut all = gym("gym", &invited());
    all[2] = all[2].replace("SEQUENCE:5", "SEQUENCE:7");
    put(&at, all);
    at.control("spread", Some(""));
    let answered = at
        .client
        .answer_event(&at.source, "gym", ME, Reply::Accepted);
    assert_eq!(answered, Ok(()));
    assert_eq!(at.held("gym"), accepted(&invited()));
    assert!(!at.dir().join("refusals").exists());
}

/// Taking back what was written would tell the organizer again.
#[test]
fn an_answer_that_stops_half_way_is_completed_by_answering_again() {
    let at = remote();
    at.add("gym", &invited());
    let puts = at.puts().len();
    at.control("allow", Some("2"));
    let answer = || {
        at.client
            .answer_event(&at.source, "gym", ME, Reply::Accepted)
    };
    answer().unwrap_err();
    at.control("allow", None);
    assert_eq!(at.puts().len(), puts + 2);
    assert_eq!(answer(), Ok(()));
    assert_eq!(at.held("gym"), accepted(&invited()));
    assert_eq!(at.puts().len(), puts + 4);
}

/// An answer that the server does not show, and one that an edit follows at once.
#[test]
fn an_answer_is_called_sent_only_when_it_is_kept() {
    let at = remote();
    at.control("noetag", Some(""));
    let one = stored(Single)[0].replace("END:VEVENT", &format!("{}END:VEVENT", invited()));
    let worker = worker(&at);
    let answer_op = |answer| Op::Answer {
        source: at.source.clone(),
        uid: "gym".into(),
        me: ME.into(),
        answer,
    };
    put(&at, vec![one]);
    let from = shown(&at, &worker);
    at.control("lag", Some("2 first"));
    send(&worker, 1, answer_op(Reply::Accepted));
    send(&worker, 2, edit(&at, &from, 0, "New", ""));
    assert_eq!(answers_to(&worker, 2), ok(&[1, 2]));
    let held = at.held("gym").join("");
    assert!(held.contains("SUMMARY:New"), "{held}");
    assert!(
        held.contains(&format!("PARTSTAT=ACCEPTED:mailto:{ME}")),
        "{held}"
    );
    settle(&at);
    at.control("lag", Some("60 first"));
    send(&worker, 3, answer_op(Reply::Declined));
    let said = answers_within(&worker, Duration::from_secs(12));
    assert_eq!(said, ["3: ok", "3: not-kept"]);
}
