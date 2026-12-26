//! "This and following": a series cut at one occurrence.
//!
//! The old series ends with an UNTIL just before the occurrence. The occurrence and everything after it
//! become a new series with its own UID that carries every property of the old one (people, alerts,
//! extension properties), the edits of the draft, and the skipped days and moved instances that lie after
//! the cut, shifted with the series.

use chrono::{Duration, NaiveDateTime, Utc};
use chrono_tz::Tz;

use crate::alarm;
use crate::ical::{Event, parse_events, to_utc, wall_time};
use crate::recur;
use crate::text::split_line;
use crate::write::{
    Draft, Repeat, alarms_of, blocks_of, description_line, follow_date, follow_line, follow_until,
    has_rid, in_zone, line_shift, name_of, pick, plain, set_alarms, shifted_line, span_lines,
    text_line, top_level,
};

/// True when the rule counts occurrences (`COUNT=`). Splitting such a series would need the number of
/// occurrences before the cut.
pub fn has_count(rule: &str) -> bool {
    parts(rule).any(|p| p.to_ascii_uppercase().starts_with("COUNT="))
}

fn parts(rule: &str) -> impl Iterator<Item = &str> {
    rule.split(';').filter(|p| !p.is_empty())
}

/// `rule` ended just before the occurrence that starts at `start` (wall-clock in `tz`): any UNTIL or COUNT
/// is replaced. A timed event's UNTIL is in UTC, one second before the start; an all-day event's is the
/// day before.
pub fn series_until(rule: &str, start: NaiveDateTime, tz: Tz, all_day: bool) -> String {
    let until = if all_day {
        (start.date() - Duration::days(1))
            .format("%Y%m%d")
            .to_string()
    } else {
        (to_utc(tz, start) - Duration::seconds(1))
            .format("%Y%m%dT%H%M%SZ")
            .to_string()
    };
    let mut kept: Vec<String> = parts(rule)
        .filter(|p| {
            let up = p.to_ascii_uppercase();
            !up.starts_with("UNTIL=") && !up.starts_with("COUNT=")
        })
        .map(str::to_string)
        .collect();
    kept.push(format!("UNTIL={until}"));
    kept.join(";")
}

/// The old series after the cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// The series component to store: its rule ends before the cut, and no skipped day or extra
    /// day after the cut is left.
    pub old: String,
    /// The RECURRENCE-IDs of the moved instances at or after the cut, to be removed from the old UID.
    pub gone: Vec<String>,
}

/// The new series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub cut: Cut,
    /// The series component of the new series.
    pub new_series: String,
    /// The moved instances after the cut, rewritten for the new series.
    pub moved: Vec<String>,
}

/// What the series is before the cut: its blocks, the series' own block as an event, and the cut.
struct Parts {
    blocks: Vec<Vec<String>>,
    master: Event,
    cut: NaiveDateTime,
    rule: String,
}

/// None when the occurrence is the first one: nothing before it stays, so the caller changes the whole series.
fn parts_of(stored: &str, occ: &Event) -> Result<Option<Parts>, &'static str> {
    if occ.recurrence_id.is_some() {
        return Err("moved-instance");
    }
    let blocks = blocks_of(stored);
    let own = pick(&blocks, None).ok_or("no-component")?;
    let master = parse_events(&plain(own), occ.tz)
        .into_iter()
        .next()
        .ok_or("no-component")?;
    let rule = master.rrule.clone().ok_or("no-rule")?;
    if has_count(&rule) {
        return Err("count-rule");
    }
    if occ.start <= master.start {
        return Ok(None);
    }
    Ok(Some(Parts {
        blocks,
        master,
        cut: occ.start,
        rule,
    }))
}

impl Parts {
    /// True when the date or date-time `value` of a property with `params` is at or after the cut.
    fn at_or_after_cut(&self, value: &str, params: &[(String, String)]) -> bool {
        wall_time(value, params, self.master.tz).is_some_and(|t| t >= self.cut)
    }

    fn series(&self) -> &Vec<String> {
        pick(&self.blocks, None).expect("checked in parts_of")
    }

    /// The moved instances at or after the cut: (RECURRENCE-ID value, block).
    fn later_instances(&self) -> Vec<(String, &Vec<String>)> {
        self.blocks
            .iter()
            .filter(|b| has_rid(b))
            .filter_map(|b| {
                let (_, params, value) = b
                    .iter()
                    .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")
                    .and_then(|l| split_line(l))?;
                self.at_or_after_cut(value, &params)
                    .then(|| (value.to_string(), b))
            })
            .collect()
    }

