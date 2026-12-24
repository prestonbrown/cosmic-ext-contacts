//! When the sign that something is still being read is on show: once reading has lasted [`AFTER`], until
//! nothing is left to read. A quick read draws nothing.

use std::time::{Duration, Instant};

pub const AFTER: Duration = Duration::from_millis(300);

#[derive(Debug, Default)]
pub struct Sign {
    since: Option<Instant>,
}

impl Sign {
    /// Takes whether something is being read at `now`. True when that has just begun, so the caller can
    /// draw again after [`AFTER`].
    pub fn set(&mut self, busy: bool, now: Instant) -> bool {
        if !busy {
            self.since = None;
            return false;
        }
        let began = self.since.is_none();
        self.since.get_or_insert(now);
        began
    }

    pub fn shown(&self, now: Instant) -> bool {
        self.since
            .is_some_and(|s| now.saturating_duration_since(s) >= AFTER)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_waits_300_ms_stays_while_busy_and_starts_over() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut s = Sign::default();
        assert!(!s.set(false, ms(0)) && !s.shown(ms(1000)));
        assert!(s.set(true, ms(0)), "reading began");
        assert!(!s.shown(ms(299)));
        assert!(s.shown(ms(300)));
        // Still busy: the wait is counted from where it began.
        assert!(!s.set(true, ms(400)));
        assert!(s.shown(ms(401)));
        s.set(false, ms(500));
        assert!(!s.shown(ms(1000)), "gone when all is read");
        assert!(s.set(true, ms(1000)));
        assert!(!s.shown(ms(1100)), "a new read waits again");
    }
}
