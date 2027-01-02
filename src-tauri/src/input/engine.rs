use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{
    Aim, Clipboard, Contact, InputBackend, InputError, Key, Modifier, MouseButton, PenPhase,
    PenSample, TargetOs, TouchPhase, TouchSample, MAX_TOUCHES,
};
use crate::apps::App;
use crate::config::{
    Action, Deck, Gestures, LayoutTarget, Mode, Press, Settings, Shortcut, Turn, LAYOUTS, SLOTS,
};
use crate::protocol::{ButtonState, ClientEvent, Gesture};

/// Feel of the pointer and scroll. Speeds are finger CSS px per ms.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    /// PC pixels per finger px at speed setting 1.0.
    pub base_gain: f64,
    /// Curve multipliers at acceleration setting 1.0.
    pub accel_slow: f64,
    pub accel_fast: f64,
    pub speed_slow: f64,
    pub speed_fast: f64,
    /// Weight of the newest packet in the averaged distance and interval.
    pub smoothing: f64,
    /// Bounds on the averaged packet interval, so bunched packets do not read
    /// as flicks. `dt_max` cannot apply to single packets: four frames held
    /// back arrive further apart than that.
    pub dt_min: Duration,
    pub dt_max: Duration,
    /// Interval assumed for the first packet of a motion, and the least one
    /// assumed until that long has passed.
    pub dt_first: Duration,
    /// A pause this long forgets the speed.
    pub speed_reset: Duration,
    /// Wheel units (120 per notch) per finger px of a slow scroll at scroll
    /// setting 1.0.
    pub scroll_units_per_px: f64,
    /// Scroll gain multiplier: 1 up to `scroll_speed_slow`, rising smoothly to
    /// `scroll_accel_fast` at `scroll_speed_fast`.
    pub scroll_accel_fast: f64,
    pub scroll_speed_slow: f64,
    pub scroll_speed_fast: f64,
    /// Wheel units for fingers moving twice as far apart. The zoom speed, like
    /// the scroll speed settings, is none of its business.
    pub zoom_units_per_doubling: f64,
    /// Ctrl+wheel is sent this much at a time: a whole notch, as some programs
    /// zoom one step for every turn however small.
    pub zoom_step: i32,
    /// A pause this long drops what was short of a step.
    pub zoom_reset: Duration,
    /// Wheel units one step of the dial scrolls.
    pub dial_scroll_step: i32,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            base_gain: 1.5,
            accel_slow: 0.6,
            accel_fast: 2.4,
            speed_slow: 0.05,
            speed_fast: 1.5,
            smoothing: 0.2,
            dt_min: Duration::from_millis(6),
            dt_max: Duration::from_millis(50),
            dt_first: Duration::from_millis(16),
            speed_reset: Duration::from_millis(100),
            scroll_units_per_px: 2.5,
            scroll_accel_fast: 2.2,
            scroll_speed_slow: 0.1,
            scroll_speed_fast: 2.0,
            zoom_units_per_doubling: 600.0,
            zoom_step: 120,
            zoom_reset: Duration::from_millis(300),
            dial_scroll_step: 120,
        }
    }
}

impl Tuning {
    /// Gain multiplier: a smooth step from `accel_slow` to `accel_fast`,
    /// flattened towards 1 as `acceleration` goes to 0.
    pub fn accel(&self, speed: f64, acceleration: f64) -> f64 {
        let step = smoothstep(speed, self.speed_slow, self.speed_fast);
        let curve = self.accel_slow + (self.accel_fast - self.accel_slow) * step;
        1.0 + acceleration * (curve - 1.0)
    }

    /// Scroll gain multiplier, never below 1. The pointer's acceleration
    /// setting does not apply.
    pub fn scroll_accel(&self, speed: f64) -> f64 {
        let step = smoothstep(speed, self.scroll_speed_slow, self.scroll_speed_fast);
        1.0 + (self.scroll_accel_fast - 1.0) * step
    }
}

/// 0 up to `low`, 1 from `high`, smooth between.
fn smoothstep(value: f64, low: f64, high: f64) -> f64 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Wire motion is in 1/16 finger px.
const WIRE_SCALE: f64 = 16.0;
/// A pinch is in thousandths of the natural log of the finger spacing.
const PINCH_SCALE: f64 = 1000.0;

/// A click of a side button that the OS took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Navigation {
    Back,
    Forward,
}

/// Which of the pen and the fingers the OS heard of through an event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Said {
    pub pen: bool,
    pub touch: bool,
    /// A finger went down where none was touching.
    pub first_touch: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Up,
    Down,
    /// Down on the OS although it should not be: the release failed.
    ReleasePending,
}

/// A key that is down on the OS.
struct Pressed {
    key: Key,
    /// Who wants it down, a bit each: the buttons of the deck, and `CHORD`
    /// while a combination is typed. 0 is waiting for a release.
    by: u64,
}

const CHORD: u64 = 1 << 63;

/// The bit of a button of the deck; its number, layout * SLOTS + slot, is less
/// than 36.
fn holder(layout: u8, slot: u8) -> u64 {
    1 << (usize::from(layout) * SLOTS + usize::from(slot))
}

/// The OS side, with what is currently held down on it.
struct Device {
    backend: Box<dyn InputBackend>,
    buttons: [Hold; BUTTONS.len()],
    /// In press order.
    keys: Vec<Pressed>,
    /// What the pen last did, while it is there. Leaving cannot fail, so it is
    /// never pending.
    pen: Option<PenSample>,
    /// Where each finger that is touching is, by its id. Cancelling cannot fail
    /// either.
    touches: [Option<(u16, u16)>; MAX_TOUCHES],
    /// What the OS has taken since the latest event came in.
    said: Said,
}

impl Device {
    /// Returns whether the button is down.
    fn press_button(&mut self, button: MouseButton) -> bool {
        let hold = &mut self.buttons[button as usize];
        match *hold {
            Hold::Down => {}
            // Already down on the OS; wanted again, so no longer to be released.
            Hold::ReleasePending => *hold = Hold::Down,
            Hold::Up => {
                if self.backend.button(button, true).is_ok() {
                    *hold = Hold::Down;
                }
            }
        }
        *hold == Hold::Down
    }

    fn release_button(&mut self, button: MouseButton) {
        if self.buttons[button as usize] == Hold::Up {
            return;
        }
        self.buttons[button as usize] = match self.backend.button(button, false) {
            Ok(()) => Hold::Up,
            Err(_) => Hold::ReleasePending,
        };
    }

    fn press_key(&mut self, key: Key, by: u64) -> bool {
        if let Some(held) = self.keys.iter_mut().find(|held| held.key == key) {
            held.by |= by;
            return true;
        }
        let pressed = self.backend.key(key, true).is_ok();
        if pressed {
            self.keys.push(Pressed { key, by });
        }
        pressed
    }

    /// Presses a combination for `by`, stopping at a key the OS refuses.
    fn press_combination(&mut self, modifiers: &[Modifier], key: Key, by: u64) -> bool {
        let os = TargetOs::current();
        modifiers.iter().all(|m| self.press_key(m.key(os), by)) && self.press_key(key, by)
    }

    /// Presses a combination and lets go of it again. Returns whether all of
    /// it was pressed.
    fn chord(&mut self, modifiers: &[Modifier], key: Key) -> bool {
        // A key stuck by an earlier failure would change this combination.
        if self.has_stuck_key() {
            return false;
        }
        let pressed = self.press_combination(modifiers, key, CHORD);
        self.let_go(CHORD);
        pressed
    }

    /// Keeps a combination down for `by`, or none of it.
    fn hold(&mut self, modifiers: &[Modifier], key: Key, by: u64) {
        if !self.press_combination(modifiers, key, by) {
            self.let_go(by);
        }
    }

    /// Releases, latest first, the keys that nobody wants down once `by` does
    /// not; with 0, only those whose release failed.
    fn let_go(&mut self, by: u64) {
        for i in (0..self.keys.len()).rev() {
            let held = &mut self.keys[i];
            held.by &= !by;
            if held.by == 0 && self.backend.key(held.key, false).is_ok() {
                self.keys.remove(i);
            }
        }
    }

    fn release_keys(&mut self) {
        for held in &mut self.keys {
            held.by = 0;
        }
        self.let_go(0);
    }

    fn has_stuck_key(&self) -> bool {
        self.keys.iter().any(|held| held.by == 0)
    }

    /// One step of zooming. Returns false if no more are worth trying.
    fn zoom_step(&mut self, delta: i32) -> bool {
        // A key stuck by an earlier failure would turn this into something else.
        if self.has_stuck_key() {
            return false;
        }
        let primary = Modifier::Primary.key(TargetOs::current());
        // `zoom` lets go of the modifier, which a button may be holding.
        if self.keys.iter().any(|held| held.key == primary) {
            return self.backend.scroll(0, delta).is_ok();
        }
        let result = self.backend.zoom(delta);
        if result == Err(InputError::Partial) {
            // Released, and retried if that fails, like any key.
            self.keys.push(Pressed {
                key: primary,
                by: 0,
            });
            self.let_go(0);
        }
        result.is_ok()
    }

    fn pen(&mut self, sample: PenSample) {
        if sample.phase == PenPhase::Leave {
            self.pen_leave();
        } else {
            self.pen = self.backend.pen(sample).is_ok().then_some(sample);
            self.said.pen |= self.pen.is_some();
        }
    }

    fn pen_leave(&mut self) {
        if self.pen.take().is_some() {
            self.backend.pen_leave();
        }
    }

    /// What one finger did. A finger that is not touching starts with `Down`.
    fn touch(&mut self, sample: TouchSample) {
        let Some(&at) = self.touches.get(usize::from(sample.id)) else {
            return;
        };
        let phase = match (at, sample.phase) {
            (None, TouchPhase::Down) => TouchPhase::Down,
            (None, _) => return,
            // Its lift was lost, or it would not touch down again.
            (Some(_), TouchPhase::Down) => TouchPhase::Move,
            (Some(_), phase) => phase,
        };
        self.tell_touches(Some(Contact {
            id: sample.id,
            x: sample.x,
            y: sample.y,
            phase,
        }));
    }