    fn cut(&self) -> Cut {
        let until = series_until(&self.rule, self.cut, self.master.tz, self.master.all_day);
        let mut old: Vec<String> = self
            .series()
            .iter()
            .filter_map(|l| {
                if !top_level(l) {
                    return Some(l.clone());
                }
                match name_of(l).as_str() {
                    "RRULE" => Some(format!("RRULE:{until}")),
                    "EXDATE" | "RDATE" => {
                        values_where(l, |v, params| !self.at_or_after_cut(v, params))
                    }
                    _ => Some(l.clone()),
                }
            })
            .collect();
        crate::write::float_until(&mut old, self.master.tz);
        Cut {
            old: plain(&old),
            gone: self.later_instances().into_iter().map(|(r, _)| r).collect(),
        }
    }
}

/// The wall times in `tz` of the extra dates among `lines`.
pub(crate) fn extra_dates<'a>(lines: impl Iterator<Item = &'a str>, tz: Tz) -> Vec<NaiveDateTime> {
    let found = std::cell::RefCell::new(Vec::new());
    for line in lines.filter(|l| name_of(l) == "RDATE") {
        values_where(line, |value, params| {
            found.borrow_mut().extend(wall_time(value, params, tz));
            true
        });
    }
    found.into_inner()
}

/// `line` (a property with comma separated values) with only the values `keep` accepts, given each value
/// and the line's parameters; None when none is left.
pub(crate) fn values_where(
    line: &str,
    keep: impl Fn(&str, &[(String, String)]) -> bool,
) -> Option<String> {
    let (name, params, value) = split_line(line)?;
    let kept: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|v| keep(v, &params))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let mut out = name;
    for (k, v) in params {
        out.push_str(&format!(";{k}={v}"));
    }
    out.push(':');
    out.push_str(&kept.join(","));
    Some(out)
}

/// `component` (a series) with the day that starts at `slot`, the wall time in its zone, skipped. The date is
/// written as the start of the series is: EDS writes one without a zone as UTC, or leaves the zone out.
pub(crate) fn with_exdate(component: &str, slot: NaiveDateTime) -> Option<String> {
    let mut block = blocks_of(component).into_iter().next()?;
    let start = block
        .iter()
        .find(|l| top_level(l) && name_of(l) == "DTSTART")?;
    let (_, params, value) = split_line(start)?;
    let zone = params.iter().map(|(k, v)| format!(";{k}={v}"));
    let zone: String = zone.collect();
    let format = match (value.contains('T'), value.ends_with(['Z', 'z'])) {
        (false, _) => "%Y%m%d",
        (true, false) => "%Y%m%dT%H%M%S",
        (true, true) => "%Y%m%dT%H%M%SZ",
    };
    let end = block.len() - 1;
    block.insert(end, format!("EXDATE{zone}:{}", slot.format(format)));
    Some(plain(&block))
}

/// `component` (a series) without the EXDATE value that skips the occurrence starting at `rid` (the
/// RECURRENCE-ID text of that occurrence); None when it skips no such occurrence.
pub(crate) fn without_exdate(component: &str, rid: &str) -> Option<String> {
    let blocks = blocks_of(component);
    let block = pick(&blocks, None)?;
    let master = parse_events(&plain(block), Tz::UTC).into_iter().next()?;
    let wanted = wall_time(rid, &[], master.tz)?;
    let mut changed = false;
    let lines: Vec<String> = block
        .iter()
        .filter_map(|l| {
            if !top_level(l) || name_of(l) != "EXDATE" {
                return Some(l.clone());
            }
            let kept = values_where(l, |v, params| {
                wall_time(v, params, master.tz) != Some(wanted)
            });
            changed |= kept.as_deref() != Some(l.as_str());
            kept
        })
        .collect();
    changed.then(|| plain(&lines))
}

/// The old series cut before `occ`, for deleting "this and following". Ok(None) for the first occurrence,
/// where the whole series goes. Errors are short codes: `moved-instance`, `no-rule`, `count-rule`,
/// `no-component`.
pub fn truncate(stored: &str, occ: &Event) -> Result<Option<Cut>, &'static str> {
    Ok(parts_of(stored, occ)?.map(|p| p.cut()))
}

