//! A window nobody asked to keep goes away once the phone is there: one opened
//! at sign-in, or by the hotkey while no phone was connected. Any use of it, or
//! opening it by hand, keeps it.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::sleep;

use super::startup::AUTOSTART_FLAG;

/// From the phone connecting to the window closing.
const DELAY: Duration = Duration::from_millis(1500);

/// What brought the window up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opening {
    /// The tray, a second start of the exe, or a start that was not Windows's.
    ByHand,
    Autostart,
    Hotkey,
}

impl Opening {
    /// How this run of the app came to be, by its arguments.
    pub fn of_launch<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> Self {
        // The first is the exe.
        match args
            .into_iter()
            .skip(1)
            .any(|arg| arg.as_ref() == AUTOSTART_FLAG)
        {
            true => Self::Autostart,
            false => Self::ByHand,
        }
    }
}

#[derive(Default)]
pub struct AutoHide {
    /// The window is to close once a phone connects.
    armed: bool,
    connected: bool,
    /// Counts the phone's arrivals, so that a delay from an earlier one is void.
    arrival: u64,
}

impl AutoHide {
    /// The window has been brought up. `existed` is false if it was just made.
    pub fn opened(&mut self, by: Opening, existed: bool, connected: bool) {
        if by == Opening::ByHand {
            self.armed = false;
        } else if !existed {
            self.armed = !connected;
            self.connected = connected;
        }
        // One that is already there goes on as it was: the hotkey only brings
        // it to the front.
    }

    /// The phone has come or gone. On arrival at a window that is to close,
    /// gives the ticket to ask with after the delay.
    pub fn phone(&mut self, connected: bool) -> Option<u64> {
        let arrived = connected && !self.connected;
        self.connected = connected;
        if arrived {
            self.arrival += 1;
        }
        (arrived && self.armed).then_some(self.arrival)
    }

    /// The window has been used, or has gone.
    pub fn keep(&mut self) {
        self.armed = false;
    }

    fn due(&self, ticket: u64) -> bool {
        self.armed && self.connected && ticket == self.arrival
    }

    /// The window says nothing stands in the way. True if it is to be closed,
    /// which is asked for once.
    pub fn close(&mut self) -> bool {
        let close = self.armed && self.connected;
        if close {
            self.armed = false;
        }
        close
    }
}

/// After the delay, `ask`s the window whether it can go, unless it has been
/// used or the phone has left meanwhile.
pub async fn ask_later(state: &Mutex<AutoHide>, ticket: u64, ask: impl FnOnce()) {
    sleep(DELAY).await;
    let due = lock(state).due(ticket);
    if due {
        ask();
    }
}

pub fn lock(state: &Mutex<AutoHide>) -> MutexGuard<'_, AutoHide> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::*;

    /// A window made by `by`, with no phone there.
    fn made(by: Opening) -> AutoHide {
        let mut state = AutoHide::default();
        state.opened(by, false, false);
        state
    }

    #[test]
    fn only_the_flag_of_the_sign_in_entry_means_a_start_by_windows() {
        let launch = |args: &[&str]| Opening::of_launch(args);
        assert_eq!(launch(&["PocketPad.exe"]), Opening::ByHand);
        assert_eq!(
            launch(&["PocketPad.exe", "--autostart"]),
            Opening::Autostart
        );
        assert_eq!(launch(&["--autostarted"]), Opening::ByHand);
        // A folder named so is not the flag.
        assert_eq!(launch(&[r"C:\--autostart\PocketPad.exe"]), Opening::ByHand);
    }

    #[test]
    fn a_window_from_sign_in_or_the_hotkey_closes_when_the_phone_arrives() {
        for by in [Opening::Autostart, Opening::Hotkey] {
            let mut state = made(by);
            let ticket = state.phone(true).expect("armed");
            assert!(state.due(ticket), "{by:?}");
            assert!(state.close(), "{by:?}");
            assert!(!state.close(), "asked for once");
        }
    }

    #[test]
    fn a_window_opened_by_hand_stays() {
        let mut state = made(Opening::ByHand);
        assert_eq!(state.phone(true), None);
        assert!(!state.close());

        // Also one that was to close, once it has been asked for by hand.
        let mut state = made(Opening::Autostart);
        state.opened(Opening::ByHand, true, false);
        assert_eq!(state.phone(true), None);
    }

    #[test]
    fn the_hotkey_arms_only_a_window_it_makes_with_no_phone_there() {
        let mut state = AutoHide::default();
        state.opened(Opening::Hotkey, false, true);
        assert_eq!(state.phone(false), None);
        assert_eq!(state.phone(true), None, "was connected when opened");

        let mut state = made(Opening::ByHand);
        state.opened(Opening::Hotkey, true, false);
        assert_eq!(state.phone(true), None, "was there already, by hand");

        // Pressed again on a window that is to close, which changes nothing,
        // even as the phone arrives.
        let mut state = made(Opening::Autostart);
        state.opened(Opening::Hotkey, true, true);
        assert!(state.phone(true).is_some());
    }

    #[test]
    fn use_before_the_delay_is_over_keeps_the_window() {
        let mut state = made(Opening::Autostart);
        state.keep();
        assert_eq!(state.phone(true), None);

        let mut state = made(Opening::Autostart);
        let ticket = state.phone(true).unwrap();
        state.keep();
        assert!(!state.due(ticket));
        assert!(!state.close());
    }

    #[test]
    fn a_phone_that_leaves_within_the_delay_leaves_the_window() {
        let mut state = made(Opening::Autostart);
        let first = state.phone(true).unwrap();
        assert_eq!(state.phone(false), None);
        assert!(!state.due(first));
        assert!(!state.close());
        // The next arrival counts again, and only its own delay.
        let second = state.phone(true).unwrap();
        assert!(!state.due(first));
        assert!(state.due(second));
    }

    #[test]
    fn the_same_phone_told_again_is_no_arrival() {
        let mut state = made(Opening::Autostart);
        assert!(state.phone(true).is_some());
        // As when input is paused.
        assert_eq!(state.phone(true), None);
    }

    #[tokio::test(start_paused = true)]
    async fn the_window_is_asked_after_a_second_and_a_half() {
        let state = Arc::new(Mutex::new(made(Opening::Autostart)));
        let asked = Arc::new(AtomicBool::new(false));
        let ticket = lock(&state).phone(true).unwrap();
        let (held, seen) = (state.clone(), asked.clone());
        tokio::spawn(async move {
            ask_later(&held, ticket, move || seen.store(true, Ordering::SeqCst)).await;
        });
        sleep(Duration::from_millis(1400)).await;
        assert!(!asked.load(Ordering::SeqCst));
        sleep(Duration::from_millis(200)).await;
        assert!(asked.load(Ordering::SeqCst));
    }

    #[tokio::test(start_paused = true)]
    async fn a_window_used_meanwhile_is_not_asked() {
        let state = Mutex::new(made(Opening::Autostart));
        let ticket = lock(&state).phone(true).unwrap();
        let asking = ask_later(&state, ticket, || panic!("asked"));
        let using = async {
            sleep(Duration::from_millis(1000)).await;
            lock(&state).keep();
        };
        tokio::join!(asking, using);
    }
}
