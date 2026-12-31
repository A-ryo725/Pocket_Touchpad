#[cfg(any(target_os = "windows", test))]
mod apart;
mod clipboard;
mod engine;
#[cfg(any(target_os = "windows", test))]
mod fingers;
mod keys;
#[cfg(not(target_os = "windows"))]
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

use std::fmt;

pub use clipboard::Clipboard;
pub use engine::{InputEngine, Navigation, Said, Tuning};
pub use keys::{Key, Modifier, TargetOs};
/// For CI's tests, which take its devices away by hand.
#[cfg(all(test, target_os = "windows"))]
pub use windows::WindowsBackend;

use crate::display::Area;

pub use crate::protocol::{MouseButton, PenPhase, PenSample, TouchPhase, TouchSample, MAX_TOUCHES};

/// The screen the pen and the fingers are on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Aim {
    pub screen: Area,
    /// The top left of the desktop all screens make up, which the OS counts
    /// the places of a pen or a finger from.
    pub origin: (i32, i32),
}

/// A finger on the screen, as the OS is to be told of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    /// Which finger, less than `MAX_TOUCHES`.
    pub id: u8,
    /// From the left and top edge of the screen aimed at, 0 to 65535.
    pub x: u16,
    pub y: u16,
    pub phase: TouchPhase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    Unsupported,
    /// The OS refused the event.
    Rejected,
    /// The OS took only the start of a batch, so a key may be left down.
    Partial,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "このOSの入力操作には対応していません",
            Self::Rejected => "OSが入力操作を受け付けませんでした",
            Self::Partial => "OSが入力操作の一部しか受け付けませんでした",
        })
    }
}

impl std::error::Error for InputError {}

pub trait InputBackend: Send {
    fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError>;
    fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError>;
    /// 120 is one notch, +y is wheel up, +x is right.
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError>;
    fn key(&mut self, k: Key, down: bool) -> Result<(), InputError>;
    /// One step of zooming, 120 to a wheel notch and + to zoom in. The primary
    /// modifier is pressed and released within the call, with nothing able to
    /// come between; after `Partial` it may still be down.
    fn zoom(&mut self, delta: i32) -> Result<(), InputError>;
    /// Where `pen` and `touch` go from now on; with `None` neither is called.
    /// Only told while no finger is there. A pen that is there goes with the
    /// old screen, without being lifted.
    fn aim(&mut self, aim: Option<Aim>);
    /// A pen over or on the screen aimed at, never `PenPhase::Leave`. After an
    /// error it has left.
    fn pen(&mut self, sample: PenSample) -> Result<(), InputError>;
    /// Lifts the pen and takes it away, whatever it takes; nothing if it is not
    /// there.
    fn pen_leave(&mut self);
    /// Every finger that is touching the screen aimed at, as Windows needs all
    /// of them each time; one that has not changed is a `Move`. After an error
    /// no finger is touching.
    fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError>;
    /// Takes every finger away, as if it had never meant to touch. Cannot
    /// fail; nothing if no finger is touching.
    fn touch_cancel(&mut self);
    /// The clipboard, for the thread that pastes.
    fn clipboard(&self) -> Box<dyn Clipboard> {
        Box::new(clipboard::NoClipboard)
    }
}

/// The main screen, to aim at while no other is chosen.
pub fn main_aim() -> Option<Aim> {
    #[cfg(target_os = "windows")]
    return windows::main_aim();
    // Without a backend there is no screen to ask about; this stands in, so
    // that the development server and its tests hear of pens and fingers.
    #[cfg(not(target_os = "windows"))]
    Some(Aim {
        screen: Area {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
        origin: (0, 0),
    })
}

/// Width / height of the primary screen.
pub fn screen_aspect() -> f64 {
    #[cfg(target_os = "windows")]
    if let (width @ 1.., height @ 1..) = windows::screen_size() {
        return f64::from(width) / f64::from(height);
    }
    16.0 / 9.0
}

/// The real input backend of this OS.
pub fn platform_backend() -> Box<dyn InputBackend> {
    #[cfg(target_os = "windows")]
    return Box::<windows::WindowsBackend>::default();
    #[cfg(not(target_os = "windows"))]
    return Box::new(unsupported::Unsupported);
}
