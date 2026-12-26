//! When a picture is due.

use std::time::{Duration, Instant};

/// How long to look for a change while nothing is due.
const LOOK: Duration = Duration::from_millis(100);
/// So as not to spin while the link is full.
const SHORTEST: Duration = Duration::from_millis(1);

#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub interval: Duration,
    /// How long a screen that has come to rest is sent on, which sharpens it.
    pub refine: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(1) / 60,
            refine: Duration::from_millis(300),
        }
    }
}

pub struct Pace {
    tuning: Tuning,
    changed: Option<Instant>,
    /// Changed since the last picture.
    dirty: bool,
    /// The earliest time for the next picture.
    next: Option<Instant>,
}

impl Pace {
    pub fn new(tuning: Tuning) -> Self {
        Self {
            tuning,
            changed: None,
            dirty: false,
            next: None,
        }
    }

    pub fn changed(&mut self, now: Instant) {
        self.changed = Some(now);
        self.dirty = true;
    }

    /// `key` asks for a picture whether or not there is a change; `ready` is
    /// whether the last one has gone out.
    pub fn due(&self, now: Instant, key: bool, ready: bool) -> bool {
        ready && self.wanted(now, key) && self.next.is_none_or(|next| now >= next)
    }

    /// Returns since when the screen has looked like the picture. One that only
    /// sharpens the last is new to the tablet all the same.
    pub fn sent(&mut self, now: Instant) -> Instant {
        let interval = self.tuning.interval;
        // Counted from when it was due, or each delay would add to the next.
        let steady = self.next.unwrap_or(now) + interval;
        self.next = Some(steady.max(now + interval / 2));
        let dirty = std::mem::take(&mut self.dirty);
        self.changed.filter(|_| dirty).unwrap_or(now)
    }

    /// How long to look for a change before asking again.
    pub fn wait(&self, now: Instant, key: bool) -> Duration {
        if !self.wanted(now, key) {
            return LOOK;
        }
        let left = self.next.map(|next| next.saturating_duration_since(now));
        left.unwrap_or_default().max(SHORTEST)
    }

    fn wanted(&self, now: Instant, key: bool) -> bool {
        let refining = |at| now.saturating_duration_since(at) < self.tuning.refine;
        key || self.dirty || self.changed.is_some_and(refining)
    }
}

/// When to tell the user that the screen cannot be shown. The lock screen and
/// the like end a capture for a moment only.
#[derive(Default)]
pub struct Trouble {
    shown: bool,
    since: Option<Instant>,
}

impl Trouble {
    /// How long failures go on before the user is told.
    const GIVE_UP: Duration = Duration::from_secs(3);

    pub fn picture(&mut self) {
        self.shown = true;
        self.since = None;
    }

    /// After a failure: whether to give up.
    pub fn failed(&mut self, now: Instant) -> bool {
        // Without a single picture there is little hope, and the user waits.
        !self.shown || now - *self.since.get_or_insert(now) >= Self::GIVE_UP
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn a_still_screen_sends_nothing() {
        let now = Instant::now();
        let pace = Pace::new(Tuning::default());
        assert!(!pace.due(now, false, true));
        assert_eq!(pace.wait(now, false), 100 * MS);
    }

    #[test]
    fn a_change_goes_out_at_once_and_no_two_within_a_sixtieth() {
        let now = Instant::now();
        let mut pace = Pace::new(Tuning::default());
        pace.changed(now);
        assert!(pace.due(now, false, true));
        pace.sent(now);
        pace.changed(now + 5 * MS);
        assert!(!pace.due(now + 16 * MS, false, true));
        let wait = pace.wait(now + 5 * MS, false);
        assert!(wait > 11 * MS && wait < 12 * MS, "{wait:?}");
        assert!(pace.due(now + 17 * MS, false, true));
    }

    #[test]
    fn trouble_is_told_once_it_lasts() {
        let now = Instant::now();
        let second = Duration::from_secs(1);
        let mut trouble = Trouble::default();
        assert!(trouble.failed(now), "nothing was ever shown");

        // However long nothing has moved before it.
        let mut trouble = Trouble::default();
        trouble.picture();
        assert!(!trouble.failed(now + 60 * second));
        assert!(!trouble.failed(now + 62 * second));
        trouble.picture();
        assert!(!trouble.failed(now + 64 * second));
        assert!(trouble.failed(now + 67 * second));
    }

    #[test]
    fn a_picture_is_as_old_as_the_change_it_shows() {
        let now = Instant::now();
        let mut pace = Pace::new(Tuning::default());
        pace.changed(now);
        assert_eq!(pace.sent(now + 3 * MS), now);
        assert_eq!(pace.sent(now + 20 * MS), now + 20 * MS);
    }

    #[test]
    fn a_late_picture_does_not_delay_the_ones_after_it() {
        let now = Instant::now();
        let mut pace = Pace::new(Tuning::default());
        pace.changed(now);
        pace.sent(now);
        pace.changed(now + 20 * MS);
        pace.sent(now + 20 * MS);
        assert!(pace.due(now + 34 * MS, false, true));
        assert!(!pace.due(now + 33 * MS, false, true));
    }

    #[test]
    fn it_sharpens_a_screen_that_has_come_to_rest_and_then_stops() {
        let now = Instant::now();
        let mut pace = Pace::new(Tuning::default());
        pace.changed(now);
        let mut sent = vec![];
        for ms in 0..1000 {
            let at = now + ms * MS;
            if pace.due(at, false, true) {
                pace.sent(at);
                sent.push(ms);
            }
        }
        let last = *sent.last().unwrap();
        assert!((280..300).contains(&last), "{last}");
        assert!((17..=18).contains(&sent.len()), "{}", sent.len());
    }

    #[test]
    fn a_key_picture_is_due_on_a_still_screen_too() {
        let now = Instant::now();
        let pace = Pace::new(Tuning::default());
        assert!(pace.due(now, true, true));
        assert_eq!(pace.wait(now, true), MS);
    }

    #[test]
    fn what_changed_while_the_link_was_full_goes_out_once() {
        let now = Instant::now();
        let tuning = Tuning {
            refine: Duration::ZERO,
            ..Tuning::default()
        };
        let mut pace = Pace::new(tuning);
        for ms in 0..100 {
            pace.changed(now + ms * MS);
            assert!(!pace.due(now + ms * MS, false, false));
        }
        // Looks again soon, but does not spin.
        assert_eq!(pace.wait(now + 100 * MS, false), MS);
        assert!(pace.due(now + 100 * MS, false, true));
        pace.sent(now + 100 * MS);
        assert!(!pace.due(now + 200 * MS, false, true));
    }
}
