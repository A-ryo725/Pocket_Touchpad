use std::convert::Infallible;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{watch, Notify};
use tokio::time::sleep;

use crate::config::Settings;
use crate::input::{main_aim, screen_aspect, Aim, InputEngine, Navigation, Said};
use crate::network::{generate_token, token_matches};
use crate::protocol::{self, ClientEvent};
use crate::screen::{platform_source, Source};

/// Round trips the statistics are taken over.
const RTT_SAMPLES: usize = 60;
/// How often `shutdown` tries again, as no timer outlives the process.
const SHUTDOWN_RETRIES: u32 = 5;

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub ping_interval: Duration,
    /// A phone that sends nothing for this long is dropped.
    pub idle_timeout: Duration,
    /// Pause between attempts to release what the OS would not let go of.
    pub release_retry: Duration,
    /// How often a pen or a finger that is there is said again: Windows takes
    /// one it has not heard of for a while to be gone.
    pub pointer_refresh: Duration,
    /// Windows holds back the down of a first finger until a frame comes at
    /// least 8 ms after it, so the finger is said once more this soon.
    pub first_touch_repeat: Duration,
    /// The least between two attempts to show the screen.
    pub screen_restart: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ping_interval: Duration::from_millis(500),
            idle_timeout: Duration::from_secs(2),
            release_retry: Duration::from_millis(200),
            pointer_refresh: Duration::from_millis(40),
            first_touch_repeat: Duration::from_millis(10),
            screen_restart: Duration::from_secs(1),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub connected: bool,
    /// Input is dropped until this is taken back.
    pub paused: bool,
    pub rtt_median_ms: Option<f32>,
    pub rtt_p95_ms: Option<f32>,
    /// Input frames a second over the last ping interval.
    pub receive_rate: u32,
    /// The phone page has been asked for in this run.
    pub page_reached: bool,
    /// A phone has connected in this run.
    pub phone_seen: bool,
    /// Why the tablet cannot be shown the screen, if it is to be.
    pub screen_problem: Option<String>,
}

/// Why a phone is turned away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Refusal {
    BadToken,
    Busy,
    ShuttingDown,
}

/// The latest round trips in microseconds.
#[derive(Default)]
struct Rtt {
    samples: Vec<u32>,
    next: usize,
}

impl Rtt {
    fn add(&mut self, micros: u32) {
        if self.samples.len() < RTT_SAMPLES {
            self.samples.push(micros);
        } else {
            self.samples[self.next] = micros;
        }
        self.next = (self.next + 1) % RTT_SAMPLES;
    }

    /// Nearest-rank percentile.
    fn percentile_ms(&self, percent: usize) -> Option<f32> {
        let mut sorted = [0; RTT_SAMPLES];
        let sorted = &mut sorted[..self.samples.len()];
        sorted.copy_from_slice(&self.samples);
        sorted.sort_unstable();
        let rank = (sorted.len() * percent).div_ceil(100);
        Some(*sorted.get(rank.checked_sub(1)?)? as f32 / 1000.0)
    }
}

/// Input frames counted between two pings.
struct Rate {
    /// Since `since`. Counting is all the hot path does.
    frames: u32,
    since: Instant,
    per_second: u32,
}

impl Rate {
    fn new(now: Instant) -> Self {
        Self {
            frames: 0,
            since: now,
            per_second: 0,
        }
    }

    /// Takes the count, unless less than `shortest` has passed.
    fn sample(&mut self, now: Instant, shortest: Duration) {
        let span = now.saturating_duration_since(self.since);
        if span < shortest || span.is_zero() {
            return;
        }
        self.per_second = (f64::from(self.frames) / span.as_secs_f64()).round() as u32;
        self.frames = 0;
        self.since = now;
    }
}

/// The phone that has the slot.
struct Phone {
    client: String,
    session: u64,
    /// Carries the config frame. Dropping it closes the connection.
    config: watch::Sender<String>,
    /// See `Claim::screen`.
    screen: watch::Sender<bool>,
}

