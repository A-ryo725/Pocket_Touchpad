//! Decides when the extra monitor comes and goes. It only decides: whoever
//! carries out an order tells what came of it, and tells the time.

use std::time::{Duration, Instant};

use super::{nearest, Size, SIZES};

/// What happened.
///
/// Whoever feeds these keeps to the following, as the keeper cannot look at the
/// screens itself. A monitor that Windows brings back while none is meant to be
/// there is said with `Again`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// A tablet with a screen of this size is to have a monitor.
    Wanted(Size),
    /// The tablet is gone, maybe only for a moment.
    Lost,
    /// No monitor is to be there, from now.
    Stop,
    /// The order to attach was carried out: the monitor is on the desktop.
    Attached,
    /// The order could not be carried out. After an order to attach, this says
    /// that no monitor is on the desktop: if one was left there all the same,
    /// answer `Left` instead, so that it is never believed gone. After an order
    /// to detach it may still be there.
    Failed,
    /// The order to detach was carried out, or there was nothing to take away.
    Detached,
    /// An order to attach failed, yet the monitor is on the desktop.
    Left,
    /// A monitor is on the desktop that should not be: try to take it away once
    /// more.
    Again,
    /// Someone else took the monitor away. Said only once the outstanding order
    /// has its answer, and only from a fresh look at the screens, never from a
    /// notification that may be old: our own orders change them too.
    Removed,
}

/// What is to be done, to be answered with `Attached`, `Detached`, `Failed` or
/// `Left`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Attach(Size),
    Detach,
}

#[derive(Clone, Copy)]
enum Monitor {
    Absent,
    Present(Size),
    /// It would not go, so it may or may not be there.
    Unsure,
}

pub struct Keeper {
    linger: Duration,
    monitor: Monitor,
    wanted: Option<Size>,
    /// When to stop wanting it, after the tablet was lost.
    leaving: Option<Instant>,
    /// The order that has no answer yet.
    out: Option<Order>,
    /// Whether something was asked for since that order was given.
    asked_since: bool,
}

impl Keeper {
    /// `linger` is how long the monitor stays after its tablet is lost, so that
    /// a short break does not move the windows that are on it.
    pub fn new(linger: Duration) -> Self {
        Self {
            linger,
            monitor: Monitor::Absent,
            wanted: None,
            leaving: None,
            out: None,
            asked_since: false,
        }
    }

    pub fn take(&mut self, input: Input, now: Instant) -> Option<Order> {
        match input {
            Input::Wanted(view) => self.ask(Some(view)),
            Input::Stop => self.ask(None),
            Input::Lost => {
                if self.wanted.is_some() {
                    self.leaving.get_or_insert(now + self.linger);
                }
                None
            }
            // An answer that does not fit the order that is out changes nothing,
            // so that it cannot clear that one.
            Input::Attached => {
                let Some(Order::Attach(view)) = self.out else {
                    return None;
                };
                self.out = None;
                self.monitor = Monitor::Present(view);
                self.order()
            }
            Input::Detached => {
                if self.out != Some(Order::Detach) {
                    return None;
                }
                self.out = None;
                self.monitor = Monitor::Absent;
                self.order()
            }
            Input::Failed => {
                if self.out.take()? == Order::Detach {
                    self.monitor = Monitor::Unsure;
                }
                // Tried again by itself, it would most likely fail for ever.
                self.asked_since.then(|| self.order()).flatten()
            }
            Input::Left => {
                let Some(Order::Attach(_)) = self.out else {
                    return None;
                };
                self.out = None;
                self.monitor = Monitor::Unsure;
                // Only a wish made meanwhile is followed once it has gone:
                // the one that failed is not tried again.
                if !self.asked_since {
                    self.wanted = None;
                    self.leaving = None;
                }
                self.order()
            }
            Input::Again => {
                if self.out.is_some() {
                    return None;
                }
                match self.monitor {
                    Monitor::Present(_) => return None,
                    Monitor::Absent => {
                        self.wanted = None;
                        self.leaving = None;
                    }
                    Monitor::Unsure => {}
                }
                self.monitor = Monitor::Unsure;
                self.order()
            }
            Input::Removed => {
                // With an order out, its answer says how things are.
                if self.out.is_none() {
                    self.monitor = Monitor::Absent;
                    self.wanted = None;
                    self.leaving = None;
                }
                None
            }
        }
    }

    /// Takes back the order that is out, which was not carried out, and gives
    /// what is to be done now.
    pub fn withdraw(&mut self) -> Option<Order> {
        self.out.take()?;
        self.order()
    }

    /// Whether no order is out and no monitor is there that is meant to be, so
    /// that one which is on the desktop all the same can be taken away with
    /// `Input::Again`.
    pub fn shows_none(&self) -> bool {
        self.out.is_none() && !matches!(self.monitor, Monitor::Present(_))
    }

