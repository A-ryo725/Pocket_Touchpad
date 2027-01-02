use std::convert::Infallible;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::{watch, Notify};
use tokio::time::sleep;

use crate::apps::App;
use crate::config::{Mode, Settings};
use crate::display::{Area, Display, Hold, Layout, Monitors, News, Shown, Size};
use crate::input::{main_aim, screen_aspect, Aim, Clipboard, InputEngine, Navigation, Said};
use crate::network::{generate_token, token_matches};
use crate::protocol::{self, ClientEvent};
use crate::screen::{platform_source, Source};

/// Round trips the statistics are taken over.
const RTT_SAMPLES: usize = 60;
/// How often `shutdown` tries again, as no timer outlives the process.
const SHUTDOWN_RETRIES: u32 = 5;
/// Pastes that wait behind the one being made; more are dropped.
const PASTES_WAITING: usize = 4;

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
    /// How long the extra monitor stays after its tablet is lost.
    pub monitor_linger: Duration,
    /// The longest `hold_display` waits.
    pub monitor_hold: Duration,
    /// Pause between attempts at a clipboard another program has open.
    pub paste_retry: Duration,
    /// How long they go on before the paste is given up.
    pub paste_patience: Duration,
    /// The least from the paste keys to the next text in the clipboard, so that
    /// the program has read the one before.
    pub paste_gap: Duration,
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
            monitor_linger: Duration::from_secs(10),
            monitor_hold: Duration::from_secs(10),
            paste_retry: Duration::from_millis(10),
            paste_patience: Duration::from_millis(300),
            paste_gap: Duration::from_millis(150),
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

/// What the tablet is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Showing {
    Off,
    /// The screen of this name, as `Mirror::start` takes it.
    On(Option<String>),
}

/// The main screen as the OS has it now: its width / height, and the aim at
/// it. Stands in until the layout of the screens has been told, and is not
/// asked for after.
type Asked = Option<(f64, Option<Aim>)>;

/// Width / height.
fn shape(screen: Area) -> f64 {
    f64::from(screen.width.max(1)) / f64::from(screen.height.max(1))
}

/// The config of a change of settings, still to be written.
struct Untold {
    settings: Settings,
    paused: bool,
    aspect: f64,
    screen: bool,
    /// `State::shows` when this was so.
    as_of: u64,
}

/// What the screens come to for the pen, the fingers and the tablet.
struct Scene {
    aim: Option<Aim>,
    /// Width / height of the screen the tablet stands for.
    aspect: f64,
    showing: Showing,
}

/// Told of the top left of the extra monitor.
type MonitorMoved = Box<dyn Fn((i32, i32)) + Send + Sync>;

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
    screen: watch::Sender<Showing>,
    /// The size of its screen, as it has said.
    view: Option<Size>,
    /// The monitor has been told of since it said that size, so that the one
    /// shown is not left over from another tablet.
    answered: bool,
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
    /// Why the video could not be had.
    screen_problem: Option<String>,
    /// How the screens make up the desktop, once that has been told.
    layout: Option<Layout>,
    /// The extra monitor, from when it is told of until it is gone.
    monitor: Option<Shown>,
    /// Why there is no monitor for the phone that is to have one.
    monitor_problem: Option<String>,
    /// How often what there is to show has been settled.
    shows: u64,
    shut_down: bool,
}