struct State {
    engine: InputEngine,
    settings: Settings,
    token: String,
    phone: Option<Phone>,
    /// Client id of the phone last announced to the user.
    announced: Option<String>,
    rtt: Rtt,
    rate: Rate,
    /// Changed by `Hub::set_paused` and `Hub::toggle_pause` only. Not saved.
    paused: bool,
    page_reached: bool,
    phone_seen: bool,
    screen_problem: Option<String>,
    shut_down: bool,
}

impl State {
    fn check(&self, token: &str, client: &str) -> Result<(), Refusal> {
        if self.shut_down {
            Err(Refusal::ShuttingDown)
        } else if !token_matches(&self.token, token) {
            Err(Refusal::BadToken)
        } else if self.phone.as_ref().is_some_and(|p| p.client != client) {
            Err(Refusal::Busy)
        } else {
            Ok(())
        }
    }
}

/// Everything the connections and the app share.
pub struct Hub {
    state: Mutex<State>,
    status: watch::Sender<Status>,
    release_failed: Notify,
    navigated: OnceLock<Box<dyn Fn(Navigation) + Send + Sync>>,
    screen_source: OnceLock<Source>,
    pub(super) timing: Timing,
    /// Origin of the ping timestamps.
    epoch: Instant,
}

impl Phone {
    fn show_screen(&self, shown: bool) {
        self.screen.send_if_modified(|current| {
            let changed = *current != shown;
            *current = shown;
            changed
        });
    }

    /// Pushes a config frame, unless it is the one the phone has.
    fn send(&self, json: String) {
        self.config.send_if_modified(|current| {
            let changed = *current != json;
            *current = json;
            changed
        });
    }
}

/// Holds the slot; dropping it, on any exit path, releases all input.
pub(super) struct Claim {
    pub(super) hub: Arc<Hub>,
    pub(super) session: u64,
    pub(super) config: watch::Receiver<String>,
    /// Whether to show the screen. Off and on again at once counts as changed,
    /// although the value is the same.
    pub(super) screen: watch::Receiver<bool>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.hub.end(self.session);
    }
}

impl Hub {
    pub fn new(engine: InputEngine, settings: Settings) -> Arc<Hub> {
        Self::with_timing(engine, settings, Timing::default())
    }

    pub fn with_timing(mut engine: InputEngine, settings: Settings, timing: Timing) -> Arc<Hub> {
        let settings = settings.sanitized();
        engine.apply_settings(&settings);
        Arc::new(Hub {
            state: Mutex::new(State {
                engine,
                settings,
                token: generate_token(),
                phone: None,
                announced: None,
                rtt: Rtt::default(),
                rate: Rate::new(Instant::now()),
                paused: false,
                page_reached: false,
                phone_seen: false,
                screen_problem: None,
                shut_down: false,
            }),
            status: watch::Sender::default(),
            release_failed: Notify::new(),
            navigated: OnceLock::new(),
            screen_source: OnceLock::new(),
            timing,
            epoch: Instant::now(),
        })
    }

    /// `tell` is called after each back or forward click the OS has taken. It
    /// runs where input is handled, so it must not wait. Only the first one set
    /// is called.
    pub(crate) fn on_navigation(&self, tell: impl Fn(Navigation) + Send + Sync + 'static) {
        let _ = self.navigated.set(Box::new(tell));
    }

    /// What to show instead of this PC's screen. Only the first one set is used.
    pub fn set_screen_source(&self, source: Source) {
        let _ = self.screen_source.set(source);
    }

    pub(super) fn screen_source(&self) -> Source {
        self.screen_source.get_or_init(platform_source).clone()
    }

    /// Why the screen cannot be shown to `session`, or that it is.
    pub(super) fn screen_problem(&self, session: u64, problem: Option<String>) {
        let mut state = self.lock();
        // It may have been turned off meanwhile, and then has no problem.
        let shown = state.settings.shows_screen(state.paused);
        if shown && state.phone.as_ref().is_some_and(|p| p.session == session) {
            state.screen_problem = problem;
            self.publish(&state);
        }
    }

    pub fn token(&self) -> String {
        self.lock().token.clone()
    }

