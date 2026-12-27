//! Which monitors PocketPad has to do with, by the device path that stays with
//! each: the one it shows, and the one it put on the desktop itself, which it
//! may take off again where others are someone else's.

use std::time::{Duration, Instant};

/// How long a monitor has to be missing to be gone. Screens drop out for a
/// moment when the PC resumes or a monitor wakes.
pub const GONE_AFTER: Duration = Duration::from_secs(1);

#[derive(Default)]
pub struct Owned {
    shown: Option<String>,
    added: Option<String>,
    /// Since when `added` has not been on the desktop.
    missing: Option<Instant>,
}

impl Owned {
    /// The monitor that is shown.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// The monitor that was put on the desktop from here and is not yet known to
    /// be gone.
    pub fn added(&self) -> Option<&str> {
        self.added.as_deref()
    }

    /// Before Windows is asked to put `monitor` on the desktop, so that it is
    /// known even if that fails and leaves it there.
    pub fn adding(&mut self, monitor: &str) {
        self.added = Some(monitor.into());
        self.shown = self.added.clone();
        self.missing = None;
    }

    /// `monitor` is shown, or none is.
    pub fn show(&mut self, monitor: Option<&str>) {
        self.shown = monitor.map(Into::into);
    }

    /// The virtual screens on the desktop, as just read at `now`.
    ///
    /// One that was missing that long ago is taken to have been gone ever since,
    /// as every change of the screens is looked at: what is there now was put
    /// there anew, by someone else.
    pub fn seen(&mut self, there: &[&str], now: Instant) {
        let Some(added) = &self.added else {
            return;
        };
        if self.missing.is_some_and(|since| now - since >= GONE_AFTER) {
            self.added = None;
            self.missing = None;
        } else if there.contains(&added.as_str()) {
            self.missing = None;
        } else {
            self.missing.get_or_insert(now);
        }
    }

    /// Whether `monitor`, a virtual screen on the desktop, is to be taken off
    /// when none is wanted. With `every_one_ours` all are.
    pub fn takes_off(&self, monitor: &str, every_one_ours: bool) -> bool {
        every_one_ours || self.added() == Some(monitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGAIN: Duration = Duration::from_millis(1);

    fn added() -> (Owned, Instant) {
        let mut owned = Owned::default();
        owned.adding("x");
        (owned, Instant::now())
    }

    #[test]
    fn a_monitor_is_ours_from_before_it_is_added() {
        let (owned, _) = added();
        assert_eq!((owned.added(), owned.shown()), (Some("x"), Some("x")));
    }

    #[test]
    fn it_stays_ours_while_it_is_there_or_only_gone_for_a_moment() {
        let (mut owned, now) = added();
        owned.seen(&["v", "x"], now);
        owned.seen(&[], now + GONE_AFTER);
        assert_eq!(owned.added(), Some("x"));
        owned.seen(&["x"], now + GONE_AFTER + AGAIN);
        // The next time it is missing starts anew.
        owned.seen(&[], now + GONE_AFTER * 3);
        owned.seen(&[], now + GONE_AFTER * 4 - AGAIN);
        assert_eq!(owned.added(), Some("x"));
    }

    #[test]
    fn once_gone_for_good_it_is_not_ours_when_it_comes_back() {
        let (mut owned, now) = added();
        owned.seen(&["v"], now);
        owned.seen(&["v"], now + GONE_AFTER);
        assert_eq!(owned.added(), None);
        owned.seen(&["x"], now + GONE_AFTER * 2);
        assert_eq!(owned.added(), None);
        // It is still the one that was being shown, until another is.
        assert_eq!(owned.shown(), Some("x"));
    }

    #[test]
    fn showing_one_that_is_there_does_not_make_it_ours() {
        let mut owned = Owned::default();
        owned.show(Some("y"));
        assert_eq!((owned.added(), owned.shown()), (None, Some("y")));
        // And the one that was added stays known beside it.
        let (mut owned, _) = added();
        owned.show(Some("y"));
        assert_eq!((owned.added(), owned.shown()), (Some("x"), Some("y")));
        owned.show(None);
        assert_eq!((owned.added(), owned.shown()), (Some("x"), None));
    }

    #[test]
    fn one_that_is_back_only_after_that_is_someone_elses() {
        let (mut owned, now) = added();
        owned.seen(&[], now);
        owned.seen(&["x"], now + GONE_AFTER);
        assert_eq!(owned.added(), None);
    }

    #[test]
    fn only_what_was_added_is_taken_off_unless_every_one_is_ours() {
        let (mut owned, _) = added();
        // Even before it has been shown, as after adding it failed.
        owned.show(None);
        assert!(owned.takes_off("x", false));
        assert!(!owned.takes_off("v", false));
        assert!(owned.takes_off("v", true));
        assert!(!Owned::default().takes_off("x", false));
    }
}