    /// Every finger in one call, as the OS wants them: the one that did
    /// something, if any, and the others where they are.
    fn tell_touches(&mut self, changed: Option<Contact>) {
        let resting = |id, (x, y)| Contact {
            id,
            x,
            y,
            phase: TouchPhase::Move,
        };
        let mut contacts = [resting(0, (0, 0)); MAX_TOUCHES];
        let mut count = 0;
        for (id, at) in (0..).zip(self.touches) {
            let changed = changed.filter(|contact| contact.id == id);
            if let Some(contact) = changed.or_else(|| at.map(|at| resting(id, at))) {
                contacts[count] = contact;
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let first = !self.touching() && changed.is_some_and(|c| c.phase == TouchPhase::Down);
        if self.backend.touch(&contacts[..count]).is_err() {
            // The backend has let go of them all.
            self.touches = [None; MAX_TOUCHES];
            return;
        }
        self.said.touch = true;
        self.said.first_touch |= first;
        if let Some(contact) = changed {
            let gone = matches!(contact.phase, TouchPhase::Up | TouchPhase::Cancel);
            self.touches[usize::from(contact.id)] = (!gone).then_some((contact.x, contact.y));
        }
    }

    fn touching(&self) -> bool {
        self.touches.iter().any(Option::is_some)
    }

    fn touch_cancel(&mut self) {
        if self.touching() {
            self.backend.touch_cancel();
            self.touches = [None; MAX_TOUCHES];
        }
    }

    fn has_pending(&self) -> bool {
        self.has_stuck_key() || self.buttons.contains(&Hold::ReleasePending)
    }
}

const BUTTONS: [MouseButton; 5] = [
    MouseButton::Left,
    MouseButton::Right,
    MouseButton::Middle,
    MouseButton::Back,
    MouseButton::Forward,
];

#[derive(Clone, Copy)]
struct Speed {
    /// First and latest packet of this motion.
    since: Instant,
    at: Instant,
    /// Moving averages per packet, in finger px and ms.
    distance: f64,
    interval: f64,
}

/// Averaged finger speed over the packets of one motion.
#[derive(Default)]
struct SpeedMeter(Option<Speed>);

impl SpeedMeter {
    /// Takes in a packet of `distance` finger px and returns the speed in px/ms.
    fn measure(&mut self, distance: f64, now: Instant, t: &Tuning) -> f64 {
        let millis = |d: Duration| d.as_secs_f64() * 1000.0;
        let previous = self
            .0
            .filter(|p| now.saturating_duration_since(p.at) <= t.speed_reset);
        let next = match previous {
            Some(p) => {
                let interval = millis(now.saturating_duration_since(p.at));
                Speed {
                    at: now,
                    distance: p.distance + t.smoothing * (distance - p.distance),
                    interval: p.interval + t.smoothing * (interval - p.interval),
                    ..p
                }
            }
            None => Speed {
                since: now,
                at: now,
                distance,
                interval: millis(t.dt_first),
            },
        };
        self.0 = Some(next);
        // Packets right behind the first are a burst, not a faster finger.
        let floor = if now.saturating_duration_since(next.since) < t.dt_first {
            t.dt_first
        } else {
            t.dt_min
        };
        next.distance / next.interval.clamp(millis(floor), millis(t.dt_max))
    }
}

#[derive(Default)]
struct Motion {
    pointer: SpeedMeter,
    scroll: SpeedMeter,
    move_rest: [f64; 2],
    scroll_rest: [f64; 2],
    /// Wheel units of zoom still to send, and when a pinch was last heard.
    zoom_rest: f64,
    zoomed_at: Option<Instant>,
}

/// What the phone's pen is doing, as it last said, whatever became of that.
#[derive(Clone, Copy, Default, PartialEq)]
enum Tip {
    #[default]
    Up,
    Down,
    /// Down through a change of screen: it is not heard until it has been up,
    /// or it would press on the new screen by itself.
    HeldOver,
}

/// Turns client events into OS input. Only the current session is obeyed.
pub struct InputEngine {
    device: Device,
    tuning: Tuning,
    pointer_speed: f64,
    acceleration: f64,
    scroll_speed: f64,
    natural_scroll: bool,
    shortcuts: Vec<Shortcut>,
    gestures: Gestures,
    deck: Deck,
    mode: Mode,
    /// The text the latest event asked to have pasted.
    paste: Option<Arc<str>>,
    /// The app the latest event asked to have opened.
    open: Option<Arc<App>>,
    /// The layout the latest event asked to switch to.
    switch_layout: Option<u8>,
    /// As the backend was last told.
    aim: Option<Aim>,
    tip: Tip,
    motion: Motion,
    session: Option<u64>,
    last_session: u64,
}

impl InputEngine {
    pub fn new(backend: Box<dyn InputBackend>, settings: &Settings) -> Self {
        let mut engine = Self {
            device: Device {
                backend,
                buttons: [Hold::Up; BUTTONS.len()],
                keys: Vec::with_capacity(8),
                pen: None,
                touches: [None; MAX_TOUCHES],
                said: Said::default(),
            },
            tuning: Tuning::default(),
            pointer_speed: 1.0,
            acceleration: 0.0,
            scroll_speed: 1.0,
            natural_scroll: true,
            shortcuts: Vec::new(),
            gestures: Gestures::default(),
            deck: Deck::default(),
            mode: Mode::default(),
            paste: None,
            open: None,
            switch_layout: None,
            aim: None,
            tip: Tip::Up,
            motion: Motion::default(),
            session: None,
            last_session: 0,
        };
        engine.apply_settings(settings);
        engine
    }

    /// Chooses the screen of the pen and the fingers; without one they are
    /// dropped. A change takes away those that are there, none of them as a
    /// lift: a finger or a pen lifted is a click or a drop, and the old place
    /// may no longer be where it was.
    pub fn aim(&mut self, aim: Option<Aim>) {
        if self.aim != aim {
            self.device.touch_cancel();
            // The backend takes the pen away itself when told of the change.
            self.device.pen = None;
            if self.tip == Tip::Down {
                self.tip = Tip::HeldOver;
            }
            self.aim = aim;
            self.device.backend.aim(aim);
        }
    }

    pub fn apply_settings(&mut self, settings: &Settings) {
        let settings = settings.clone().sanitized();
        self.pointer_speed = settings.pointer_speed.into();
        self.acceleration = settings.acceleration.into();
        self.scroll_speed = settings.scroll_speed.into();
        self.natural_scroll = settings.natural_scroll;
        self.shortcuts = settings.shortcuts;
        self.gestures = settings.gestures;
        let new_deck = self.deck != settings.deck;
        self.deck = settings.deck;
        if self.mode != settings.mode {
            self.mode = settings.mode;
            // The new mode may have no way to let go of what the old one held.
            self.release_all();
        } else if new_deck {
            // A button being held may now stand for other keys, or be gone.
            self.device.release_keys();
        }
    }

    /// Releases everything and makes any earlier session stale.
    pub fn begin_session(&mut self) -> u64 {
        self.release_all();
        self.motion = Motion::default();
        // A new connection's page knows of no stroke from before.
        self.tip = Tip::Up;
        self.last_session += 1;
        self.session = Some(self.last_session);
        self.last_session
    }

    /// Returns false while a release is still outstanding; call
    /// `retry_pending` until it succeeds.
    pub fn end_session(&mut self, session: u64) -> bool {
        if self.session == Some(session) {
            self.release_all();
            self.session = None;
        }
        !self.device.has_pending()
    }

    /// True while a release that failed still waits for `retry_pending`.
    pub fn release_pending(&self) -> bool {
        self.device.has_pending()
    }

    /// Retries releases that failed, leaving what the user holds alone.
    /// Returns true when none is outstanding.
    pub fn retry_pending(&mut self) -> bool {
        if !self.device.has_pending() {
            return true;
        }
        for button in BUTTONS {
            if self.device.buttons[button as usize] == Hold::ReleasePending {
                self.device.release_button(button);
            }
        }
        self.device.let_go(0);
        !self.device.has_pending()
    }

    /// Returns the navigation the event made the OS perform, if any.
    pub fn handle(
        &mut self,
        session: u64,
        event: &ClientEvent,
        now: Instant,
    ) -> Option<Navigation> {
        self.device.said = Said::default();
        self.paste = None;
        self.open = None;
        self.switch_layout = None;
        self.retry_pending();
        if self.session != Some(session) {
            return None;
        }
        // Kept up even for what is dropped below, as it may be all that is
        // said of a lift.
        if let ClientEvent::Pen(sample) = event {
            self.tip = match (sample.phase, self.tip) {
                (PenPhase::Contact, Tip::Up) => Tip::Down,
                (PenPhase::Contact, held) => held,
                _ => Tip::Up,
            };
        }
        // What this mode has no use for was sent before the phone heard of the
        // mode, and is dropped. Not all that was sent before is caught so: a pen
        // tablet and a second monitor both take a pen, and whatever arrives
        // after a pause that has ended is taken. The phone follows those with a
        // Leave, Cancels and Ups once it hears of the change, lifting what they
        // press.
        // Without a screen there is nowhere for a pen or a finger to be.
        let wanted = match event {
            ClientEvent::Pen(_) => {
                matches!(self.mode, Mode::Pen | Mode::Monitor)
                    && self.aim.is_some()
                    && self.tip != Tip::HeldOver
            }
            ClientEvent::Touch(_) => self.mode == Mode::Monitor && self.aim.is_some(),
            ClientEvent::DeckButton { .. }
            | ClientEvent::Dial { .. }
            | ClientEvent::DialCenter { .. } => self.mode == Mode::Deck,
            ClientEvent::Shortcut { .. } | ClientEvent::Pong { .. } => true,
            _ => self.mode == Mode::Touchpad,
        };
        if !wanted {
            return None;
        }
        match *event {
            ClientEvent::Pen(sample) => self.device.pen(sample),
            ClientEvent::Move { dx, dy } => self.move_by(dx, dy, now),
            ClientEvent::Scroll { dx, dy } => self.scroll_by(dx, dy, now),
            ClientEvent::Button { button, state } => match state {
                ButtonState::Down => {
                    self.device.press_button(button);
                }
                ButtonState::Up => self.device.release_button(button),
                ButtonState::Click => return self.click(button),
            },
            ClientEvent::Shortcut { id } => self.shortcut(id),
            ClientEvent::Pinch { value } => self.zoom_by(value, now),
            ClientEvent::Gesture { gesture } => self.gesture(gesture),
            ClientEvent::Pong { .. } => {}
            ClientEvent::Touch(sample) => self.device.touch(sample),
            ClientEvent::DeckButton { layout, slot, down } => self.deck_button(layout, slot, down),
            ClientEvent::Dial {
                layout,
                role,
                steps,
            } => self.turn_dial(layout, role, steps),
            ClientEvent::DialCenter { layout } => self.dial_center(layout),
        }
        None
    }

    /// The backend's, for the thread that pastes.
    pub fn clipboard(&self) -> Box<dyn Clipboard> {
        self.device.backend.clipboard()
    }

    /// The text the latest event given to `handle` asked to have pasted. The
    /// caller puts it in the clipboard, which may be kept waiting, and then
    /// calls `paste`.
    pub fn take_paste(&mut self) -> Option<Arc<str>> {
        self.paste.take()
    }

    /// The app the latest event given to `handle` asked to have opened. The
    /// caller has it opened, which may take long.
    pub fn take_open(&mut self) -> Option<Arc<App>> {
        self.open.take()
    }

    /// The layout the latest event given to `handle` switched to.
    pub fn take_switch_layout(&mut self) -> Option<u8> {
        self.switch_layout.take()
    }

    /// Presses the paste keys once, if `session` is still the current one and
    /// still a left-hand device. Returns whether it did.
    pub fn paste(&mut self, session: u64) -> bool {
        self.retry_pending();
        self.session == Some(session)
            && self.mode == Mode::Deck
            && self.device.chord(&[Modifier::Primary], Key::KeyV)
    }

    /// What the latest event given to `handle` made the OS hear of. A frame
    /// that was dropped says nothing, so what rests must still be refreshed.
    pub fn said(&self) -> Said {
        self.device.said
    }

    /// Whether a pen or a finger is there, which the OS wants to keep hearing
    /// about.
    pub fn pointer_active(&self) -> bool {
        self.device.pen.is_some() || self.device.touching()
    }

    /// Says again where a pen or fingers that may be resting are: those asked
    /// for, as one that is moving must not keep the others from being said.
    pub fn refresh_pointers(&mut self, session: u64, pen: bool, touch: bool) {
        if self.session != Some(session) {
            return;
        }
        if let Some(sample) = self.device.pen.filter(|_| pen) {
            self.device.pen(sample);
        }
        if touch {
            self.device.tell_touches(None);
        }
    }

    fn click(&mut self, button: MouseButton) -> Option<Navigation> {
        if self.device.buttons[button as usize] != Hold::Up {
            return None;
        }
        let pressed = self.device.press_button(button);
        self.device.release_button(button);
        match button {
            MouseButton::Back if pressed => Some(Navigation::Back),
            MouseButton::Forward if pressed => Some(Navigation::Forward),
            _ => None,
        }
    }

    /// Returns true when everything has been released.
    pub fn release_all(&mut self) -> bool {
        self.device.touch_cancel();
        self.device.pen_leave();
        for button in BUTTONS {
            self.device.release_button(button);
        }
        self.device.release_keys();
        !self.device.has_pending()
    }

    fn move_by(&mut self, dx: i16, dy: i16, now: Instant) {
        let x = f64::from(dx) / WIRE_SCALE;
        let y = f64::from(dy) / WIRE_SCALE;
        let gain = self.gain(x.hypot(y), now);
        let (x, y) = whole(&mut self.motion.move_rest, x * gain, y * gain);
        if (x, y) != (0, 0) {
            // A lost movement is not worth retrying.
            let _ = self.device.backend.move_rel(x, y);
        }
    }

    fn gain(&mut self, distance: f64, now: Instant) -> f64 {
        let t = &self.tuning;
        let speed = self.motion.pointer.measure(distance, now, t);
        self.pointer_speed * t.base_gain * t.accel(speed, self.acceleration)
    }

    fn scroll_by(&mut self, dx: i16, dy: i16, now: Instant) {
        let x = f64::from(dx) / WIRE_SCALE;
        let y = f64::from(dy) / WIRE_SCALE;
        let t = &self.tuning;
        let speed = self.motion.scroll.measure(x.hypot(y), now, t);
        // Natural: the content follows the finger. +y is wheel up, +x is right.
        let direction = if self.natural_scroll { 1.0 } else { -1.0 };
        let gain = direction * self.scroll_speed * t.scroll_units_per_px * t.scroll_accel(speed);
        let (x, y) = whole(&mut self.motion.scroll_rest, -x * gain, y * gain);
        if (x, y) != (0, 0) {
            let _ = self.device.backend.scroll(x, y);
        }
    }

    fn shortcut(&mut self, id: u16) {
        if let Some(shortcut) = self.shortcuts.iter().find(|s| s.id == id) {
            self.device.chord(&shortcut.modifiers, shortcut.key);
        }
    }

    fn gesture(&mut self, gesture: Gesture) {
        match self.gestures.get(gesture) {
            Action::Nothing => {}
            Action::MiddleClick => {
                self.click(MouseButton::Middle);
            }
            Action::Shortcut { modifiers, key, .. } => {
                self.device.chord(modifiers, *key);
            }
        }
    }

    fn switch_layout(&mut self, target: LayoutTarget, layout: u8) {
        if !target.valid_from(usize::from(layout)) {
            return;
        }
        let next = target.resolve(layout);
        if next != self.deck.selected && usize::from(next) < LAYOUTS {
            self.deck.selected = next;
            // Every key held on the old layout must be let go immediately.
            self.device.release_keys();
            self.switch_layout = Some(next);
        }
    }

    fn deck_button(&mut self, layout: u8, slot: u8, down: bool) {
        let by = holder(layout, slot);
        if !down {
            self.device.let_go(by);
            return;
        }
        // Sent before the phone heard of another choice.
        if layout != self.deck.selected {
            return;
        }
        let button = self
            .deck
            .layouts
            .get(usize::from(layout))
            .and_then(|layout| layout.visible_button(usize::from(slot)));
        match button.map(|button| &button.press) {
            Some(Press::App { app }) => self.open = Some(app.clone()),
            Some(Press::Text { text }) => self.paste = Some(text.clone()),
            Some(Press::SwitchLayout { layout: target }) => self.switch_layout(*target, layout),
            Some(Press::Keys {
                modifiers,
                key,
                hold: true,
            }) => self.device.hold(modifiers, *key, by),
            Some(Press::Keys { modifiers, key, .. }) => {
                self.device.chord(modifiers, *key);
            }
            None => {}
        }
    }

    fn dial_center(&mut self, layout: u8) {
        if layout != self.deck.selected {
            return;
        }
        let target = self
            .deck
            .layouts
            .get(usize::from(layout))
            .and_then(|layout| layout.dial_center);
        if let Some(target) = target {
            self.switch_layout(target, layout);
        }
    }

    fn turn_dial(&mut self, layout: u8, role: u8, steps: i16) {
        if layout != self.deck.selected {
            return;
        }
        let role = self
            .deck
            .layouts
            .get(usize::from(layout))
            .and_then(|layout| layout.dial.get(usize::from(role)));
        let Some(role) = role else {
            return;
        };
        let count = steps.unsigned_abs();
        let scrolled = i32::from(steps) * self.tuning.dial_scroll_step;
        match &role.turn {
            // To the right goes down the page: -y.
            Turn::Scroll => {
                let _ = self.device.backend.scroll(0, -scrolled);
            }
            Turn::ScrollSideways => {
                let _ = self.device.backend.scroll(scrolled, 0);
            }
            Turn::Zoom => {
                let delta = i32::from(steps.signum()) * self.tuning.zoom_step;
                for _ in 0..count {
                    if !self.device.zoom_step(delta) {
                        break;
                    }
                }
            }
            Turn::Keys { right, left } => {
                let combo = if steps > 0 { right } else { left };
                for _ in 0..count {
                    self.device.chord(&combo.modifiers, combo.key);
                }
            }
        }
    }

    fn zoom_by(&mut self, value: i16, now: Instant) {
        let t = &self.tuning;
        let motion = &mut self.motion;
        let paused = motion
            .zoomed_at
            .is_none_or(|at| now.saturating_duration_since(at) > t.zoom_reset);
        if paused {
            motion.zoom_rest = 0.0;
        }
        motion.zoomed_at = Some(now);
        let doublings = f64::from(value) / PINCH_SCALE / std::f64::consts::LN_2;
        motion.zoom_rest += doublings * t.zoom_units_per_doubling;
        let steps = (motion.zoom_rest / f64::from(t.zoom_step)).trunc() as i32;
        motion.zoom_rest -= f64::from(steps * t.zoom_step);

        let delta = steps.signum() * t.zoom_step;
        for _ in 0..steps.unsigned_abs() {
            if !self.device.zoom_step(delta) {
                break;
            }
        }
    }
}

impl Drop for InputEngine {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// Adds to the carried fraction and takes out the whole part.
fn whole(rest: &mut [f64; 2], x: f64, y: f64) -> (i32, i32) {
    rest[0] += x;
    rest[1] += y;
    let out = [rest[0].trunc(), rest[1].trunc()];
    rest[0] -= out[0];
    rest[1] -= out[1];
    (out[0] as i32, out[1] as i32)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::apps::App;
    use crate::config::{
        Action, Deck, DeckButton, Gestures, Join, KeyCombo, Press, Role, Shortcut, Turn,
    };
    use crate::display::Area;
    use crate::input::{
        Contact, InputError, Key, Modifier, MouseButton, PenPhase, PenSample, TargetOs, TouchPhase,
        TouchSample, MAX_TOUCHES,
    };
    use crate::protocol::{ButtonState, Gesture};
    use crate::testing::MAIN;

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call {
        Move(i32, i32),
        Button(MouseButton, bool),
        Scroll(i32, i32),
        Key(Key, bool),
        Zoom(i32),
        Aim(Option<Aim>),
        Pen(PenSample),
        PenLeave,
        /// The contacts of one call, then `None`.
        Touch([Option<Contact>; MAX_TOUCHES]),
        TouchCancel,
    }

    #[derive(Default)]
    struct Shared {
        /// Every attempted call, including failed ones.
        calls: Vec<Call>,
        failing: Vec<Call>,
        /// Every touch fails.
        touch_refused: bool,
        /// What every zoom fails with.
        zoom_error: Option<InputError>,
    }

    #[derive(Clone, Default)]
    struct Recorder(Arc<Mutex<Shared>>);

    impl Recorder {
        fn take(&self) -> Vec<Call> {
            std::mem::take(&mut self.0.lock().unwrap().calls)
        }

        fn fail(&self, calls: &[Call]) {
            self.0.lock().unwrap().failing = calls.to_vec();
        }

        fn record(&self, call: Call) -> Result<(), InputError> {
            let mut shared = self.0.lock().unwrap();
            shared.calls.push(call);
            if shared.failing.contains(&call) {
                Err(InputError::Rejected)
            } else {
                Ok(())
            }
        }
    }

    impl InputBackend for Recorder {
        fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
            self.record(Call::Move(dx, dy))
        }
        fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError> {
            self.record(Call::Button(b, down))
        }
        fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
            self.record(Call::Scroll(dx, dy))
        }
        fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
            self.record(Call::Key(k, down))
        }
        fn zoom(&mut self, delta: i32) -> Result<(), InputError> {
            let mut shared = self.0.lock().unwrap();
            shared.calls.push(Call::Zoom(delta));
            shared.zoom_error.map_or(Ok(()), Err)
        }
        fn aim(&mut self, aim: Option<Aim>) {
            let _ = self.record(Call::Aim(aim));
        }
        fn pen(&mut self, sample: PenSample) -> Result<(), InputError> {
            self.record(Call::Pen(sample))
        }
        fn pen_leave(&mut self) {
            let _ = self.record(Call::PenLeave);
        }
        fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError> {
            let mut shared = self.0.lock().unwrap();
            let mut all = [None; MAX_TOUCHES];
            for (slot, &contact) in all.iter_mut().zip(contacts) {
                *slot = Some(contact);
            }
            shared.calls.push(Call::Touch(all));
            if shared.touch_refused {
                Err(InputError::Rejected)
            } else {
                Ok(())
            }
        }
        fn touch_cancel(&mut self) {
            let _ = self.record(Call::TouchCancel);
        }
    }

