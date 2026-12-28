//! The thread that has the monitors carry out what `Keeper` decides, and tells
//! what came of it. Windows takes its time over each change of the screens, so
//! nothing that asks for one waits for it.

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::keeper::{Input, Keeper, Order};
use super::retries::Retries;
use super::{Layout, Look, Monitors, Shown, Size, GONE_AFTER};

/// What `close` waits at most, so that a Windows that does not answer cannot
/// keep the app from ending.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

const TAKEN_AWAY: &str = "仮想モニターが外れました。つなぎ直すとまた出ます。";

const BUSY: &str = "画面の切り替えが終わりません。少し待ってから、もう一度試してください。";

/// The waits of the worker, short ones in tests.
#[derive(Clone, Copy)]
struct Times {
    linger: Duration,
    /// The first wait before taking a monitor off is tried again, and between
    /// looks at screens that could not be read.
    retry_first: Duration,
    retry_longest: Duration,
    /// What `hold` waits at most.
    hold: Duration,
}

/// What the worker tells.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// The monitor is there, and this is the screen to show. The answer to
    /// `want`, also where it was there already.
    Extra(Shown),
    /// The monitor that was told of is gone, as asked.
    Gone,
    /// Why there is no monitor, or why it would not go, in words for the user.
    /// Trying again to take it away is not told each time.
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
    /// To be answered once no order is being carried out.
    Hold(Sender<()>),
    Release,
    /// To be answered, if anyone waits, once nothing of ours is left.
    Close(Option<Sender<()>>),
}

/// The way to the worker's thread. None of its calls waits but `hold` and
/// `close`. When the last one is dropped, the monitor is taken away and the
/// thread ends.
#[derive(Clone)]
pub struct Display {
    way: Arc<Way>,
}

struct Way {
    messages: Sender<Message>,
    hold_wait: Duration,
}

impl Drop for Way {
    fn drop(&mut self) {
        let _ = self.messages.send(Message::Close(None));
    }
}

/// While this lives, the worker leaves the screens alone. See `Display::hold`.
#[must_use]
pub struct Hold {
    display: Display,
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.display.send(Message::Release);
    }
}

impl Display {
    /// `linger` is how long the monitor stays after its tablet is lost, and
    /// `hold` what `hold` waits at most. `tell` is called on the worker's
    /// thread, with none of its locks held, and must not call `close` or `hold`.
    pub fn start(
        monitors: Box<dyn Monitors>,
        linger: Duration,
        hold: Duration,
        tell: Box<dyn Fn(News) + Send>,
    ) -> Display {
        let times = Times {
            linger,
            retry_first: Duration::from_secs(5),
            retry_longest: Duration::from_secs(60),
            hold,
        };
        Self::timed(monitors, times, tell)
    }

