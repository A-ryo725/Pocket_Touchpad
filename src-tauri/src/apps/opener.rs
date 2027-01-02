//! Opens the apps one after another, on a thread of its own, as that may take
//! long: Windows may be waiting for the user to let an app change the PC.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::{App, Failure, Launcher};

/// Apps that wait behind the one being opened; more are dropped.
const WAITING: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Timing {
    /// The least from the end of one opening of an app to a press that opens it
    /// again, so that touching a button over and over opens it once.
    gap: Duration,
    /// An app that has waited longer than this for those before it is not
    /// opened: it would come out of nowhere.
    patience: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            gap: Duration::from_secs(1),
            patience: Duration::from_secs(5),
        }
    }
}

/// The way to the thread that opens, which ends once this is gone.
pub struct Opener {
    /// With when each was asked for.
    asked: SyncSender<(Arc<App>, Instant)>,
}

impl Opener {
    /// `failed` is told, on that thread, of an app that could not be opened,
    /// with the error there was of it, but not of one the user refused.
    pub fn start(
        launcher: Box<dyn Launcher>,
        failed: impl Fn(&App, Option<u32>) + Send + 'static,
    ) -> Opener {
        Self::with_timing(launcher, failed, Timing::default())
    }

    fn with_timing(
        launcher: Box<dyn Launcher>,
        failed: impl Fn(&App, Option<u32>) + Send + 'static,
        timing: Timing,
    ) -> Opener {
        let (asked, queued) = sync_channel(WAITING);
        thread::spawn(move || open_in_turn(queued, launcher, failed, timing));
        Opener { asked }
    }

    /// Never waits.
    pub fn open(&self, app: Arc<App>) {
        // A full queue loses the press.
        let _ = self.asked.try_send((app, Instant::now()));
    }
}