    struct Rig {
        engine: InputEngine,
        rec: Recorder,
        session: u64,
        start: Instant,
    }

    impl Rig {
        fn new(settings: Settings) -> Self {
            let rec = Recorder::default();
            let mut engine = InputEngine::new(Box::new(rec.clone()), &settings);
            let session = engine.begin_session();
            engine.aim(Some(MAIN));
            rec.take();
            Self {
                engine,
                rec,
                session,
                start: Instant::now(),
            }
        }

        fn at(&mut self, ms: u64, event: ClientEvent) {
            let now = self.start + Duration::from_millis(ms);
            self.engine.handle(self.session, &event, now);
        }

        fn at_us(&mut self, us: u64, event: ClientEvent) {
            let now = self.start + Duration::from_micros(us);
            self.engine.handle(self.session, &event, now);
        }

        fn send(&mut self, event: ClientEvent) {
            self.at(0, event);
        }

        fn button(&mut self, button: MouseButton, state: ButtonState) {
            self.send(ClientEvent::Button { button, state });
        }

        /// Wheel units sent since the last call, summed per axis.
        fn wheel(&self) -> (i32, i32) {
            self.rec.take().into_iter().fold((0, 0), |sum, c| match c {
                Call::Scroll(x, y) => (sum.0 + x, sum.1 + y),
                _ => sum,
            })
        }

        fn moves(&self) -> Vec<(i32, i32)> {
            self.rec
                .take()
                .into_iter()
                .filter_map(|c| match c {
                    Call::Move(x, y) => Some((x, y)),
                    _ => None,
                })
                .collect()
        }
    }

    fn scroll_y(dy: i16) -> ClientEvent {
        ClientEvent::Scroll { dx: 0, dy }
    }

    fn settings(acceleration: f32) -> Settings {
        Settings {
            acceleration,
            shortcuts: vec![
                Shortcut {
                    id: 7,
                    label: "t".into(),
                    modifiers: vec![Modifier::Ctrl, Modifier::Shift],
                    key: Key::KeyT,
                    image: None,
                },
                Shortcut {
                    id: 8,
                    label: "c".into(),
                    modifiers: vec![Modifier::Primary, Modifier::Primary],
                    key: Key::KeyC,
                    image: None,
                },
            ],
            ..Settings::default()
        }
    }

    fn move_x(dx: i16) -> ClientEvent {
        ClientEvent::Move { dx, dy: 0 }
    }

    fn total_x(moves: &[(i32, i32)]) -> i32 {
        moves.iter().map(|m| m.0).sum()
    }

    const CTRL_DOWN: Call = Call::Key(Key::ControlLeft, true);
    const CTRL_UP: Call = Call::Key(Key::ControlLeft, false);
    const SHIFT_DOWN: Call = Call::Key(Key::ShiftLeft, true);
    const SHIFT_UP: Call = Call::Key(Key::ShiftLeft, false);
    const T_DOWN: Call = Call::Key(Key::KeyT, true);
    const T_UP: Call = Call::Key(Key::KeyT, false);
    const LEFT_DOWN: Call = Call::Button(MouseButton::Left, true);
    const LEFT_UP: Call = Call::Button(MouseButton::Left, false);
    const RIGHT_DOWN: Call = Call::Button(MouseButton::Right, true);
    const RIGHT_UP: Call = Call::Button(MouseButton::Right, false);

    #[test]
    fn subpixel_accumulates() {
        let mut rig = Rig::new(settings(0.0));
        for i in 0..32 {
            rig.at(i * 16, move_x(1));
        }
        let moves = rig.moves();
        // 32/16 finger px at gain 1.5
        assert_eq!(total_x(&moves), 3);
        assert!(moves.iter().all(|&m| m != (0, 0)));
    }

    #[test]
    fn slow_negative_motion_is_symmetric() {
        let run = |dx: i16| {
            let mut rig = Rig::new(settings(1.0));
            for i in 0..100 {
                rig.at(i * 16, ClientEvent::Move { dx, dy: dx });
            }
            rig.moves()
        };
        let forward = run(3);
        let back = run(-3);
        assert!(!forward.is_empty());
        let mirrored: Vec<_> = back.iter().map(|&(x, y)| (-x, -y)).collect();
        assert_eq!(forward, mirrored);
    }

    #[test]
    fn accel_zero_is_linear() {
        for interval in [6, 16, 50] {
            let mut rig = Rig::new(settings(0.0));
            for i in 0..10 {
                rig.at(i * interval, move_x(160));
                rig.at(i * interval, move_x(1600));
            }
            assert_eq!(total_x(&rig.moves()), 10 * (15 + 150));
        }
    }

    #[test]
    fn pointer_speed_scales_movement() {
        let mut rig = Rig::new(Settings {
            pointer_speed: 2.0,
            ..settings(0.0)
        });
        rig.send(ClientEvent::Move { dx: 160, dy: -320 });
        assert_eq!(rig.moves(), [(30, -60)]);
    }

    #[test]
    fn accel_monotonic_and_bounded() {
        let tuning = Tuning::default();
        for acceleration in [0.0, 0.3, 1.0] {
            let mut previous = 0.0;
            for step in 0..2000 {
                let gain = tuning.accel(f64::from(step) * 0.01, acceleration);
                assert!(gain >= previous);
                assert!(gain <= tuning.accel_fast);
                previous = gain;
            }
        }
        assert_eq!(tuning.accel(0.0, 0.0), 1.0);
        assert_eq!(tuning.accel(100.0, 0.0), 1.0);
        assert!((tuning.accel(0.0, 1.0) - 0.6).abs() < 1e-9);
        assert!((tuning.accel(100.0, 1.0) - tuning.accel_fast).abs() < 1e-9);
    }

    #[test]
    fn fast_motion_gets_more_gain_than_slow() {
        let run = |dx: i16| {
            let mut rig = Rig::new(settings(1.0));
            for i in 0..50 {
                rig.at(i * 16, move_x(dx));
            }
            f64::from(total_x(&rig.moves())) / (50.0 * f64::from(dx) / 16.0)
        };
        assert!(run(8) < 1.0, "slow gain {}", run(8));
        assert!(run(640) > 3.0, "fast gain {}", run(640));
    }

    #[test]
    fn burst_does_not_spike() {
        // Packets delivered together count as no closer than 6ms apart.
        let mut steady = Rig::new(settings(1.0));
        for i in 0..40 {
            steady.at(i * 6, move_x(64));
        }
        let settled = steady.moves().last().unwrap().0;

        let mut rig = Rig::new(settings(1.0));
        for i in 0..10 {
            rig.at(i * 16, move_x(64));
        }
        rig.moves();
        for _ in 0..40 {
            rig.at(160, move_x(64));
        }
        let burst = rig.moves();
        assert!(
            burst.iter().all(|m| m.0 <= settled + 1),
            "{settled} {burst:?}"
        );
    }

    #[test]
    fn long_intervals_are_capped() {
        let run = |interval: u64| {
            let mut rig = Rig::new(settings(1.0));
            for i in 0..40 {
                rig.at(i * interval, move_x(640));
            }
            rig.moves();
            for i in 40..50 {
                rig.at(i * interval, move_x(640));
            }
            total_x(&rig.moves())
        };
        assert!((run(90) - run(50)).abs() <= 1, "{} {}", run(90), run(50));
    }

    const FRAME_US: u64 = 16_667;

    #[test]
    fn bunched_packets_travel_like_even_ones() {
        // A 60Hz path, held back and delivered `group` packets at a time.
        let total = |dx: i16, group: u64| {
            let mut rig = Rig::new(settings(0.5));
            for i in 0..120 {
                let delivered = i / group * group + group - 1;
                rig.at_us(delivered * FRAME_US, move_x(dx));
            }
            f64::from(total_x(&rig.moves()))
        };
        for dx in [32, 80, 160, 224, 320, 480] {
            let even = total(dx, 1);
            for group in 2..=4 {
                let off = total(dx, group) / even - 1.0;
                assert!(off.abs() <= 0.12, "dx {dx} group {group}: {off:+.3}");
            }
        }
    }

    #[test]
    fn first_packets_after_a_reset_neither_spike_nor_stall() {
        let lone = {
            let mut rig = Rig::new(settings(1.0));
            rig.send(move_x(320));
            total_x(&rig.moves())
        };
        for (name, spacing) in [("burst", 0), ("even", FRAME_US)] {
            let mut rig = Rig::new(settings(1.0));
            for start in [0, 1_000_000] {
                for i in 0..4 {
                    rig.at_us(start + i * spacing, move_x(320));
                    let moved = total_x(&rig.moves());
                    assert!((moved - lone).abs() <= 2, "{name} {i}: {moved} vs {lone}");
                }
            }
        }
    }

