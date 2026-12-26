//! What the worker was asked and has not done yet.

use std::collections::VecDeque;

use async_channel::{Receiver, TryRecvError};

use crate::client::Error;
use crate::source::Source;
use crate::worker::{EventsReply, Op, Reply, Request};

/// Writes keep their order; of the rest, the newest of each kind wins.
#[derive(Default)]
pub(crate) struct Inbox {
    pub writes: VecDeque<(u64, Op)>,
    pub sources: bool,
    pub events: Option<Request>,
    pub tasks: Option<Vec<Source>>,
    pub watch: Option<Vec<Source>>,
    pub preview: Option<Request>,
    /// Nobody can ask any more.
    pub closed: bool,
}

/// True when both change the same event.
fn same_event(a: &Op, b: &Op) -> bool {
    let uid = a.uid();
    uid.is_some() && uid == b.uid() && a.source().uid == b.source().uid
}

impl Inbox {
    pub fn put(&mut self, r: Request) {
        match r {
            Request::Write { id, op } => self.writes.push_back((id, *op)),
            Request::Sources => self.sources = true,
            Request::Watch(list) => self.watch = Some(list),
            Request::Tasks(list) => self.tasks = Some(list),
            Request::Events { .. } => self.events = Some(r),
            Request::Preview { .. } => self.preview = Some(r),
        }
    }

    /// Takes in everything asked so far.
    pub fn fill(&mut self, rx: &Receiver<Request>) {
        loop {
            match rx.try_recv() {
                Ok(r) => self.put(r),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Closed) => {
                    self.closed = true;
                    return;
                }
            }
        }
    }

    /// True when something other than a write is asked.
    pub fn asks(&self) -> bool {
        self.sources
            || self.events.is_some()
            || self.tasks.is_some()
            || self.watch.is_some()
            || self.preview.is_some()
    }

    /// The first write that `waits` does not hold back. One behind it waits for an earlier one of the same event.
    pub fn next_write(&mut self, waits: impl Fn(&Op) -> bool) -> Option<(u64, Op)> {
        let free = |i: &usize| {
            let op = &self.writes[*i].1;
            !waits(op) && !self.writes.range(..*i).any(|(_, w)| same_event(w, op))
        };
        let at = (0..self.writes.len()).find(free)?;
        self.writes.remove(at)
    }

    /// Takes out the writes that change an event of `which` as a window showed it. An Undo or a Restore is not one:
    /// it looks at what is there before it writes.
    pub fn drop_edits(&mut self, which: impl Fn(&Op) -> bool) -> Vec<u64> {
        let edits = |op: &Op| !matches!(op, Op::Restore { .. }) && which(op);
        let (gone, left) = std::mem::take(&mut self.writes)
            .into_iter()
            .partition::<Vec<_>, _>(|(_, op)| edits(op));
        self.writes = left.into();
        gone.into_iter().map(|(id, _)| id).collect()
    }
}

/// The replies that answer a batch of requests with the error `e`: one for each kind asked.
pub(crate) fn error_replies(
    e: &Error,
    sources: bool,
    tasks: Option<&[Source]>,
    events: Option<&Request>,
) -> Vec<Reply> {
    let mut out = Vec::new();
    if sources {
        out.push(Reply::Sources(Err(e.clone())));
    }
    if let Some(list) = tasks {
        let lists = list
            .iter()
            .map(|s| (s.uid.clone(), Err(e.clone())))
            .collect();
        out.push(Reply::Tasks(lists));
    }
    if let Some(Request::Events {
        seq,
        from,
        to,
        sources,
        ..
    }) = events
    {
        let calendars = sources
            .iter()
            .map(|s| (s.uid.clone(), Err(e.clone())))
            .collect();
        out.push(Reply::Events(EventsReply {
            seq: *seq,
            from: *from,
            to: *to,
            calendars,
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ical::Reply as Guest;
    use crate::series::Saved;
    use crate::source::Kind;
    use chrono::{TimeZone, Utc};
    use chrono_tz::Tz;

    fn source() -> Source {
        named("work")
    }

    fn named(uid: &str) -> Source {
        Source {
            uid: uid.into(),
            kind: Kind::Calendar,
            name: "Work".into(),
            color: None,
            enabled: true,
            account: String::new(),
            account_uid: String::new(),
            provider: String::new(),
            status: String::new(),
            needs_sign_in: false,
            backend: "local".into(),
            order: 0,
        }
    }

    fn edit(uid: &str) -> Op {
        Op::Answer {
            source: source(),
            uid: uid.into(),
            me: String::new(),
            answer: Guest::Accepted,
        }
    }

    fn undo(uid: &str) -> Op {
        let text = format!("BEGIN:VEVENT\r\nUID:{uid}\r\nEND:VEVENT\r\n");
        Op::Restore {
            source: source(),
            saved: Saved {
                components: vec![text],
                ..Default::default()
            },
        }
    }

    fn color() -> Op {
        Op::Color {
            source: source(),
            color: None,
        }
    }

    fn inbox(all: Vec<Op>) -> Inbox {
        let mut inbox = Inbox::default();
        for (id, op) in (1..).zip(all) {
            let op = Box::new(op);
            inbox.put(Request::Write { id, op });
        }
        inbox
    }

    #[test]
    fn a_write_that_waits_holds_up_the_ones_of_its_event_and_no_other() {
        let all = || vec![edit("a"), edit("b"), undo("a"), color(), color()];
        let order = |mut inbox: Inbox, waits: &dyn Fn(&Op) -> bool| -> Vec<u64> {
            std::iter::from_fn(|| inbox.next_write(waits))
                .map(|(id, _)| id)
                .collect()
        };
        assert_eq!(order(inbox(all()), &|_| false), [1, 2, 3, 4, 5]);
        let answers_to_a = |op: &Op| matches!(op, Op::Answer { uid, .. } if uid == "a");
        assert_eq!(order(inbox(all()), &answers_to_a), [2, 4, 5]);
    }

    #[test]
    fn only_edits_of_the_event_are_dropped() {
        let mut inbox = inbox(vec![edit("a"), edit("b"), undo("a"), color(), edit("a")]);
        assert_eq!(
            inbox.drop_edits(|op| op.uid().as_deref() == Some("a")),
            [1, 5]
        );
        let left: Vec<u64> = inbox.writes.iter().map(|(id, _)| *id).collect();
        assert_eq!(left, [2, 3, 4]);
    }

    #[test]
    fn every_kind_asked_in_a_batch_gets_the_error_and_the_events_one_keeps_its_sequence() {
        let t = Utc.with_ymd_and_hms(2027, 3, 1, 0, 0, 0).unwrap();
        let events = Request::Events {
            seq: 9,
            from: t,
            to: t,
            zone: Tz::UTC,
            sources: vec![named("a"), named("b")],
        };
        let tasks = vec![named("l")];
        let e = Error("io".into());
        let replies = error_replies(&e, true, Some(&tasks), Some(&events));
        assert_eq!(replies.len(), 3);
        assert!(matches!(&replies[0], Reply::Sources(Err(x)) if x.0 == "io"));
        assert!(matches!(&replies[1], Reply::Tasks(l) if l.len() == 1 && l[0].0 == "l"));
        let Reply::Events(r) = &replies[2] else {
            panic!("events")
        };
        assert_eq!(r.seq, 9);
        let names: Vec<&str> = r.calendars.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(r.calendars.iter().all(|(_, x)| x.is_err()));
        assert!(error_replies(&e, false, None, None).is_empty());
    }
}