    /// Issues a new token, disconnects the phone and releases all input.
    pub fn regenerate(&self) -> String {
        let token = generate_token();
        self.update(|state| {
            state.token.clone_from(&token);
            state.announced = None;
            self.disconnect(state);
        });
        token
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn update_settings(&self, settings: Settings) {
        let settings = settings.sanitized();
        // Asked and built before locking, as input waits for the lock.
        let (aspect, aim) = (screen_aspect(), main_aim());
        let mut json = [false, true].map(|paused| settings.client_config_json(paused, aspect));
        self.update(|state| {
            // Aimed before anything is let go of, here and below: a pen must
            // not be lifted on a screen that has moved.
            state.engine.aim(aim);
            state.engine.apply_settings(&settings);
            if let Some(phone) = &state.phone {
                phone.send(std::mem::take(&mut json[usize::from(state.paused)]));
            }
            state.settings = settings;
            self.show_screen(state);
        });
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    /// While paused, whatever is held has been let go of and input is dropped;
    /// the phone stays connected and is told.
    pub fn set_paused(&self, paused: bool) {
        // Asked before locking, as input waits for the lock.
        let screen = (screen_aspect(), main_aim());
        self.update(|state| self.pause(state, paused, screen));
    }

    pub fn toggle_pause(&self) {
        let screen = (screen_aspect(), main_aim());
        self.update(|state| self.pause(state, !state.paused, screen));
    }

    fn pause(&self, state: &mut State, paused: bool, (aspect, aim): (f64, Option<Aim>)) {
        if state.paused == paused {
            return;
        }
        state.paused = paused;
        state.engine.aim(aim);
        if paused {
            // What the OS will not take now is retried like any failed release.
            state.engine.release_all();
        }
        if let Some(phone) = &state.phone {
            phone.send(state.settings.client_config_json(paused, aspect));
        }
        self.show_screen(state);
        self.publish(state);
    }

    /// Has the session start or stop the screen, if that has changed.
    fn show_screen(&self, state: &mut State) {
        let shown = state.settings.shows_screen(state.paused);
        if let Some(phone) = &state.phone {
            phone.show_screen(shown);
        }
        if !shown && state.screen_problem.take().is_some() {
            self.publish(state);
        }
    }

    /// The phone page has been asked for.
    pub(super) fn page_requested(&self) {
        let mut state = self.lock();
        state.page_reached = true;
        self.publish(&state);
    }

    /// Whether the connected phone differs from the last one announced; if so,
    /// it counts as announced from now on. Regenerating forgets that one.
    pub fn take_unannounced_phone(&self) -> bool {
        let mut state = self.lock();
        let client = state.phone.as_ref().map(|p| p.client.clone());
        if client.is_none() || client == state.announced {
            return false;
        }
        state.announced = client;
        true
    }

    pub fn status(&self) -> Status {
        self.status.borrow().clone()
    }

    /// Clone a value and drop the borrow before calling back into the hub: it
    /// publishes while locked, so holding a borrow across a call can deadlock.
    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.status.subscribe()
    }

    /// Releases everything for good; no phone is accepted afterwards.
    pub fn shutdown(&self) {
        self.update(|state| {
            state.shut_down = true;
            self.disconnect(state);
        });
        for _ in 0..SHUTDOWN_RETRIES {
            if self.lock().engine.retry_pending() {
                break;
            }
            thread::sleep(self.timing.release_retry);
        }
    }

    pub(super) fn check(&self, token: &str, client: &str) -> Result<(), Refusal> {
        self.lock().check(token, client)
    }

    /// Takes the slot, replacing an earlier connection of the same phone.
    pub(super) fn claim(self: &Arc<Self>, token: &str, client: &str) -> Result<Claim, Refusal> {
        let (aspect, aim) = (screen_aspect(), main_aim());
        self.update(|state| {
            state.check(token, client)?;
            state.engine.aim(aim);
            let session = state.engine.begin_session();
            let json = state.settings.client_config_json(state.paused, aspect);
            let (config, receiver) = watch::channel(json);
            let (screen, shown) = watch::channel(false);
            state.phone = Some(Phone {
                client: client.to_string(),
                session,
                config,
                screen,
            });
            state.screen_problem = None;
            self.show_screen(state);
            state.rtt = Rtt::default();
            state.rate = Rate::new(Instant::now());
            state.phone_seen = true;
            self.publish(state);
            Ok(Claim {
                hub: self.clone(),
                session,
                config: receiver,
                screen: shown,
            })
        })
    }

    /// An event from the connection that was given `session`. Says which of the
    /// pen and the fingers the OS heard of through it.
    pub(super) fn handle(&self, session: u64, event: ClientEvent) -> Said {
        match event {
            ClientEvent::Pong { timestamp } => {
                self.pong(session, timestamp);
                Said::default()
            }
            event => {
                let (navigation, said) = self.update(|state| {
                    if state.phone.as_ref().is_some_and(|p| p.session == session) {
                        state.rate.frames = state.rate.frames.saturating_add(1);
                    }
                    if state.paused {
                        return Default::default();
                    }
                    let navigation = state.engine.handle(session, &event, Instant::now());
                    (navigation, state.engine.said())
                });
                // Told once the input is out and the state unlocked.
                if let (Some(navigation), Some(tell)) = (navigation, self.navigated.get()) {
                    tell(navigation);
                }
                said
            }
        }
    }

    /// Whether `session` has a pen or a finger there that `refresh_pointers`
    /// should keep there.
    pub(super) fn pointer_active(&self, session: u64) -> bool {
        let state = self.lock();
        state.phone.as_ref().is_some_and(|p| p.session == session) && state.engine.pointer_active()
    }

    pub(super) fn refresh_pointers(&self, session: u64, pen: bool, touch: bool) {
        self.lock().engine.refresh_pointers(session, pen, touch);
    }

    /// The next ping for `session`, which is also when its input is counted.
    pub(super) fn ping_frame(&self, session: u64) -> Vec<u8> {
        {
            let mut state = self.lock();
            if state.phone.as_ref().is_some_and(|p| p.session == session) {
                let before = state.rate.per_second;
                state
                    .rate
                    .sample(Instant::now(), self.timing.ping_interval / 2);
                if state.rate.per_second != before {
                    self.publish(&state);
                }
            }
        }
        let timestamp = self.now_micros();
        let (buffer, len) = protocol::encode(&ClientEvent::Pong { timestamp });
        buffer[..len].to_vec()
    }

    /// Retries failed releases, asleep while there are none.
    pub(super) async fn retry_releases(&self) -> Infallible {
        loop {
            self.release_failed.notified().await;
            while !self.lock().engine.retry_pending() {
                sleep(self.timing.release_retry).await;
            }
        }
    }

    fn pong(&self, session: u64, timestamp: u32) {
        let micros = self.now_micros().wrapping_sub(timestamp);
        let mut state = self.lock();
        let current = state.phone.as_ref().is_some_and(|p| p.session == session);
        // Anything slower would have timed out, so it is not an echo of ours.
        if current && u128::from(micros) <= self.timing.idle_timeout.as_micros() {
            state.rtt.add(micros);
            self.publish(&state);
        }
    }

    /// Wrapping microseconds.
    fn now_micros(&self) -> u32 {
        self.epoch.elapsed().as_micros() as u32
    }

    fn end(&self, session: u64) {
        self.update(|state| {
            if state.phone.as_ref().is_some_and(|p| p.session == session) {
                self.disconnect(state);
            }
        });
    }

    fn disconnect(&self, state: &mut State) {
        if let Some(phone) = state.phone.take() {
            state.engine.end_session(phone.session);
        }
        state.screen_problem = None;
        state.rtt = Rtt::default();
        state.rate = Rate::new(Instant::now());
        self.publish(state);
    }

    /// Called with the state locked, so updates arrive in order.
    fn publish(&self, state: &State) {
        let status = Status {
            connected: state.phone.is_some(),
            paused: state.paused,
            rtt_median_ms: state.rtt.percentile_ms(50),
            rtt_p95_ms: state.rtt.percentile_ms(95),
            receive_rate: state.rate.per_second,
            page_reached: state.page_reached,
            phone_seen: state.phone_seen,
            screen_problem: state.screen_problem.clone(),
        };
        self.status.send_if_modified(|current| {
            let changed = *current != status;
            *current = status;
            changed
        });
    }

    /// Changes the state, then wakes the retry timer if a release failed.
    fn update<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.lock();
        let result = change(&mut state);
        if state.engine.release_pending() {
            self.release_failed.notify_one();
        }
        result
    }

