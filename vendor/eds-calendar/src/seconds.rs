//! A `chrono::Duration` written as whole seconds, which is all a calendar's durations have.

use chrono::Duration;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

fn from<E: Error>(seconds: i64) -> Result<Duration, E> {
    Duration::try_seconds(seconds).ok_or_else(|| E::custom("duration out of range"))
}

pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
    d.num_seconds().serialize(s)
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
    from(i64::deserialize(d)?)
}

pub mod list {
    use super::*;

    pub fn serialize<S: Serializer>(all: &[Duration], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(all.iter().map(Duration::num_seconds))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Duration>, D::Error> {
        Vec::<i64>::deserialize(d)?.into_iter().map(from).collect()
    }
}
