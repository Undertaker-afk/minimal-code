//! Running indicators that do not flicker: a state shows only once it lasted a
//! moment, and then stays a moment. Approvals and errors never go through this.

use std::time::{Duration, Instant};

/// A state shorter than this never shows.
const SHOW_AFTER: Duration = Duration::from_millis(400);
/// Once shown, the indicator stays at least this long.
const KEEP_FOR: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, Debug, Default)]
pub struct DelayedStatus {
    on_since: Option<Instant>,
    shown_since: Option<Instant>,
}

impl DelayedStatus {
    /// Takes whether the state is on at `now`. Returns when the answer of
    /// [`Self::is_shown`] changes next unless the state changes first.
    pub fn update(&mut self, on: bool, now: Instant) -> Option<Instant> {
        if on {
            let since = *self.on_since.get_or_insert(now);
            if self.shown_since.is_none() {
                let due = since + SHOW_AFTER;
                if now < due {
                    return Some(due);
                }
                self.shown_since = Some(due);
            }
            return None;
        }
        self.on_since = None;
        let until = self.shown_since? + KEEP_FOR;
        if now < until {
            return Some(until);
        }
        self.shown_since = None;
        None
    }

    pub fn is_shown(&self) -> bool {
        self.shown_since.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_late_and_stays_a_while() {
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let mut status = DelayedStatus::default();

        // A short state never shows.
        assert_eq!(status.update(true, at(0)), Some(at(400)));
        assert!(!status.is_shown());
        assert_eq!(status.update(false, at(300)), None);
        assert!(!status.is_shown());

        // A longer one shows after the delay ...
        status.update(true, at(1000));
        assert_eq!(status.update(true, at(1399)), Some(at(1400)));
        assert!(!status.is_shown());
        assert_eq!(status.update(true, at(1450)), None);
        assert!(status.is_shown());

        // ... and stays at least as long, even when it ends right away.
        assert_eq!(status.update(false, at(1500)), Some(at(1800)));
        assert!(status.is_shown());
        assert_eq!(status.update(false, at(1800)), None);
        assert!(!status.is_shown());
    }
}
