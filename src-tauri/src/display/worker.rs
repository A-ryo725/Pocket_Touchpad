//! The thread that has the monitors carry out what `Keeper` decides, and tells
//! what came of it. Windows takes its time over each change of the screens, so
//! nothing that asks for one waits for it.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::keeper::{Input, Keeper, Order};
use super::{Layout, Monitors, Shown, Size};

/// What `close` waits at most, so that a Windows that does not answer cannot
/// keep the app from ending.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

const TAKEN_AWAY: &str = "仮想モニターが外れました。つなぎ直すとまた出ます。";

/// What the worker tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The monitor is there, and this is the screen to show. The answer to
    /// `want`, also where it was there already.
    Extra(Shown),
    /// The monitor that was told of is gone, as asked.
    Gone,
    /// Why there is no monitor, or why it would not go, in words for the user.
    Failed(String),
    /// How the screens are laid out. Told at the start and at every change, and
    /// before an `Extra` that builds on it.
    Moved(Layout),
}

enum Message {
    Want(Size, Option<(i32, i32)>),
    Lost,
    Stop,
    /// The screens may have changed.
    Changed,
    /// To be answered, if anyone waits, once nothing of ours is left.
    Close(Option<Sender<()>>),
}

/// The way to the worker's thread. None of its calls waits but `close`. When the
/// last one is dropped, the monitor is taken away and the thread ends.
#[derive(Clone)]
pub struct Display {
    way: Arc<Way>,
}

struct Way(Sender<Message>);

impl Drop for Way {
    fn drop(&mut self) {
        let _ = self.0.send(Message::Close(None));
    }
}

impl Display {
    /// `linger` is how long the monitor stays after its tablet is lost. `tell`
    /// is called on the worker's thread, with none of its locks held, and must
    /// not call `close`.
    pub fn start(
        monitors: Box<dyn Monitors>,
        linger: Duration,
        tell: Box<dyn Fn(News) + Send>,
    ) -> Display {
        let (way, messages) = channel();
        let changed = way.clone();
        let worker = Worker {
            monitors,
            keeper: Keeper::new(linger),
            tell,
            order: None,
            at: None,
            seen: None,
            extra: None,
            asked: false,
            changed: false,
            ended: Vec::new(),
            closing: false,
        };
        thread::spawn(move || worker.run(messages, changed));
        Display {
            way: Arc::new(Way(way)),
        }
    }

    /// A tablet with a screen of the size `view` is to have a monitor, at `at`
    /// if it fits there. Answered by `Extra` or `Failed`.
    pub fn want(&self, view: Size, at: Option<(i32, i32)>) {
        self.send(Message::Want(view, at));
    }

    /// The tablet is gone, maybe only for a moment.
    pub fn lost(&self) {
        self.send(Message::Lost);
    }

    /// No monitor is to be there, from now.
    pub fn stop(&self) {
        self.send(Message::Stop);
    }

    /// Waits until the monitor is gone, but three seconds at most. For when the
    /// app ends. Nothing is done for what is asked after it.
    pub fn close(&self) {
        let (ended, end) = channel();
        self.send(Message::Close(Some(ended)));
        // An error is the thread having ended already, or the wait running out.
        let _ = end.recv_timeout(CLOSE_WAIT);
    }

    fn send(&self, message: Message) {
        // Refused only once the thread has ended.
        let _ = self.way.0.send(message);
    }
}

struct Worker {
    monitors: Box<dyn Monitors>,
    keeper: Keeper,
    tell: Box<dyn Fn(News) + Send>,
    /// Given by the keeper and not yet answered.
    order: Option<Order>,
    /// Where the monitor was last, as the latest `want` said.
    at: Option<(i32, i32)>,
    /// The screens as last told.
    seen: Option<Layout>,
    /// The monitor that was told of, until it is asked or seen to be gone.
    extra: Option<Shown>,
    /// A `want` has had no answer yet.
    asked: bool,
    /// The screens may have changed since they were last looked at.
    changed: bool,
    ended: Vec<Sender<()>>,
    closing: bool,
}

