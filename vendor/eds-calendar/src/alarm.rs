//! An event's alarms: what each one does and when, and writing the ones an editor offers. Only a display
//! alarm that counts from the start and fires once is edited; every other one stays as it is stored.

use chrono::{Duration, NaiveDateTime};

use crate::ical::parse_duration;
use crate::text::{escape, split_line};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Action {
    Display,
    Audio,
    Email,
    /// No ACTION, or another one.
    #[default]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Trigger {
    /// This long before the start; negative is after it.
    Start(#[cfg_attr(feature = "serde", serde(with = "crate::seconds"))] Duration),
    /// This long before the end.
    End(#[cfg_attr(feature = "serde", serde(with = "crate::seconds"))] Duration),
    /// At this moment, in UTC.
    At(NaiveDateTime),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Alarm {
    pub action: Action,
    pub trigger: Trigger,
    /// It goes off again after a while (REPEAT).
    pub repeats: bool,
}

impl Alarm {
    /// A display alarm `before` the start.
    pub fn display(before: Duration) -> Alarm {
        Alarm {
            action: Action::Display,
            trigger: Trigger::Start(before),
            repeats: false,
        }
    }

    /// How long before the start, for an alarm an editor can change; None for one it leaves alone.
    pub fn editable(&self) -> Option<Duration> {
        match (self.action, self.trigger, self.repeats) {
            (Action::Display, Trigger::Start(before), false) => Some(before),
            _ => None,
        }
    }
}

/// The editable alarms' times, the earliest to fire first, each once.
pub fn editable(alarms: &[Alarm]) -> Vec<Duration> {
    let mut all: Vec<Duration> = alarms.iter().filter_map(Alarm::editable).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.dedup();
    all
}

/// The alarm that the lines of one VALARM describe; None without a readable trigger.
pub(crate) fn read<'a>(lines: impl IntoIterator<Item = &'a str>) -> Option<Alarm> {
    let mut action = Action::Other;
    let mut trigger = None;
    let mut repeats = false;
    for line in lines {
        let Some((name, params, value)) = split_line(line) else {
            continue;
        };
        let has = |key: &str, wanted: &str| {
            params
                .iter()
                .any(|(k, v)| k == key && v.eq_ignore_ascii_case(wanted))
        };
        match name.as_str() {
            "ACTION" => {
                action = match value.trim().to_ascii_uppercase().as_str() {
                    "DISPLAY" => Action::Display,
                    "AUDIO" => Action::Audio,
                    "EMAIL" => Action::Email,
                    _ => Action::Other,
                }
            }
            "REPEAT" => repeats = value.trim() != "0",
            "TRIGGER" => {
                let value = value.trim();
                trigger = if has("VALUE", "DATE-TIME") {
                    NaiveDateTime::parse_from_str(
                        value.trim_end_matches(['Z', 'z']),
                        "%Y%m%dT%H%M%S",
                    )
                    .ok()
                    .map(Trigger::At)
                } else {
                    parse_duration(value).map(|d| {
                        if has("RELATED", "END") {
                            Trigger::End(-d)
                        } else {
                            Trigger::Start(-d)
                        }
                    })
                };
            }
            _ => {}
        }
    }
    Some(Alarm {
        action,
        trigger: trigger?,
        repeats,
    })
}

/// An iCalendar duration that fires `before` the start: `-PT15M`, `-P1D`, `PT9H`.
fn trigger_value(before: Duration) -> String {
    let seconds = before.num_seconds();
    let sign = if seconds > 0 { "-" } else { "" };
    let seconds = seconds.unsigned_abs();
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (hours, minutes, last) = (rest / 3_600, rest % 3_600 / 60, rest % 60);
    let mut time = String::new();
    for (n, unit) in [(hours, 'H'), (minutes, 'M'), (last, 'S')] {
        if n > 0 {
            time.push_str(&format!("{n}{unit}"));
        }
    }
    match (days, time.is_empty()) {
        (0, true) => "PT0S".to_string(),
        (0, false) => format!("{sign}PT{time}"),
        (d, true) => format!("{sign}P{d}D"),
        (d, false) => format!("{sign}P{d}DT{time}"),
    }
}

/// The lines of a new display alarm `before` the start of an event called `summary`, under the alarm
/// UID `uid`, as Evolution writes one.
pub(crate) fn lines(before: Duration, summary: &str, uid: &str) -> Vec<String> {
    let text = if summary.trim().is_empty() {
        "Reminder"
    } else {
        summary.trim()
    };
    vec![
        "BEGIN:VALARM".into(),
        format!("X-EVOLUTION-ALARM-UID:{uid}"),
        "ACTION:DISPLAY".into(),
        format!("DESCRIPTION:{}", escape(text)),
        format!(
            "TRIGGER;VALUE=DURATION;RELATED=START:{}",
            trigger_value(before)
        ),
        "END:VALARM".into(),
    ]
}