    /// A panic elsewhere must not stop input from being released.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    use crate::config::Mode;
    use crate::input::{
        Aim, Contact, InputBackend, InputError, Key, MouseButton, Navigation, PenPhase, PenSample,
    };
    use crate::protocol::{ButtonState, TouchPhase, TouchSample};

    #[derive(Clone, Default)]
    struct Recorder {
        /// Button states, including the refused ones.
        calls: Arc<Mutex<Vec<bool>>>,
        /// This many releases are refused.
        refusals: Arc<AtomicU32>,
        /// What it heard of the screen and of the pen leaving it.
        screen: Arc<Mutex<Vec<Heard>>>,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Heard {
        Aim(Option<Aim>),
        PenLeave,
    }

    impl InputBackend for Recorder {
        fn move_rel(&mut self, _: i32, _: i32) -> Result<(), InputError> {
            Ok(())
        }
        fn button(&mut self, _: MouseButton, down: bool) -> Result<(), InputError> {
            self.calls.lock().unwrap().push(down);
            let refused = !down
                && self
                    .refusals
                    .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok();
            if refused {
                Err(InputError::Rejected)
            } else {
                Ok(())
            }
        }
        fn scroll(&mut self, _: i32, _: i32) -> Result<(), InputError> {
            Ok(())
        }
        fn key(&mut self, _: Key, _: bool) -> Result<(), InputError> {
            Ok(())
        }
        fn zoom(&mut self, _: i32) -> Result<(), InputError> {
            Ok(())
        }
        fn aim(&mut self, aim: Option<Aim>) {
            self.screen.lock().unwrap().push(Heard::Aim(aim));
        }
        fn pen(&mut self, _: PenSample) -> Result<(), InputError> {
            Ok(())
        }
        fn pen_leave(&mut self) {
            self.screen.lock().unwrap().push(Heard::PenLeave);
        }
        /// A touch counts as a press, and cancelling as a release.
        fn touch(&mut self, _: &[Contact]) -> Result<(), InputError> {
            self.calls.lock().unwrap().push(true);
            Ok(())
        }
        fn touch_cancel(&mut self) {
            self.calls.lock().unwrap().push(false);
        }
    }