impl Worker {
    fn run(mut self, messages: Receiver<Message>, changed: Sender<Message>) {
        self.monitors.watch(Box::new(move || {
            let _ = changed.send(Message::Changed);
        }));
        let tidied = self.monitors.tidy();
        self.look();
        if let Err(why) = tidied {
            (self.tell)(News::Failed(why));
        }
        while !self.closing {
            let message = match self.keeper.due() {
                Some(due) => messages.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(message) => self.take(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => self.take(Message::Close(None)),
            }
            self.settle(&messages);
        }
        // One that the keeper does not know of may be left, as after a tidying
        // that failed.
        if self.look().extra.is_some() {
            if let Err(why) = self.monitors.tidy() {
                (self.tell)(News::Failed(why));
            }
            self.look();
        }
        for ended in self.ended.drain(..) {
            let _ = ended.send(());
        }
    }

    fn take(&mut self, message: Message) {
        if self.closing && !matches!(message, Message::Close(_)) {
            return;
        }
        match message {
            Message::Want(view, at) => {
                // A monitor that was taken away is to be attached again for
                // this tablet, even if no word of it has come yet.
                self.look_again();
                self.at = at;
                self.asked = true;
                self.feed(Input::Wanted(view));
            }
            Message::Lost => {
                self.asked = false;
                self.feed(Input::Lost);
            }
            Message::Stop => {
                self.asked = false;
                self.feed(Input::Stop);
            }
            Message::Changed => self.changed = true,
            Message::Close(ended) => {
                self.ended.extend(ended);
                self.closing = true;
                self.asked = false;
                self.feed(Input::Stop);
            }
        }
    }

    fn feed(&mut self, input: Input) {
        // The keeper gives no order while one is out, so none is overwritten.
        let order = self.keeper.take(input, Instant::now());
        self.order = self.order.or(order);
    }

    /// Carries out what is ordered until nothing is left to do, and then sees to
    /// what changed.
    fn settle(&mut self, messages: &Receiver<Message>) {
        loop {
            // All that has come, so that only the latest wish is followed.
            self.drain(messages);
            let due = self.keeper.tick(Instant::now());
            self.order = self.order.or(due);
            match self.order {
                Some(Order::Attach(view)) => self.attach(view, messages),
                Some(Order::Detach) => self.detach(messages),
                None => break,
            }
        }
        if self.changed {
            self.look_again();
        }
        if self.asked {
            // It was there already, so no order told of it.
            if let Some(shown) = self.extra.clone() {
                self.asked = false;
                (self.tell)(News::Extra(shown));
            }
        }
    }

    fn attach(&mut self, view: Size, messages: &Receiver<Message>) {
        let attached = self.monitors.attach(view, self.at);
        let now = self.look();
        // Taken before the answer is told, so that it serves them too.
        self.drain(messages);
        match attached {
            Ok(shown) => {
                self.extra = Some(shown.clone());
                self.asked = false;
                (self.tell)(News::Extra(shown));
                self.answer(Input::Attached);
            }
            Err(why) => {
                self.asked = false;
                (self.tell)(News::Failed(why));
                if now.extra.is_none() {
                    self.answer(Input::Failed);
                } else {
                    // It could not be taken off again, so it is there, and is
                    // to go. See `Input::Failed`.
                    self.order = None;
                    self.feed(Input::Attached);
                    self.feed(Input::Stop);
                }
            }
        }
    }

    fn detach(&mut self, messages: &Receiver<Message>) {
        let detached = self.monitors.detach();
        // Whether or not it went, it is not being shown any more.
        let told = self.extra.take();
        self.look();
        // Taken while the order is out, so that what follows is what is wanted
        // now.
        self.drain(messages);
        match detached {
            Ok(()) => {
                if told.is_some() {
                    (self.tell)(News::Gone);
                }
                self.answer(Input::Detached);
            }
            Err(why) => {
                self.asked = false;
                (self.tell)(News::Failed(why));
                self.answer(Input::Failed);
            }
        }
    }

    fn drain(&mut self, messages: &Receiver<Message>) {
        while let Ok(message) = messages.try_recv() {
            self.take(message);
        }
    }

    /// Answers the order that is out.
    fn answer(&mut self, answer: Input) {
        self.order = None;
        self.feed(answer);
    }

    /// Reads the screens, and tells of them if they differ.
    fn look(&mut self) -> Layout {
        let now = self.monitors.layout();
        if self.seen.as_ref() != Some(&now) {
            self.seen = Some(now.clone());
            (self.tell)(News::Moved(now.clone()));
        }
        now
    }

    /// Sees what someone else did to the screens. Left for later while an order
    /// is out, as that changes them too.
    fn look_again(&mut self) {
        if self.order.is_some() {
            return;
        }
        self.changed = false;
        let was_there = self.seen.as_ref().map(|seen| seen.extra.is_some());
        let now = self.look();
        match (&self.extra, now.extra) {
            (Some(_), None) => {
                self.extra = None;
                (self.tell)(News::Failed(TAKEN_AWAY.into()));
                self.feed(Input::Removed);
            }
            (Some(_), extra) => self.extra = extra,
            // Brought back while none is wanted, as with Win+P. Nobody would
            // see what is on it, so it goes, if it is ours. Only when it comes
            // back: one that would not go is not tried at every change.
            (None, Some(_)) if was_there == Some(false) => {
                if let Err(why) = self.monitors.tidy() {
                    (self.tell)(News::Failed(why));
                }
                self.look();
            }
            (None, _) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread::sleep;
    use std::time::Instant;

    use super::super::Area;
    use super::*;

    const WIDE: Size = Size {
        width: 1920,
        height: 1080,
    };
    const SQUARE: Size = Size {
        width: 1024,
        height: 768,
    };
    const LONG: Duration = Duration::from_secs(600);
    const SHORT: Duration = Duration::from_millis(50);
    const PATIENCE: Duration = Duration::from_secs(5);

    fn main_screen() -> Area {
        Area {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }
    }

    fn shown(x: i32) -> Shown {
        Shown {
            name: Some("extra".into()),
            area: Area {
                x,
                y: 0,
                width: 1440,
                height: 1080,
            },
        }
    }

    fn layout(extra: Option<Shown>) -> Layout {
        Layout {
            main: main_screen(),
            origin: (0, 0),
            extra,
        }
    }

    /// The screens of a pretend PC, and what was asked of them.
    #[derive(Default)]
    struct Desk {
        extra: Option<Shown>,
        calls: Vec<String>,
        changed: Option<Box<dyn Fn() + Send>>,
        /// Why attaching fails, and whether the monitor is left there.
        attach_fails: Option<(String, bool)>,
        detach_fails: Option<String>,
        tidy_fails: Option<String>,
        /// Attaching waits for word here.
        gate: Option<Receiver<()>>,
        detach_takes: Duration,
    }

    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Desk>>);

    impl Fake {
        fn desk(&self) -> MutexGuard<'_, Desk> {
            self.0.lock().unwrap()
        }

        fn calls(&self) -> Vec<String> {
            self.desk().calls.clone()
        }

        /// As Windows does when the screens change.
        fn changes(&self, extra: Option<Shown>) {
            let mut desk = self.desk();
            desk.extra = extra;
            (desk.changed.as_ref().expect("watched"))();
        }
    }

    impl Monitors for Fake {
        fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String> {
            let gate = {
                let mut desk = self.desk();
                let call = format!("attach {}x{} {at:?}", view.width, view.height);
                desk.calls.push(call);
                desk.gate.take()
            };
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(PATIENCE);
            }
            let mut desk = self.desk();
            if let Some((why, left)) = desk.attach_fails.clone() {
                if left {
                    desk.extra = Some(shown(1920));
                }
                return Err(why);
            }
            desk.extra = Some(shown(1920));
            Ok(shown(1920))
        }

        fn detach(&mut self) -> Result<(), String> {
            let takes = {
                let mut desk = self.desk();
                desk.calls.push("detach".into());
                desk.detach_takes
            };
            sleep(takes);
            let mut desk = self.desk();
            if let Some(why) = desk.detach_fails.clone() {
                return Err(why);
            }
            desk.extra = None;
            Ok(())
        }

        fn tidy(&mut self) -> Result<(), String> {
            let mut desk = self.desk();
            desk.calls.push("tidy".into());
            if let Some(why) = desk.tidy_fails.clone() {
                return Err(why);
            }
            desk.extra = None;
            Ok(())
        }

        fn layout(&self) -> Layout {
            layout(self.desk().extra.clone())
        }

        fn watch(&mut self, changed: Box<dyn Fn() + Send>) {
            self.desk().changed = Some(changed);
        }
    }