    fn timed(monitors: Box<dyn Monitors>, times: Times, tell: Box<dyn Fn(News) + Send>) -> Display {
        let (way, messages) = channel();
        let changed = way.clone();
        let worker = Worker {
            monitors,
            keeper: Keeper::new(times.linger),
            tell,
            retries: Retries::new(times.retry_first, times.retry_longest),
            reread_after: times.retry_first,
            order: None,
            in_hand: false,
            retrying: false,
            view: None,
            at: None,
            seen: None,
            ours: false,
            extra: None,
            asked: false,
            unseen: false,
            changed: false,
            reread: None,
            missing: None,
            holds: 0,
            waiting: Vec::new(),
            ended: Vec::new(),
            closing: false,
        };
        thread::spawn(move || worker.run(messages, changed));
        Display {
            way: Arc::new(Way {
                messages: way,
                hold_wait: times.hold,
            }),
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

    /// Has the worker leave the screens alone while something else changes them,
    /// as installing or removing the driver does. Waits until what it is doing
    /// is done, as long as `start` was told at most; if that is not enough, the
    /// error says so in words for the user and nothing is to be started. A
    /// monitor that is to be taken off, as after `stop`, has been taken off by
    /// then, or has refused.
    ///
    /// While the `Hold` lives no monitor is attached, taken off or tidied away.
    /// What is asked meanwhile is remembered, the latest wish winning, and is
    /// acted on when the `Hold` is dropped, after a fresh look at the screens.
    ///
    /// Must not be called from `tell`, which runs on the worker's thread: the
    /// wait would be for itself.
    pub fn hold(&self) -> Result<Hold, String> {
        let (acknowledge, acknowledged) = channel();
        self.send(Message::Hold(acknowledge));
        // Dropped again with the error.
        let hold = Hold {
            display: self.clone(),
        };
        match acknowledged.recv_timeout(self.way.hold_wait) {
            // Or the thread has ended, which changes no screens any more.
            Ok(()) | Err(RecvTimeoutError::Disconnected) => Ok(hold),
            Err(RecvTimeoutError::Timeout) => Err(BUSY.into()),
        }
    }

    /// Waits until the monitor is gone, but three seconds at most. For when the
    /// app ends. Nothing is done for what is asked after it. While a `Hold`
    /// lives the monitor stays; the next start tidies it away.
    pub fn close(&self) {
        let (ended, end) = channel();
        self.send(Message::Close(Some(ended)));
        // An error is the thread having ended already, or the wait running out.
        let _ = end.recv_timeout(CLOSE_WAIT);
    }

    fn send(&self, message: Message) {
        // Refused only once the thread has ended.
        let _ = self.way.messages.send(message);
    }
}

struct Worker {
    monitors: Box<dyn Monitors>,
    keeper: Keeper,
    tell: Box<dyn Fn(News) + Send>,
    /// When to try again to take off what should not be on the desktop.
    retries: Retries,
    reread_after: Duration,
    /// Given by the keeper and not yet answered.
    order: Option<Order>,
    /// Whether `order` is being carried out right now.
    in_hand: bool,
    /// Whether `order` is the worker's own further try.
    retrying: bool,
    /// The size of the latest `want`.
    view: Option<Size>,
    /// Where the monitor was last, as the latest `want` said.
    at: Option<(i32, i32)>,
    /// The screens as last told.
    seen: Option<Layout>,
    /// Whether, as last read, a monitor is on the desktop that can be taken off.
    ours: bool,
    /// The monitor that is there, until it is asked or seen to be gone. Told
    /// of at once, or once the screens have been read with it on them.
    extra: Option<Shown>,
    /// A `want` has had no answer yet.
    asked: bool,
    /// The screens have not had `extra` on them at any look since it was
    /// attached.
    unseen: bool,
    /// The screens may have changed since they were last looked at.
    changed: bool,
    /// When to read the screens again, after they could not be.
    reread: Option<Instant>,
    /// `extra` was not there at a look. When to look whether it is still not.
    missing: Option<Instant>,
    /// The `Hold`s that live, and those of them still to be answered.
    holds: usize,
    waiting: Vec<Sender<()>>,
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
            self.retries.failed(Instant::now());
            (self.tell)(News::Failed(why));
        }
        // With a `Hold` the screens are not to be touched, not even to end.
        while !(self.closing && self.holds == 0) {
            let message = match self.due() {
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
        // One more try for what is still there, as after a detach that failed.
        self.look();
        if self.ours {
            if let Err(why) = self.monitors.detach() {
                (self.tell)(News::Failed(why));
            }
            self.look();
        }
        for ended in self.ended.drain(..) {
            let _ = ended.send(());
        }
    }

    /// When there is something to do without being told.
    fn due(&self) -> Option<Instant> {
        let idle = self.holds == 0;
        let retry = self.retries.due().filter(|_| idle && self.stray());
        let looks = [self.reread, self.missing].map(|at| at.filter(|_| idle));
        [self.keeper.due(), retry, looks[0], looks[1]]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether a monitor is on the desktop that should not be.
    fn stray(&self) -> bool {
        self.ours && self.keeper.shows_none() && !self.closing
    }

    fn take(&mut self, message: Message) {
        let wish = matches!(message, Message::Want(..) | Message::Lost | Message::Stop);
        if self.closing && wish {
            return;
        }
        match message {
            Message::Want(view, at) => {
                // A monitor that was taken away is to be attached again for
                // this tablet, even if no word of it has come yet.
                self.look_again();
                self.view = Some(view);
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
            Message::Hold(acknowledge) => {
                self.holds += 1;
                self.waiting.push(acknowledge);
            }
            Message::Release => {
                self.holds = self.holds.saturating_sub(1);
                if self.holds == 0 {
                    self.released();
                }
            }
            Message::Close(ended) => {
                self.ended.extend(ended);
                self.closing = true;
                self.asked = false;
                self.feed(Input::Stop);
            }
        }
    }

    /// Goes by how things are now, and by what is wanted now.
    fn released(&mut self) {
        // An order that had to wait may not be what is to be done any more.
        if !self.in_hand && self.order.is_some() {
            self.order = self.keeper.withdraw();
        }
        self.changed = true;
        self.retries.done();
    }

    fn feed(&mut self, input: Input) {
        // The keeper gives no order while one is out, so none is overwritten.
        let order = self.keeper.take(input, Instant::now());
        self.order = self.order.or(order);
    }

    /// Carries out what is ordered and sees to what changed, until nothing is
    /// left to do.
    fn settle(&mut self, messages: &Receiver<Message>) {
        loop {
            // All that has come, so that only the latest wish is followed.
            self.drain(messages);
            let due = self.keeper.tick(Instant::now());
            self.order = self.order.or(due);
            // A monitor to be taken off goes first, unless someone holds the
            // screens already: whoever asked for that before holding is to
            // find it gone.
            let held = self.holds > self.waiting.len();
            if held || self.order != Some(Order::Detach) {
                // Between orders, so whoever waits to hold can go on.
                for acknowledge in self.waiting.drain(..) {
                    let _ = acknowledge.send(());
                }
                if self.holds > 0 {
                    return;
                }
            }
            if let Some(order) = self.order {
                self.in_hand = true;
                match order {
                    Order::Attach(view) => self.attach(view, messages),
                    Order::Detach => self.detach(messages),
                }
            } else if self.look_due() {
                self.look_again();
            } else if self.stray() && self.retries.may_try(Instant::now()) {
                self.retrying = true;
                self.feed(Input::Again);
            } else {
                break;
            }
        }
        // Only once the screens have been read with it on them, so that the
        // `Moved` that holds it comes first.
        if self.asked && self.missing.is_none() && self.reread.is_none() {
            // It was there already, or could not be told of when it came.
            if let Some(shown) = self.extra.clone() {
                self.asked = false;
                (self.tell)(News::Extra(shown));
            }
        }
    }

    fn look_due(&self) -> bool {
        let now = Instant::now();
        let due = |at: Option<Instant>| at.is_some_and(|at| now >= at);
        self.changed || due(self.reread) || due(self.missing)
    }

    fn attach(&mut self, view: Size, messages: &Receiver<Message>) {
        let attached = self.monitors.attach(view, self.at);
        self.missing = None;
        let now = self.look();
        // Taken before the answer is told, so that it serves them too.
        self.drain(messages);
        match attached {
            Ok(shown) => {
                self.extra = Some(shown.clone());
                self.retries.done();
                self.unseen = now.is_none_or(|now| now.layout.extra.is_none());
                if self.unseen {
                    // Told by `settle`, once a look has it, to whoever still
                    // waits. A failure on the way here was not the last word.
                    self.asked = self.keeper.awaited();
                    self.changed = true;
                } else {
                    self.asked = false;
                    (self.tell)(News::Extra(shown));
                }
                self.answer(Input::Attached);
            }
            Err(why) => {
                self.asked = false;
                (self.tell)(News::Failed(why));
                // Unreadable screens do not say that nothing was left.
                let gone = now.is_some_and(|now| !now.ours);
                self.answer(if gone { Input::Failed } else { Input::Left });
            }
        }
    }

    fn detach(&mut self, messages: &Receiver<Message>) {
        let detached = self.monitors.detach();
        // Whether or not it went, it is not being shown any more.
        let told = self.extra.take();
        self.missing = None;
        // Even should the screens not be readable now.
        self.ours &= detached.is_err();
        self.look();
        // Taken while the order is out, so that what follows is what is wanted
        // now.
        self.drain(messages);
        match detached {
            Ok(()) => {
                // Should it be there all the same, it is soon tried again.
                self.retries.done();
                if told.is_some() {
                    (self.tell)(News::Gone);
                }
                self.answer(Input::Detached);
            }
            Err(why) => {
                self.asked = false;
                let first = self.retries.failed(Instant::now());
                if first || !self.retrying {
                    (self.tell)(News::Failed(why));
                }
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
        self.in_hand = false;
        self.retrying = false;
        self.feed(answer);
    }

    /// Reads the screens, and tells of them if they differ. Where they cannot be
    /// read, they are read again later.
    fn look(&mut self) -> Option<Look> {
        let Some(now) = self.monitors.look() else {
            let later = Instant::now() + self.reread_after;
            self.reread = Some(later);
            self.missing = self.missing.map(|_| later);
            return None;
        };
        self.reread = None;
        self.ours = now.ours;
        if !now.ours {
            self.retries.done();
        }
        if self.seen.as_ref() != Some(&now.layout) {
            self.seen = Some(now.layout.clone());
            (self.tell)(News::Moved(now.layout.clone()));
        }
        Some(now)
    }

    /// Sees what someone else did to the screens. Left for later while an order
    /// is out, as that changes them too, and while the screens are held.
    fn look_again(&mut self) {
        if self.order.is_some() || self.holds > 0 {
            return;
        }
        self.changed = false;
        let Some(now) = self.look() else {
            return;
        };
        if self.extra.is_none() {
            return;
        }
        if now.layout.extra.is_some() {
            self.extra = now.layout.extra;
            self.unseen = false;
            self.missing = None;
            return;
        }
        // Screens drop out for a moment, so it has to be missing twice.
        match self.missing {
            None => self.missing = Some(Instant::now() + GONE_AFTER),
            Some(again) if Instant::now() >= again => self.taken_away(),
            Some(_) => {}
        }
    }

    fn taken_away(&mut self) {
        self.extra = None;
        self.missing = None;
        (self.tell)(News::Failed(TAKEN_AWAY.into()));
        self.feed(Input::Removed);
        // One that never showed has had its answer: another attach would only
        // go the same way, over and over.
        if std::mem::take(&mut self.unseen) {
            self.asked = false;
        }
        // A tablet that has had no answer yet still wants one.
        if let (true, Some(view)) = (self.asked, self.view) {
            self.feed(Input::Wanted(view));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::thread::sleep;
    use std::time::Instant;

    use super::super::retries::AT_ONCE;
    use super::super::{Area, GONE_AFTER};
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
        /// The monitor on the desktop is the owner's, not to be taken off.
        theirs: bool,
        unreadable: bool,
        /// The screens cannot be read from the end of the next attach.
        unreadable_after_attach: bool,
        /// The next attach is followed by the monitor dropping out for a moment.
        drops_out_after_attach: bool,
        /// How often it is there again right after it was taken off.
        comes_back: u32,
        /// Why attaching fails, and whether the monitor is left there. Once.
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
            if let Some((why, left)) = desk.attach_fails.take() {
                if left {
                    desk.extra = Some(shown(1920));
                }
                return Err(why);
            }
            desk.extra = Some(shown(1920));
            desk.unreadable |= std::mem::take(&mut desk.unreadable_after_attach);
            if std::mem::take(&mut desk.drops_out_after_attach) {
                desk.extra = None;
            }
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
            if desk.comes_back > 0 {
                desk.comes_back -= 1;
            } else if !desk.theirs {
                desk.extra = None;
            }
            Ok(())
        }

        fn tidy(&mut self) -> Result<(), String> {
            let mut desk = self.desk();
            desk.calls.push("tidy".into());
            if let Some(why) = desk.tidy_fails.clone() {
                return Err(why);
            }
            if !desk.theirs {
                desk.extra = None;
            }
            Ok(())
        }

        fn look(&self) -> Option<Look> {
            let desk = self.desk();
            (!desk.unreadable).then(|| Look {
                layout: layout(desk.extra.clone()),
                ours: desk.extra.is_some() && !desk.theirs,
            })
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

    /// Long enough that nothing is tried again while a test looks.
    fn start(fake: &Fake, linger: Duration) -> (Display, Heard) {
        let times = Times {
            linger,
            retry_first: LONG,
            retry_longest: LONG,
            hold: PATIENCE,
        };
        timed(fake, times)
    }

    fn timed(fake: &Fake, times: Times) -> (Display, Heard) {
        let (tell, heard): (Sender<News>, _) = channel();
        let tell = move |news| {
            let _ = tell.send(news);
        };
        let display = Display::timed(Box::new(fake.clone()), times, Box::new(tell));
        (display, Heard(heard))
    }

    /// One that soon tries again.
    fn retrying() -> Times {
        Times {
            linger: LONG,
            retry_first: SHORT,
            retry_longest: SHORT * 4,
            hold: PATIENCE,
        }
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
    fn a_tidy_that_fails_is_told_and_not_tried_again_by_changes_of_the_screens() {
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
    fn a_tidy_that_failed_goes_at_the_later_retry() {
        let fake = Fake::default();
        fake.desk().extra = Some(shown(1920));
        fake.desk().tidy_fails = Some("locked".into());
        let (_display, heard) = timed(&fake, retrying());
        heard.next();
        assert_eq!(heard.next(), News::Failed("locked".into()));
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "detach"]);
    }

    #[test]
    fn it_goes_at_the_later_retry_without_a_word_for_each_failure() {
        let fake = Fake::default();
        let (display, heard) = timed(&fake, retrying());
        heard.next();
        display.want(SQUARE, None);
        heard.next();
        heard.next();
        fake.desk().calls.clear();
        fake.desk().detach_fails = Some("stuck".into());
        display.stop();
        assert_eq!(heard.next(), News::Failed("stuck".into()));
        eventually("tried again and again", || fake.calls().len() >= 4);
        heard.nothing_more();
        fake.desk().detach_fails = None;
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.nothing_more();
        assert!(fake.calls().iter().all(|call| call == "detach"));
    }

    #[test]
    fn another_shape_comes_once_a_later_retry_takes_the_old_one_away() {
        let fake = Fake::default();
        let (display, heard) = timed(&fake, retrying());
        heard.next();
        display.want(SQUARE, None);
        heard.next();
        heard.next();
        fake.desk().calls.clear();
        fake.desk().detach_fails = Some("locked".into());
        display.want(WIDE, None);
        assert_eq!(heard.next(), News::Failed("locked".into()));
        fake.desk().detach_fails = None;
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        let calls = fake.calls();
        assert_eq!(calls.last().unwrap(), "attach 1920x1080 None", "{calls:?}");
    }

    #[test]
    fn one_that_comes_back_right_after_it_went_is_taken_off_again() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().comes_back = 1;
        display.stop();
        assert_eq!(heard.next(), News::Gone);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["detach", "detach"]);
    }

    #[test]
    fn one_that_keeps_coming_back_is_not_fought_without_end() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().comes_back = 1000;
        display.stop();
        assert_eq!(heard.next(), News::Gone);
        heard.nothing_more();
        // As asked, and then only so often as is tried at once.
        assert_eq!(fake.calls().len(), 1 + AT_ONCE);
        for _ in 0..3 {
            fake.changes(Some(shown(1920)));
        }
        heard.nothing_more();
        assert_eq!(fake.calls().len(), 1 + AT_ONCE);
    }

    #[test]
    fn a_monitor_of_the_owners_is_left_alone() {
        let fake = Fake::default();
        fake.desk().extra = Some(shown(1920));
        fake.desk().theirs = true;
        let (display, heard) = timed(&fake, retrying());
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        heard.nothing_more();
        display.close();
        assert_eq!(fake.calls(), ["tidy"]);
    }

    #[test]
    fn screens_that_cannot_be_read_are_looked_at_again_later() {
        let fake = Fake::default();
        let (display, heard) = timed(&fake, retrying());
        heard.next();
        display.want(SQUARE, None);
        heard.next();
        heard.next();
        fake.desk().unreadable = true;
        fake.changes(None);
        heard.nothing_more();
        // No further word of a change comes.
        fake.desk().unreadable = false;
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Failed(TAKEN_AWAY.into()));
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
    fn an_extra_waits_until_the_screens_can_be_read() {
        let fake = Fake::default();
        let (display, heard) = timed(&fake, retrying());
        heard.next();
        fake.desk().unreadable_after_attach = true;
        display.want(SQUARE, None);
        heard.nothing_more();
        fake.desk().unreadable = false;
        // Whoever hears of it knows where it is.
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
    }

    #[test]
    fn an_extra_waits_for_a_layout_that_has_it() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        fake.desk().drops_out_after_attach = true;
        display.want(SQUARE, None);
        sleep(Duration::from_millis(100));
        fake.changes(Some(shown(-1440)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(-1440)))));
        assert_eq!(heard.next(), News::Extra(shown(-1440)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
    }

    /// The monitor for `SQUARE` is there, one for `WIDE` is asked for and
    /// the old one will not go. The screens cannot be read once the new one is
    /// attached.
    fn a_shape_change_that_is_stuck(fake: &Fake) -> (Display, Heard) {
        let (display, heard) = timed(fake, retrying());
        heard.next();
        display.want(SQUARE, None);
        heard.next();
        heard.next();
        fake.desk().calls.clear();
        fake.desk().detach_fails = Some("locked".into());
        fake.desk().unreadable_after_attach = true;
        display.want(WIDE, None);
        assert_eq!(heard.next(), News::Failed("locked".into()));
        (display, heard)
    }

    /// A later try takes the old one away and attaches the new one.
    fn unstick(fake: &Fake, heard: &Heard) {
        fake.desk().detach_fails = None;
        assert_eq!(heard.next(), News::Moved(layout(None)));
        eventually("attached", || {
            let last = fake.calls().pop();
            last.is_some_and(|call| call == "attach 1920x1080 None")
        });
        heard.nothing_more();
        fake.desk().unreadable = false;
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
    }

    #[test]
    fn an_extra_is_still_owed_after_a_failure_that_a_later_try_mends() {
        let fake = Fake::default();
        let (_display, heard) = a_shape_change_that_is_stuck(&fake);
        unstick(&fake, &heard);
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        heard.nothing_more();
    }

    #[test]
    fn no_extra_is_owed_to_a_tablet_lost_before_the_screens_could_be_read() {
        let fake = Fake::default();
        let (display, heard) = a_shape_change_that_is_stuck(&fake);
        display.lost();
        unstick(&fake, &heard);
        heard.nothing_more();
    }

    #[test]
    fn a_monitor_that_never_shows_is_not_attached_over_and_over() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        fake.desk().drops_out_after_attach = true;
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Failed(TAKEN_AWAY.into()));
        sleep(GONE_AFTER);
        assert_eq!(fake.calls(), ["tidy", "attach 1024x768 None"]);
        // The next connection asks anew.
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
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
    fn a_wish_made_while_one_was_being_left_behind_is_followed() {
        let fake = Fake::default();
        let (release, gate) = channel();
        fake.desk().gate = Some(gate);
        fake.desk().attach_fails = Some(("half done".into(), true));
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        eventually("attaching", || fake.calls().len() == 2);
        display.want(WIDE, None);
        release.send(()).unwrap();
        heard.next();
        assert_eq!(heard.next(), News::Failed("half done".into()));
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        let calls = [
            "tidy",
            "attach 1024x768 None",
            "detach",
            "attach 1920x1080 None",
        ];
        assert_eq!(fake.calls(), calls);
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
        let gone = Instant::now();
        fake.changes(None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        let why = "仮想モニターが外れました。つなぎ直すとまた出ます。";
        assert_eq!(heard.next(), News::Failed(why.into()));
        assert!(gone.elapsed() >= GONE_AFTER);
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
    fn a_monitor_gone_for_a_moment_is_not_a_loss() {
        let fake = Fake::default();
        let (_display, heard) = showing(&fake, LONG);
        fake.changes(None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        fake.changes(Some(shown(-1440)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(-1440)))));
        sleep(GONE_AFTER);
        heard.nothing_more();
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
    }

    #[test]
    fn a_tablet_that_comes_while_one_is_gone_for_a_moment_waits_for_it() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().extra = None;
        display.want(SQUARE, None);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        fake.changes(Some(shown(1920)));
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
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
        assert_eq!(fake.calls(), ["detach"]);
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
    fn a_hold_waits_for_the_order_in_hand() {
        let fake = Fake::default();
        let (release, gate) = channel();
        fake.desk().gate = Some(gate);
        let (display, heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        eventually("attaching", || fake.calls().len() == 2);
        let holding = display.clone();
        let (held, holds) = channel();
        let thread = std::thread::spawn(move || held.send(holding.hold().is_ok()));
        assert!(holds.recv_timeout(Duration::from_millis(200)).is_err());
        release.send(()).unwrap();
        assert_eq!(holds.recv_timeout(PATIENCE), Ok(true));
        thread.join().unwrap().unwrap();
        heard.next();
        assert_eq!(heard.next(), News::Extra(shown(1920)));
    }

    /// As the driver is removed: the monitor is off before anyone holds.
    #[test]
    fn a_monitor_asked_off_before_a_hold_is_off_when_it_is_answered() {
        let fake = Fake::default();
        let (release, gate) = channel();
        fake.desk().gate = Some(gate);
        let (display, _heard) = started(&fake, LONG);
        display.want(SQUARE, None);
        eventually("attaching", || fake.calls().len() == 2);
        // Both wait for the worker, which takes them together.
        display.stop();
        let holding = display.clone();
        let asked = fake.clone();
        let thread = std::thread::spawn(move || {
            let hold = holding.hold();
            (hold.is_ok(), asked.calls(), asked.desk().extra.clone())
        });
        sleep(Duration::from_millis(100));
        release.send(()).unwrap();
        let (held, calls, extra) = thread.join().unwrap();
        assert!(held);
        assert_eq!(
            calls.last().map(String::as_str),
            Some("detach"),
            "{calls:?}"
        );
        assert_eq!(extra, None);
    }

    #[test]
    fn a_hold_is_answered_though_the_monitor_would_not_go() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        fake.desk().detach_fails = Some("stuck".into());
        display.stop();
        let hold = display.hold();
        assert!(hold.is_ok());
        assert_eq!(heard.next(), News::Failed("stuck".into()));
        assert_eq!(fake.calls(), ["detach"]);
    }

    #[test]
    fn while_held_nothing_is_done_and_the_latest_wish_is_followed_after() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        let hold = display.hold().unwrap();
        display.want(SQUARE, None);
        display.want(WIDE, None);
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy"]);
        drop(hold);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        assert_eq!(fake.calls(), ["tidy", "attach 1920x1080 None"]);
    }

    #[test]
    fn while_held_the_linger_runs_out_but_the_monitor_waits() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, SHORT);
        let hold = display.hold().unwrap();
        display.lost();
        heard.nothing_more();
        assert!(fake.calls().is_empty());
        drop(hold);
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(heard.next(), News::Gone);
    }

    #[test]
    fn what_changed_while_held_is_seen_after() {
        let fake = Fake::default();
        let (display, heard) = showing(&fake, LONG);
        let hold = display.hold().unwrap();
        fake.changes(Some(shown(-1440)));
        heard.nothing_more();
        drop(hold);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(-1440)))));
        heard.nothing_more();
    }

    #[test]
    fn a_monitor_left_there_while_held_is_tidied_after() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        let hold = display.hold().unwrap();
        fake.changes(Some(shown(1920)));
        heard.nothing_more();
        assert_eq!(fake.calls(), ["tidy"]);
        drop(hold);
        assert_eq!(heard.next(), News::Moved(layout(Some(shown(1920)))));
        assert_eq!(heard.next(), News::Moved(layout(None)));
        assert_eq!(fake.calls(), ["tidy", "detach"]);
    }

    #[test]
    fn every_hold_has_to_be_dropped() {
        let fake = Fake::default();
        let (display, heard) = started(&fake, LONG);
        let (first, second) = (display.hold().unwrap(), display.hold().unwrap());
        display.want(SQUARE, None);
        drop(first);
        heard.nothing_more();
        drop(second);
        heard.next();
        assert_eq!(heard.next(), News::Extra(shown(1920)));
    }

    #[test]
    fn a_hold_that_is_not_answered_in_time_is_none() {
        let fake = Fake::default();
        let (release, gate) = channel();
        fake.desk().gate = Some(gate);
        let (display, heard) = timed(
            &fake,
            Times {
                hold: SHORT,
                ..retrying()
            },
        );
        heard.next();
        display.want(SQUARE, None);
        eventually("attaching", || fake.calls().len() == 2);
        assert!(display.hold().is_err());
        release.send(()).unwrap();
        heard.next();
        assert_eq!(heard.next(), News::Extra(shown(1920)));
        // Nothing is held: the next wish is followed.
        display.want(WIDE, None);
        heard.next();
        assert_eq!(heard.next(), News::Gone);
    }

    #[test]
    fn closing_while_held_leaves_the_screens_alone_until_the_hold_goes() {
        let fake = Fake::default();
        let (display, _heard) = showing(&fake, LONG);
        let hold = display.hold().unwrap();
        let other = display.clone();
        let closing = std::thread::spawn(move || other.close());
        sleep(Duration::from_millis(200));
        assert!(fake.calls().is_empty(), "{:?}", fake.calls());
        drop(hold);
        closing.join().unwrap();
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
