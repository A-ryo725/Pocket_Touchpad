use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::input::{Key, Modifier, TargetOs};

/// A combination the PC listens for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyCombo {
    pub modifiers: Vec<Modifier>,
    pub key: Key,
}

impl KeyCombo {
    /// A key typed by itself would be lost to every program, so it takes a
    /// modifier, unless it is a function key.
    fn usable(&self) -> bool {
        use Key::{AltLeft, ControlLeft, MetaLeft, ShiftLeft};
        if matches!(self.key, ControlLeft | ShiftLeft | AltLeft | MetaLeft) {
            return false;
        }
        !self.modifiers.is_empty() || self.key.is_function()
    }

    /// Whether the two are pressed with the same keys on `os`.
    pub fn same_keys(&self, other: &Self, os: TargetOs) -> bool {
        let held = |combo: &Self| {
            let keys: Vec<Key> = combo.modifiers.iter().map(|m| m.key(os)).collect();
            [
                Key::ControlLeft,
                Key::AltLeft,
                Key::ShiftLeft,
                Key::MetaLeft,
            ]
            .map(|key| keys.contains(&key))
        };
        self.key == other.key && held(self) == held(other)
    }
}

/// A global hotkey of the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub enabled: bool,
    #[serde(flatten)]
    pub combo: KeyCombo,
}

impl Hotkey {
    /// Pauses input and takes it up again.
    pub fn pause_default() -> Self {
        Self::ctrl_alt(Key::KeyP)
    }

    /// Opens the window with the QR code.
    pub fn open_default() -> Self {
        Self::ctrl_alt(Key::KeyO)
    }

    fn ctrl_alt(key: Key) -> Self {
        Self {
            enabled: true,
            combo: KeyCombo {
                modifiers: vec![Modifier::Ctrl, Modifier::Alt],
                key,
            },
        }
    }

    /// `default` gives the keys if these cannot be used.
    pub(super) fn sanitized(mut self, default: Self) -> Self {
        let mut seen = Vec::new();
        self.combo.modifiers.retain(|m| {
            let new = !seen.contains(m);
            seen.push(*m);
            new
        });
        if !self.combo.usable() {
            self.combo = default.combo;
        }
        self
    }

    /// One that cannot be read, as one from a newer version may not, takes the
    /// default, so that it does not cost the rest of the file.
    fn read<'de, D: Deserializer<'de>>(deserializer: D, default: Self) -> Result<Self, D::Error> {
        let given = Value::deserialize(deserializer)?;
        Ok(Self::deserialize(given).unwrap_or(default))
    }
}

pub(super) fn read_pause<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Hotkey, D::Error> {
    Hotkey::read(deserializer, Hotkey::pause_default())
}

pub(super) fn read_open<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Hotkey, D::Error> {
    Hotkey::read(deserializer, Hotkey::open_default())
}