    #[test]
    fn gap_resets_speed() {
        let mut fresh = Rig::new(settings(1.0));
        fresh.send(move_x(160));
        let expected = fresh.moves();

        let mut rig = Rig::new(settings(1.0));
        for i in 0..20 {
            rig.at(i * 8, move_x(1600));
        }
        rig.moves();
        rig.at(500, move_x(160));
        let got = rig.moves();
        // The leftover fraction from before the gap may add one pixel.
        assert!(
            (total_x(&got) - total_x(&expected)).abs() <= 1,
            "{got:?} {expected:?}"
        );
    }

    #[test]
    fn natural_scroll_flips_sign() {
        let run = |natural_scroll: bool| {
            let mut rig = Rig::new(Settings {
                natural_scroll,
                ..settings(0.0)
            });
            // Slow enough for no acceleration.
            rig.send(ClientEvent::Scroll { dx: 8, dy: 16 });
            rig.rec.take()
        };
        // 2.5 wheel units per finger px, whole units only
        assert_eq!(run(true), [Call::Scroll(-1, 2)]);
        assert_eq!(run(false), [Call::Scroll(1, -2)]);
    }

    #[test]
    fn scroll_accumulates_apart_from_movement() {
        let mut rig = Rig::new(Settings {
            scroll_speed: 0.5,
            ..settings(0.0)
        });
        // 12/16 px at 1.25 units per px is just short of one unit.
        for _ in 0..12 {
            rig.send(ClientEvent::Scroll { dx: 0, dy: 1 });
            rig.send(move_x(1));
        }
        assert_eq!(
            rig.rec
                .take()
                .iter()
                .filter(|c| matches!(c, Call::Scroll(..)))
                .count(),
            0
        );
        rig.send(ClientEvent::Scroll { dx: 0, dy: 1 });
        assert_eq!(rig.rec.take(), [Call::Scroll(0, 1)]);
    }

    #[test]
    fn slow_scroll_is_2_5_units_per_px() {
        // 1px per 60Hz frame is 0.06 px/ms.
        let mut rig = Rig::new(settings(1.0));
        for i in 0..100 {
            rig.at_us(i * FRAME_US, scroll_y(16));
        }
        assert_eq!(rig.wheel(), (0, 250));
    }

    #[test]
    fn scroll_accel_monotonic_and_bounded() {
        let tuning = Tuning::default();
        let mut previous = 1.0;
        for step in 0..1000 {
            let gain = tuning.scroll_accel(f64::from(step) * 0.01);
            assert!(gain >= previous);
            assert!(gain <= 2.2);
            previous = gain;
        }
        assert_eq!(tuning.scroll_accel(0.0), 1.0);
        assert_eq!(tuning.scroll_accel(0.1), 1.0);
        assert!(tuning.scroll_accel(0.2) > 1.0);
        assert!(tuning.scroll_accel(1.9) < 2.2);
        assert_eq!(tuning.scroll_accel(2.0), 2.2);
    }

    #[test]
    fn fast_swipe_scrolls_about_twice_the_old_flat_gain() {
        // 300px in 300ms at 60Hz.
        let mut rig = Rig::new(settings(0.0));
        for i in 0..18 {
            rig.at_us(i * FRAME_US, scroll_y(if i % 3 == 0 { 266 } else { 267 }));
        }
        let ratio = f64::from(rig.wheel().1) / (300.0 * 2.0);
        assert!((1.8..=2.4).contains(&ratio), "{ratio}");
    }

    #[test]
    fn bunched_scroll_packets_travel_like_even_ones() {
        let total = |dy: i16, group: u64| {
            let mut rig = Rig::new(settings(0.5));
            for i in 0..120 {
                let delivered = i / group * group + group - 1;
                rig.at_us(delivered * FRAME_US, scroll_y(dy));
            }
            f64::from(rig.wheel().1)
        };
        for dy in [32, 80, 160, 224, 320, 480] {
            let even = total(dy, 1);
            for group in 2..=4 {
                let off = total(dy, group) / even - 1.0;
                assert!(off.abs() <= 0.12, "dy {dy} group {group}: {off:+.3}");
            }
        }
    }

    #[test]
    fn pointer_acceleration_does_not_affect_scroll() {
        let run = |acceleration: f32| {
            let mut rig = Rig::new(settings(acceleration));
            for i in 0..30 {
                rig.at(i * 16, scroll_y(320));
            }
            rig.wheel()
        };
        assert_eq!(run(0.0), run(1.0));
    }

    #[test]
    fn scroll_speed_multiplies_the_accelerated_gain() {
        let run = |scroll_speed: f32| {
            let mut rig = Rig::new(Settings {
                scroll_speed,
                ..settings(0.0)
            });
            for i in 0..30 {
                rig.at(i * 16, scroll_y(320));
            }
            rig.wheel().1
        };
        assert!((run(2.0) - 2 * run(1.0)).abs() <= 1);
    }

    #[test]
    fn both_scroll_axes_use_the_vector_speed() {
        let y = |dx: i16| {
            let mut rig = Rig::new(settings(0.0));
            for i in 0..30 {
                rig.at(i * 16, ClientEvent::Scroll { dx, dy: 16 });
            }
            rig.wheel().1
        };
        // A slow y component is accelerated by a fast x one.
        assert_eq!(y(0), 75);
        assert!(y(320) > 100, "{}", y(320));
    }

    #[test]
    fn scroll_speed_is_measured_apart_from_the_pointer() {
        // A fast pointer does not speed up the scroll right after it.
        let mut rig = Rig::new(settings(1.0));
        for i in 0..20 {
            rig.at(i * 8, move_x(1600));
        }
        rig.rec.take();
        for i in 0..40 {
            rig.at(160 + i * 16, scroll_y(16));
        }
        assert_eq!(rig.wheel(), (0, 100));

        // Nor does a fast scroll change the pointer.
        let moves = |scrolling: bool| {
            let mut rig = Rig::new(settings(1.0));
            for i in 0..20 {
                if scrolling {
                    rig.at(i * 16, scroll_y(1600));
                }
                rig.at(i * 16, move_x(32));
            }
            rig.moves()
        };
        assert_eq!(moves(true), moves(false));
    }

    #[test]
    fn gap_resets_scroll_speed() {
        let mut rig = Rig::new(settings(0.0));
        for i in 0..20 {
            rig.at(i * 8, scroll_y(1600));
        }
        rig.wheel();
        for i in 0..40 {
            rig.at(500 + i * 16, scroll_y(16));
        }
        assert!((rig.wheel().1 - 100).abs() <= 1);
    }

    #[test]
    fn applied_settings_take_effect() {
        let mut rig = Rig::new(settings(0.0));
        rig.engine.apply_settings(&Settings {
            pointer_speed: 3.0,
            shortcuts: Vec::new(),
            ..settings(0.0)
        });
        rig.send(move_x(160));
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(rig.rec.take(), [Call::Move(45, 0)]);
    }