/// The two series for an edit of `occ` and every later occurrence to `draft`; see [`truncate`] for the
/// errors and the first occurrence.
pub fn split(
    stored: &str,
    occ: &Event,
    draft: &Draft,
    new_uid: &str,
    now: chrono::DateTime<Utc>,
) -> Result<Option<Split>, &'static str> {
    let Some(p) = parts_of(stored, occ)? else {
        return Ok(None);
    };
    let tz = p.master.tz;
    let new_start = if draft.all_day {
        draft.start
    } else {
        in_zone(draft.zone, draft.start, tz)
    };
    let shift = new_start - p.cut;
    // Dates after the cut follow the new series: moved, and rewritten when it is all-day or timed now.
    let retype = draft.all_day != p.master.all_day;
    let by = line_shift(shift, retype, new_start.date() - p.cut.date());
    let retyped = retype.then_some((draft.all_day, tz, new_start.time()));
    let rule_changed =
        draft.repeat != Repeat::Unchanged && draft.repeat != Repeat::from_rrule(Some(&p.rule));
    let new_rule = if rule_changed {
        draft.repeat.rrule()
    } else {
        let rule = follow_date(&p.rule, p.cut.date(), new_start.date());
        let at_cut = Event {
            start: p.cut,
            ..p.master.clone()
        };
        Some(follow_until(&rule, &at_cut, new_start, draft.all_day))
    };

    let replaced = [
        "UID", "DTSTAMP", "SUMMARY", "LOCATION", "DTSTART", "DTEND", "DURATION", "RRULE", "EXDATE",
        "RDATE",
    ];
    let new_notes = draft.description != occ.description;
    let mut block: Vec<String> = p
        .series()
        .iter()
        .filter(|l| {
            let name = name_of(l);
            !top_level(l)
                || !(replaced.contains(&name.as_str()) || (new_notes && name == "DESCRIPTION"))
        })
        .cloned()
        .collect();
    let mut add = vec![
        format!("UID:{new_uid}"),
        format!("DTSTAMP:{}", now.format("%Y%m%dT%H%M%SZ")),
    ];
    add.extend(text_line("SUMMARY", &draft.summary));
    add.extend(text_line("LOCATION", &draft.location));
    if new_notes {
        add.extend(description_line(&draft.description));
    }
    add.extend(span_lines(draft, tz));
    let repeats = new_rule.is_some();
    // The days a new rule has; exceptions for any other day go.
    let ruled = new_rule.as_deref().filter(|_| rule_changed).map(|rule| {
        let extra: Vec<String> = p
            .series()
            .iter()
            .filter(|l| top_level(l) && name_of(l) == "RDATE")
            .filter_map(|l| values_where(l, |v, params| p.at_or_after_cut(v, params)))
            .map(|l| follow_line(&l, by, tz, retyped))
            .collect();
        recur::Ruled::new(rule, new_start, tz, draft.all_day)
            .with_extra(extra_dates(extra.iter().map(String::as_str), tz))
    });
    let in_rule = |line: &str| {
        let Some((_, params, value)) = split_line(line) else {
            return true;
        };
        ruled
            .as_ref()
            .is_none_or(|r| wall_time(value, &params, tz).is_none_or(|t| r.has(t)))
    };
    add.extend(new_rule.map(|r| format!("RRULE:{r}")));
    if repeats {
        for l in p
            .series()
            .iter()
            .filter(|l| top_level(l) && matches!(name_of(l).as_str(), "EXDATE" | "RDATE"))
        {
            add.extend(
                values_where(l, |v, params| p.at_or_after_cut(v, params))
                    .map(|l| follow_line(&l, by, tz, retyped))
                    .and_then(|l| {
                        if name_of(&l) != "EXDATE" {
                            return Some(l);
                        }
                        values_where(&l, |v, params| {
                            ruled
                                .as_ref()
                                .is_none_or(|r| wall_time(v, params, tz).is_none_or(|t| r.has(t)))
                        })
                    }),
            );
        }
    }
    // Properties go before any alarm, as the format wants.
    let at = block
        .iter()
        .position(|l| !top_level(l))
        .unwrap_or(block.len() - 1);
    block.splice(at..at, add);
    if let Some(wanted) = &draft.alarms {
        set_alarms(&mut block, wanted, &draft.summary);
    }
    crate::write::float_until(&mut block, tz);

    let moved = if repeats {
        p.later_instances()
            .into_iter()
            .filter(|(_, b)| {
                b.iter()
                    .find(|l| top_level(l) && name_of(l) == "RECURRENCE-ID")
                    .is_none_or(|l| in_rule(&follow_line(l, by, tz, retyped)))
            })
            .map(|(_, b)| {
                let mut lines: Vec<String> = b
                    .iter()
                    .map(|l| {
                        if !top_level(l) {
                            return l.clone();
                        }
                        match name_of(l).as_str() {
                            "UID" => format!("UID:{new_uid}"),
                            "RECURRENCE-ID" => follow_line(l, by, tz, retyped),
                            "DTSTART" | "DTEND" => shifted_line(l, by, tz),
                            _ => l.clone(),
                        }
                    })
                    .collect();
                if let Some(wanted) = &draft.alarms
                    && alarms_of(b) == alarm::editable(&occ.alarms)
                {
                    set_alarms(&mut lines, wanted, &draft.summary);
                }
                plain(&lines)
            })
            .collect()
    } else {
        Vec::new()
    };
    Ok(Some(Split {
        cut: p.cut(),
        new_series: plain(&block),
        moved,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono_tz::America::New_York;

    fn dt(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn a_timed_series_ends_one_second_before_the_occurrence_in_utc() {
        // 9:00 in New York on 10 March 2027 is 14:00 UTC (standard time); on 17 March it is 13:00 UTC.
        assert_eq!(
            series_until(
                "FREQ=WEEKLY;BYDAY=WE",
                dt("2027-03-10 09:00"),
                New_York,
                false
            ),
            "FREQ=WEEKLY;BYDAY=WE;UNTIL=20270310T135959Z"
        );
        assert_eq!(
            series_until(
                "FREQ=WEEKLY;BYDAY=WE",
                dt("2027-03-17 09:00"),
                New_York,
                false
            ),
            "FREQ=WEEKLY;BYDAY=WE;UNTIL=20270317T125959Z"
        );
    }

    #[test]
    fn a_utc_series_keeps_its_clock_time() {
        assert_eq!(
            series_until("FREQ=DAILY", dt("2027-03-10 00:00"), Tz::UTC, false),
            "FREQ=DAILY;UNTIL=20270309T235959Z"
        );
    }

    #[test]
    fn an_all_day_series_ends_the_day_before() {
        assert_eq!(
            series_until("FREQ=MONTHLY", dt("2027-03-01 00:00"), New_York, true),
            "FREQ=MONTHLY;UNTIL=20270228"
        );
    }

    #[test]
    fn an_old_end_is_replaced_not_added() {
        assert_eq!(
            series_until(
                "FREQ=DAILY;COUNT=10",
                dt("2027-03-10 09:00"),
                Tz::UTC,
                false
            ),
            "FREQ=DAILY;UNTIL=20270310T085959Z"
        );
        assert_eq!(
            series_until(
                "FREQ=DAILY;UNTIL=20271231T000000Z;INTERVAL=2",
                dt("2027-03-10 09:00"),
                Tz::UTC,
                false
            ),
            "FREQ=DAILY;INTERVAL=2;UNTIL=20270310T085959Z"
        );
    }

    #[test]
    fn only_a_counting_rule_is_refused() {
        assert!(has_count("FREQ=DAILY;COUNT=3"));
        assert!(has_count("freq=daily;count=3"));
        assert!(!has_count("FREQ=DAILY;UNTIL=20270101"));
        assert!(!has_count("FREQ=WEEKLY;BYDAY=MO"));
    }

    #[test]
    fn a_floating_series_is_cut_at_a_floating_time() {
        let stored = "BEGIN:VEVENT\r\nUID:s\r\nDTSTART:20270308T090000\r\nDTEND:20270308T100000\r\n\
                      RRULE:FREQ=DAILY;UNTIL=20270319T130000Z\r\nEND:VEVENT\r\n";
        let mut occurrence = parse_events(stored, New_York).remove(0);
        occurrence.start = dt("2027-03-14 09:00");
        let cut = truncate(stored, &occurrence).unwrap().unwrap();
        assert!(
            cut.old
                .contains("\r\nRRULE:FREQ=DAILY;UNTIL=20270314T085959\r\n"),
            "{}",
            cut.old
        );
    }

    const SERIES: &str = "BEGIN:VEVENT\r\nUID:s@x\r\nSUMMARY:Planning\r\n\
DTSTART;TZID=America/New_York:20270303T090000\r\nDTEND;TZID=America/New_York:20270303T093000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=America/New_York:20270310T090000,20270331T090000\r\n\
ATTENDEE:mailto:a@example.test\r\nX-KEEP:1\r\nBEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:s@x\r\nRECURRENCE-ID;TZID=America/New_York:20270324T090000\r\nSUMMARY:One-off\r\n\
DTSTART;TZID=America/New_York:20270324T090000\r\nDTEND;TZID=America/New_York:20270324T093000\r\nEND:VEVENT\r\n";

    fn occurrence(day: u32) -> Event {
        let mut e = parse_events(SERIES, New_York).remove(0);
        e.start = dt(&format!("2027-03-{day:02} 09:00"));
        e
    }

    fn draft(start: &str, end: &str) -> Draft {
        Draft {
            summary: "Planning".into(),
            location: String::new(),
            description: String::new(),
            all_day: false,
            start: dt(start),
            end: dt(end),
            zone: New_York,
            repeat: Repeat::Unchanged,
            alarms: None,
        }
    }

    #[test]
    fn the_split_on_the_third_occurrence_cuts_the_old_series_and_shifts_what_follows() {
        let now = Utc.with_ymd_and_hms(2027, 3, 15, 12, 0, 0).unwrap();
        let s = split(
            SERIES,
            &occurrence(17),
            &draft("2027-03-17 10:00", "2027-03-17 10:45"),
            "n@x",
            now,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            s.cut.old,
            "BEGIN:VEVENT\r\nUID:s@x\r\nSUMMARY:Planning\r\n\
DTSTART;TZID=America/New_York:20270303T090000\r\nDTEND;TZID=America/New_York:20270303T093000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE;UNTIL=20270317T125959Z\r\nEXDATE;TZID=America/New_York:20270310T090000\r\n\
ATTENDEE:mailto:a@example.test\r\nX-KEEP:1\r\nBEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\n"
        );
        assert_eq!(s.cut.gone, ["20270324T090000"]);
        assert_eq!(
            s.new_series,
            "BEGIN:VEVENT\r\nATTENDEE:mailto:a@example.test\r\nX-KEEP:1\r\n\
UID:n@x\r\nDTSTAMP:20270315T120000Z\r\nSUMMARY:Planning\r\n\
DTSTART;TZID=America/New_York:20270317T100000\r\nDTEND;TZID=America/New_York:20270317T104500\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=America/New_York:20270331T100000\r\n\
BEGIN:VALARM\r\nTRIGGER:-PT5M\r\nEND:VALARM\r\nEND:VEVENT\r\n"
        );
        assert_eq!(s.moved.len(), 1);
        assert!(s.moved[0].contains("UID:n@x\r\n"));
        assert!(s.moved[0].contains("RECURRENCE-ID;TZID=America/New_York:20270324T100000\r\n"));
        assert!(s.moved[0].contains("DTSTART;TZID=America/New_York:20270324T100000\r\n"));
    }

    #[test]
    fn notes_that_were_not_touched_go_to_the_new_series_as_stored() {
        const NOTES: &str = "DESCRIPTION;LANGUAGE=en:\\n agenda\\n";
        let stored = SERIES.replacen(
            "SUMMARY:Planning\r\n",
            &format!("SUMMARY:Planning\r\n{NOTES}\r\n"),
            1,
        );
        let mut occ = parse_events(&stored, New_York).remove(0);
        occ.start = dt("2027-03-17 09:00");
        let d = Draft {
            description: "\n agenda\n".into(),
            ..draft("2027-03-17 10:00", "2027-03-17 10:45")
        };
        let s = split(&stored, &occ, &d, "n@x", Utc::now())
            .unwrap()
            .unwrap();
        assert!(
            s.new_series.contains(&format!("\r\n{NOTES}\r\n")),
            "{}",
            s.new_series
        );
        assert_eq!(s.new_series.matches("DESCRIPTION").count(), 1);
    }

    #[test]
    fn the_new_series_ends_as_much_later_as_it_starts() {
        // The last one is Wednesday 31 March 9:00 in New York, 13:00 UTC.
        let stored = SERIES.replace("BYDAY=WE", "BYDAY=WE;UNTIL=20270331T130000Z");
        let s = split(
            &stored,
            &occurrence(17),
            &draft("2027-03-18 10:00", "2027-03-18 10:30"),
            "n@x",
            Utc::now(),
        )
        .unwrap()
        .unwrap();
        assert!(
            s.new_series
                .contains("RRULE:FREQ=WEEKLY;BYDAY=TH;UNTIL=20270401T140000Z\r\n"),
            "{}",
            s.new_series
        );
    }

    #[test]
    fn the_first_occurrence_is_not_split() {
        let d = draft("2027-03-03 09:00", "2027-03-03 09:30");
        assert_eq!(
            split(SERIES, &occurrence(3), &d, "n@x", Utc::now()),
            Ok(None)
        );
        assert_eq!(truncate(SERIES, &occurrence(3)), Ok(None));
    }

    #[test]
    fn a_moved_instance_and_a_counted_rule_are_refused() {
        let mut moved = occurrence(24);
        moved.recurrence_id = Some(dt("2027-03-24 09:00"));
        assert_eq!(truncate(SERIES, &moved), Err("moved-instance"));
        let counted = SERIES.replace("BYDAY=WE", "BYDAY=WE;COUNT=6");
        assert_eq!(truncate(&counted, &occurrence(17)), Err("count-rule"));
    }

    #[test]
    fn skipped_days_written_in_utc_are_compared_as_instants() {
        // 9:00 New York on 17 March is 13:00 UTC; 03-17 04:00Z is before the cut although its digits
        // are not, and 03-17 13:00Z is the cut itself.
        let stored = "BEGIN:VEVENT\r\nUID:s@x\r\nSUMMARY:P\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
DTEND;TZID=America/New_York:20270303T093000\r\nRRULE:FREQ=WEEKLY;BYDAY=WE\r\n\
EXDATE:20270310T130000Z,20270317T130000Z,20270324T130000Z\r\nEND:VEVENT\r\n";
        let s = split(
            stored,
            &occurrence(17),
            &draft("2027-03-17 09:00", "2027-03-17 09:30"),
            "n@x",
            Utc::now(),
        )
        .unwrap()
        .unwrap();
        assert!(
            s.cut.old.contains("EXDATE:20270310T130000Z\r\n"),
            "{}",
            s.cut.old
        );
        assert!(
            s.new_series
                .contains("EXDATE:20270317T130000Z,20270324T130000Z\r\n"),
            "{}",
            s.new_series
        );
    }

    #[test]
    fn an_all_day_split_of_a_timed_series_rewrites_the_dates_after_the_cut() {
        let mut d = draft("2027-03-17 00:00", "2027-03-18 00:00");
        d.all_day = true;
        let s = split(SERIES, &occurrence(17), &d, "n@x", Utc::now())
            .unwrap()
            .unwrap();
        assert!(
            s.new_series.contains("EXDATE;VALUE=DATE:20270331\r\n"),
            "{}",
            s.new_series
        );
        assert!(
            s.moved[0].contains("RECURRENCE-ID;VALUE=DATE:20270324\r\n"),
            "{}",
            s.moved[0]
        );
    }

    #[test]
    fn one_skipped_day_is_taken_out_of_an_exdate_list_whatever_zone_it_is_written_in() {
        let stored = "BEGIN:VEVENT\r\nUID:s@x\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=America/New_York:20270310T090000,20270317T090000\r\n\
EXDATE:20270324T130000Z\r\nEND:VEVENT\r\n";
        assert_eq!(
            without_exdate(stored, "20270317T090000").unwrap(),
            "BEGIN:VEVENT\r\nUID:s@x\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=America/New_York:20270310T090000\r\n\
EXDATE:20270324T130000Z\r\nEND:VEVENT\r\n"
        );
        assert_eq!(
            without_exdate(stored, "20270324T090000").unwrap(),
            "BEGIN:VEVENT\r\nUID:s@x\r\nDTSTART;TZID=America/New_York:20270303T090000\r\n\
RRULE:FREQ=WEEKLY;BYDAY=WE\r\nEXDATE;TZID=America/New_York:20270310T090000,20270317T090000\r\nEND:VEVENT\r\n"
        );
        assert_eq!(without_exdate(stored, "20270331T090000"), None);
    }
}
