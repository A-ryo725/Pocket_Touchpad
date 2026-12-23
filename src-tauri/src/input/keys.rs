use serde::{Deserialize, Serialize};

/// Physical keys, named and serialized as `KeyboardEvent.code`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Key {
    KeyA,
    KeyB,
    KeyC,
    KeyD,
    KeyE,
    KeyF,
    KeyG,
    KeyH,
    KeyI,
    KeyJ,
    KeyK,
    KeyL,
    KeyM,
    KeyN,
    KeyO,
    KeyP,
    KeyQ,
    KeyR,
    KeyS,
    KeyT,
    KeyU,
    KeyV,
    KeyW,
    KeyX,
    KeyY,
    KeyZ,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    F13,
    F14,
    F15,
    F16,
    F17,
    F18,
    F19,
    F20,
    F21,
    F22,
    F23,
    F24,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Insert,
    Delete,
    Backspace,
    Tab,
    Enter,
    Escape,
    Space,
    Minus,
    Equal,
    Comma,
    Period,
    Slash,
    Semicolon,
    BracketLeft,
    BracketRight,
    AudioVolumeUp,
    AudioVolumeDown,
    AudioVolumeMute,
    MediaPlayPause,
    MediaTrackNext,
    MediaTrackPrevious,
    BrowserBack,
    BrowserForward,
    ControlLeft,
    ShiftLeft,
    AltLeft,
    MetaLeft,
}

impl Key {
    /// F1 to F24.
    pub fn is_function(self) -> bool {
        (Self::F1 as u8..=Self::F24 as u8).contains(&(self as u8))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Modifier {
    /// Ctrl on Windows, Cmd on macOS.
    Primary,
    Ctrl,
    Alt,
    Shift,
    Meta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetOs {
    Windows,
    MacOs,
}

impl TargetOs {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Windows
        }
    }
}

impl Modifier {
    pub fn key(self, os: TargetOs) -> Key {
        match self {
            Self::Primary if os == TargetOs::MacOs => Key::MetaLeft,
            Self::Primary | Self::Ctrl => Key::ControlLeft,
            Self::Alt => Key::AltLeft,
            Self::Shift => Key::ShiftLeft,
            Self::Meta => Key::MetaLeft,
        }
    }
}