    const DOWN: ClientEvent = ClientEvent::Button {
        button: MouseButton::Left,
        state: ButtonState::Down,
    };

    fn hub() -> (Arc<Hub>, Arc<Mutex<Vec<bool>>>) {
        let (hub, calls, _) = refusing_hub();
        (hub, calls)
    }

    fn refusing_hub() -> (Arc<Hub>, Arc<Mutex<Vec<bool>>>, Arc<AtomicU32>) {
        let (hub, recorder) = recorded_hub();
        (hub, recorder.calls, recorder.refusals)
    }

    fn recorded_hub() -> (Arc<Hub>, Recorder) {
        let recorder = Recorder::default();
        let engine = InputEngine::new(Box::new(recorder.clone()), &Settings::default());
        let timing = Timing {
            release_retry: Duration::from_millis(1),
            ..Timing::default()
        };
        let hub = Hub::with_timing(engine, Settings::default(), timing);
        (hub, recorder)
    }

    /// A copy, so a failing assert does not poison the recorder.
    fn recorded(calls: &Mutex<Vec<bool>>) -> Vec<bool> {
        calls.lock().unwrap().clone()
    }

    #[test]
    fn default_timing_is_the_designed_one() {
        let timing = Timing::default();
        assert_eq!(timing.ping_interval, Duration::from_millis(500));
        assert_eq!(timing.idle_timeout, Duration::from_secs(2));
        assert_eq!(timing.release_retry, Duration::from_millis(200));
        assert_eq!(timing.pointer_refresh, Duration::from_millis(40));
        assert_eq!(timing.first_touch_repeat, Duration::from_millis(10));
    }

