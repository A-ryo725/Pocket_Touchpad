//! When to try again to take off a monitor that is on the desktop and should
//! not be. Windows may refuse for a while, as when it is the only screen left or
//! the PC is locked, and a program may keep bringing it back.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How often it is taken off as soon as it is seen, within `AT_ONCE_WITHIN`.
pub const AT_ONCE: usize = 5;
pub const AT_ONCE_WITHIN: Duration = Duration::from_secs(60);

pub struct Retries {
    first: Duration,
    longest: Duration,
    wait: Duration,
    at: Option<Instant>,
    failing: bool,
    at_once: VecDeque<Instant>,
}

impl Retries {
    /// After a failure the first wait is `first`, and each next one twice the
    /// last, up to `longest`.
    pub fn new(first: Duration, longest: Duration) -> Self {
        Self {
            first,
            longest,
            wait: first,
            at: None,
            failing: false,
            at_once: VecDeque::new(),
        }
    }

    /// When there is a next try.
    pub fn due(&self) -> Option<Instant> {
        self.at
    }

    /// Taking it off failed. True if it is the first failure since `done`.
    pub fn failed(&mut self, now: Instant) -> bool {
        let first = !self.failing;
        self.failing = true;
        self.at = Some(now + self.wait);
        self.wait = (self.wait * 2).min(self.longest);
        first
    }

    /// Nothing is left to take off.
    pub fn done(&mut self) {
        self.failing = false;
        self.wait = self.first;
        self.at = None;
    }

    /// Whether to try now, with one there to take off.
    pub fn may_try(&mut self, now: Instant) -> bool {
        if let Some(at) = self.at {
            if now < at {
                return false;
            }
            self.at = None;
            return true;
        }
        while self
            .at_once
            .front()
            .is_some_and(|&tried| now - tried >= AT_ONCE_WITHIN)
        {
            self.at_once.pop_front();
        }
        if self.at_once.len() < AT_ONCE {
            self.at_once.push_back(now);
            true
        } else {
            self.at = Some(now + self.longest);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Duration = Duration::from_secs(5);
    const LONGEST: Duration = Duration::from_secs(60);
    const EARLY: Duration = Duration::from_millis(1);

    fn retries() -> (Retries, Instant) {
        (Retries::new(FIRST, LONGEST), Instant::now())
    }

    #[test]
    fn one_that_is_seen_is_tried_at_once() {
        let (mut retries, now) = retries();
        assert!(retries.may_try(now));
        assert_eq!(retries.due(), None);
    }

    #[test]
    fn after_a_failure_the_wait_doubles_up_to_the_longest() {
        let (mut retries, mut now) = retries();
        for wait in [5, 10, 20, 40, 60, 60] {
            retries.failed(now);
            let wait = Duration::from_secs(wait);
            assert_eq!(retries.due(), Some(now + wait));
            assert!(!retries.may_try(now + wait - EARLY));
            now += wait;
            assert!(retries.may_try(now), "{wait:?}");
        }
    }

    #[test]
    fn only_the_first_failure_is_news() {
        let (mut retries, now) = retries();
        assert!(retries.failed(now));
        assert!(!retries.failed(now));
        retries.done();
        assert!(retries.failed(now));
    }

    #[test]
    fn once_done_the_next_failure_starts_over() {
        let (mut retries, now) = retries();
        retries.failed(now);
        retries.failed(now);
        retries.done();
        assert_eq!(retries.due(), None);
        retries.failed(now);
        assert_eq!(retries.due(), Some(now + FIRST));
    }

    #[test]
    fn one_that_keeps_coming_back_is_soon_only_tried_slowly() {
        let (mut retries, now) = retries();
        for _ in 0..AT_ONCE {
            assert!(retries.may_try(now));
            retries.done();
        }
        assert!(!retries.may_try(now));
        assert_eq!(retries.due(), Some(now + LONGEST));
        assert!(!retries.may_try(now + LONGEST - EARLY));
        assert!(retries.may_try(now + LONGEST));
        retries.done();
        // A minute later it is as at the start.
        assert!(retries.may_try(now + AT_ONCE_WITHIN));
    }
}
