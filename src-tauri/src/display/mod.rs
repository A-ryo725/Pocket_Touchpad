//! The extra monitor: when it is there, how large and where. What of that
//! needs no OS is here.

pub mod driver;
pub mod keeper;
mod layout;
#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use self::windows::{driver, helper, install, remove};
pub use layout::{
    changes, mending, nearest, new_origin, other_monitors, place, retried, to_main, ways,
    with_virtual, Kept, Mending, Rate, Setting, Signal, Way, SIZES,
};
#[cfg(not(windows))]
pub use unsupported::{driver, helper, install, remove};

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