fn open_in_turn(
    asked: Receiver<(Arc<App>, Instant)>,
    mut launcher: Box<dyn Launcher>,
    failed: impl Fn(&App, Option<u32>),
    timing: Timing,
) {
    // The apps opened lately, each with until when a press of it is too soon.
    let mut lately: Vec<(Arc<App>, Instant)> = Vec::new();
    for (app, at) in asked {
        // By when it was pressed, not by now: a press made while the app was
        // being opened is not to open another.
        lately.retain(|&(_, until)| at < until);
        if at.elapsed() > timing.patience || lately.iter().any(|(other, _)| other.is_same(&app)) {
            continue;
        }
        // A launcher that panics must not end the thread, and with it all
        // opening.
        let opened = catch_unwind(AssertUnwindSafe(|| launcher.open(&app)));
        lately.push((app.clone(), Instant::now() + timing.gap));
        let code = match opened {
            Ok(Ok(()) | Err(Failure::Refused)) => continue,
            Ok(Err(Failure::Failed(code))) => code,
            Err(_) => None,
        };
        // Nor must telling of it.
        let _ = catch_unwind(AssertUnwindSafe(|| failed(&app, code)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// Longer than anything here takes.
    const LONG: Duration = Duration::from_secs(600);
    /// What Windows says of `fails`.
    const CODE: u32 = 0x8007_0002;
    const GAP: Duration = Duration::from_millis(200);
    /// For what would go wrong if a loaded machine stalled the test for as long
    /// as this.
    const MARGIN: Duration = Duration::from_secs(1);

    /// The name of each app that could not be opened, with what was said of it.
    type Told = Vec<(String, Option<u32>)>;

    #[derive(Clone, Default)]
    struct Fake {
        /// The names of the apps it was asked to open, in order.
        asked: Arc<Mutex<Vec<String>>>,
        /// An opening does not end while a test holds this.
        gate: Arc<Mutex<()>>,
        /// Those it was told could not be opened.
        failed: Arc<Mutex<Told>>,
    }

    impl Launcher for Fake {
        fn open(&mut self, app: &App) -> Result<(), Failure> {
            self.asked.lock().unwrap().push(app.name.clone());
            drop(self.gate.lock());
            match app.name.as_str() {
                "fails" => Err(Failure::Failed(Some(CODE))),
                "refused" => Err(Failure::Refused),
                "panics" => panic!("a launcher that breaks"),
                "slow" => {
                    thread::sleep(MARGIN * 2);
                    Ok(())
                }
                _ => Ok(()),
            }
        }
    }

    impl Fake {
        /// Waits until it was last asked for `last`, and says all it was asked.
        fn until(&self, last: &str) -> Vec<String> {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let asked = self.asked.lock().unwrap().clone();
                if asked.last().is_some_and(|name| name == last) {
                    return asked;
                }
                assert!(Instant::now() < deadline, "{last} not opened: {asked:?}");
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn start(gap: Duration, patience: Duration) -> (Opener, Fake) {
        let fake = Fake::default();
        let failed = fake.failed.clone();
        let opener = Opener::with_timing(
            Box::new(fake.clone()),
            move |app, code| failed.lock().unwrap().push((app.name.clone(), code)),
            Timing { gap, patience },
        );
        (opener, fake)
    }

    /// An app of its own for every name.
    fn app(name: &str) -> Arc<App> {
        Arc::new(App {
            name: name.into(),
            id: Some(name.into()),
            path: None,
            icon: false,
        })
    }

    fn open(opener: &Opener, names: &[&str]) {
        for name in names {
            opener.open(app(name));
        }
    }

    #[test]
    fn default_timing_is_the_designed_one() {
        let timing = Timing::default();
        assert_eq!(timing.gap, Duration::from_secs(1));
        assert_eq!(timing.patience, Duration::from_secs(5));
    }

    #[test]
    fn apps_are_opened_in_the_order_asked() {
        let (opener, fake) = start(GAP, LONG);
        open(&opener, &["a", "b", "c"]);
        assert_eq!(fake.until("c"), ["a", "b", "c"]);
    }

    #[test]
    fn the_same_app_pressed_again_at_once_is_opened_once() {
        let (opener, fake) = start(LONG, LONG);
        open(&opener, &["a", "a"]);
        // The same, under another name.
        opener.open(Arc::new(App {
            name: "renamed".into(),
            ..(*app("a")).clone()
        }));
        open(&opener, &["b"]);
        assert_eq!(fake.until("b"), ["a", "b"]);
        open(&opener, &["a", "c"]);
        assert_eq!(fake.until("c"), ["a", "b", "c"]);
    }

    #[test]
    fn the_time_between_counts_from_the_end_of_the_opening_before() {
        let (opener, fake) = start(GAP, LONG);
        let gate = fake.gate.lock().unwrap();
        open(&opener, &["a"]);
        fake.until("a");
        thread::sleep(GAP * 2);
        // Long after the first press, but before that has been opened.
        open(&opener, &["a"]);
        drop(gate);
        open(&opener, &["b"]);
        assert_eq!(fake.until("b"), ["a", "b"]);
        thread::sleep(GAP * 2);
        open(&opener, &["a"]);
        assert_eq!(fake.until("a"), ["a", "b", "a"]);
    }

    #[test]
    fn a_press_is_judged_by_when_it_was_made_not_by_when_its_turn_came() {
        let (opener, fake) = start(MARGIN, LONG);
        // The last is pressed at once, and gets its turn long after.
        open(&opener, &["a", "slow", "a", "b"]);
        assert_eq!(fake.until("b"), ["a", "slow", "b"]);
    }

    #[test]
    fn asking_never_waits_and_only_four_wait_their_turn() {
        let (opener, fake) = start(GAP, LONG);
        let gate = fake.gate.lock().unwrap();
        open(&opener, &["0"]);
        fake.until("0");
        open(&opener, &["1", "2", "3", "4", "5"]);
        drop(gate);
        fake.until("4");
        // The fifth has been dropped, not put off.
        open(&opener, &["6"]);
        assert_eq!(fake.until("6"), ["0", "1", "2", "3", "4", "6"]);
    }

    #[test]
    fn what_has_waited_too_long_is_not_opened() {
        let (opener, fake) = start(GAP, MARGIN);
        let gate = fake.gate.lock().unwrap();
        open(&opener, &["a"]);
        fake.until("a");
        open(&opener, &["b"]);
        thread::sleep(MARGIN * 2);
        drop(gate);
        open(&opener, &["c"]);
        assert_eq!(fake.until("c"), ["a", "c"]);
    }

    #[test]
    fn a_failure_is_told_and_a_refusal_is_not() {
        let (opener, fake) = start(GAP, LONG);
        open(&opener, &["fails", "refused", "a"]);
        fake.until("a");
        assert_eq!(
            *fake.failed.lock().unwrap(),
            [("fails".to_string(), Some(CODE))]
        );
    }

    #[test]
    fn a_launcher_that_panics_does_not_keep_the_next_app_from_opening() {
        let (opener, fake) = start(GAP, LONG);
        open(&opener, &["panics", "a"]);
        assert_eq!(fake.until("a"), ["panics", "a"]);
        // Windows has said nothing of it.
        assert_eq!(*fake.failed.lock().unwrap(), [("panics".to_string(), None)]);
    }

    #[test]
    fn a_panic_while_telling_of_a_failure_does_not_keep_the_next_app_from_opening() {
        let fake = Fake::default();
        let opener = Opener::with_timing(
            Box::new(fake.clone()),
            |_, _| panic!("a notice that breaks"),
            Timing {
                gap: GAP,
                patience: LONG,
            },
        );
        open(&opener, &["fails", "a"]);
        assert_eq!(fake.until("a"), ["fails", "a"]);
    }
}