    /// What the worker tells.
    struct Heard(Receiver<News>);

    impl Heard {
        fn next(&self) -> News {
            self.0.recv_timeout(PATIENCE).expect("something to be told")
        }

        fn nothing_more(&self) {
            let more = self.0.recv_timeout(Duration::from_millis(200));
            assert!(more.is_err(), "{more:?}");
        }
    }

    fn start(fake: &Fake, linger: Duration) -> (Display, Heard) {
        let (tell, heard): (Sender<News>, _) = channel();
        let tell = move |news| {
            let _ = tell.send(news);
        };
        let display = Display::start(Box::new(fake.clone()), linger, Box::new(tell));
        (display, Heard(heard))
    }

    /// Started, with its first word taken.
    fn started(fake: &Fake, linger: Duration) -> (Display, Heard) {
        let (display, heard) = start(fake, linger);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        (display, heard)
    }

    /// With the monitor there.
    fn showing(fake: &Fake, linger: Duration) -> (Display, Heard) {
        let (display, heard) = started(fake, linger);
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        fake.desk().calls.clear();
        (display, heard)
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < until, "{what}");
            sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn it_tidies_up_before_anything_else() {
        let fake = Fake::default();
        fake.desk().extra = Some(shown(1920));
        let (display, heard) = start(&fake, LONG);
        display.want(SQUARE, None);
        // Told once, after the tidying.
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.next();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
    }

