//! Shows a screen of this PC on the tablet, over a connection of its own.
//! Input neither waits for it nor shares a lock with it.

#[cfg(any(windows, test))]
mod geometry;
#[cfg(any(windows, test))]
mod pace;
mod stream;
#[cfg(not(windows))]
mod unsupported;
#[cfg(windows)]
mod windows;

#[cfg(all(windows, test))]
pub(crate) use self::windows::filmed;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Instant;

use tokio::sync::mpsc;

pub use stream::{Event, Mirror};

/// The most that is sent, which is also where it starts.
pub const MAX_BITS_PER_SECOND: u32 = 10_000_000;

/// One picture as H.264, in Annex B form.
pub struct Picture {
    pub data: Vec<u8>,
    /// When the screen came to look like this.
    pub at: Instant,
}

/// What is asked of whoever makes the pictures.
pub struct Wanted {
    key: AtomicBool,
    stop: AtomicBool,
    bits: AtomicU32,
    screen: Option<String>,
}

impl Default for Wanted {
    fn default() -> Self {
        Self {
            key: AtomicBool::new(true),
            stop: AtomicBool::new(false),
            bits: AtomicU32::new(MAX_BITS_PER_SECOND),
            screen: None,
        }
    }
}

impl Wanted {
    /// Which screen to film, as GDI and DXGI call it; None is the main one.
    pub fn screen(&self) -> Option<&str> {
        self.screen.as_deref()
    }

    /// Whether a picture that needs no earlier one is due. Asking settles it.
    pub fn take_key(&self) -> bool {
        self.key.swap(false, Ordering::Relaxed)
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn bits_per_second(&self) -> u32 {
        self.bits.load(Ordering::Relaxed)
    }
}

/// Where the pictures go. It holds one, so that none grows old waiting.
pub struct Pictures(mpsc::Sender<Picture>);

impl Pictures {
    /// Whether the last picture is on its way. To be asked before encoding, as
    /// an encoded picture cannot be left out: the next builds on it.
    pub fn ready(&self) -> bool {
        self.0.capacity() > 0
    }

    /// `false` once nobody takes them any more.
    pub fn send(&self, picture: Picture) -> bool {
        self.0.blocking_send(picture).is_ok()
    }
}

/// Makes the pictures. Called on a thread of its own once the tablet is ready,
/// and returns when `Wanted::stopped`. The error is shown to the user.
pub type Source = Arc<dyn Fn(&Wanted, &Pictures) -> Result<(), String> + Send + Sync>;

/// The real screens of this PC.
pub fn platform_source() -> Source {
    #[cfg(windows)]
    return windows::source();
    #[cfg(not(windows))]
    unsupported::source()
}
