//! Hides short cache underruns. A live stream starves mpv for a few
//! milliseconds again and again; showing each one makes the label flicker.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

/// An underrun must last this long before the user is told about it.
pub const DELAY: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct Debounce {
    since: Option<Instant>,
    shown: bool,
}

impl Debounce {
    /// Feeds a raw `paused-for-cache` change. Returns `Some(false)` when a
    /// shown underrun ends.
    pub fn set(&mut self, buffering: bool, now: Instant) -> Option<bool> {
        if buffering {
            if !self.shown {
                self.since.get_or_insert(now);
            }
            return None;
        }
        self.since = None;
        std::mem::take(&mut self.shown).then_some(false)
    }

    /// Returns `Some(true)` once, when an underrun has lasted [`DELAY`].
    pub fn tick(&mut self, now: Instant) -> Option<bool> {
        if now.saturating_duration_since(self.since?) < DELAY {
            return None;
        }
        self.since = None;
        self.shown = true;
        Some(true)
    }

    /// Time until [`Self::tick`] has something to report.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.since
            .map(|since| (since + DELAY).saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_underruns_are_never_reported() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        for i in 0..10 {
            let at = start + Duration::from_millis(i * 300);
            assert_eq!(debounce.set(true, at), None);
            assert_eq!(debounce.tick(at + Duration::from_millis(100)), None);
            assert_eq!(debounce.set(false, at + Duration::from_millis(100)), None);
        }
        assert_eq!(debounce.tick(start + Duration::from_secs(10)), None);
    }

    #[test]
    fn a_long_underrun_is_reported_once_and_then_cleared() {
        let start = Instant::now();
        let mut debounce = Debounce::default();
        debounce.set(true, start);
        assert_eq!(debounce.wait(start), Some(DELAY));
        // A repeated `true` must not restart the delay.
        debounce.set(true, start + Duration::from_secs(1));
        assert_eq!(debounce.tick(start + DELAY), Some(true));
        assert_eq!(debounce.tick(start + DELAY * 2), None);
        assert_eq!(debounce.set(false, start + DELAY * 2), Some(false));
    }
}