    #[test]
    fn replaced_connection_can_neither_press_nor_end() {
        let (hub, calls) = hub();
        let token = hub.token();
        let old = hub.claim(&token, "a").ok().unwrap();
        let new = hub.claim(&token, "a").ok().unwrap();

        hub.handle(old.session, DOWN);
        assert!(recorded(&calls).is_empty());
        drop(old);
        assert!(hub.status().connected);
        assert_eq!(hub.check(&token, "b"), Err(Refusal::Busy));

        hub.handle(new.session, DOWN);
        drop(new);
        assert_eq!(recorded(&calls), [true, false]);
        assert!(!hub.status().connected);
    }

    #[test]
    fn a_takeover_cancels_the_fingers_and_the_old_frames_do_nothing() {
        let (hub, calls) = hub();
        hub.update_settings(Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        });
        let token = hub.token();
        let old = hub.claim(&token, "a").ok().unwrap();
        let finger = |phase| {
            ClientEvent::Touch(TouchSample {
                id: 0,
                phase,
                x: 1,
                y: 2,
            })
        };
        hub.handle(old.session, finger(TouchPhase::Down));

        let new = hub.claim(&token, "a").ok().unwrap();
        assert_eq!(recorded(&calls), [true, false]);
        for phase in [TouchPhase::Move, TouchPhase::Down, TouchPhase::Up] {
            hub.handle(old.session, finger(phase));
        }
        drop(old);
        drop(new);
        assert_eq!(recorded(&calls), [true, false]);
    }