    #[test]
    fn duplicate_down_sent_once() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.button(MouseButton::Left, ButtonState::Up);
        rig.button(MouseButton::Left, ButtonState::Up);
        rig.button(MouseButton::Right, ButtonState::Up);
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_UP]);
    }

    #[test]
    fn back_and_forward_ignore_the_scroll_direction() {
        for natural_scroll in [true, false] {
            let mut rig = Rig::new(Settings {
                natural_scroll,
                ..settings(0.0)
            });
            rig.button(MouseButton::Back, ButtonState::Click);
            rig.button(MouseButton::Forward, ButtonState::Click);
            assert_eq!(
                rig.rec.take(),
                [
                    Call::Button(MouseButton::Back, true),
                    Call::Button(MouseButton::Back, false),
                    Call::Button(MouseButton::Forward, true),
                    Call::Button(MouseButton::Forward, false),
                ]
            );
        }
    }

    fn click(rig: &mut Rig, button: MouseButton, state: ButtonState) -> Option<Navigation> {
        let event = ClientEvent::Button { button, state };
        rig.engine.handle(rig.session, &event, rig.start)
    }

    #[test]
    fn only_an_injected_side_button_click_is_a_navigation() {
        use ButtonState::{Click, Down, Up};
        let mut rig = Rig::new(settings(0.0));
        assert_eq!(
            click(&mut rig, MouseButton::Back, Click),
            Some(Navigation::Back)
        );
        assert_eq!(
            click(&mut rig, MouseButton::Forward, Click),
            Some(Navigation::Forward)
        );
        for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
            assert_eq!(click(&mut rig, button, Click), None);
        }
        assert_eq!(click(&mut rig, MouseButton::Back, Down), None);
        // Ignored while held, so nothing was injected.
        assert_eq!(click(&mut rig, MouseButton::Back, Click), None);
        assert_eq!(click(&mut rig, MouseButton::Back, Up), None);
        assert_eq!(
            rig.engine.handle(rig.session, &move_x(160), rig.start),
            None
        );

        rig.rec.fail(&[Call::Button(MouseButton::Back, true)]);
        assert_eq!(click(&mut rig, MouseButton::Back, Click), None);
        rig.rec.fail(&[]);
        let old = rig.session;
        rig.engine.begin_session();
        assert_eq!(rig.session, old);
        assert_eq!(click(&mut rig, MouseButton::Back, Click), None);
    }

    #[test]
    fn held_back_and_forward_are_released_on_disconnect() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Back, ButtonState::Down);
        rig.button(MouseButton::Forward, ButtonState::Down);
        rig.rec.take();
        rig.engine.end_session(rig.session);
        assert_eq!(
            rig.rec.take(),
            [
                Call::Button(MouseButton::Back, false),
                Call::Button(MouseButton::Forward, false),
            ]
        );
    }

    #[test]
    fn click_is_down_up_and_ignored_while_held() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Right, ButtonState::Click);
        assert_eq!(rig.rec.take(), [RIGHT_DOWN, RIGHT_UP]);
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.button(MouseButton::Left, ButtonState::Click);
        assert_eq!(rig.rec.take(), [LEFT_DOWN]);
    }

    #[test]
    fn shortcut_order() {
        let mut rig = Rig::new(settings(0.0));
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(
            rig.rec.take(),
            [CTRL_DOWN, SHIFT_DOWN, T_DOWN, T_UP, SHIFT_UP, CTRL_UP]
        );
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn repeated_modifier_is_pressed_once() {
        let mut rig = Rig::new(settings(0.0));
        rig.send(ClientEvent::Shortcut { id: 8 });
        let primary = Modifier::Primary.key(TargetOs::current());
        assert_eq!(
            rig.rec.take(),
            [
                Call::Key(primary, true),
                Call::Key(Key::KeyC, true),
                Call::Key(Key::KeyC, false),
                Call::Key(primary, false),
            ]
        );
    }

    #[test]
    fn unknown_shortcut_and_pong_do_nothing() {
        let mut rig = Rig::new(settings(0.0));
        rig.send(ClientEvent::Shortcut { id: 999 });
        rig.send(ClientEvent::Pong { timestamp: 1 });
        rig.send(ClientEvent::Move { dx: 0, dy: 0 });
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn failed_shortcut_releases_modifiers() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[T_DOWN]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(
            rig.rec.take(),
            [CTRL_DOWN, SHIFT_DOWN, T_DOWN, SHIFT_UP, CTRL_UP]
        );

        rig.rec.fail(&[SHIFT_DOWN]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(rig.rec.take(), [CTRL_DOWN, SHIFT_DOWN, CTRL_UP]);

        rig.engine.release_all();
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn stuck_modifier_is_retried_before_the_next_shortcut() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[CTRL_UP]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        rig.rec.take();
        rig.rec.fail(&[]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(
            rig.rec.take(),
            [CTRL_UP, CTRL_DOWN, SHIFT_DOWN, T_DOWN, T_UP, SHIFT_UP, CTRL_UP]
        );
    }

    #[test]
    fn release_all_releases_buttons_and_modifiers() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.button(MouseButton::Right, ButtonState::Down);
        rig.rec.fail(&[SHIFT_UP, CTRL_UP]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        rig.rec.take();

        // One failure must not stop the others.
        rig.rec.fail(&[LEFT_UP, SHIFT_UP]);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [LEFT_UP, RIGHT_UP, SHIFT_UP, CTRL_UP]);

        rig.rec.fail(&[]);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [LEFT_UP, SHIFT_UP]);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn failed_up_stays_held_and_failed_down_does_not() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[LEFT_UP]);
        rig.button(MouseButton::Left, ButtonState::Click);
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_UP]);
        rig.rec.fail(&[]);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [LEFT_UP]);

        rig.rec.fail(&[LEFT_DOWN]);
        rig.button(MouseButton::Left, ButtonState::Click);
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_DOWN]);
    }

    #[test]
    fn stale_session_ignored() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        let old = rig.session;
        rig.session = rig.engine.begin_session();
        assert_ne!(old, rig.session);
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_UP]);

        rig.button(MouseButton::Right, ButtonState::Down);
        rig.rec.take();
        rig.engine.handle(old, &move_x(160), rig.start);
        rig.engine.end_session(old);
        assert_eq!(rig.rec.take(), []);

        rig.engine.end_session(rig.session);
        assert_eq!(rig.rec.take(), [RIGHT_UP]);
        rig.send(move_x(160));
        rig.button(MouseButton::Left, ButtonState::Down);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn click_with_a_failed_up_is_retried_before_the_next_event() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[LEFT_UP]);
        rig.button(MouseButton::Left, ButtonState::Click);
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_UP]);
        rig.send(move_x(160));
        assert_eq!(rig.rec.take(), [LEFT_UP, Call::Move(15, 0)]);

        rig.rec.fail(&[]);
        rig.send(move_x(160));
        assert_eq!(rig.rec.take(), [LEFT_UP, Call::Move(15, 0)]);
        rig.button(MouseButton::Left, ButtonState::Click);
        assert_eq!(rig.rec.take(), [LEFT_DOWN, LEFT_UP]);
    }

    #[test]
    fn pressing_again_cancels_the_pending_release() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[LEFT_UP]);
        rig.button(MouseButton::Left, ButtonState::Click);
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.rec.take();

        rig.rec.fail(&[]);
        rig.send(move_x(160));
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [Call::Move(15, 0)]);
        rig.button(MouseButton::Left, ButtonState::Up);
        assert_eq!(rig.rec.take(), [LEFT_UP]);
    }

    #[test]
    fn shortcut_is_abandoned_while_a_modifier_is_stuck() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[CTRL_UP]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        rig.rec.take();
        rig.send(ClientEvent::Shortcut { id: 7 });
        assert_eq!(rig.rec.take(), [CTRL_UP]);
    }

    #[test]
    fn failed_release_at_session_end_is_reported_and_retried() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.rec.take();
        rig.rec.fail(&[LEFT_UP]);
        assert!(!rig.engine.end_session(rig.session));
        assert_eq!(rig.rec.take(), [LEFT_UP]);
        assert!(!rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [LEFT_UP]);

        rig.rec.fail(&[]);
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [LEFT_UP]);
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn release_results_are_reported() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Right, ButtonState::Down);
        rig.rec.fail(&[RIGHT_UP]);
        assert!(!rig.engine.release_all());
        rig.rec.fail(&[]);
        assert!(rig.engine.release_all());
        assert!(rig.engine.end_session(rig.session));
    }

    #[test]
    fn retry_pending_leaves_a_held_button_alone() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.rec.take();
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn dropping_the_engine_releases_everything() {
        let mut rig = Rig::new(settings(0.0));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.rec.take();
        let rec = rig.rec.clone();
        drop(rig);
        assert_eq!(rec.take(), [LEFT_UP]);
    }

    #[test]
    fn unsanitized_settings_are_tamed() {
        let mut rig = Rig::new(settings(0.0));
        rig.engine.apply_settings(&Settings {
            pointer_speed: 100.0,
            ..settings(0.0)
        });
        rig.send(move_x(160));
        assert_eq!(rig.rec.take(), [Call::Move(75, 0)]);

        rig.engine.apply_settings(&Settings {
            pointer_speed: f32::NAN,
            scroll_speed: f32::NAN,
            ..settings(0.0)
        });
        rig.send(move_x(160));
        rig.send(scroll_y(16));
        assert_eq!(rig.rec.take(), [Call::Move(15, 0), Call::Scroll(0, 2)]);
    }

    #[test]
    fn new_session_starts_without_leftover_fraction() {
        let mut rig = Rig::new(settings(0.0));
        rig.send(move_x(10));
        rig.session = rig.engine.begin_session();
        rig.send(move_x(1));
        assert_eq!(rig.rec.take(), []);
    }

    fn pinch(value: i16) -> ClientEvent {
        ClientEvent::Pinch { value }
    }

    /// ln 2 is a little over 693 thousandths, so 694 is a doubling.
    const DOUBLE: i16 = 694;
    const NOTCH_IN: Call = Call::Zoom(120);
    const NOTCH_OUT: Call = Call::Zoom(-120);

    #[test]
    fn doubling_the_spacing_is_600_wheel_units_in_notches() {
        let mut rig = Rig::new(settings(0.0));
        rig.send(pinch(DOUBLE));
        assert_eq!(rig.rec.take(), [NOTCH_IN; 5]);
        rig.send(pinch(-DOUBLE));
        assert_eq!(rig.rec.take(), [NOTCH_OUT; 5]);
    }

    #[test]
    fn small_pinches_add_up_to_whole_notches() {
        let mut rig = Rig::new(settings(0.0));
        // 138 thousandths are 119.5 units.
        for i in 0..138 {
            rig.at(i * 8, pinch(1));
        }
        assert_eq!(rig.rec.take(), []);
        rig.at(1104, pinch(1));
        assert_eq!(rig.rec.take(), [NOTCH_IN]);
    }

    #[test]
    fn a_pause_forgets_what_was_short_of_a_notch() {
        let reset = Tuning::default().zoom_reset.as_millis() as u64;
        let mut rig = Rig::new(settings(0.0));
        rig.at(0, pinch(100));
        rig.at(reset, pinch(100));
        assert_eq!(rig.rec.take(), [NOTCH_IN]);
        rig.at(1000, pinch(100));
        rig.at(1000 + reset + 1, pinch(100));
        assert_eq!(rig.rec.take(), []);

        rig.session = rig.engine.begin_session();
        rig.at(1000 + reset + 2, pinch(100));
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn zoom_takes_no_notice_of_the_scroll_settings() {
        let mut rig = Rig::new(Settings {
            natural_scroll: false,
            scroll_speed: 3.0,
            ..settings(0.0)
        });
        rig.send(pinch(DOUBLE));
        assert_eq!(rig.rec.take(), [NOTCH_IN; 5]);
    }

    #[test]
    fn a_partly_sent_zoom_lets_go_of_the_modifier() {
        let mut rig = Rig::new(settings(0.0));
        let up = Call::Key(Modifier::Primary.key(TargetOs::current()), false);
        rig.rec.0.lock().unwrap().zoom_error = Some(InputError::Partial);
        rig.send(pinch(DOUBLE));
        // The first notch failed, so no more are tried.
        assert_eq!(rig.rec.take(), [NOTCH_IN, up]);
        assert!(!rig.engine.release_pending());

        // A release that fails too is kept and tried again.
        rig.rec.fail(&[up]);
        rig.send(pinch(DOUBLE));
        assert_eq!(rig.rec.take(), [NOTCH_IN, up]);
        assert!(rig.engine.release_pending());
        rig.rec.fail(&[]);
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [up]);
    }

    #[test]
    fn a_refused_zoom_sends_nothing_more() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.0.lock().unwrap().zoom_error = Some(InputError::Rejected);
        rig.send(pinch(DOUBLE));
        assert_eq!(rig.rec.take(), [NOTCH_IN]);
        assert!(!rig.engine.release_pending());
    }

    #[test]
    fn no_zoom_while_a_key_is_stuck_down() {
        let mut rig = Rig::new(settings(0.0));
        rig.rec.fail(&[CTRL_UP]);
        rig.send(ClientEvent::Shortcut { id: 7 });
        rig.rec.take();
        rig.send(pinch(DOUBLE));
        assert_eq!(rig.rec.take(), [CTRL_UP]);
        rig.rec.fail(&[]);
        rig.send(pinch(DOUBLE));
        let mut expected = vec![CTRL_UP];
        expected.extend([NOTCH_IN; 5]);
        assert_eq!(rig.rec.take(), expected);
    }

    fn gesture(gesture: Gesture) -> ClientEvent {
        ClientEvent::Gesture { gesture }
    }

    fn assigned(swipe_up: Action) -> Settings {
        Settings {
            gestures: Gestures {
                swipe_up,
                swipe_down: Action::Nothing,
                tap: Action::MiddleClick,
                ..Gestures::default()
            },
            ..settings(0.0)
        }
    }

    fn ctrl_shift_t() -> Action {
        Action::Shortcut {
            label: "t".into(),
            modifiers: vec![Modifier::Ctrl, Modifier::Shift],
            key: Key::KeyT,
        }
    }

    #[test]
    fn a_gesture_runs_its_shortcut_like_the_bar_does() {
        let mut rig = Rig::new(assigned(ctrl_shift_t()));
        rig.send(gesture(Gesture::SwipeUp));
        assert_eq!(
            rig.rec.take(),
            [CTRL_DOWN, SHIFT_DOWN, T_DOWN, T_UP, SHIFT_UP, CTRL_UP]
        );

        rig.rec.fail(&[T_DOWN]);
        rig.send(gesture(Gesture::SwipeUp));
        assert_eq!(
            rig.rec.take(),
            [CTRL_DOWN, SHIFT_DOWN, T_DOWN, SHIFT_UP, CTRL_UP]
        );

        rig.rec.fail(&[CTRL_UP]);
        rig.send(gesture(Gesture::SwipeUp));
        rig.rec.take();
        rig.send(gesture(Gesture::SwipeUp));
        assert_eq!(rig.rec.take(), [CTRL_UP]);
        rig.engine.release_all();
    }

    #[test]
    fn a_gesture_bound_to_middle_click_clicks() {
        let mut rig = Rig::new(assigned(Action::Nothing));
        let middle = |down| Call::Button(MouseButton::Middle, down);
        rig.send(gesture(Gesture::Tap));
        assert_eq!(rig.rec.take(), [middle(true), middle(false)]);
        // Ignored while the button is held, like any click.
        rig.button(MouseButton::Middle, ButtonState::Down);
        rig.send(gesture(Gesture::Tap));
        assert_eq!(rig.rec.take(), [middle(true)]);
    }

    #[test]
    fn an_unassigned_gesture_does_nothing() {
        let mut rig = Rig::new(assigned(Action::Nothing));
        rig.send(gesture(Gesture::SwipeUp));
        rig.send(gesture(Gesture::SwipeDown));
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn applied_gestures_take_effect() {
        let mut rig = Rig::new(assigned(Action::Nothing));
        rig.engine.apply_settings(&assigned(ctrl_shift_t()));
        rig.send(gesture(Gesture::SwipeUp));
        assert_eq!(rig.rec.take().len(), 6);
    }

    #[test]
    fn a_stale_session_neither_zooms_nor_gestures() {
        let mut rig = Rig::new(assigned(ctrl_shift_t()));
        let old = rig.session;
        rig.session = rig.engine.begin_session();
        rig.engine.handle(old, &pinch(DOUBLE), rig.start);
        rig.engine
            .handle(old, &gesture(Gesture::SwipeUp), rig.start);
        assert_eq!(rig.rec.take(), []);
    }

    fn mode_settings(mode: Mode) -> Settings {
        Settings {
            mode,
            deck: test_deck(),
            ..settings(0.0)
        }
    }

    fn sample(phase: PenPhase, x: u16) -> PenSample {
        PenSample {
            phase,
            x,
            y: 5,
            pressure: if phase == PenPhase::Contact { 600 } else { 0 },
        }
    }

    const LEAVE: ClientEvent = ClientEvent::Pen(PenSample {
        phase: PenPhase::Leave,
        x: 0,
        y: 0,
        pressure: 0,
    });

    #[test]
    fn a_pen_hovers_draws_and_leaves() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        let hover = sample(PenPhase::Hover, 1);
        let contact = sample(PenPhase::Contact, 2);
        for event in [ClientEvent::Pen(hover), ClientEvent::Pen(contact), LEAVE] {
            rig.send(event);
        }
        assert_eq!(
            rig.rec.take(),
            [Call::Pen(hover), Call::Pen(contact), Call::PenLeave]
        );
        // It has left already.
        rig.send(LEAVE);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_touchpad_ignores_a_pen() {
        let mut rig = Rig::new(mode_settings(Mode::Touchpad));
        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
        assert!(!rig.engine.pointer_active());
        assert_eq!(rig.rec.take(), []);
    }

    /// Everything a finger on a touchpad sends.
    fn send_fingers(rig: &mut Rig) {
        rig.send(ClientEvent::Move { dx: 160, dy: 160 });
        rig.send(ClientEvent::Scroll { dx: 160, dy: 160 });
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.button(MouseButton::Left, ButtonState::Click);
        rig.send(ClientEvent::Pinch { value: 1000 });
        rig.send(ClientEvent::Gesture {
            gesture: Gesture::Tap,
        });
    }

    #[test]
    fn only_the_pen_and_shortcuts_work_as_pen_tablet_and_monitor() {
        for mode in [Mode::Pen, Mode::Monitor] {
            let mut rig = Rig::new(mode_settings(mode));
            send_fingers(&mut rig);
            assert_eq!(rig.rec.take(), [], "{mode:?}");
            rig.send(ClientEvent::Shortcut { id: 7 });
            assert!(rig.rec.take().contains(&T_DOWN), "{mode:?}");
            let drawing = sample(PenPhase::Contact, 1);
            rig.send(ClientEvent::Pen(drawing));
            assert_eq!(rig.rec.take(), [Call::Pen(drawing)], "{mode:?}");
        }
    }

    #[test]
    fn leaving_pen_mode_lifts_the_pen_for_good() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        let drawing = ClientEvent::Pen(sample(PenPhase::Contact, 1));
        rig.send(drawing);
        rig.rec.take();
        rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
        assert_eq!(rig.rec.take(), [Call::PenLeave]);
        // Sent before the phone heard of it.
        rig.send(drawing);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn every_change_of_mode_lets_go_of_what_is_held() {
        let modes = [Mode::Touchpad, Mode::Pen, Mode::Monitor, Mode::Deck];
        for from in modes {
            for to in modes.into_iter().filter(|&to| to != from) {
                let mut rig = Rig::new(mode_settings(from));
                // What the mode can hold.
                let released: &[Call] = match from {
                    Mode::Touchpad => {
                        rig.button(MouseButton::Left, ButtonState::Down);
                        &[LEFT_UP]
                    }
                    Mode::Pen => {
                        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
                        &[Call::PenLeave]
                    }
                    Mode::Monitor => {
                        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
                        rig.send(touch(0, TouchPhase::Down, 1));
                        &[Call::TouchCancel, Call::PenLeave]
                    }
                    Mode::Deck => {
                        rig.send(deck_button(0, 0, true));
                        &[SHIFT_UP]
                    }
                };
                rig.rec.take();
                rig.engine.apply_settings(&mode_settings(to));
                assert_eq!(rig.rec.take(), released, "{from:?} to {to:?}");
            }
        }
    }

    #[test]
    fn a_contact_late_over_a_change_of_use_is_taken_until_the_phone_lifts_it() {
        let drawing = sample(PenPhase::Contact, 1);
        for (from, to) in [(Mode::Pen, Mode::Monitor), (Mode::Monitor, Mode::Pen)] {
            let mut rig = Rig::new(mode_settings(from));
            rig.send(ClientEvent::Pen(drawing));
            rig.engine.apply_settings(&mode_settings(to));
            rig.rec.take();
            // Sent before the phone heard of the change. Both uses take a pen.
            rig.send(ClientEvent::Pen(drawing));
            assert_eq!(rig.rec.take(), [Call::Pen(drawing)], "{from:?} to {to:?}");
            // What the phone sends once it has heard.
            rig.send(LEAVE);
            assert_eq!(rig.rec.take(), [Call::PenLeave], "{from:?} to {to:?}");
            assert!(!rig.engine.pointer_active());
        }
    }

    #[test]
    fn a_finger_late_over_a_release_is_taken_until_the_phone_cancels_it() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        // As a pause that has ended again leaves it.
        rig.engine.release_all();
        rig.send(touch(0, TouchPhase::Down, 1));
        assert!(rig.engine.pointer_active());
        rig.send(touch(0, TouchPhase::Cancel, 1));
        assert!(!rig.engine.pointer_active());
    }

    #[test]
    fn other_settings_do_not_interrupt_a_stroke() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
        rig.rec.take();
        rig.engine.apply_settings(&Settings {
            show_buttons: true,
            ..mode_settings(Mode::Pen)
        });
        assert_eq!(rig.rec.take(), []);
        assert!(rig.engine.pointer_active());
    }

    #[test]
    fn release_all_and_the_end_of_a_session_lift_the_pen() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        let drawing = ClientEvent::Pen(sample(PenPhase::Contact, 1));
        rig.send(drawing);
        rig.rec.take();
        rig.engine.release_all();
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [Call::PenLeave]);
        rig.send(drawing);
        rig.rec.take();
        rig.engine.end_session(rig.session);
        assert_eq!(rig.rec.take(), [Call::PenLeave]);
    }

    #[test]
    fn refresh_repeats_the_last_sample_while_the_pen_is_there() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        let drawing = sample(PenPhase::Contact, 9);
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take(), []);
        rig.send(ClientEvent::Pen(drawing));
        rig.rec.take();
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take(), [Call::Pen(drawing)]);
        rig.engine.refresh_pointers(rig.session + 1, true, true);
        assert_eq!(rig.rec.take(), [], "another session");
        rig.send(LEAVE);
        rig.rec.take();
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_refused_pen_has_left() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        let drawing = sample(PenPhase::Contact, 9);
        rig.rec.fail(&[Call::Pen(drawing)]);
        rig.send(ClientEvent::Pen(drawing));
        assert!(!rig.engine.pointer_active());
        rig.rec.take();
        rig.engine.refresh_pointers(rig.session, true, true);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), []);
        rig.rec.fail(&[]);
        rig.send(ClientEvent::Pen(drawing));
        assert!(rig.engine.pointer_active());
    }

    /// The finger `id` at (x, x + 1), so that each one is told apart.
    fn touch(id: u8, phase: TouchPhase, x: u16) -> ClientEvent {
        ClientEvent::Touch(TouchSample {
            id,
            phase,
            x,
            y: x + 1,
        })
    }

    fn contact(id: u8, phase: TouchPhase, x: u16) -> Contact {
        Contact {
            id,
            x,
            y: x + 1,
            phase,
        }
    }

    /// One call of `touch` with these contacts.
    fn contacts(contacts: &[Contact]) -> Call {
        let mut all = [None; MAX_TOUCHES];
        for (slot, &contact) in all.iter_mut().zip(contacts) {
            *slot = Some(contact);
        }
        Call::Touch(all)
    }

    use TouchPhase::{Cancel, Down, Move as Moving, Up};

    #[test]
    fn a_finger_lifted_or_cancelled_leaves_the_others_down() {
        for end in [Up, Cancel] {
            let mut rig = Rig::new(mode_settings(Mode::Monitor));
            rig.send(touch(0, Down, 10));
            rig.send(touch(1, Down, 20));
            rig.send(touch(0, end, 30));
            assert_eq!(
                rig.rec.take(),
                [
                    contacts(&[contact(0, Down, 10)]),
                    contacts(&[contact(0, Moving, 10), contact(1, Down, 20)]),
                    contacts(&[contact(0, end, 30), contact(1, Moving, 20)]),
                ],
                "{end:?}"
            );
            rig.send(touch(1, Moving, 40));
            assert_eq!(rig.rec.take(), [contacts(&[contact(1, Moving, 40)])]);
        }
    }

    #[test]
    fn ten_fingers_are_told_at_once_in_the_order_of_their_ids() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        for id in (0..10).rev() {
            rig.send(touch(id, Down, id.into()));
        }
        let calls = rig.rec.take();
        let mut all: Vec<_> = (0..10).map(|id| contact(id, Moving, id.into())).collect();
        all[0].phase = Down;
        assert_eq!(calls.last(), Some(&contacts(&all)));
    }

    #[test]
    fn what_a_finger_that_is_not_there_does_is_ignored() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        for phase in [Moving, Up, Cancel] {
            rig.send(touch(3, phase, 10));
        }
        assert_eq!(rig.rec.take(), []);
        rig.send(touch(3, Down, 10));
        rig.rec.take();
        // Its lift was lost, or it would not touch down again.
        rig.send(touch(3, Down, 20));
        assert_eq!(rig.rec.take(), [contacts(&[contact(3, Moving, 20)])]);
        // Another finger is not there however many are.
        rig.send(touch(4, Up, 20));
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_finger_the_frame_cannot_name_is_ignored() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.send(touch(MAX_TOUCHES as u8, Down, 10));
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn only_a_monitor_is_touched() {
        for mode in [Mode::Touchpad, Mode::Pen] {
            let mut rig = Rig::new(mode_settings(mode));
            rig.send(touch(0, Down, 10));
            assert_eq!(rig.rec.take(), [], "{mode:?}");
            assert!(!rig.engine.pointer_active(), "{mode:?}");
        }
    }

    #[test]
    fn release_all_and_the_end_of_a_session_cancel_touches_once() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.send(touch(0, Down, 10));
        rig.send(touch(1, Down, 20));
        rig.rec.take();
        rig.engine.release_all();
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), [Call::TouchCancel]);
        // Gone, so their frames mean nothing.
        rig.send(touch(0, Moving, 30));
        assert_eq!(rig.rec.take(), []);
        rig.send(touch(0, Down, 30));
        rig.rec.take();
        rig.engine.end_session(rig.session);
        assert_eq!(rig.rec.take(), [Call::TouchCancel]);
    }

    #[test]
    fn nothing_is_cancelled_when_no_finger_is_touching() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.engine.release_all();
        rig.send(touch(0, Down, 10));
        rig.send(touch(0, Up, 10));
        rig.rec.take();
        rig.engine.release_all();
        rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
        rig.engine.end_session(rig.session);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn after_a_refused_touch_no_finger_is_touching() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.send(touch(0, Down, 10));
        rig.rec.0.lock().unwrap().touch_refused = true;
        rig.send(touch(1, Down, 20));
        assert!(!rig.engine.pointer_active());
        rig.rec.0.lock().unwrap().touch_refused = false;
        rig.rec.take();
        rig.send(touch(0, Moving, 30));
        rig.send(touch(1, Up, 30));
        rig.engine.refresh_pointers(rig.session, true, true);
        rig.engine.release_all();
        assert_eq!(rig.rec.take(), []);
        rig.send(touch(1, Down, 40));
        assert_eq!(rig.rec.take(), [contacts(&[contact(1, Down, 40)])]);
        assert!(rig.engine.pointer_active());
    }

    #[test]
    fn refresh_says_the_resting_fingers_again() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.send(touch(2, Down, 10));
        rig.send(touch(5, Down, 20));
        rig.rec.take();
        assert!(rig.engine.pointer_active());
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(
            rig.rec.take(),
            [contacts(&[contact(2, Moving, 10), contact(5, Moving, 20)])]
        );
        rig.engine.refresh_pointers(rig.session + 1, true, true);
        assert_eq!(rig.rec.take(), [], "another session");
        rig.send(touch(2, Up, 10));
        rig.send(touch(5, Cancel, 20));
        rig.rec.take();
        assert!(!rig.engine.pointer_active());
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_pen_and_fingers_are_there_together() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        let drawing = sample(PenPhase::Contact, 7);
        rig.send(ClientEvent::Pen(drawing));
        rig.send(touch(0, Down, 10));
        rig.rec.take();
        let finger = contacts(&[contact(0, Moving, 10)]);
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take(), [Call::Pen(drawing), finger]);
        // Each is said again only when asked for.
        rig.engine.refresh_pointers(rig.session, true, false);
        assert_eq!(rig.rec.take(), [Call::Pen(drawing)]);
        rig.engine.refresh_pointers(rig.session, false, true);
        assert_eq!(rig.rec.take(), [finger]);
        rig.send(LEAVE);
        rig.rec.take();
        assert!(rig.engine.pointer_active(), "the finger is still there");
    }

    #[test]
    fn a_finger_going_down_where_none_was_is_the_first() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        let first = |rig: &mut Rig, event| {
            rig.send(event);
            rig.engine.said().first_touch
        };
        assert!(first(&mut rig, touch(3, Down, 10)));
        assert!(!first(&mut rig, touch(3, Moving, 20)));
        // Taken for a move, its lift having been lost.
        assert!(!first(&mut rig, touch(3, Down, 20)));
        assert!(!first(&mut rig, touch(0, Down, 30)), "it joins one");
        assert!(!first(&mut rig, touch(3, Up, 20)));
        assert!(!first(&mut rig, touch(3, Down, 20)), "one is still there");
        for end in [touch(3, Up, 20), touch(0, Cancel, 30)] {
            assert!(!first(&mut rig, end));
        }
        assert!(first(&mut rig, touch(0, Down, 30)), "none was left");

        rig.send(touch(0, Up, 30));
        rig.rec.0.lock().unwrap().touch_refused = true;
        assert!(!first(&mut rig, touch(0, Down, 30)), "not injected");
    }

    #[test]
    fn only_what_the_os_was_told_counts_as_said() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        let said = |rig: &mut Rig, event| {
            rig.send(event);
            rig.engine.said()
        };
        let nothing = Said::default();
        let fingers = Said {
            touch: true,
            ..nothing
        };
        let pen = Said {
            pen: true,
            ..nothing
        };
        let drawing = ClientEvent::Pen(sample(PenPhase::Contact, 1));
        let first = Said {
            first_touch: true,
            ..fingers
        };
        assert_eq!(said(&mut rig, touch(1, Down, 10)), first);
        assert_eq!(said(&mut rig, touch(1, Moving, 10)), fingers);
        // Not down, so nothing is told however much it moves.
        assert_eq!(said(&mut rig, touch(0, Moving, 10)), nothing);
        assert_eq!(said(&mut rig, drawing), pen);
        assert_eq!(said(&mut rig, LEAVE), nothing);
        rig.rec.0.lock().unwrap().touch_refused = true;
        assert_eq!(said(&mut rig, touch(1, Moving, 20)), nothing);
        rig.rec.fail(&[Call::Pen(sample(PenPhase::Contact, 1))]);
        assert_eq!(said(&mut rig, drawing), nothing);
        rig.rec.fail(&[]);
        assert_eq!(said(&mut rig, drawing), pen);
        rig.engine.handle(rig.session + 1, &drawing, rig.start);
        assert_eq!(rig.engine.said(), nothing, "another session");
    }

    /// Right of `MAIN`.
    const RIGHT: Aim = Aim {
        screen: Area {
            x: 1920,
            ..MAIN.screen
        },
        origin: MAIN.origin,
    };

    /// A pen on the screen and a finger on it, on a second monitor.
    fn pen_and_finger_down() -> Rig {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
        rig.send(touch(0, TouchPhase::Down, 2));
        rig.rec.take();
        rig
    }

    #[test]
    fn another_screen_takes_every_finger_and_the_pen_away() {
        // Another one, the same one as the desktop grew to its left, and none.
        let grown = Aim {
            origin: (-1440, 0),
            ..MAIN
        };
        for aim in [Some(RIGHT), Some(grown), None] {
            let mut rig = pen_and_finger_down();
            rig.engine.aim(aim);
            // The fingers are let go of where they are, before the backend hears
            // of the change. It takes the pen away itself: a lift would be put
            // at a place, and the old one may no longer be where it was.
            assert_eq!(rig.rec.take(), [Call::TouchCancel, Call::Aim(aim)]);
            assert!(!rig.engine.pointer_active());
            rig.engine.refresh_pointers(rig.session, true, true);
            assert_eq!(rig.rec.take(), [], "{aim:?}");
        }
    }

    #[test]
    fn the_same_aim_again_leaves_them() {
        let mut rig = pen_and_finger_down();
        rig.engine.aim(Some(MAIN));
        assert_eq!(rig.rec.take(), []);
        rig.engine.refresh_pointers(rig.session, true, true);
        assert_eq!(rig.rec.take().len(), 2, "both are still there");
    }

    #[test]
    fn without_a_screen_touches_and_the_pen_are_dropped() {
        let mut rig = Rig::new(mode_settings(Mode::Monitor));
        rig.engine.aim(None);
        rig.rec.take();
        for event in [
            ClientEvent::Pen(sample(PenPhase::Contact, 1)),
            ClientEvent::Pen(sample(PenPhase::Leave, 1)),
            touch(0, TouchPhase::Down, 2),
            touch(0, TouchPhase::Up, 2),
        ] {
            rig.send(event);
            assert_eq!(rig.engine.said(), Said::default());
        }
        assert_eq!(rig.rec.take(), []);
        assert!(!rig.engine.pointer_active());

        rig.engine.aim(Some(MAIN));
        rig.rec.take();
        rig.send(touch(0, TouchPhase::Down, 2));
        assert_eq!(
            rig.rec.take(),
            [contacts(&[contact(0, TouchPhase::Down, 2)])]
        );
    }

    #[test]
    fn without_a_screen_the_mouse_still_works() {
        let mut rig = Rig::new(settings(0.0));
        rig.engine.aim(None);
        rig.rec.take();
        rig.send(move_x(160));
        rig.send(scroll_y(160));
        rig.button(MouseButton::Left, ButtonState::Click);
        rig.send(ClientEvent::Shortcut { id: 8 });
        let calls = rig.rec.take();
        assert!(matches!(calls[0], Call::Move(15, 0)), "{calls:?}");
        assert!(matches!(calls[1], Call::Scroll(0, _)), "{calls:?}");
        assert_eq!(calls[2..4], [LEFT_DOWN, LEFT_UP]);
        assert_eq!(calls.len(), 8, "the keys of the shortcut: {calls:?}");
    }

    /// The pen at `x`, as the phone says it, and what the OS hears of it.
    fn pen_says(rig: &mut Rig, phase: PenPhase, x: u16) -> Vec<Call> {
        rig.send(ClientEvent::Pen(sample(phase, x)));
        rig.rec.take()
    }

    /// A pen touching, then the screen changed under it.
    fn pen_held_over() -> Rig {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        pen_says(&mut rig, PenPhase::Contact, 1);
        rig.engine.aim(Some(RIGHT));
        rig.rec.take();
        rig
    }

    #[test]
    fn a_pen_held_across_a_change_of_screen_does_not_press_again() {
        let mut rig = pen_held_over();
        for x in [2, 3] {
            assert_eq!(pen_says(&mut rig, PenPhase::Contact, x), []);
            assert_eq!(rig.engine.said(), Said::default());
        }
        assert!(!rig.engine.pointer_active());
        // Nor on the screen after that one.
        rig.engine.aim(Some(MAIN));
        rig.rec.take();
        assert_eq!(pen_says(&mut rig, PenPhase::Contact, 4), []);
    }

    #[test]
    fn a_pen_that_has_hovered_since_presses_again() {
        let mut rig = pen_held_over();
        let hover = sample(PenPhase::Hover, 2);
        assert_eq!(pen_says(&mut rig, PenPhase::Hover, 2), [Call::Pen(hover)]);
        let contact = sample(PenPhase::Contact, 3);
        assert_eq!(
            pen_says(&mut rig, PenPhase::Contact, 3),
            [Call::Pen(contact)]
        );
    }

    #[test]
    fn a_pen_that_has_left_since_presses_again() {
        let mut rig = pen_held_over();
        // There is no pen on this screen for it to leave.
        assert_eq!(pen_says(&mut rig, PenPhase::Leave, 2), []);
        let contact = sample(PenPhase::Contact, 3);
        assert_eq!(
            pen_says(&mut rig, PenPhase::Contact, 3),
            [Call::Pen(contact)]
        );
    }

    #[test]
    fn a_pen_that_was_not_touching_presses_on_the_new_screen() {
        // Never there, as at the first aim, or hovering over the old screen.
        for before in [None, Some(PenPhase::Hover)] {
            let mut rig = Rig::new(mode_settings(Mode::Pen));
            rig.engine.aim(None);
            rig.engine.aim(Some(MAIN));
            if let Some(phase) = before {
                pen_says(&mut rig, phase, 1);
            }
            rig.engine.aim(Some(RIGHT));
            rig.rec.take();
            let contact = sample(PenPhase::Contact, 2);
            assert_eq!(
                pen_says(&mut rig, PenPhase::Contact, 2),
                [Call::Pen(contact)],
                "{before:?}"
            );
        }
    }

    #[test]
    fn a_pen_pressed_while_there_was_no_screen_does_not_press_when_one_comes() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        rig.engine.aim(None);
        pen_says(&mut rig, PenPhase::Contact, 1);
        rig.engine.aim(Some(MAIN));
        rig.rec.take();
        assert_eq!(pen_says(&mut rig, PenPhase::Contact, 2), []);
        // Lifted while there was none counts as well.
        rig.engine.aim(None);
        pen_says(&mut rig, PenPhase::Leave, 3);
        rig.engine.aim(Some(MAIN));
        rig.rec.take();
        let contact = sample(PenPhase::Contact, 4);
        assert_eq!(
            pen_says(&mut rig, PenPhase::Contact, 4),
            [Call::Pen(contact)]
        );
    }

    #[test]
    fn the_same_screen_again_lets_a_held_pen_go_on() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        pen_says(&mut rig, PenPhase::Contact, 1);
        rig.engine.aim(Some(MAIN));
        assert_eq!(rig.rec.take(), []);
        let contact = sample(PenPhase::Contact, 2);
        assert_eq!(
            pen_says(&mut rig, PenPhase::Contact, 2),
            [Call::Pen(contact)]
        );
    }

    #[test]
    fn a_new_connection_has_its_own_pen() {
        let mut rig = pen_held_over();
        rig.session = rig.engine.begin_session();
        rig.rec.take();
        let contact = sample(PenPhase::Contact, 2);
        assert_eq!(
            pen_says(&mut rig, PenPhase::Contact, 2),
            [Call::Pen(contact)]
        );
    }

    const Z_DOWN: Call = Call::Key(Key::KeyZ, true);
    const Z_UP: Call = Call::Key(Key::KeyZ, false);
    const SPACE_DOWN: Call = Call::Key(Key::Space, true);
    const SPACE_UP: Call = Call::Key(Key::Space, false);

    const TEXT: &str = "一行目\n二行目";

    fn app() -> App {
        App {
            name: "メモ帳".into(),
            id: Some("Notepad!App".into()),
            path: None,
            icon: false,
        }
    }

    /// What the tests of the deck press. Slot 4 of the first layout is free,
    /// its slot 6 pastes and 7 opens an app, and the second one has a single
    /// role.
    fn test_deck() -> Deck {
        let button = |modifiers: &[Modifier], key, hold| {
            Some(DeckButton {
                label: "b".into(),
                image: None,
                join: None,
                press: Press::Keys {
                    modifiers: modifiers.to_vec(),
                    key,
                    hold,
                },
            })
        };
        let text = Some(DeckButton {
            label: "t".into(),
            image: None,
            join: None,
            press: Press::Text { text: TEXT.into() },
        });
        let role = |turn| Role {
            label: "r".into(),
            image: None,
            turn,
        };
        let combo = |key| KeyCombo {
            modifiers: Vec::new(),
            key,
        };
        let shift = button(&[], Key::ShiftLeft, true);
        let mut deck = Deck::default();
        let [first, second, _] = &mut deck.layouts;
        first.buttons = Default::default();
        first.buttons[0] = shift.clone();
        first.buttons[1] = button(&[Modifier::Ctrl], Key::KeyZ, false);
        first.buttons[2] = button(&[], Key::ControlLeft, true);
        first.buttons[3] = button(&[Modifier::Ctrl], Key::Space, true);
        first.buttons[5] = shift.clone();
        first.buttons[6] = text;
        first.buttons[7] = Some(DeckButton {
            label: "a".into(),
            image: None,
            join: None,
            press: Press::App {
                app: Arc::new(app()),
            },
        });
        first.dial = vec![
            role(Turn::Zoom),
            role(Turn::Scroll),
            role(Turn::ScrollSideways),
            role(Turn::Keys {
                right: combo(Key::BracketRight),
                left: combo(Key::BracketLeft),
            }),
        ];
        second.buttons[0] = shift;
        second.dial = vec![role(Turn::Zoom)];
        deck
    }

    fn deck_button(layout: u8, slot: u8, down: bool) -> ClientEvent {
        ClientEvent::DeckButton { layout, slot, down }
    }

    fn dial(role: u8, steps: i16) -> ClientEvent {
        ClientEvent::Dial {
            layout: 0,
            role,
            steps,
        }
    }

    fn second_layout() -> Settings {
        let mut settings = mode_settings(Mode::Deck);
        settings.deck.selected = 1;
        settings
    }

    fn deck_rig() -> Rig {
        Rig::new(mode_settings(Mode::Deck))
    }

    /// What the OS hears when a button of the first layout is touched.
    fn down(rig: &mut Rig, slot: u8) -> Vec<Call> {
        rig.send(deck_button(0, slot, true));
        rig.rec.take()
    }

    /// And when it is let go of.
    fn up(rig: &mut Rig, slot: u8) -> Vec<Call> {
        rig.send(deck_button(0, slot, false));
        rig.rec.take()
    }

    #[test]
    fn a_held_button_holds_its_keys_until_it_is_let_go() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, 3), [CTRL_DOWN, SPACE_DOWN]);
        assert_eq!(down(&mut rig, 3), []);
        assert_eq!(up(&mut rig, 3), [SPACE_UP, CTRL_UP]);
        assert_eq!(up(&mut rig, 3), []);
    }

    #[test]
    fn a_tap_is_typed_on_landing() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, 1), [CTRL_DOWN, Z_DOWN, Z_UP, CTRL_UP]);
        assert_eq!(up(&mut rig, 1), []);
    }

    #[test]
    fn a_tap_joins_what_is_held() {
        let mut rig = deck_rig();
        down(&mut rig, 0);
        // Shift stays down.
        assert_eq!(down(&mut rig, 1), [CTRL_DOWN, Z_DOWN, Z_UP, CTRL_UP]);
        assert_eq!(down(&mut rig, 2), [CTRL_DOWN]);
        // Ctrl is down already, and stays so.
        assert_eq!(down(&mut rig, 1), [Z_DOWN, Z_UP]);
        assert_eq!(up(&mut rig, 2), [CTRL_UP]);
    }

    #[test]
    fn two_buttons_of_one_key_hold_it_together() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, 0), [SHIFT_DOWN]);
        assert_eq!(down(&mut rig, 5), []);
        assert_eq!(up(&mut rig, 0), []);
        assert_eq!(up(&mut rig, 5), [SHIFT_UP]);
    }

    #[test]
    fn the_dial_turns_into_its_role() {
        let mut rig = deck_rig();
        let mut turn = |role, steps| {
            rig.send(dial(role, steps));
            rig.rec.take()
        };
        let right = |down| Call::Key(Key::BracketRight, down);
        let left = |down| Call::Key(Key::BracketLeft, down);
        assert_eq!(turn(0, 2), [NOTCH_IN, NOTCH_IN]);
        assert_eq!(turn(1, 2), [Call::Scroll(0, -240)]);
        assert_eq!(turn(2, 2), [Call::Scroll(240, 0)]);
        assert_eq!(
            turn(3, 2),
            [right(true), right(false), right(true), right(false)]
        );
        assert_eq!(turn(0, -1), [NOTCH_OUT]);
        assert_eq!(turn(1, -1), [Call::Scroll(0, 120)]);
        assert_eq!(turn(2, -1), [Call::Scroll(-120, 0)]);
        assert_eq!(turn(3, -1), [left(true), left(false)]);
    }

    #[test]
    fn zooming_leaves_a_held_ctrl_down() {
        let mut rig = deck_rig();
        down(&mut rig, 2);
        rig.send(dial(0, 1));
        // `zoom` would have let go of Ctrl.
        assert_eq!(rig.rec.take(), [Call::Scroll(0, 120)]);
        assert_eq!(up(&mut rig, 2), [CTRL_UP]);

        // Another key held is no reason against it.
        down(&mut rig, 0);
        rig.send(dial(0, 1));
        assert_eq!(rig.rec.take(), [NOTCH_IN]);
    }

    #[test]
    fn a_failed_release_is_retried_without_the_held_ones() {
        let mut rig = deck_rig();
        down(&mut rig, 0);
        down(&mut rig, 2);
        rig.rec.fail(&[CTRL_UP]);
        assert_eq!(up(&mut rig, 2), [CTRL_UP]);
        assert!(rig.engine.release_pending());
        assert!(!rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [CTRL_UP]);

        rig.rec.fail(&[]);
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), [CTRL_UP]);
        assert_eq!(up(&mut rig, 0), [SHIFT_UP]);
    }

    #[test]
    fn a_button_takes_back_a_key_whose_release_failed() {
        let mut rig = deck_rig();
        down(&mut rig, 2);
        rig.rec.fail(&[CTRL_UP]);
        up(&mut rig, 2);
        // Retried first, and still refused.
        assert_eq!(down(&mut rig, 2), [CTRL_UP]);
        rig.rec.fail(&[]);
        assert!(rig.engine.retry_pending());
        assert_eq!(rig.rec.take(), []);
        assert_eq!(up(&mut rig, 2), [CTRL_UP]);
    }

    #[test]
    fn a_failed_press_lets_go_of_its_own_keys() {
        let mut rig = deck_rig();
        rig.rec.fail(&[SPACE_DOWN]);
        assert_eq!(down(&mut rig, 3), [CTRL_DOWN, SPACE_DOWN, CTRL_UP]);
        assert_eq!(up(&mut rig, 3), []);

        // Not those that another button holds.
        down(&mut rig, 2);
        assert_eq!(down(&mut rig, 3), [SPACE_DOWN]);
        assert_eq!(up(&mut rig, 3), []);
        assert_eq!(up(&mut rig, 2), [CTRL_UP]);
    }

    /// Shift and Ctrl held by two buttons.
    fn shift_and_ctrl_held() -> Rig {
        let mut rig = deck_rig();
        down(&mut rig, 0);
        down(&mut rig, 2);
        rig
    }

    #[test]
    fn everything_held_is_let_go() {
        let mut renamed = mode_settings(Mode::Deck);
        renamed.deck.layouts[0].name = "x".into();
        type End<'a> = &'a dyn Fn(&mut Rig);
        let ends: [(&str, End); 6] = [
            ("release_all", &|rig| {
                rig.engine.release_all();
            }),
            ("end_session", &|rig| {
                rig.engine.end_session(rig.session);
            }),
            ("begin_session", &|rig| {
                rig.engine.begin_session();
            }),
            ("another mode", &|rig| {
                rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
            }),
            ("another deck", &|rig| {
                rig.engine.apply_settings(&renamed);
            }),
            ("another layout", &|rig| {
                rig.engine.apply_settings(&second_layout());
            }),
        ];
        for (name, end) in ends {
            let mut rig = shift_and_ctrl_held();
            end(&mut rig);
            assert_eq!(rig.rec.take(), [CTRL_UP, SHIFT_UP], "{name}");
            // Sent for fingers that were still there.
            assert_eq!(up(&mut rig, 0), [], "{name}");
            assert_eq!(up(&mut rig, 2), [], "{name}");
        }

        let mut rig = shift_and_ctrl_held();
        rig.engine.apply_settings(&Settings {
            pointer_speed: 2.0,
            ..mode_settings(Mode::Deck)
        });
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_new_deck_does_not_lift_a_pen() {
        let mut rig = Rig::new(mode_settings(Mode::Pen));
        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
        rig.rec.take();
        rig.engine.apply_settings(&Settings {
            deck: Deck::default(),
            ..mode_settings(Mode::Pen)
        });
        assert_eq!(rig.rec.take(), []);
        assert!(rig.engine.pointer_active());
    }

    #[test]
    fn a_layout_not_chosen_takes_no_press_and_no_turn() {
        let turn = |layout| ClientEvent::Dial {
            layout,
            role: 0,
            steps: 1,
        };
        let mut rig = deck_rig();
        rig.send(deck_button(1, 0, true));
        rig.send(turn(1));
        assert_eq!(rig.rec.take(), []);

        rig.engine.apply_settings(&second_layout());
        rig.send(deck_button(0, 0, true));
        rig.send(turn(0));
        assert_eq!(rig.rec.take(), []);
        rig.send(deck_button(1, 0, true));
        rig.send(turn(1));
        assert_eq!(rig.rec.take(), [SHIFT_DOWN, NOTCH_IN]);
        // A release is taken from any layout.
        rig.send(deck_button(1, 0, false));
        assert_eq!(rig.rec.take(), [SHIFT_UP]);
    }

    /// The slot of the first layout that pastes.
    const PASTES: u8 = 6;

    /// Ctrl+V, or Cmd+V, as one press.
    fn paste_keys() -> [Call; 4] {
        let primary = Modifier::Primary.key(TargetOs::current());
        [
            Call::Key(primary, true),
            Call::Key(Key::KeyV, true),
            Call::Key(Key::KeyV, false),
            Call::Key(primary, false),
        ]
    }

    #[test]
    fn a_text_button_presses_nothing_and_asks_once_for_its_paste() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, PASTES), []);
        assert_eq!(rig.engine.take_paste().as_deref(), Some(TEXT));
        assert_eq!(rig.engine.take_paste(), None);
        assert_eq!(up(&mut rig, PASTES), []);
        assert_eq!(rig.engine.take_paste(), None);

        // One not taken is not handed out for a later event.
        down(&mut rig, PASTES);
        down(&mut rig, 1);
        assert_eq!(rig.engine.take_paste(), None);
    }

    #[test]
    fn a_text_button_asks_nothing_where_a_button_does_nothing() {
        let mut rig = deck_rig();
        down(&mut rig, PASTES);
        let old = rig.session;
        rig.session = rig.engine.begin_session();
        rig.engine
            .handle(old, &deck_button(0, PASTES, true), rig.start);
        assert_eq!(rig.engine.take_paste(), None, "another connection");

        rig.engine.apply_settings(&second_layout());
        down(&mut rig, PASTES);
        assert_eq!(rig.engine.take_paste(), None, "another layout");

        rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
        down(&mut rig, PASTES);
        assert_eq!(rig.engine.take_paste(), None, "another mode");
    }

    /// The slot of the first layout that opens an app.
    const OPENS: u8 = 7;

    fn opened(rig: &mut Rig) -> Option<App> {
        rig.engine.take_open().map(|app| (*app).clone())
    }

    #[test]
    fn an_app_button_presses_nothing_and_asks_once_for_its_app() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, OPENS), []);
        assert_eq!(rig.engine.take_paste(), None);
        assert_eq!(opened(&mut rig), Some(app()));
        assert_eq!(opened(&mut rig), None);
        assert_eq!(up(&mut rig, OPENS), []);
        assert_eq!(opened(&mut rig), None);

        // One not taken is not handed out for a later event.
        down(&mut rig, OPENS);
        down(&mut rig, 1);
        assert_eq!(opened(&mut rig), None);
    }

    #[test]
    fn an_app_button_asks_nothing_where_a_button_does_nothing() {
        let mut rig = deck_rig();
        let old = rig.session;
        rig.session = rig.engine.begin_session();
        rig.engine
            .handle(old, &deck_button(0, OPENS, true), rig.start);
        assert_eq!(opened(&mut rig), None, "another connection");

        rig.engine.apply_settings(&second_layout());
        down(&mut rig, OPENS);
        assert_eq!(opened(&mut rig), None, "another layout");

        rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
        down(&mut rig, OPENS);
        assert_eq!(opened(&mut rig), None, "another mode");

        let mut joined = mode_settings(Mode::Deck);
        joined.deck.layouts[0].buttons[usize::from(PASTES)]
            .as_mut()
            .unwrap()
            .join = Some(Join::Right);
        rig.engine.apply_settings(&joined);
        down(&mut rig, OPENS);
        assert_eq!(opened(&mut rig), None, "a hidden cell");
    }

    #[test]
    fn a_paste_presses_the_primary_modifier_and_v() {
        let mut rig = deck_rig();
        assert!(rig.engine.paste(rig.session));
        assert_eq!(rig.rec.take(), paste_keys());
    }

    #[test]
    fn a_paste_joins_what_is_held() {
        let mut rig = deck_rig();
        down(&mut rig, 0);
        assert!(rig.engine.paste(rig.session));
        assert_eq!(rig.rec.take(), paste_keys());
        assert_eq!(up(&mut rig, 0), [SHIFT_UP]);
    }

    #[test]
    fn a_paste_is_for_the_same_connection_and_the_deck_only() {
        let mut rig = deck_rig();
        let old = rig.session;
        rig.session = rig.engine.begin_session();
        assert!(!rig.engine.paste(old), "a replaced connection");
        rig.engine.end_session(rig.session);
        assert!(!rig.engine.paste(rig.session), "an ended connection");
        rig.session = rig.engine.begin_session();
        rig.engine.apply_settings(&mode_settings(Mode::Touchpad));
        assert!(!rig.engine.paste(rig.session), "another mode");
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_paste_presses_nothing_while_a_key_is_stuck() {
        let mut rig = deck_rig();
        down(&mut rig, 0);
        rig.rec.fail(&[SHIFT_UP]);
        up(&mut rig, 0);
        assert!(!rig.engine.paste(rig.session));
        // Only the release, tried once more.
        assert_eq!(rig.rec.take(), [SHIFT_UP]);

        // Which goes through, and then the paste does.
        rig.rec.fail(&[]);
        assert!(rig.engine.paste(rig.session));
        let mut expected = vec![SHIFT_UP];
        expected.extend(paste_keys());
        assert_eq!(rig.rec.take(), expected);
    }

    #[test]
    fn a_paste_the_os_refuses_leaves_nothing_down() {
        let mut rig = deck_rig();
        let [primary_down, v_down, _, primary_up] = paste_keys();
        rig.rec.fail(&[v_down]);
        assert!(!rig.engine.paste(rig.session));
        assert_eq!(rig.rec.take(), [primary_down, v_down, primary_up]);
    }

    #[test]
    fn empty_slots_and_missing_roles_do_nothing() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, 4), []);
        assert_eq!(up(&mut rig, 4), []);
        rig.engine.apply_settings(&second_layout());
        rig.send(ClientEvent::Dial {
            layout: 1,
            role: 3,
            steps: 2,
        });
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn only_the_deck_takes_its_frames() {
        for mode in [Mode::Touchpad, Mode::Pen, Mode::Monitor] {
            let mut rig = Rig::new(mode_settings(mode));
            for event in [deck_button(0, 0, true), deck_button(0, 1, true), dial(1, 2)] {
                rig.send(event);
            }
            assert_eq!(rig.rec.take(), [], "{mode:?}");
        }

        // With a screen aimed at, so that the mode alone is against these.
        let mut rig = deck_rig();
        rig.send(move_x(160));
        rig.button(MouseButton::Left, ButtonState::Down);
        rig.send(ClientEvent::Pen(sample(PenPhase::Contact, 1)));
        rig.send(touch(0, TouchPhase::Down, 1));
        assert_eq!(rig.rec.take(), []);
    }

    #[test]
    fn a_joined_button_works_while_a_press_on_its_hidden_partner_is_ignored() {
        let mut settings = mode_settings(Mode::Deck);
        let first = &mut settings.deck.layouts[0];
        first.buttons[1].as_mut().unwrap().join = Some(crate::config::Join::Right);
        first.buttons[6].as_mut().unwrap().join = Some(crate::config::Join::Below);
        first.buttons[9] = Some(DeckButton {
            label: "hidden".into(),
            image: None,
            join: None,
            press: Press::Keys {
                modifiers: Vec::new(),
                key: Key::KeyH,
                hold: true,
            },
        });
        let mut rig = Rig::new(settings);

        assert_eq!(down(&mut rig, 1), [CTRL_DOWN, Z_DOWN, Z_UP, CTRL_UP]);
        assert_eq!(up(&mut rig, 1), []);
        // Slot 2 is covered by slot 1's Right join.
        assert_eq!(down(&mut rig, 2), []);
        assert_eq!(up(&mut rig, 2), []);

        assert_eq!(down(&mut rig, PASTES), []);
        assert_eq!(rig.engine.take_paste().as_deref(), Some(TEXT));
        // Slot 9 is covered by slot 6's Below join.
        assert_eq!(down(&mut rig, 9), []);
        assert_eq!(rig.engine.take_paste(), None);
        assert_eq!(up(&mut rig, 9), []);
    }

    #[test]
    fn releasing_a_slot_that_became_hidden_still_lets_go() {
        let mut rig = deck_rig();
        assert_eq!(down(&mut rig, 2), [CTRL_DOWN]);
        let mut hidden = mode_settings(Mode::Deck);
        hidden.deck.layouts[0].buttons[1].as_mut().unwrap().join = Some(crate::config::Join::Right);
        rig.engine.apply_settings(&hidden);
        // `apply_settings` already releases held keys on deck changes, and
        // releasing a hidden slot directly remains accepted.
        assert_eq!(rig.rec.take(), [CTRL_UP]);
        assert_eq!(up(&mut rig, 2), []);
        assert_eq!(down(&mut rig, 2), []);
    }

    #[test]
    fn switching_layouts_releases_held_keys_and_respects_mode_and_selection() {
        let switch = |target| {
            Some(DeckButton {
                label: "sw".into(),
                image: None,
                join: None,
                press: Press::SwitchLayout { layout: target },
            })
        };
        let mut settings = mode_settings(Mode::Deck);
        settings.deck.layouts[0].buttons[8] = switch(LayoutTarget::Index(2));
        settings.deck.layouts[2].buttons[0] = switch(LayoutTarget::Next);
        settings.deck.layouts[0].buttons[1] = Some(DeckButton {
            join: Some(crate::config::Join::Right),
            ..settings.deck.layouts[0].buttons[1].take().unwrap()
        });
        // Hidden behind slot 1's Right join.
        settings.deck.layouts[0].buttons[2] = switch(LayoutTarget::Index(1));
        settings.deck.layouts[0].dial_center = Some(LayoutTarget::Index(1));
        settings.deck.layouts[1].dial_center = None;
        settings.deck.layouts[2].dial_center = Some(LayoutTarget::Next);

        let mut rig = Rig::new(settings.clone());
        // Hold Ctrl on layout 0, then switch to layout 2 by button.
        settings.deck.layouts[0].buttons[3] = Some(DeckButton {
            label: "hold".into(),
            image: None,
            join: None,
            press: Press::Keys {
                modifiers: vec![Modifier::Ctrl],
                key: Key::ControlLeft,
                hold: true,
            },
        });
        rig.engine.apply_settings(&settings);
        assert_eq!(down(&mut rig, 3), [CTRL_DOWN]);
        // Hidden slot 2 is ignored.
        assert_eq!(down(&mut rig, 2), []);
        assert_eq!(rig.engine.take_switch_layout(), None);
        // Unselected layout press is ignored.
        rig.send(deck_button(2, 0, true));
        assert_eq!(rig.engine.take_switch_layout(), None);
        // Active layout button switches to 2 and releases Ctrl.
        assert_eq!(down(&mut rig, 8), [CTRL_UP]);
        assert_eq!(rig.engine.take_switch_layout(), Some(2));
        assert_eq!(rig.engine.take_switch_layout(), None);
        // Next from 2 wraps to 0.
        rig.send(deck_button(2, 0, true));
        assert_eq!(rig.engine.take_switch_layout(), Some(0));
        // DialCenter on layout 0 switches to 1 (and releases held keys).
        assert_eq!(down(&mut rig, 3), [CTRL_DOWN]);
        rig.send(ClientEvent::DialCenter { layout: 2 }); // stale
        assert_eq!(rig.engine.take_switch_layout(), None);
        rig.send(ClientEvent::DialCenter { layout: 0 });
        assert_eq!(rig.rec.take(), [CTRL_UP]);
        assert_eq!(rig.engine.take_switch_layout(), Some(1));
        // DialCenter on layout 1 (where dial_center is None) does nothing.
        rig.send(ClientEvent::DialCenter { layout: 1 });
        assert_eq!(rig.engine.take_switch_layout(), None);

        // Non-deck modes ignore DialCenter.
        for mode in [Mode::Touchpad, Mode::Pen, Mode::Monitor] {
            let mut other = mode_settings(mode);
            other.deck.layouts[0].dial_center = Some(LayoutTarget::Next);
            let mut r = Rig::new(other);
            r.send(ClientEvent::DialCenter { layout: 0 });
            assert_eq!(r.engine.take_switch_layout(), None, "{mode:?}");
        }
    }
}
