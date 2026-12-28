//! The extra monitor: when it is there, how large and where. What of that
//! needs no OS is here.

pub mod driver;
pub mod keeper;
mod layout;
mod owned;
mod retries;
#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod windows;
mod worker;

pub use owned::{Owned, GONE_AFTER};
pub use worker::{Display, Hold, News};

#[cfg(windows)]
pub use self::windows::{driver, helper, install, platform_monitors, remove};
pub use layout::{
    changes, fitting, laid_out, mending, nearest, new_origin, other_monitors, place, retried,
    to_main, ways, with_virtual, worth_widening, Kept, Listed, Mending, Rate, Setting, Signal, Way,
    SIZES,
};
#[cfg(not(windows))]
pub use unsupported::{driver, helper, install, platform_monitors, remove};

/// Width and height in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Where a screen is on the desktop, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The screen to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// As GDI and DXGI call it, `\\.\DISPLAY3`. None is the main screen.
    pub name: Option<String>,
    pub area: Area,
}

/// How the screens make up the desktop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub main: Area,
    /// The top left of the virtual desktop, which positions for touches and the
    /// pen are counted from.
    pub origin: (i32, i32),
    /// The extra monitor, while it is on the desktop.
    pub extra: Option<Shown>,
}

/// The screens as just read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    pub layout: Layout,
    /// Whether a monitor is on the desktop that `detach` would take off.
    pub ours: bool,
}

/// The extra monitor and the screens beside it, as the OS has them. Every call
/// may take seconds, so only the worker's thread makes them.
pub trait Monitors: Send {
    /// Puts a monitor for a tablet with a screen of the size `view` on the
    /// desktop, at `at` if it fits there, and gives the screen to show. An error
    /// says why in words for the user. After one, no monitor is left on the
    /// desktop unless it could not be taken off again, which `look` shows.
    fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String>;
    /// Takes off what may be taken off. Nothing there is not an error.
    fn detach(&mut self) -> Result<(), String>;
    /// Takes off what an earlier run that was cut short left on the desktop,
    /// and only where the driver is PocketPad's own.
    fn tidy(&mut self) -> Result<(), String>;
    /// The screens as they are now, or `None` where they cannot be read, which
    /// says nothing about what is gone.
    fn look(&self) -> Option<Look>;
    /// Has `changed` called, from any thread, whenever the screens may have
    /// changed, for as long as this lives.
    fn watch(&mut self, changed: Box<dyn Fn() + Send>);
}