    #[test]
    fn a_tidy_that_fails_is_told_and_not_tried_again_by_itself() {
        let fake = Fake::default();
        fake.desk().extra = Some(shown(1920));
        fake.desk().tidy_fails = Some("stuck".into());
        let (_display, heard) = start(&fake, LONG);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Failed("stuck".into()));
        fake.changes(Some(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy"]);
    }

    #[test]
    fn a_wanted_monitor_is_told_of() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, Some((-1440, 0)));
        // Where the screens are comes before what is to be shown on them.
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 Some((-1440, 0))"]);
    }

    #[test]
    fn a_monitor_still_there_is_told_of_again() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        display.lost();
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        assert!(fake.calls().is_empty());
    }

    #[test]
    fn another_shape_takes_it_away_and_attaches_anew() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        display.want(WIDE, None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Gone);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        assert_eq!(fake.calls(), ["detach", "attach 1920x1080 None"]);
    }

    #[test]
    fn only_the_latest_wish_is_followed() {
        let fake = Fake::default();
        let (release, gate) = channel();
        fake.desk().gate = Some(gate);
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        eventually("attaching", || fake.calls().len() == 2);
        display.want(WIDE, None);
        display.want(SQUARE, None);
        release.send(()).unwrap();
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
    }

    #[test]
    fn a_lost_tablet_keeps_the_monitor_for_a_while() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, Duration::from_millis(300));
        let lost = Instant::now();
        display.lost();
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert!(lost.elapsed() >= Duration::from_millis(300));
        assert_eq!(heard.next(), News::Gone);
        assert_eq!(fake.calls(), ["detach"]);
    }

    #[test]
    fn stopping_takes_it_away_at_once() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        display.stop();
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Gone);
        heard.nothing_more();
    }

    #[test]
    fn a_failure_gives_its_reason() {
        let fake = Fake::default();
        fake.desk().attach_fails = Some(("no driver".into(), false));
        let (display, heard) = started(&fake, SHORT);
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Failed("no driver".into()));
        display.lost();
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
    }

    #[test]
    fn a_monitor_left_behind_by_a_failure_is_taken_away() {
        let fake = Fake::default();
        fake.desk().attach_fails = Some(("half done".into(), true));
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Failed("half done".into()));
        // No `Gone`: it was never told of.
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None", "detach"]);
    }

    #[test]
    fn a_monitor_left_behind_that_would_not_go_is_taken_away_at_the_end() {
        let fake = Fake::default();
        fake.desk().attach_fails = Some(("half done".into(), true));
        fake.desk().detach_fails = Some("stuck".into());
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        heard.next();
        assert_eq!(heard.next(), News::Failed("half done".into()));
        assert_eq!(heard.next(), News::Failed("stuck".into()));
        fake.desk().detach_fails = None;
        display.close();
        assert_eq!(fake.calls()[3..], ["detach"]);
        assert_eq!(fake.desk().extra, None);
    }

    #[test]
    fn a_monitor_taken_away_outside_is_told_as_a_failure() {
        let fake = Fake::default();
        let (_display, heard) = showing(&fake, LONG);
        fake.changes(None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        let why = "仮想モニターが外れました。つなぎ直すとまた出ます。";
        assert_eq!(heard.next(), News::Failed(why.into()));
        heard.nothing_more();
        assert!(fake.calls().is_empty(), "attached again by itself");
    }

    #[test]
    fn the_next_tablet_gets_it_again_even_if_no_word_of_the_loss_came() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().extra = None;
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert!(matches!(heard.next(), News::Failed(_)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        assert_eq!(fake.calls(), ["attach 1024x768 None"]);
    }

    #[test]
    fn our_own_changes_are_not_taken_for_a_loss() {
        let fake = Fake::default();
        let (release, gate) = channel();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().gate = Some(gate);
        display.want(WIDE, None);
        eventually("attaching anew", || fake.calls().len() == 2);
        // The word of our own detach, late.
        fake.changes(None);
        release.send(()).unwrap();
        let told: Vec<News> = (0..4).map(|_| heard.next()).collect();
        assert_eq!(told[3], News::Extra(shown(1920)), "{told:?}");
        heard.nothing_more();
    }

    #[test]
    fn a_monitor_brought_back_while_none_is_wanted_is_taken_away() {
        let fake = Fake::default();
        let (_display, heard) = showing(&fake, LONG);
        fake.changes(None);
        heard.next();
        heard.next();
        // As Windows' own "extend" does.
        fake.changes(Some(shown(1920)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy"]);
    }

    #[test]
    fn a_monitor_that_would_not_go_is_not_tried_again_by_changes_of_the_screens() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().detach_fails = Some("stuck".into());
        display.stop();
        assert_eq!(heard.next(), News::Failed("stuck".into()));
        fake.changes(Some(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["detach"]);
    }

    #[test]
    fn moving_it_is_told() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.changes(Some(shown(-1440)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(-1440)))));
        heard.nothing_more();
        // And it is where it is that is told of from now.
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Extra(shown(-1440)));
    }

    #[test]
    fn closing_waits_until_it_is_gone() {
        let fake = Fake::default();
        let (display, _heard) = showing(&fake, LONG);
        fake.desk().detach_takes = Duration::from_millis(300);
        display.close();
        assert_eq!(fake.calls(), ["detach"]);
        assert_eq!(fake.desk().extra, None);
        // Nothing comes of anything after that.
        display.want(SQUARE, None);
        display.close();
        assert_eq!(fake.calls(), ["detach"]);
    }

    #[test]
    fn closing_gives_up_after_a_while() {
        let fake = Fake::default();
        let (display, _heard) = showing(&fake, LONG);
        fake.desk().detach_takes = LONG;
        let asked = Instant::now();
        display.close();
        let waited = asked.elapsed();
        assert!(waited >= Duration::from_secs(3), "{waited:?}");
        assert!(waited < Duration::from_secs(6), "{waited:?}");
    }

    #[test]
    fn dropping_the_last_way_to_it_takes_it_away() {
        let fake = Fake::default();
        let (display, _heard) = showing(&fake, LONG);
        let other = display.clone();
        drop(display);
        sleep(Duration::from_millis(100));
        assert!(fake.calls().is_empty());
        drop(other);
        eventually("taken away", || fake.desk().extra.is_none());
        // And the thread ends, which lets go of the monitors.
        eventually("ended", || Arc::strong_count(&fake.0) == 1);
    }
}