    #[test]
    fn settings_that_keep_the_screen_keep_the_fingers() {
        let (hub, calls) = hub();
        let monitor = Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        };
        hub.update_settings(monitor.clone());
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let finger = ClientEvent::Touch(TouchSample {
            id: 0,
            phase: TouchPhase::Down,
            x: 1,
            y: 2,
        });
        hub.handle(claim.session, finger);
        hub.update_settings(Settings {
            pointer_speed: 2.0,
            ..monitor
        });
        assert_eq!(recorded(&calls), [true]);
    }

    #[test]
    fn the_engine_is_aimed_at_the_main_screen_when_a_phone_claims_the_slot() {
        let (hub, recorder) = recorded_hub();
        let _claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let aimed = [Heard::Aim(main_aim())];
        assert_eq!(*recorder.screen.lock().unwrap(), aimed);
        // The same screen again, which the backend is not told of.
        hub.update_settings(Settings::default());
        hub.toggle_pause();
        assert_eq!(*recorder.screen.lock().unwrap(), aimed);
    }

    #[test]
    fn a_pause_that_finds_another_screen_takes_the_pen_away_without_lifting_it() {
        let (hub, recorder) = recorded_hub();
        hub.update_settings(Settings {
            mode: Mode::Pen,
            ..Settings::default()
        });
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let drawing = PenSample {
            phase: PenPhase::Contact,
            x: 1,
            y: 2,
            pressure: 3,
        };
        hub.handle(claim.session, ClientEvent::Pen(drawing));
        recorder.screen.lock().unwrap().clear();

        let moved = main_aim().map(|aim| Aim {
            origin: (aim.origin.0 - 1440, aim.origin.1),
            ..aim
        });
        hub.update(|state| hub.pause(state, true, (1.6, moved)));
        // A lift would have gone to where the screen no longer is.
        assert_eq!(*recorder.screen.lock().unwrap(), [Heard::Aim(moved)]);
    }

    #[test]
    fn only_a_different_phone_is_announced_again() {
        let (hub, _) = hub();
        let token = hub.token();
        // Connects, asks twice and leaves.
        let announced = |token: &str, client: &str| {
            let _claim = hub.claim(token, client).ok().unwrap();
            [hub.take_unannounced_phone(), hub.take_unannounced_phone()]
        };
        assert!(!hub.take_unannounced_phone(), "no phone");
        assert_eq!(announced(&token, "a"), [true, false]);
        assert_eq!(announced(&token, "a"), [false, false], "woke up");
        assert_eq!(announced(&token, "b"), [true, false]);
        assert_eq!(announced(&token, "a"), [true, false]);
        let token = hub.regenerate();
        assert_eq!(announced(&token, "a"), [true, false], "new QR");
    }

    #[test]
    fn a_navigation_is_told_after_the_input_and_outside_the_lock() {
        let (hub, calls) = hub();
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let told = Arc::new(Mutex::new(Vec::new()));
        let (seen, injected, weak) = (told.clone(), calls.clone(), Arc::downgrade(&hub));
        hub.on_navigation(move |navigation| {
            let hub = weak.upgrade().unwrap();
            let unlocked = hub.state.try_lock().is_ok();
            let calls = injected.lock().unwrap().len();
            seen.lock().unwrap().push((navigation, calls, unlocked));
        });
        let click = |button| ClientEvent::Button {
            button,
            state: ButtonState::Click,
        };
        hub.handle(claim.session, click(MouseButton::Left));
        hub.handle(claim.session, DOWN);
        hub.handle(claim.session, ClientEvent::Move { dx: 16, dy: 0 });
        hub.handle(claim.session + 1, click(MouseButton::Back));
        assert_eq!(*told.lock().unwrap(), []);

        hub.handle(claim.session, click(MouseButton::Forward));
        // The left click and press, then both halves of this one.
        assert_eq!(
            *told.lock().unwrap(),
            [(Navigation::Forward, calls.lock().unwrap().len(), true)]
        );
    }

    #[test]
    fn a_poisoned_lock_still_releases() {
        let (hub, calls) = hub();
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        hub.handle(claim.session, DOWN);
        let poisoner = hub.clone();
        let panicked = thread::spawn(move || {
            let _state = poisoner.lock();
            panic!("poisoning the lock");
        })
        .join();
        assert!(panicked.is_err() && hub.state.is_poisoned());
        drop(claim);
        assert_eq!(recorded(&calls), [true, false]);
    }

    #[test]
    fn shutdown_tries_a_refused_release_again() {
        let (hub, calls, refusals) = refusing_hub();
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        hub.handle(claim.session, DOWN);
        refusals.store(3, Ordering::SeqCst);
        hub.shutdown();
        assert_eq!(recorded(&calls), [true, false, false, false, false]);
    }

    #[test]
    fn the_receive_rate_is_the_frames_of_the_last_interval_per_second() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let shortest = Duration::from_millis(250);
        let mut rate = Rate::new(start);
        rate.frames = 60;
        // The first ping comes at once; too soon to tell.
        rate.sample(at(1), shortest);
        assert_eq!(rate.per_second, 0);
        rate.sample(at(500), shortest);
        assert_eq!(rate.per_second, 120);
        rate.frames = 30;
        rate.sample(at(1500), shortest);
        assert_eq!(rate.per_second, 30);
        rate.sample(at(2000), shortest);
        assert_eq!(rate.per_second, 0, "idle");
    }

    #[test]
    fn only_frames_of_the_current_phone_are_counted() {
        let (hub, _) = hub();
        let token = hub.token();
        let old = hub.claim(&token, "a").ok().unwrap();
        let new = hub.claim(&token, "a").ok().unwrap();
        hub.handle(old.session, DOWN);
        hub.handle(new.session, DOWN);
        hub.handle(new.session, ClientEvent::Pong { timestamp: 0 });
        assert_eq!(hub.lock().rate.frames, 1);
    }

    #[test]
    fn percentiles_cover_the_latest_round_trips() {
        let mut rtt = Rtt::default();
        assert_eq!(rtt.percentile_ms(50), None);
        rtt.add(4000);
        assert_eq!(rtt.percentile_ms(50), Some(4.0));
        assert_eq!(rtt.percentile_ms(95), Some(4.0));
        // 60 more push the first one out: 1 ms to 60 ms remain.
        for ms in 1..=60 {
            rtt.add(ms * 1000);
        }
        assert_eq!(rtt.percentile_ms(50), Some(30.0));
        assert_eq!(rtt.percentile_ms(95), Some(57.0));
        assert_eq!(rtt.percentile_ms(100), Some(60.0));
    }
}