impl State {
    /// Whether what the phone of `session` asked to have pasted still is to be.
    fn wants_paste(&self, session: u64) -> bool {
        self.phone.as_ref().is_some_and(|p| p.session == session)
            && !self.paused
            && self.settings.mode == Mode::Deck
    }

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

/// The place of the extra monitor while it is shown, if it is another than the
/// settings hold, which then do.
fn remember(state: &mut State) -> Option<(i32, i32)> {
    // Without both, as when not extending, what is on the desktop is not ours to
    // remember, or not there.
    state.monitor.as_ref()?;
    let extra = state.layout.as_ref()?.extra.as_ref()?;
    let at = (extra.area.x, extra.area.y);
    // (0, 0) is only ever the main screen's, which is no place to put it back
    // beside the others.
    if at == (0, 0) || state.settings.monitor_at == Some(at) {
        return None;
    }
    state.settings.monitor_at = Some(at);
    Some(at)
}

/// A text a phone has asked to have pasted.
struct Paste {
    session: u64,
    text: Arc<str>,
}

/// Puts one text after another in the clipboard and has it pasted. A thread of
/// its own, as the clipboard may keep it waiting; it ends when the hub is gone,
/// which it therefore holds only weakly, and never while it waits.
fn paste_in_turn(
    hub: Weak<Hub>,
    pastes: Receiver<Paste>,
    mut clipboard: Box<dyn Clipboard>,
    timing: Timing,
) {
    let mut pasted_at: Option<Instant> = None;
    for Paste { session, text } in pastes {
        if let Some(at) = pasted_at {
            thread::sleep(timing.paste_gap.saturating_sub(at.elapsed()));
        }
        let deadline = Instant::now() + timing.paste_patience;
        let copied = loop {
            let Some(hub) = hub.upgrade() else { return };
            // What nobody waits for is not to replace what has been copied.
            if !hub.lock().wants_paste(session) {
                break false;
            }
            drop(hub);
            if clipboard.set_text(&text).is_ok() {
                break true;
            }
            thread::sleep(timing.paste_retry);
            // Past the time nothing is pasted, so one more attempt would only
            // replace what has been copied.
            if Instant::now() >= deadline {
                break false;
            }
        };
        // Without the text in it, the keys would paste what was copied before.
        if !copied {
            continue;
        }
        let Some(hub) = hub.upgrade() else { return };
        // Asked again in the same step as the keys are pressed. A clipboard
        // that answered only late is as one that never did: by then the keys
        // would come out of nowhere.
        if hub.update(|state| {
            Instant::now() < deadline && state.wants_paste(session) && state.engine.paste(session)
        }) {
            pasted_at = Some(Instant::now());
        }
    }
}

/// Everything the connections and the app share.
pub struct Hub {
    state: Mutex<State>,
    status: watch::Sender<Status>,
    release_failed: Notify,
    navigated: OnceLock<Box<dyn Fn(Navigation) + Send + Sync>>,
    opened: OnceLock<Box<dyn Fn(Arc<App>) + Send + Sync>>,
    layout_switched: OnceLock<Box<dyn Fn(u8) + Send + Sync>>,
    screen_source: OnceLock<Source>,
    /// The way to what widens the desktop. Its calls do not wait, but `close`,
    /// which is not for while the state is locked.
    display: OnceLock<Display>,
    monitor_moved: OnceLock<MonitorMoved>,
    /// To the thread that pastes. Sending never waits.
    pastes: SyncSender<Paste>,
    pub(super) timing: Timing,
    /// Origin of the ping timestamps.
    epoch: Instant,
}

impl Phone {
    /// Whether that is a change.
    fn show(&self, showing: Showing) -> bool {
        self.screen.send_if_modified(|current| {
            let changed = *current != showing;
            *current = showing;
            changed
        })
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
    /// What to show. Off and on again at once counts as changed, although the
    /// value is the same.
    pub(super) screen: watch::Receiver<Showing>,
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
        let clipboard = engine.clipboard();
        let (pastes, queued) = sync_channel(PASTES_WAITING);
        let hub = Arc::new(Hub {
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
                layout: None,
                monitor: None,
                monitor_problem: None,
                shows: 0,
                shut_down: false,
            }),
            status: watch::Sender::default(),
            release_failed: Notify::new(),
            navigated: OnceLock::new(),
            opened: OnceLock::new(),
            layout_switched: OnceLock::new(),
            screen_source: OnceLock::new(),
            display: OnceLock::new(),
            monitor_moved: OnceLock::new(),
            pastes,
            timing,
            epoch: Instant::now(),
        });
        let weak = Arc::downgrade(&hub);
        thread::spawn(move || paste_in_turn(weak, queued, clipboard, timing));
        hub
    }

    /// `tell` is called after each back or forward click the OS has taken. It
    /// runs where input is handled, so it must not wait. Only the first one set
    /// is called.
    pub(crate) fn on_navigation(&self, tell: impl Fn(Navigation) + Send + Sync + 'static) {
        let _ = self.navigated.set(Box::new(tell));
    }

    /// `tell` is called with the app of each press of a button that opens one.
    /// It runs where input is handled, so it must not wait: an `Opener` is what
    /// does the opening. Only the first one set is called.
    pub fn on_open(&self, tell: impl Fn(Arc<App>) + Send + Sync + 'static) {
        let _ = self.opened.set(Box::new(tell));
    }

    /// `tell` is called with the new layout index whenever the phone switches
    /// the deck layout. Runs with the state unlocked. Only the first set is called.
    pub fn on_layout_switched(&self, tell: impl Fn(u8) + Send + Sync + 'static) {
        let _ = self.layout_switched.set(Box::new(tell));
    }

    /// Has the desktop widened by `monitors`, which the settings may then ask
    /// for. Only the first one set is used, and before phones are served.
    pub fn set_monitors(self: &Arc<Self>, monitors: Box<dyn Monitors>) {
        let asked = self.ask_screen();
        let hub = Arc::downgrade(self);
        let tell = move |news| {
            if let Some(hub) = hub.upgrade() {
                hub.monitor_news(news);
            }
        };
        // What the worker tells first waits for the lock, so it finds the
        // display set.
        self.update(|state| {
            self.display.get_or_init(|| {
                let (linger, hold) = (self.timing.monitor_linger, self.timing.monitor_hold);
                Display::start(monitors, linger, hold, Box::new(tell))
            });
            self.aim(state, asked);
        });
    }

    /// `tell` is called with the top left of the extra monitor whenever it is
    /// another than the settings have, which then hold it. It runs on the
    /// display's thread, so it must not wait for that. Only the first one set
    /// is called.
    pub fn on_monitor_moved(&self, tell: impl Fn((i32, i32)) + Send + Sync + 'static) {
        let _ = self.monitor_moved.set(Box::new(tell));
    }

    /// A tablet of this size that has connected, for the tests of the app.
    #[cfg(test)]
    pub(crate) fn pretend_tablet(self: &Arc<Self>, size: Size) -> impl Drop {
        let claim = self.claim(&self.token(), "tablet").expect("room");
        self.view(claim.session, size);
        claim
    }

    /// Handles an event as the currently connected phone, for the tests of the app.
    #[cfg(test)]
    pub(crate) fn pretend_event(&self, event: ClientEvent) -> Said {
        let session = self.lock().phone.as_ref().expect("phone").session;
        self.handle(session, event)
    }

    /// The phone of `session` has a screen of this size. Only the first word of
    /// it counts.
    pub(super) fn view(&self, session: u64, size: Size) {
        self.update(|state| {
            let Some(phone) = state.phone.as_mut().filter(|p| p.session == session) else {
                return;
            };
            if phone.view.is_none() {
                phone.view = Some(size);
                self.want(state);
            }
        });
    }

    /// Whether the desktop is to be widened for the tablet.
    fn extends(&self, settings: &Settings) -> bool {
        self.display.get().is_some() && settings.extends()
    }

    /// Asks for a monitor for the phone, if one is to be had and it has said
    /// its size. Answered by news.
    fn want(&self, state: &State) {
        let view = state.phone.as_ref().and_then(|phone| phone.view);
        if let (Some(display), Some(view)) = (self.display.get(), view) {
            if state.settings.extends() {
                display.want(view, state.settings.monitor_at);
            }
        }
    }

    /// No monitor is to be there, from now.
    fn stop_monitor(&self, state: &mut State) {
        if let Some(display) = self.display.get() {
            display.stop();
        }
        state.monitor = None;
        state.monitor_problem = None;
    }

    /// `Display::hold`, around installing and removing the driver. None where
    /// nothing widens the desktop. Waits, so not for while the state is locked,
    /// nor for the main thread.
    pub fn hold_display(&self) -> Result<Option<Hold>, String> {
        self.display.get().map(Display::hold).transpose()
    }

    /// Asks again for the monitor of a tablet that waits for one, as what
    /// failed may work now that the driver has been installed or removed.
    /// Nothing else asks again while the settings stay.
    pub fn want_again(&self) {
        let asked = self.ask_screen();
        self.update(|state| {
            if !self.extends(&state.settings) || state.monitor.is_some() {
                return;
            }
            if let Some(phone) = &mut state.phone {
                phone.answered = false;
            }
            state.monitor_problem = None;
            self.want(state);
            self.show(state, asked);
        });
    }

    /// News of the screens, on the display's thread.
    fn monitor_news(&self, news: News) {
        let asked = self.ask_screen();
        let moved = self.update(|state| {
            if state.shut_down {
                return None;
            }
            match news {
                News::Moved(layout) => {
                    // It may have another name or place. While it is not on the
                    // desktop, what was known of it is kept.
                    if let (Some(monitor), Some(extra)) = (&mut state.monitor, &layout.extra) {
                        monitor.clone_from(extra);
                    }
                    state.layout = Some(layout);
                }
                News::Extra(shown) => {
                    // Otherwise it is on its way out already.
                    if self.extends(&state.settings) {
                        state.monitor = Some(shown);
                        state.monitor_problem = None;
                        if let Some(phone) = &mut state.phone {
                            phone.answered = phone.view.is_some();
                        }
                    }
                }
                News::Gone => state.monitor = None,
                News::Failed(why) => {
                    // It may still be there, but not as one to be shown.
                    state.monitor = None;
                    if self.extends(&state.settings) && state.phone.is_some() {
                        state.monitor_problem = Some(why);
                    }
                }
            }
            self.aim(state, asked);
            self.show(state, asked);
            remember(state)
        });
        // Told with the state unlocked.
        if let (Some(at), Some(tell)) = (moved, self.monitor_moved.get()) {
            tell(at);
        }
    }

    /// Asks the OS about the main screen, if that is not known yet. Not for
    /// while the state is locked.
    fn ask_screen(&self) -> Asked {
        // Let go of at the end of this line, before the OS is asked.
        let known = self.lock().layout.is_some();
        (!known).then(|| (screen_aspect(), main_aim()))
    }

    fn scene(&self, state: &State, asked: Asked) -> Scene {
        let layout = state.layout.as_ref();
        let (mut aim, mut aspect) = match layout {
            Some(layout) => {
                let main = Aim {
                    screen: layout.main,
                    origin: layout.origin,
                };
                (Some(main), shape(layout.main))
            }
            // Without a layout, it has been asked.
            None => asked.map_or((None, 1.0), |(aspect, aim)| (aim, aspect)),
        };
        // The screen to be seen, if there is one, by its name.
        let mut screen = Some(None);
        if self.extends(&state.settings) {
            // Nowhere to touch but on the monitor, only while it is there, and
            // for a phone only once it is shown it: before that it would press
            // on what nobody sees.
            let answered = state.phone.as_ref().map(|phone| phone.answered);
            let extra = layout.and_then(|layout| Some((layout.extra.as_ref()?, layout.origin)));
            aim = state
                .monitor
                .as_ref()
                .filter(|_| answered != Some(false))
                .and(extra)
                .map(|(extra, origin)| Aim {
                    screen: extra.area,
                    origin,
                });
            if let Some(monitor) = &state.monitor {
                aspect = shape(monitor.area);
            }
            screen = state
                .monitor
                .as_ref()
                .filter(|_| answered == Some(true))
                .map(|monitor| monitor.name.clone());
        }
        let showing = match screen {
            Some(name) if state.settings.shows_screen(state.paused) => Showing::On(name),
            _ => Showing::Off,
        };
        Scene {
            aim,
            aspect,
            showing,
        }
    }

    /// Aims the pen and the fingers. Before anything is let go of: a pen must
    /// not be lifted on a screen that has moved. Never for an input frame.
    fn aim(&self, state: &mut State, asked: Asked) {
        let aim = self.scene(state, asked).aim;
        state.engine.aim(aim);
    }

    /// Tells the phone, and its session about the video, what there now is.
    fn show(&self, state: &mut State, asked: Asked) {
        let (aspect, screen) = self.show_video(state, asked);
        if let Some(phone) = &state.phone {
            phone.send(state.settings.config_json(state.paused, aspect, screen));
        }
    }

    /// As `show`, but leaves the config to the caller, and says what it is to
    /// say of the screen: its width / height, and whether there is one to show.
    fn show_video(&self, state: &mut State, asked: Asked) -> (f64, bool) {
        let Scene {
            aspect, showing, ..
        } = self.scene(state, asked);
        let screen = showing != Showing::Off;
        if let Some(phone) = &state.phone {
            // What was wrong with another picture, or with none, is past.
            if phone.show(showing) || !screen {
                state.screen_problem = None;
            }
        }
        state.shows += 1;
        self.publish(state);
        (aspect, screen)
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
        let shown = state
            .phone
            .as_ref()
            .is_some_and(|p| p.session == session && *p.screen.borrow() != Showing::Off);
        if shown {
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
        let asked = self.ask_screen();
        self.update(|state| {
            state.token.clone_from(&token);
            state.announced = None;
            self.disconnect(state);
            self.stop_monitor(state);
            self.aim(state, asked);
        });
        token
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    /// Where the extra monitor was is not taken from `settings`: the screens
    /// alone say that.
    pub fn update_settings(&self, settings: Settings) {
        let untold = self.change_settings(settings);
        self.tell_settings(untold);
    }

    /// All of `update_settings` but for the config, which is written afterwards
    /// with the state unlocked, as input waits for it.
    fn change_settings(&self, settings: Settings) -> Untold {
        let mut settings = settings.sanitized();
        // Copied and asked before locking, for the same reason.
        let told = settings.clone();
        let asked = self.ask_screen();
        self.update(|state| {
            settings.monitor_at = state.settings.monitor_at;
            let extended = self.extends(&state.settings);
            let extends = self.extends(&settings);
            state.settings = settings;
            if extended && !extends {
                self.stop_monitor(state);
            }
            // Aimed before anything is let go of, here and below: a pen must
            // not be lifted on a screen that has moved.
            self.aim(state, asked);
            state.engine.apply_settings(&state.settings);
            // Only on turning to it: what has failed, or was taken away in
            // Windows, is not tried again for every setting.
            if extends && !extended {
                if let Some(phone) = &mut state.phone {
                    phone.answered = false;
                }
                self.want(state);
            }
            let (aspect, screen) = self.show_video(state, asked);
            Untold {
                settings: told,
                paused: state.paused,
                aspect,
                screen,
                as_of: state.shows,
            }
        })
    }

    fn tell_settings(&self, untold: Untold) {
        let Untold {
            settings,
            paused,
            aspect,
            screen,
            as_of,
        } = untold;
        let json = settings.config_json(paused, aspect, screen);
        let state = self.lock();
        // Whatever has shown since has sent a config of its own, which is newer
        // and holds these settings or later ones.
        if state.shows == as_of {
            if let Some(phone) = &state.phone {
                phone.send(json);
            }
        }
    }

    pub fn paused(&self) -> bool {
        self.lock().paused
    }

    /// While paused, whatever is held has been let go of and input is dropped;
    /// the phone stays connected and is told.
    pub fn set_paused(&self, paused: bool) {
        // Asked before locking, as input waits for the lock.
        let asked = self.ask_screen();
        self.update(|state| self.pause(state, paused, asked));
    }

    pub fn toggle_pause(&self) {
        let asked = self.ask_screen();
        self.update(|state| self.pause(state, !state.paused, asked));
    }

    fn pause(&self, state: &mut State, paused: bool, asked: Asked) {
        if state.paused == paused {
            return;
        }
        state.paused = paused;
        self.aim(state, asked);
        if paused {
            // What the OS will not take now is retried like any failed release.
            state.engine.release_all();
        }
        self.show(state, asked);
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
        // Waits, so with the state unlocked: its thread tells news to it.
        if let Some(display) = self.display.get() {
            display.close();
        }
    }

    pub(super) fn check(&self, token: &str, client: &str) -> Result<(), Refusal> {
        self.lock().check(token, client)
    }

    /// Takes the slot, replacing an earlier connection of the same phone.
    pub(super) fn claim(self: &Arc<Self>, token: &str, client: &str) -> Result<Claim, Refusal> {
        let asked = self.ask_screen();
        self.update(|state| {
            state.check(token, client)?;
            self.aim(state, asked);
            let session = state.engine.begin_session();
            // Both are sent by `show`, below.
            let (config, receiver) = watch::channel(String::new());
            let (screen, shown) = watch::channel(Showing::Off);
            state.phone = Some(Phone {
                client: client.to_string(),
                session,
                config,
                screen,
                view: None,
                answered: false,
            });
            // Anew for this phone, after what the one before held was let go.
            self.aim(state, asked);
            state.screen_problem = None;
            state.monitor_problem = None;
            self.show(state, asked);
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
                let (navigation, said, text, app, switched) = self.update(|state| {
                    if state.phone.as_ref().is_some_and(|p| p.session == session) {
                        state.rate.frames = state.rate.frames.saturating_add(1);
                    }
                    if state.paused {
                        return Default::default();
                    }
                    let navigation = state.engine.handle(session, &event, Instant::now());
                    let switched = state.engine.take_switch_layout();
                    if let Some(next) = switched {
                        state.settings.deck.selected = next;
                    }
                    (
                        navigation,
                        state.engine.said(),
                        state.engine.take_paste(),
                        state.engine.take_open(),
                        switched,
                    )
                });
                if let Some(text) = text {
                    // A full queue, or a thread that has died, loses the paste.
                    let _ = self.pastes.try_send(Paste { session, text });
                }
                if let (Some(app), Some(tell)) = (app, self.opened.get()) {
                    tell(app);
                }
                if switched.is_some() {
                    let asked = self.ask_screen();
                    let untold = self.update(|state| {
                        let (aspect, screen) = self.show_video(state, asked);
                        Untold {
                            settings: state.settings.clone(),
                            paused: state.paused,
                            aspect,
                            screen,
                            as_of: state.shows,
                        }
                    });
                    let selected = untold.settings.deck.selected;
                    self.tell_settings(untold);
                    if let Some(tell) = self.layout_switched.get() {
                        tell(selected);
                    }
                }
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
            if let Some(display) = self.display.get() {
                display.lost();
            }
        }
        state.screen_problem = None;
        state.monitor_problem = None;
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
            screen_problem: state
                .monitor_problem
                .clone()
                .or_else(|| state.screen_problem.clone()),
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
    use std::sync::mpsc::{channel, Receiver};

    use serde_json::{json, Value};

    use super::*;
    use crate::apps::App;
    use crate::config::{DeckButton, Mode, MonitorKind, Press};
    use crate::display::{Area, Layout, Look, Shown};
    use crate::input::{
        Aim, Clipboard, Contact, InputBackend, InputError, Key, Modifier, MouseButton, Navigation,
        PenPhase, PenSample, TargetOs,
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
        moves: Arc<AtomicU32>,
        /// How often it was told of a pen.
        pens: Arc<AtomicU32>,
        /// Its keys and its clipboard.
        board: Arc<Board>,
    }

    /// Something done that a paste is made of.
    #[derive(Clone, Debug, PartialEq)]
    enum Did {
        Copy(String),
        Key(Key, bool),
    }

    #[derive(Default)]
    struct Board {
        /// The texts the clipboard took and the keys pressed, in order.
        log: Mutex<Vec<(Did, Instant)>>,
        /// Attempts at the clipboard, refused ones too.
        tries: AtomicU32,
        /// This many attempts find it in use.
        busy: AtomicU32,
        /// Every attempt at this text finds it in use.
        never: Mutex<&'static str>,
        /// An attempt waits while a test holds this.
        gate: Mutex<()>,
    }

    impl Board {
        fn note(&self, did: Did) {
            self.log.lock().unwrap().push((did, Instant::now()));
        }

        fn done(&self) -> Vec<Did> {
            let log = self.log.lock().unwrap();
            log.iter().map(|(did, _)| did.clone()).collect()
        }

        fn hold(&self) -> MutexGuard<'_, ()> {
            self.gate.lock().unwrap()
        }

        fn tried(&self) -> u32 {
            self.tries.load(Ordering::SeqCst)
        }
    }

    struct FakeClipboard(Arc<Board>);

    impl Clipboard for FakeClipboard {
        fn set_text(&mut self, text: &str) -> Result<(), InputError> {
            let board = &self.0;
            board.tries.fetch_add(1, Ordering::SeqCst);
            drop(board.gate.lock());
            let busy = board
                .busy
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok();
            if busy || *board.never.lock().unwrap() == text {
                return Err(InputError::Rejected);
            }
            board.note(Did::Copy(text.into()));
            Ok(())
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Heard {
        Aim(Option<Aim>),
        PenLeave,
    }

    impl InputBackend for Recorder {
        fn move_rel(&mut self, _: i32, _: i32) -> Result<(), InputError> {
            self.moves.fetch_add(1, Ordering::SeqCst);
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
        fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
            self.board.note(Did::Key(k, down));
            Ok(())
        }
        fn clipboard(&self) -> Box<dyn Clipboard> {
            Box::new(FakeClipboard(self.board.clone()))
        }
        fn zoom(&mut self, _: i32) -> Result<(), InputError> {
            Ok(())
        }
        fn aim(&mut self, aim: Option<Aim>) {
            self.screen.lock().unwrap().push(Heard::Aim(aim));
        }
        fn pen(&mut self, _: PenSample) -> Result<(), InputError> {
            self.pens.fetch_add(1, Ordering::SeqCst);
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
        assert_eq!(timing.monitor_linger, Duration::from_secs(10));
        assert_eq!(timing.monitor_hold, Duration::from_secs(10));
        assert_eq!(timing.paste_retry, Duration::from_millis(10));
        assert_eq!(timing.paste_patience, Duration::from_millis(300));
        assert_eq!(timing.paste_gap, Duration::from_millis(150));
    }

    /// The texts of the first slots of the deck of `pasting_hub`.
    const TEXTS: [&str; 6] = ["1", "2", "3", "4", "5", "6"];
    /// And the slot behind them, which presses a key.
    const KEY_SLOT: u8 = 6;
    /// How long what must not happen is given to happen.
    const SETTLE: Duration = Duration::from_millis(300);

    fn pasting_deck() -> Settings {
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        let button = |press| {
            Some(DeckButton {
                label: "b".into(),
                image: None,
                join: None,
                press,
            })
        };
        let buttons = &mut settings.deck.layouts[0].buttons;
        for (slot, text) in buttons.iter_mut().zip(TEXTS) {
            *slot = button(Press::Text { text: text.into() });
        }
        buttons[usize::from(KEY_SLOT)] = button(Press::Keys {
            modifiers: Vec::new(),
            key: Key::KeyB,
            hold: false,
        });
        settings
    }

    /// A left-hand device whose clipboard is waited for as long as `patience`.
    fn pasting_hub(patience: Duration, gap: Duration) -> (Arc<Hub>, Arc<Board>) {
        retrying_hub(Duration::from_millis(1), patience, gap)
    }

    /// The same, trying a clipboard in use again only after `retry`.
    fn retrying_hub(retry: Duration, patience: Duration, gap: Duration) -> (Arc<Hub>, Arc<Board>) {
        let recorder = Recorder::default();
        let settings = pasting_deck();
        let engine = InputEngine::new(Box::new(recorder.clone()), &settings);
        let timing = Timing {
            paste_retry: retry,
            paste_patience: patience,
            paste_gap: gap,
            ..Timing::default()
        };
        let hub = Hub::with_timing(engine, settings, timing);
        (hub, recorder.board)
    }

    fn press(hub: &Arc<Hub>, claim: &Claim, slot: u8) {
        let event = ClientEvent::DeckButton {
            layout: 0,
            slot,
            down: true,
        };
        hub.handle(claim.session, event);
    }

    /// What the paste keys come to.
    fn paste_keys() -> [Did; 4] {
        let primary = Modifier::Primary.key(TargetOs::current());
        [
            Did::Key(primary, true),
            Did::Key(Key::KeyV, true),
            Did::Key(Key::KeyV, false),
            Did::Key(primary, false),
        ]
    }

    fn pasted(text: &str) -> Vec<Did> {
        let mut all = vec![Did::Copy(text.into())];
        all.extend(paste_keys());
        all
    }

    /// Waits for as much as `expected`, and says whether that is what was done.
    fn expect(board: &Board, expected: &[Did]) {
        eventually("done", || board.done().len() >= expected.len());
        assert_eq!(board.done(), expected);
    }

    #[test]
    fn a_text_is_put_in_the_clipboard_and_then_pasted() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        expect(&board, &pasted("1"));
    }

    #[test]
    fn nothing_is_pressed_until_the_clipboard_takes_the_text() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        board.busy.store(3, Ordering::SeqCst);
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        expect(&board, &pasted("1"));
        assert_eq!(board.tried(), 4);
    }

    #[test]
    fn a_text_the_clipboard_never_takes_is_given_up_and_the_next_one_pasted() {
        let (hub, board) = pasting_hub(Duration::from_millis(100), Duration::ZERO);
        *board.never.lock().unwrap() = "1";
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        press(&hub, &claim, 1);
        // Never what was copied before in place of the first one.
        expect(&board, &pasted("2"));
        assert!(board.tried() > 2, "tried once only");
    }

    #[test]
    fn a_text_the_clipboard_takes_too_late_is_not_pasted() {
        let patience = Duration::from_millis(200);
        let (hub, board) = pasting_hub(patience, Duration::ZERO);
        let claim = connect(&hub);
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        thread::sleep(patience * 2);
        drop(gate);
        // The next one, which is in time, comes after it.
        press(&hub, &claim, 1);
        expect(&board, &[vec![Did::Copy("1".into())], pasted("2")].concat());
    }

    #[test]
    fn no_attempt_is_made_once_the_time_is_up() {
        // The wait before the second attempt is longer than the whole time.
        let patience = Duration::from_millis(200);
        let (hub, board) = retrying_hub(patience * 2, patience, Duration::ZERO);
        board.busy.store(1, Ordering::SeqCst);
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        press(&hub, &claim, 1);
        // An attempt for the first would replace what had been copied, and
        // paste nothing.
        expect(&board, &pasted("2"));
        assert_eq!(board.tried(), 2);
    }

    #[test]
    fn input_goes_on_while_the_clipboard_is_waited_for() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        let key = [Did::Key(Key::KeyB, true), Did::Key(Key::KeyB, false)];

        // Inside the clipboard, which does not answer.
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        press(&hub, &claim, KEY_SLOT);
        assert_eq!(board.done(), key);
        drop(gate);
        expect(&board, &[&key[..], &pasted("1")].concat());

        // And between the attempts at one in use.
        board.log.lock().unwrap().clear();
        *board.never.lock().unwrap() = "2";
        press(&hub, &claim, 1);
        press(&hub, &claim, KEY_SLOT);
        assert_eq!(board.done(), key);
        let tried = board.tried();
        eventually("still trying", || board.tried() > tried);
    }

    #[test]
    fn a_disconnect_while_the_text_is_put_in_pastes_nothing() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        drop(claim);
        drop(gate);
        let claim = connect(&hub);
        press(&hub, &claim, 1);
        expect(&board, &[vec![Did::Copy("1".into())], pasted("2")].concat());
    }

    /// Stops the pasting while a text is put in and another waits its turn.
    fn stopped_while_pasting(stop: impl Fn(&Hub), go_on: impl Fn(&Hub)) {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        press(&hub, &claim, 1);
        stop(&hub);
        drop(gate);
        thread::sleep(SETTLE);
        // Neither pasted, and the waiting one not even copied.
        assert_eq!(board.done(), [Did::Copy("1".into())]);

        go_on(&hub);
        press(&hub, &claim, 2);
        expect(&board, &[vec![Did::Copy("1".into())], pasted("3")].concat());
    }

    #[test]
    fn a_pause_pastes_nothing() {
        stopped_while_pasting(|hub| hub.set_paused(true), |hub| hub.set_paused(false));
    }

    #[test]
    fn another_use_of_the_phone_pastes_nothing() {
        let touchpad = |hub: &Hub| {
            hub.update_settings(Settings {
                mode: Mode::Touchpad,
                ..pasting_deck()
            });
        };
        stopped_while_pasting(touchpad, |hub| hub.update_settings(pasting_deck()));
    }

    #[test]
    fn a_hung_clipboard_does_not_keep_the_app_from_shutting_down() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        hub.shutdown();
        drop(gate);
        thread::sleep(SETTLE);
        assert_eq!(board.done(), [Did::Copy("1".into())]);
    }

    #[test]
    fn a_text_is_not_replaced_right_after_it_was_pasted() {
        let gap = Duration::from_millis(100);
        let (hub, board) = pasting_hub(PATIENCE, gap);
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        press(&hub, &claim, 1);
        expect(&board, &[pasted("1"), pasted("2")].concat());
        let log = board.log.lock().unwrap();
        let (v_up, next_copy) = (log[3].1, log[5].1);
        assert!(next_copy - v_up >= gap, "{:?}", next_copy - v_up);
    }

    #[test]
    fn only_four_pastes_wait_their_turn() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        let gate = board.hold();
        press(&hub, &claim, 0);
        eventually("asked", || board.tried() == 1);
        for slot in 1..6 {
            press(&hub, &claim, slot);
        }
        drop(gate);
        let mut expected = TEXTS[..5]
            .iter()
            .flat_map(|t| pasted(t))
            .collect::<Vec<_>>();
        expect(&board, &expected);
        // The sixth has been dropped, not put off.
        press(&hub, &claim, 0);
        expected.extend(pasted("1"));
        expect(&board, &expected);
    }

    #[test]
    fn the_thread_that_pastes_ends_with_the_hub() {
        let (hub, board) = pasting_hub(PATIENCE, Duration::ZERO);
        let claim = connect(&hub);
        press(&hub, &claim, 0);
        expect(&board, &pasted("1"));
        drop(claim);
        drop(hub);
        // The engine and its backend went with the hub; the thread's clipboard
        // goes when it has ended.
        eventually("ended", || Arc::strong_count(&board) == 1);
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
        hub.update(|state| hub.pause(state, true, Some((1.6, moved))));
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
    fn an_app_to_open_is_told_outside_the_lock_and_not_while_paused() {
        let (hub, _) = hub();
        let app = Arc::new(App {
            name: "メモ帳".into(),
            id: Some("Notepad!App".into()),
            path: None,
            icon: false,
        });
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        settings.deck.layouts[0].buttons[0] = Some(DeckButton {
            label: "a".into(),
            image: None,
            join: None,
            press: Press::App { app: app.clone() },
        });
        hub.update_settings(settings);
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let told = Arc::new(Mutex::new(Vec::new()));
        let (seen, weak) = (told.clone(), Arc::downgrade(&hub));
        hub.on_open(move |app| {
            let hub = weak.upgrade().unwrap();
            assert!(hub.state.try_lock().is_ok(), "told with the state locked");
            // What the app may well ask for, which takes the lock.
            let mode = hub.settings().mode;
            let connected = hub.status().connected;
            seen.lock().unwrap().push((app, mode, connected));
        });
        press(&hub, &claim, 0);
        let once = (app, Mode::Deck, true);
        assert_eq!(*told.lock().unwrap(), std::slice::from_ref(&once));

        hub.set_paused(true);
        press(&hub, &claim, 0);
        assert_eq!(told.lock().unwrap().len(), 1, "told while paused");

        hub.set_paused(false);
        press(&hub, &claim, 0);
        assert_eq!(*told.lock().unwrap(), [once.clone(), once]);
    }

    #[test]
    fn switching_layout_updates_settings_sends_config_and_notifies_unlocked() {
        let (hub, _) = hub();
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        settings.deck.layouts[0].buttons[0] = Some(DeckButton {
            label: "動画へ".into(),
            image: None,
            join: None,
            press: Press::SwitchLayout {
                layout: crate::config::LayoutTarget::Index(1),
            },
        });
        settings.deck.layouts[1].dial_center = Some(crate::config::LayoutTarget::Next);
        hub.update_settings(settings);
        let claim = hub.claim(&hub.token(), "a").ok().unwrap();
        let told = Arc::new(Mutex::new(Vec::new()));
        let (seen, weak) = (told.clone(), Arc::downgrade(&hub));
        hub.on_layout_switched(move |selected| {
            let hub = weak.upgrade().unwrap();
            assert!(hub.state.try_lock().is_ok(), "told with the state locked");
            assert_eq!(hub.settings().deck.selected, selected);
            seen.lock().unwrap().push(selected);
        });

        press(&hub, &claim, 0);
        assert_eq!(hub.settings().deck.selected, 1);
        assert_eq!(*told.lock().unwrap(), [1]);
        let config: serde_json::Value =
            serde_json::from_str(&claim.config.borrow()).unwrap();
        assert_eq!(config["layout"], serde_json::json!(1));

        hub.set_paused(true);
        hub.handle(claim.session, ClientEvent::DialCenter { layout: 1 });
        assert_eq!(hub.settings().deck.selected, 1);
        assert_eq!(*told.lock().unwrap(), [1]);

        hub.set_paused(false);
        hub.handle(claim.session, ClientEvent::DialCenter { layout: 1 });
        assert_eq!(hub.settings().deck.selected, 2);
        assert_eq!(*told.lock().unwrap(), [1, 2]);
        let config: serde_json::Value =
            serde_json::from_str(&claim.config.borrow()).unwrap();
        assert_eq!(config["layout"], serde_json::json!(2));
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

    const TABLET: Size = Size {
        width: 1024,
        height: 768,
    };
    const PATIENCE: Duration = Duration::from_secs(5);
    /// Longer than a test waits, so that what goes sooner did not linger.
    const LONG: Duration = Duration::from_secs(600);
    const NAME: &str = r"\\.\DISPLAY2";

    fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    fn extra_at(x: i32, y: i32) -> Shown {
        Shown {
            name: Some(NAME.into()),
            area: area(x, y, 1440, 1080),
        }
    }

    /// The screens of a pretend PC, and what was asked of them.
    #[derive(Default)]
    struct Table {
        /// 1920x1080 without one.
        main: Option<Area>,
        extra: Option<Shown>,
        calls: Vec<String>,
        attach_fails: Option<String>,
        attach_takes: Duration,
        /// Attaching waits for word here.
        gate: Option<Receiver<()>>,
        /// An attach is under way.
        attaching: bool,
        changed: Option<Box<dyn Fn() + Send>>,
    }

    #[derive(Clone, Default)]
    struct Desk(Arc<Mutex<Table>>);

    impl Desk {
        fn table(&self) -> MutexGuard<'_, Table> {
            self.0.lock().unwrap()
        }

        /// A copy, so a failing assert does not poison the desk.
        fn calls(&self) -> Vec<String> {
            self.table().calls.clone()
        }

        fn detached(&self) -> bool {
            self.calls().iter().any(|call| call == "detach")
        }

        /// As the user does in Windows' settings.
        fn change(&self, change: impl FnOnce(&mut Table)) {
            let mut table = self.table();
            change(&mut table);
            (table.changed.as_ref().expect("watched"))();
        }
    }

    impl Monitors for Desk {
        fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String> {
            let (gate, takes) = {
                let mut table = self.table();
                let call = format!("attach {}x{} {at:?}", view.width, view.height);
                table.calls.push(call);
                table.attaching = true;
                (table.gate.take(), table.attach_takes)
            };
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(PATIENCE);
            }
            thread::sleep(takes);
            let mut table = self.table();
            table.attaching = false;
            if let Some(why) = table.attach_fails.clone() {
                return Err(why);
            }
            table.extra = Some(extra_at(1920, 0));
            Ok(extra_at(1920, 0))
        }

        fn detach(&mut self) -> Result<(), String> {
            let mut table = self.table();
            table.calls.push("detach".into());
            table.extra = None;
            Ok(())
        }

        fn tidy(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn look(&self) -> Option<Look> {
            let table = self.table();
            let at = table
                .extra
                .as_ref()
                .map_or((0, 0), |e| (e.area.x, e.area.y));
            Some(Look {
                layout: Layout {
                    main: table.main.unwrap_or(area(0, 0, 1920, 1080)),
                    origin: (at.0.min(0), at.1.min(0)),
                    extra: table.extra.clone(),
                },
                ours: table.extra.is_some(),
            })
        }

        fn watch(&mut self, changed: Box<dyn Fn() + Send>) {
            self.table().changed = Some(changed);
        }
    }

    fn wider() -> Settings {
        Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        }
    }

    fn mirroring() -> Settings {
        Settings {
            monitor_kind: MonitorKind::Mirror,
            ..wider()
        }
    }

    /// A hub that can widen the desktop and is set to.
    fn widening(linger: Duration) -> (Arc<Hub>, Recorder, Desk) {
        let recorder = Recorder::default();
        let engine = InputEngine::new(Box::new(recorder.clone()), &Settings::default());
        let timing = Timing {
            release_retry: Duration::from_millis(1),
            monitor_linger: linger,
            ..Timing::default()
        };
        let hub = Hub::with_timing(engine, Settings::default(), timing);
        let desk = Desk::default();
        hub.set_monitors(Box::new(desk.clone()));
        hub.update_settings(wider());
        (hub, recorder, desk)
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < until, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn picture(claim: &Claim) -> Showing {
        claim.screen.borrow().clone()
    }

    fn monitor_shown() -> Showing {
        Showing::On(Some(NAME.into()))
    }

    /// The config the phone has.
    fn sent(claim: &Claim) -> Value {
        serde_json::from_str(&claim.config.borrow()).unwrap()
    }

    fn connect(hub: &Arc<Hub>) -> Claim {
        hub.claim(&hub.token(), "a").ok().unwrap()
    }

    /// A tablet that has said how large it is and is shown its monitor.
    fn tablet(hub: &Arc<Hub>) -> Claim {
        let claim = connect(hub);
        hub.view(claim.session, TABLET);
        // The config is the last to be told.
        eventually("shown", || sent(&claim)["screen"] == json!(true));
        assert_eq!(picture(&claim), monitor_shown());
        claim
    }

    fn aimed_last(recorder: &Recorder) -> Option<Heard> {
        recorder.screen.lock().unwrap().last().copied()
    }

    fn aimed_at(screen: Area, origin: (i32, i32)) -> Option<Heard> {
        Some(Heard::Aim(Some(Aim { screen, origin })))
    }

    fn finger_down() -> ClientEvent {
        ClientEvent::Touch(TouchSample {
            id: 0,
            phase: TouchPhase::Down,
            x: 1,
            y: 2,
        })
    }

    #[test]
    fn the_picture_waits_for_the_monitor() {
        let (hub, recorder, desk) = widening(LONG);
        let (release, gate) = channel();
        desk.table().gate = Some(gate);
        let mut claim = connect(&hub);
        assert_eq!(picture(&claim), Showing::Off);
        assert_eq!(sent(&claim)["screen"], json!(false));
        assert_eq!(aimed_last(&recorder), Some(Heard::Aim(None)));
        assert!(desk.calls().is_empty(), "before the phone says its size");

        hub.view(claim.session, TABLET);
        eventually("attaching", || desk.table().attaching);
        claim.screen.borrow_and_update();
        assert_eq!(picture(&claim), Showing::Off);
        hub.handle(claim.session, finger_down());
        assert!(recorded(&recorder.calls).is_empty(), "no screen to touch");

        release.send(()).unwrap();
        eventually("shown", || sent(&claim)["screen"] == json!(true));
        assert_eq!(picture(&claim), monitor_shown());
        claim.screen.borrow_and_update();
        assert_eq!(sent(&claim)["screenAspect"], json!(1440.0 / 1080.0));
        assert_eq!(
            aimed_last(&recorder),
            aimed_at(area(1920, 0, 1440, 1080), (0, 0))
        );
        assert_eq!(desk.calls(), ["attach 1024x768 None"]);
        // Told again, as a repeat or a change of the screens may, it goes on.
        hub.monitor_news(News::Extra(extra_at(1920, 0)));
        let layout = desk.look().unwrap().layout;
        hub.monitor_news(News::Moved(layout));
        assert!(!claim.screen.has_changed().unwrap(), "started anew");
    }

    #[test]
    fn a_lost_phone_keeps_the_monitor_for_a_while() {
        let linger = Duration::from_millis(400);
        let (hub, recorder, desk) = widening(linger);
        let claim = tablet(&hub);
        let there = aimed_at(area(1920, 0, 1440, 1080), (0, 0));
        drop(claim);
        thread::sleep(linger / 4);
        assert!(!desk.detached());

        // Back in time, it is shown once the phone has said its size.
        let claim = connect(&hub);
        assert_eq!(picture(&claim), Showing::Off);
        // Nor to be touched before that.
        assert_eq!(aimed_last(&recorder), Some(Heard::Aim(None)));
        hub.view(claim.session, TABLET);
        eventually("shown", || picture(&claim) == monitor_shown());
        assert_eq!(aimed_last(&recorder), there);
        thread::sleep(linger * 2);
        assert!(!desk.detached());

        let lost = Instant::now();
        drop(claim);
        eventually("gone", || desk.detached());
        assert!(lost.elapsed() >= linger);
        eventually("not aimed at", || {
            aimed_last(&recorder) == Some(Heard::Aim(None))
        });
    }

    fn finger(phase: TouchPhase) -> ClientEvent {
        ClientEvent::Touch(TouchSample {
            id: 0,
            phase,
            x: 1,
            y: 2,
        })
    }

    fn pen(phase: PenPhase) -> ClientEvent {
        ClientEvent::Pen(PenSample {
            phase,
            x: 1,
            y: 2,
            pressure: u16::from(phase == PenPhase::Contact),
        })
    }

    #[test]
    fn a_tablet_not_yet_shown_the_monitor_cannot_touch_it() {
        let (hub, recorder, _desk) = widening(LONG);
        drop(tablet(&hub));
        // Another one, while the monitor still stays for the first.
        let claim = hub.claim(&hub.token(), "b").ok().unwrap();
        let pens = || recorder.pens.load(Ordering::SeqCst);
        hub.handle(claim.session, finger(TouchPhase::Down));
        hub.handle(claim.session, pen(PenPhase::Contact));
        assert!(recorded(&recorder.calls).is_empty(), "touched");
        assert_eq!(pens(), 0);

        hub.view(claim.session, TABLET);
        eventually("shown", || picture(&claim) == monitor_shown());
        // What was down all along does not press now.
        hub.handle(claim.session, finger(TouchPhase::Move));
        hub.handle(claim.session, pen(PenPhase::Contact));
        assert!(recorded(&recorder.calls).is_empty(), "pressed by itself");
        assert_eq!(pens(), 0);
        // Lifted and down again, it does.
        hub.handle(claim.session, finger(TouchPhase::Up));
        hub.handle(claim.session, pen(PenPhase::Leave));
        hub.handle(claim.session, finger(TouchPhase::Down));
        hub.handle(claim.session, pen(PenPhase::Contact));
        assert_eq!(recorded(&recorder.calls), [true]);
        assert_eq!(pens(), 1);
    }

    #[test]
    fn another_mode_takes_it_away_at_once() {
        for mode in [Mode::Touchpad, Mode::Pen] {
            let (hub, recorder, desk) = widening(LONG);
            let claim = tablet(&hub);
            hub.update_settings(Settings { mode, ..wider() });
            eventually("gone", || desk.detached());
            assert_eq!(picture(&claim), Showing::Off, "{mode:?}");
            assert_eq!(
                aimed_last(&recorder),
                aimed_at(area(0, 0, 1920, 1080), (0, 0))
            );

            // Back again, by the size the phone has said.
            desk.table().calls.clear();
            hub.update_settings(wider());
            eventually("shown", || picture(&claim) == monitor_shown());
            assert_eq!(desk.calls(), ["attach 1024x768 Some((1920, 0))"]);
        }
    }

    #[test]
    fn a_new_code_takes_it_away_at_once() {
        let (hub, _, desk) = widening(LONG);
        let _claim = tablet(&hub);
        hub.regenerate();
        eventually("gone", || desk.detached());
    }

    #[test]
    fn shutting_down_takes_it_away() {
        let (hub, _, desk) = widening(LONG);
        let _claim = tablet(&hub);
        hub.shutdown();
        // Waited for, as the process ends next.
        assert!(desk.detached());
    }

    #[test]
    fn a_pause_leaves_the_monitor_and_the_picture() {
        let (hub, recorder, desk) = widening(LONG);
        let mut claim = tablet(&hub);
        claim.screen.borrow_and_update();
        let aims = recorder.screen.lock().unwrap().len();
        for paused in [true, false] {
            hub.set_paused(paused);
            assert_eq!(sent(&claim)["paused"], json!(paused));
            assert_eq!(sent(&claim)["screen"], json!(true));
        }
        thread::sleep(Duration::from_millis(100));
        assert!(!claim.screen.has_changed().unwrap());
        assert!(!desk.detached());
        assert_eq!(recorder.screen.lock().unwrap().len(), aims);
    }

    #[test]
    fn switching_to_the_same_as_main_shows_the_main_screen() {
        let (hub, recorder, desk) = widening(LONG);
        let claim = tablet(&hub);
        hub.handle(claim.session, finger_down());
        assert_eq!(recorded(&recorder.calls), [true]);

        hub.update_settings(mirroring());
        // The finger is taken away, not lifted on a screen it was not on.
        assert_eq!(recorded(&recorder.calls), [true, false]);
        let main = aimed_at(area(0, 0, 1920, 1080), (0, 0));
        assert_eq!(aimed_last(&recorder), main);
        assert_eq!(picture(&claim), Showing::On(None));
        assert_eq!(sent(&claim)["screenAspect"], json!(1920.0 / 1080.0));
        eventually("gone", || desk.detached());

        // A word of the monitor that was still on its way changes nothing.
        hub.monitor_news(News::Extra(extra_at(1920, 0)));
        assert_eq!(picture(&claim), Showing::On(None));
        assert_eq!(aimed_last(&recorder), main);
    }

    #[test]
    fn why_there_is_no_monitor_is_said() {
        for why in [
            "ドライバがありません。",
            "ドライバが使える状態ではありません。",
            "Windowsが仮想モニターを加えるのを受け付けませんでした。",
        ] {
            let (hub, _, desk) = widening(LONG);
            desk.table().attach_fails = Some(why.into());
            let claim = connect(&hub);
            hub.view(claim.session, TABLET);
            eventually(why, || hub.status().screen_problem.as_deref() == Some(why));
            assert_eq!(picture(&claim), Showing::Off);
            assert_eq!(sent(&claim)["screen"], json!(false));
            // Neither a pause nor another setting puts the reason away, nor
            // does word from a video that has stopped.
            hub.set_paused(true);
            hub.update_settings(Settings {
                pointer_speed: 2.0,
                ..wider()
            });
            hub.screen_problem(claim.session, None);
            assert_eq!(hub.status().screen_problem.as_deref(), Some(why));
            // Once there is a monitor after all, it goes.
            hub.monitor_news(News::Extra(extra_at(1920, 0)));
            assert_eq!(hub.status().screen_problem, None, "{why}");

            hub.monitor_news(News::Failed(why.into()));
            drop(claim);
            assert_eq!(hub.status().screen_problem, None, "no phone to show");
            desk.table().attach_fails = None;
            let _claim = tablet(&hub);
            assert_eq!(hub.status().screen_problem, None);
        }
    }

    #[test]
    fn a_monitor_that_would_not_go_is_no_news_of_the_main_screen() {
        let (hub, _, _) = widening(LONG);
        let _claim = tablet(&hub);
        hub.update_settings(mirroring());
        hub.monitor_news(News::Failed("外れませんでした。".into()));
        assert_eq!(hub.status().screen_problem, None);
    }

    #[test]
    fn a_monitor_taken_away_is_said_and_the_picture_stops() {
        let (hub, recorder, desk) = widening(LONG);
        let claim = tablet(&hub);
        desk.change(|table| table.extra = None);
        eventually("told", || sent(&claim)["screen"] == json!(false));
        assert!(hub.status().screen_problem.is_some());
        assert_eq!(picture(&claim), Showing::Off);
        assert_eq!(aimed_last(&recorder), Some(Heard::Aim(None)));
    }

    #[test]
    fn moving_the_monitor_moves_the_touches_and_is_remembered() {
        let (hub, recorder, desk) = widening(LONG);
        let told = Arc::new(Mutex::new(Vec::new()));
        let seen = told.clone();
        hub.on_monitor_moved(move |at| seen.lock().unwrap().push(at));
        let told = move || told.lock().unwrap().clone();
        // On the desktop, but not shown: not ours to remember.
        hub.monitor_news(News::Moved(Layout {
            main: area(0, 0, 1920, 1080),
            origin: (0, 0),
            extra: Some(extra_at(5000, 0)),
        }));
        assert_eq!(hub.settings().monitor_at, None);

        let _claim = tablet(&hub);
        eventually("remembered", || told() == [(1920, 0)]);
        assert_eq!(hub.settings().monitor_at, Some((1920, 0)));

        desk.change(|table| table.extra = Some(extra_at(-1440, 0)));
        eventually("moved", || told() == [(1920, 0), (-1440, 0)]);
        assert_eq!(
            aimed_last(&recorder),
            aimed_at(area(-1440, 0, 1440, 1080), (-1440, 0))
        );
        assert_eq!(hub.settings().monitor_at, Some((-1440, 0)));
        // What the window sends does not say where it is.
        hub.update_settings(wider());
        assert_eq!(hub.settings().monitor_at, Some((-1440, 0)));

        // Gone for a moment, it is nowhere to touch and its place is kept.
        desk.change(|table| table.extra = None);
        eventually("not aimed at", || {
            aimed_last(&recorder) == Some(Heard::Aim(None))
        });
        assert_eq!(hub.settings().monitor_at, Some((-1440, 0)));
        assert_eq!(told().len(), 2);
    }

    #[test]
    fn its_place_is_not_remembered_while_it_is_the_main_screen() {
        let (hub, _recorder, desk) = widening(LONG);
        let told = Arc::new(Mutex::new(Vec::new()));
        let seen = told.clone();
        hub.on_monitor_moved(move |at| seen.lock().unwrap().push(at));
        let told = move || told.lock().unwrap().clone();
        let _claim = tablet(&hub);
        eventually("remembered", || told() == [(1920, 0)]);
        desk.change(|table| table.extra = Some(extra_at(-1440, 0)));
        eventually("moved", || told() == [(1920, 0), (-1440, 0)]);

        // Made the main one, or left alone as the owner's monitor sleeps: the
        // corner of the desktop is not a place beside the others.
        desk.change(|table| table.extra = Some(extra_at(0, 0)));
        eventually("there", || {
            let layout = hub.lock().layout.clone();
            layout.is_some_and(|layout| layout.extra == Some(extra_at(0, 0)))
        });
        assert_eq!(hub.settings().monitor_at, Some((-1440, 0)));
        assert_eq!(told().len(), 2);
    }

    #[test]
    fn a_pen_on_a_moved_monitor_is_lifted_there_when_its_connection_goes() {
        for regenerated in [false, true] {
            let (hub, recorder, desk) = widening(LONG);
            let claim = tablet(&hub);
            hub.handle(claim.session, pen(PenPhase::Hover));
            desk.change(|table| table.extra = Some(extra_at(-1440, 0)));
            let moved = aimed_at(area(-1440, 0, 1440, 1080), (-1440, 0)).unwrap();
            eventually("moved", || aimed_last(&recorder) == Some(moved));
            // The pen says where it is again, and is there on the new place.
            hub.handle(claim.session, pen(PenPhase::Contact));
            let from = recorder.screen.lock().unwrap().len() - 1;
            if regenerated {
                hub.regenerate();
            } else {
                drop(claim);
            }
            // Lifted while still aimed where it was drawing.
            let mut heard = vec![moved, Heard::PenLeave];
            if regenerated {
                heard.push(Heard::Aim(None));
            }
            let screen = recorder.screen.lock().unwrap()[from..].to_vec();
            assert_eq!(screen, heard, "regenerated: {regenerated}");
        }
    }

    #[test]
    fn a_monitor_that_gets_another_name_is_filmed_by_it() {
        let (hub, _, desk) = widening(LONG);
        let claim = tablet(&hub);
        let renamed = r"\\.\DISPLAY5";
        desk.change(|table| {
            table.extra = Some(Shown {
                name: Some(renamed.into()),
                ..extra_at(1920, 0)
            })
        });
        eventually("renamed", || {
            picture(&claim) == Showing::On(Some(renamed.into()))
        });
    }

    #[test]
    fn a_second_view_on_one_connection_is_ignored() {
        let (hub, _, desk) = widening(LONG);
        let old = connect(&hub);
        let claim = connect(&hub);
        // The replaced connection has nothing to say.
        hub.view(old.session, TABLET);
        assert!(desk.calls().is_empty());
        hub.view(claim.session, TABLET);
        hub.view(
            claim.session,
            Size {
                width: 1920,
                height: 888,
            },
        );
        eventually("shown", || picture(&claim) == monitor_shown());
        thread::sleep(Duration::from_millis(100));
        assert_eq!(desk.calls(), ["attach 1024x768 None"]);
    }

    #[test]
    fn a_size_said_in_another_use_is_remembered() {
        let (hub, _, desk) = widening(LONG);
        hub.update_settings(Settings::default());
        let claim = connect(&hub);
        hub.view(claim.session, TABLET);
        thread::sleep(Duration::from_millis(100));
        assert!(desk.calls().is_empty());
        hub.update_settings(wider());
        eventually("shown", || picture(&claim) == monitor_shown());
    }

    #[test]
    fn input_does_not_wait_for_the_monitor() {
        let (hub, recorder, desk) = widening(LONG);
        desk.table().attach_takes = Duration::from_secs(1);
        let claim = connect(&hub);
        hub.view(claim.session, TABLET);
        eventually("attaching", || desk.table().attaching);

        let began = Instant::now();
        hub.update_settings(Settings::default());
        for _ in 0..100 {
            hub.handle(claim.session, ClientEvent::Move { dx: 160, dy: 0 });
        }
        let took = began.elapsed();
        assert!(took < Duration::from_millis(200), "{took:?}");
        assert!(desk.table().attaching, "the attach was over");
        assert_eq!(recorder.moves.load(Ordering::SeqCst), 100);
    }

    #[test]
    fn a_config_written_while_things_changed_is_not_sent() {
        let (hub, _, _desk) = widening(LONG);
        let claim = tablet(&hub);
        let bar = |shown| Settings {
            show_shortcut_bar: shown,
            ..wider()
        };
        // With nothing in between, it is.
        let untold = hub.change_settings(bar(true));
        assert_eq!(sent(&claim)["showShortcutBar"], json!(false));
        hub.tell_settings(untold);
        assert_eq!(sent(&claim)["showShortcutBar"], json!(true));

        // What came in between has told the phone, settings and all.
        let untold = hub.change_settings(bar(false));
        hub.set_paused(true);
        hub.tell_settings(untold);
        assert_eq!(sent(&claim)["paused"], json!(true));
        assert_eq!(sent(&claim)["showShortcutBar"], json!(false));

        let untold = hub.change_settings(bar(true));
        hub.monitor_news(News::Failed("gone".into()));
        hub.tell_settings(untold);
        assert_eq!(sent(&claim)["screen"], json!(false));
        assert_eq!(sent(&claim)["showShortcutBar"], json!(true));
    }

    #[test]
    fn the_screens_are_not_asked_for_once_their_layout_is_known() {
        let (hub, recorder) = recorded_hub();
        assert!(hub.ask_screen().is_some());
        let desk = Desk::default();
        desk.table().main = Some(area(0, 0, 2560, 1440));
        hub.set_monitors(Box::new(desk.clone()));
        let big = aimed_at(area(0, 0, 2560, 1440), (0, 0));
        eventually("aimed", || aimed_last(&recorder) == big);
        assert!(hub.ask_screen().is_none());
    }

    #[test]
    fn the_engine_is_aimed_anew_when_the_screens_change() {
        let (hub, recorder) = recorded_hub();
        let desk = Desk::default();
        desk.table().main = Some(area(0, 0, 2560, 1440));
        hub.set_monitors(Box::new(desk.clone()));
        let big = aimed_at(area(0, 0, 2560, 1440), (0, 0));
        eventually("aimed", || aimed_last(&recorder) == big);

        let aims = recorder.screen.lock().unwrap().len();
        let claim = connect(&hub);
        hub.toggle_pause();
        hub.toggle_pause();
        hub.update_settings(Settings::default());
        assert_eq!(recorder.screen.lock().unwrap().len(), aims);

        desk.change(|table| table.main = Some(area(0, 0, 1280, 1024)));
        let small = aimed_at(area(0, 0, 1280, 1024), (0, 0));
        eventually("told", || sent(&claim)["screenAspect"] == json!(1.25));
        assert_eq!(aimed_last(&recorder), small);
    }

    /// As after the driver is installed: nothing else asks again by itself.
    #[test]
    fn a_tablet_left_without_a_monitor_is_asked_for_again() {
        let (hub, _, desk) = widening(LONG);
        desk.table().attach_fails = Some("ドライバがありません。".into());
        let claim = connect(&hub);
        hub.view(claim.session, TABLET);
        eventually("said", || hub.status().screen_problem.is_some());

        desk.table().attach_fails = None;
        hub.want_again();
        // The old reason does not stay while the new answer is on its way.
        assert_eq!(hub.status().screen_problem, None);
        eventually("shown", || picture(&claim) == monitor_shown());
        assert_eq!(hub.status().screen_problem, None);
        assert_eq!(desk.calls().len(), 2, "{:?}", desk.calls());
    }

    #[test]
    fn asking_again_asks_for_nothing_that_is_there_or_not_wanted() {
        let (hub, _, desk) = widening(LONG);
        hub.want_again();
        let mut claim = tablet(&hub);
        claim.screen.borrow_and_update();
        hub.want_again();
        assert!(!claim.screen.has_changed().unwrap(), "shown anew");
        assert_eq!(picture(&claim), monitor_shown());
        hub.update_settings(mirroring());
        eventually("gone", || desk.detached());
        hub.want_again();
        thread::sleep(Duration::from_millis(100));
        assert_eq!(desk.calls(), ["attach 1024x768 None", "detach"]);
        assert_eq!(picture(&claim), Showing::On(None));
    }

    /// Nothing changes the screens while the driver is installed or removed.
    #[test]
    fn a_monitor_waits_while_the_display_is_held() {
        let (hub, _, desk) = widening(LONG);
        let hold = hub.hold_display().unwrap();
        assert!(hold.is_some());
        let claim = connect(&hub);
        hub.view(claim.session, TABLET);
        thread::sleep(Duration::from_millis(100));
        assert!(desk.calls().is_empty(), "{:?}", desk.calls());
        drop(hold);
        eventually("shown", || picture(&claim) == monitor_shown());
    }

    #[test]
    fn a_hold_that_cannot_be_had_is_told() {
        let timing = Timing {
            monitor_hold: Duration::from_millis(100),
            ..Timing::default()
        };
        let engine = InputEngine::new(Box::<Recorder>::default(), &Settings::default());
        let hub = Hub::with_timing(engine, Settings::default(), timing);
        assert!(matches!(hub.hold_display(), Ok(None)), "nothing to hold");
        let desk = Desk::default();
        desk.table().attach_takes = Duration::from_secs(1);
        hub.set_monitors(Box::new(desk.clone()));
        hub.update_settings(wider());
        let claim = connect(&hub);
        hub.view(claim.session, TABLET);
        eventually("attaching", || desk.table().attaching);
        let Err(why) = hub.hold_display() else {
            panic!("held while the screens were being changed");
        };
        assert!(why.ends_with('。'), "{why}");
    }
}