    /// Whether the tablet a monitor is wanted for is still there: neither lost
    /// nor stopped since it was asked for.
    pub fn awaited(&self) -> bool {
        self.wanted.is_some() && self.leaving.is_none()
    }

    /// When `tick` has something to do.
    pub fn due(&self) -> Option<Instant> {
        self.leaving
    }

    pub fn tick(&mut self, now: Instant) -> Option<Order> {
        if self.leaving.is_some_and(|at| now >= at) {
            self.ask(None)
        } else {
            None
        }
    }

    fn ask(&mut self, wanted: Option<Size>) -> Option<Order> {
        self.wanted = wanted;
        self.leaving = None;
        self.asked_since = true;
        self.order()
    }

    /// The next step from what is there to what is wanted, one at a time.
    fn order(&mut self) -> Option<Order> {
        if self.out.is_some() {
            return None;
        }
        let order = match (self.monitor, self.wanted) {
            (Monitor::Absent, Some(view)) => Order::Attach(view),
            (Monitor::Absent, None) => return None,
            (Monitor::Present(had), Some(view)) if same_shape(had, view) => return None,
            _ => Order::Detach,
        };
        self.out = Some(order);
        self.asked_since = false;
        Some(order)
    }
}

/// Whether both get the same monitor, so that it can stay.
///
/// Goes by our own six sizes, also where the driver was installed some other way
/// and has a list of its own. Ours are close together, so two views that share
/// one of them differ little, and the worst a kept monitor does is black edges a
/// little wider than need be. The other way round, a change of ours that means
/// the same size there only takes the monitor off and on again.
fn same_shape(a: Size, b: Size) -> bool {
    nearest(a, &SIZES) == nearest(b, &SIZES)
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Size = Size {
        width: 1024,
        height: 768,
    };
    const B: Size = Size {
        width: 412,
        height: 915,
    };
    const LINGER: Duration = Duration::from_secs(10);

    fn keeper() -> (Keeper, Instant) {
        (Keeper::new(LINGER), Instant::now())
    }

    /// With the monitor there, in the shape of `A`.
    fn showing() -> (Keeper, Instant) {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Attached, now);
        (keeper, now)
    }

    #[test]
    fn a_monitor_comes_when_wanted() {
        let (mut keeper, now) = keeper();
        assert_eq!(keeper.take(Input::Wanted(A), now), Some(Order::Attach(A)));
        assert_eq!(keeper.take(Input::Attached, now), None);
    }

    #[test]
    fn one_order_at_a_time() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Wanted(B), now), None);
        assert_eq!(keeper.take(Input::Attached, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));
    }

    #[test]
    fn only_the_latest_wish_is_followed() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Wanted(B), now);
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Attached, now), None);
    }

    #[test]
    fn it_stays_ten_seconds_after_a_loss() {
        let (mut keeper, now) = showing();
        assert_eq!(keeper.take(Input::Lost, now), None);
        assert_eq!(keeper.due(), Some(now + LINGER));
        assert_eq!(keeper.tick(now + Duration::from_millis(9_900)), None);
        assert_eq!(keeper.tick(now + LINGER), Some(Order::Detach));
        assert_eq!(keeper.due(), None);
    }

    #[test]
    fn a_second_loss_does_not_start_the_wait_again() {
        let (mut keeper, now) = showing();
        keeper.take(Input::Lost, now);
        keeper.take(Input::Lost, now + Duration::from_secs(5));
        assert_eq!(keeper.due(), Some(now + LINGER));
    }

    #[test]
    fn the_same_shape_back_in_time_keeps_it() {
        let (mut keeper, now) = showing();
        keeper.take(Input::Lost, now);
        assert_eq!(keeper.take(Input::Wanted(A), now), None);
        assert_eq!(keeper.due(), None);
    }

    #[test]
    fn holding_it_the_other_way_is_the_same_shape() {
        let (mut keeper, now) = showing();
        let turned = Size {
            width: 768,
            height: 1024,
        };
        assert_eq!(keeper.take(Input::Wanted(turned), now), None);
    }

    #[test]
    fn another_shape_back_in_time_replaces_it() {
        let (mut keeper, now) = showing();
        keeper.take(Input::Lost, now);
        assert_eq!(keeper.take(Input::Wanted(B), now), Some(Order::Detach));
        assert_eq!(keeper.due(), None);
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));
    }

    #[test]
    fn stop_does_not_wait() {
        let (mut keeper, now) = showing();
        assert_eq!(keeper.take(Input::Stop, now), Some(Order::Detach));

        let (mut keeper, now) = showing();
        keeper.take(Input::Lost, now);
        assert_eq!(keeper.take(Input::Stop, now), Some(Order::Detach));
        assert_eq!(keeper.due(), None);
    }

    #[test]
    fn stop_while_it_is_coming() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Stop, now), None);
        assert_eq!(keeper.take(Input::Attached, now), Some(Order::Detach));
    }

    #[test]
    fn the_wait_can_run_out_while_it_is_coming() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Lost, now);
        assert_eq!(keeper.tick(now + LINGER), None);
        assert_eq!(keeper.take(Input::Attached, now), Some(Order::Detach));
    }

    #[test]
    fn a_failure_is_not_tried_again_by_itself() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Failed, now), None);
        keeper.take(Input::Lost, now);
        assert_eq!(keeper.tick(now + LINGER), None);
        assert_eq!(keeper.take(Input::Wanted(A), now), Some(Order::Attach(A)));
    }

    #[test]
    fn what_was_asked_during_a_failure_is_still_done() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Wanted(B), now);
        assert_eq!(keeper.take(Input::Failed, now), Some(Order::Attach(B)));
        assert_eq!(keeper.take(Input::Failed, now), None);
    }

    /// With the monitor perhaps still there, as taking it away failed.
    fn stuck() -> (Keeper, Instant) {
        let (mut keeper, now) = showing();
        keeper.take(Input::Stop, now);
        assert_eq!(keeper.take(Input::Failed, now), None);
        (keeper, now)
    }

    #[test]
    fn a_monitor_that_would_not_go_is_taken_away_again_when_asked() {
        let (mut keeper, now) = stuck();
        assert_eq!(keeper.take(Input::Stop, now), Some(Order::Detach));

        let (mut keeper, now) = stuck();
        assert_eq!(keeper.take(Input::Wanted(A), now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(A)));
    }

    #[test]
    fn a_loss_after_a_failed_change_of_shape_tries_again_in_time() {
        let (mut keeper, now) = showing();
        keeper.take(Input::Wanted(B), now);
        assert_eq!(keeper.take(Input::Failed, now), None);
        assert_eq!(keeper.take(Input::Lost, now), None);
        assert_eq!(keeper.tick(now + LINGER), Some(Order::Detach));
    }

    #[test]
    fn taken_away_by_the_user_is_left_so() {
        let (mut keeper, now) = showing();
        assert_eq!(keeper.take(Input::Removed, now), None);
        assert_eq!(keeper.take(Input::Lost, now), None);
        assert_eq!(keeper.due(), None);
        assert_eq!(keeper.take(Input::Wanted(A), now), Some(Order::Attach(A)));
    }

    #[test]
    fn going_while_an_order_is_out_is_left_to_the_answer() {
        let (mut keeper, now) = showing();
        keeper.take(Input::Wanted(B), now);
        assert_eq!(keeper.take(Input::Removed, now), None);
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));
    }

    #[test]
    fn a_wrong_answer_does_not_clear_another_order() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Detached, now), None);
        // The order to attach is still out, so nothing else is ordered.
        assert_eq!(keeper.take(Input::Wanted(B), now), None);
        assert_eq!(keeper.take(Input::Attached, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Attached, now), None);
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));
    }

    #[test]
    fn a_monitor_left_behind_goes_without_trying_for_one_again() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        assert_eq!(keeper.take(Input::Left, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), None);
    }

    #[test]
    fn a_wish_made_while_it_was_being_left_behind_is_followed_after_it_goes() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Wanted(B), now);
        assert_eq!(keeper.take(Input::Left, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));
    }

    #[test]
    fn only_an_order_to_attach_can_leave_one_behind() {
        let (mut keeper, now) = showing();
        assert_eq!(keeper.take(Input::Left, now), None);
        assert_eq!(keeper.take(Input::Stop, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Left, now), None);
        assert_eq!(keeper.take(Input::Detached, now), None);
    }

    #[test]
    fn trying_again_takes_away_what_should_not_be_there() {
        // It would not go when the shape changed: the new one follows.
        let (mut keeper, now) = showing();
        keeper.take(Input::Wanted(B), now);
        keeper.take(Input::Failed, now);
        assert_eq!(keeper.take(Input::Again, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), Some(Order::Attach(B)));

        // It is there though none was thought to be, and what failed to get one
        // is not tried again.
        let (mut keeper, now) = self::keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Failed, now);
        assert_eq!(keeper.take(Input::Again, now), Some(Order::Detach));
        assert_eq!(keeper.take(Input::Detached, now), None);

        // One that is wanted stays.
        let (mut keeper, now) = showing();
        assert_eq!(keeper.take(Input::Again, now), None);
    }

    #[test]
    fn an_order_that_was_not_carried_out_is_made_anew() {
        let (mut keeper, now) = keeper();
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Wanted(B), now);
        assert_eq!(keeper.withdraw(), Some(Order::Attach(B)));
        keeper.take(Input::Stop, now);
        assert_eq!(keeper.withdraw(), None);
        // With no order out there is nothing to make anew, and a failure is not
        // tried again.
        keeper.take(Input::Wanted(A), now);
        keeper.take(Input::Failed, now);
        assert_eq!(keeper.withdraw(), None);
    }

    #[test]
    fn stop_without_a_monitor_is_nothing() {
        let (mut keeper, now) = keeper();
        assert_eq!(keeper.take(Input::Stop, now), None);
    }
}
