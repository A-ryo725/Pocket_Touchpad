mod engine;
mod keys;
#[cfg(not(target_os = "windows"))]
mod unsupported;
#[cfg(target_os = "windows")]
mod windows;

use std::fmt;

pub use engine::{InputEngine, Navigation, Tuning};
pub use keys::{Key, Modifier, TargetOs};

pub use crate::protocol::MouseButton;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    Unsupported,
    /// The OS refused the event.
    Rejected,
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "このOSの入力操作には対応していません",
            Self::Rejected => "OSが入力操作を受け付けませんでした",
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
}

/// The real input backend of this OS.
pub fn platform_backend() -> Box<dyn InputBackend> {
    #[cfg(target_os = "windows")]
    return Box::new(windows::WindowsBackend);
    #[cfg(not(target_os = "windows"))]
    return Box::new(unsupported::Unsupported);
}
