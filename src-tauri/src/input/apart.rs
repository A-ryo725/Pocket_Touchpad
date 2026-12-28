//! How far apart the pen's device and the fingers' are destroyed. Destroyed
//! together, what the second one holds stays down for good, as CI has shown;
//! 1 ms apart was enough there. No OS calls, so that it is tested everywhere.

use std::time::{Duration, Instant};

pub const APART: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Pen,
    Touch,
}

/// When each of the two devices was last destroyed.
pub struct Destroyed([Option<Instant>; 2]);

impl Destroyed {
    pub const fn never() -> Self {
        Self([None; 2])
    }

    /// What is left to wait at `now` before the device of `kind` may be
    /// destroyed. Only for one that may hold a contact, and only after the
    /// other one: waiting after its own kind would cost every refused touch of
    /// a locked screen the wait.
    pub fn wait(&self, kind: Kind, may_hold: bool, now: Instant) -> Duration {
        let other = match kind {
            Kind::Pen => Kind::Touch,
            Kind::Touch => Kind::Pen,
        };
        match self.0[other as usize] {
            Some(went) if may_hold => APART.saturating_sub(now.saturating_duration_since(went)),
            _ => Duration::ZERO,
        }
    }

    pub fn went(&mut self, kind: Kind, at: Instant) {
        self.0[kind as usize] = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn one_that_may_hold_a_contact_waits_out_the_time_after_the_other() {
        for (one, other) in [(Kind::Pen, Kind::Touch), (Kind::Touch, Kind::Pen)] {
            let start = Instant::now();
            let mut destroyed = Destroyed::never();
            assert_eq!(destroyed.wait(one, true, start), Duration::ZERO);
            destroyed.went(other, start);
            assert_eq!(destroyed.wait(one, true, start), APART);
            assert_eq!(destroyed.wait(one, true, start + 5 * MS), APART - 5 * MS);
            assert_eq!(destroyed.wait(one, true, start + APART), Duration::ZERO);
            assert_eq!(
                destroyed.wait(one, true, start + 100 * APART),
                Duration::ZERO
            );
            // Nothing of it can stay down.
            assert_eq!(destroyed.wait(one, false, start), Duration::ZERO);
            // Its own kind holds nothing up.
            assert_eq!(destroyed.wait(other, true, start), Duration::ZERO);
            // The later of the other's counts.
            destroyed.went(other, start + 10 * MS);
            assert_eq!(destroyed.wait(one, true, start + 15 * MS), APART - 5 * MS);
        }
    }
}
