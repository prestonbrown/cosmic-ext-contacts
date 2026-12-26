//! What saving an edit of a series would take away, to say before it is written.

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};

use crate::ical::{Event, parse_events, to_utc};
use crate::split::{extra_dates, split};
use crate::write::{Draft, Edit, Patched, Scope, blocks_of, patched};
use crate::{recur, write};

/// What an edit would remove besides what it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lost {
    /// Changed occurrences that go.
    pub changed: usize,
    /// Set when the edited occurrence itself would go: the day of the series' last one, in the draft's zone.
    pub last: Option<NaiveDate>,
}

/// What a person is asked about before a series changes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Preview {
    /// What saving for the edited occurrence and the later ones would remove.
    pub following: Lost,
    /// What saving for all would remove.
    pub all: Lost,
    /// The series as stored and its changed occurrences, whatever range has been read.
    pub events: Vec<Event>,
}

/// What [`Client::modify_event`](crate::Client::modify_event) with these arguments would remove from `stored`,
/// every component of the event's UID. Nothing for one occurrence, and nothing for an edit it would refuse.
pub fn lost(stored: &str, occurrence: &Event, scope: Scope, draft: &Draft) -> Lost {
    match scope {
        Scope::This => Lost::default(),
        Scope::Following => match split(stored, occurrence, draft, "lost", chrono::Utc::now()) {
            Ok(Some(parts)) => Lost {
                changed: parts.cut.gone.len().saturating_sub(parts.moved.len()),
                last: None,
            },
            Ok(None) => whole(stored, occurrence, draft),
            Err(_) => Lost::default(),
        },
        Scope::All => whole(stored, occurrence, draft),
    }
}

fn whole(stored: &str, occurrence: &Event, draft: &Draft) -> Lost {
    let edit = Edit {
        occurrence,
        scope: Scope::All,
        draft,
    };
    let Some(patched) = patched(stored, &edit) else {
        return Lost::default();
    };
    Lost {
        changed: patched.dropped.len(),
        last: ends_before(stored, &patched, occurrence, draft),
    }
}

/// The last day of the rule's own events when the edited occurrence goes because the rule ends before it.
/// A changed one goes when its RECURRENCE-ID does and the series has nothing at the new start either.
fn ends_before(
    stored: &str,
    patched: &Patched,
    occurrence: &Event,
    draft: &Draft,
) -> Option<NaiveDate> {
    let (slot, slot_tz) = write::replaced_slot(occurrence);
    let rid = write::when_value(slot_tz, slot, occurrence.all_day);
    let own = write::pick(&blocks_of(stored), Some(&rid))
        .filter(|b| write::has_rid(b))
        .and_then(|b| write::recurrence_value(b));
    if own.is_some_and(|rid| !patched.dropped.contains(&rid)) {
        return None;
    }
    let block = blocks_of(&patched.component).into_iter().next()?;
    let master = parse_events(&write::plain(&block), occurrence.tz)
        .into_iter()
        .next()?;
    let rule = master.rrule.as_deref()?.to_ascii_uppercase();
    if !rule.contains("COUNT=") && !rule.contains("UNTIL=") {
        return None;
    }
    let new_start = if draft.all_day {
        draft.start
    } else {
        to_utc(draft.zone, draft.start)
            .with_timezone(&master.tz)
            .naive_local()
    };
    let lines = block.iter().filter(|l| write::top_level(l));
    let extra = extra_dates(lines.map(String::as_str), master.tz);
    if extra.contains(&new_start) {
        return None;
    }
    let ruled: Vec<String> = block
        .iter()
        .filter(|l| !write::top_level(l) || write::name_of(l) != "RDATE")
        .cloned()
        .collect();
    let midnight = |day: NaiveDate| day.and_time(NaiveTime::MIN).and_utc();
    let from = midnight(master.start.date().pred_opt()?);
    let to = midnight(NaiveDate::from_ymd_opt(9999, 12, 30)?);
    let last: NaiveDateTime = recur::expand(
        &parse_events(&write::plain(&ruled), occurrence.tz),
        from,
        to,
    )
    .iter()
    .map(|e| e.start)
    .max()
    .unwrap_or(master.start);
    if last >= new_start {
        return None;
    }
    Some(if draft.all_day {
        last.date()
    } else {
        to_utc(master.tz, last)
            .with_timezone(&draft.zone)
            .date_naive()
    })
}

#[cfg(test)]
mod tests;
