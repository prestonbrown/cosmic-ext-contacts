//! Changes that stopped half way and could not be taken back, until they are.
//!
//! The next change of such an event starts from what the event was, so nothing of the half one stays in it. A window
//! that offers a Restore asks [`Saved::is_half_way`] whether the offer has come to its end with that change.

use crate::client::Client;
use crate::held::shows;
use crate::ical::Event;
use crate::series::{Failed, Saved};
use crate::source::Source;
use crate::worker::Op;
use crate::write::rid_of;

/// What the worker knows to be half written.
#[derive(Default)]
pub(crate) struct Halves(Vec<(Source, Saved)>);

impl Saved {
    /// True when the occurrence `day` ([`Op::day`]) is there only since the half change this is of. A change made
    /// from that one is written to what is there, and what was kept stays kept.
    pub fn is_half_way(&self, day: Option<&Event>) -> bool {
        let Some((left, day)) = self.unfinished.as_ref().zip(day) else {
            return false;
        };
        let rid = rid_of(day);
        !rid.is_empty() && (left.made.contains(&rid) || !shows(&self.components, &rid, day.tz))
    }
}

impl Halves {
    /// Remembers what a failed write in `source` left.
    pub fn keep(&mut self, source: &Source, saved: &Saved) {
        // Nothing of that change is half written.
        if !saved.missing.is_empty() {
            return;
        }
        self.take(&source.uid, saved.uid().as_deref());
        self.0.push((source.clone(), saved.clone()));
    }

    fn take(&mut self, source: &str, uid: Option<&str>) -> Option<(Source, Saved)> {
        let same = |(s, saved): &(Source, Saved)| s.uid == source && saved.uid().as_deref() == uid;
        let at = self.0.iter().position(same)?;
        Some(self.0.remove(at))
    }

    /// Before `op` is written: puts the event it changes back as it was, when a change of it stopped half way. Fails
    /// when that does not work, and `op` is not to be written then. What someone else has changed since stays, and so
    /// does what the server will not keep; `op` goes on with it.
    pub fn tidy(&mut self, c: &Client, op: &Op) -> Result<(), Failed> {
        let uid = op.uid();
        if uid.is_none() {
            return Ok(());
        }
        let Some((source, saved)) = self.take(&op.source().uid, uid.as_deref()) else {
            return Ok(());
        };
        if matches!(op, Op::Restore { .. }) {
            return Ok(());
        }
        if saved.is_half_way(op.day()) {
            self.0.push((source, saved));
            return Ok(());
        }
        match c.restore_event_saving(&source, &saved) {
            Err(Failed { error, .. }) if matches!(error.0.as_str(), "changed" | "incomplete") => {
                Ok(())
            }
            Err(Failed { error, kept }) => Err(Failed {
                error,
                kept: kept.or(Some(Box::new(saved))),
            }),
            Ok(()) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::Unfinished;
    use crate::ical::parse_events;

    #[test]
    fn a_half_way_day_is_one_that_was_made_or_that_the_event_did_not_have() {
        let series = "BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20270308T090000Z\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n";
        let saved = Saved {
            components: vec![series.into()],
            unfinished: Some(Unfinished {
                made: vec!["20270312T090000Z".into()],
                ..Default::default()
            }),
            ..Default::default()
        };
        let half_way = |place: &str| {
            let text = format!(
                "BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID:{place}\r\nDTSTART:{place}\r\nEND:VEVENT\r\n"
            );
            saved.is_half_way(parse_events(&text, chrono_tz::UTC).first())
        };
        assert!(half_way("20270312T090000Z"), "made");
        assert!(half_way("20270313T100000Z"), "not in the series");
        assert!(!half_way("20270313T090000Z"));
        assert!(!saved.is_half_way(None));
    }
}
