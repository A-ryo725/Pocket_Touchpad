use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::input::{Key, Modifier};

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
}

/// The global hotkey of the app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    pub enabled: bool,
    #[serde(flatten)]
    pub combo: KeyCombo,
}

impl Hotkey {
    /// Opens the window with the QR code.
    pub fn open_default() -> Self {
        Self {
            enabled: true,
            combo: KeyCombo {
                modifiers: vec![Modifier::Ctrl, Modifier::Alt],
                key: Key::KeyO,
            },
        }
    }

    /// Keys that cannot be used give way to the default ones.
    pub(super) fn sanitized(mut self) -> Self {
        let mut seen = Vec::new();
        self.combo.modifiers.retain(|m| {
            let new = !seen.contains(m);
            seen.push(*m);
            new
        });
        if !self.combo.usable() {
            self.combo = Self::open_default().combo;
        }
        self
    }
}

/// One that cannot be read, as one from a newer version may not, takes the
/// default, so that it does not cost the rest of the file.
pub(super) fn read_open<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Hotkey, D::Error> {
    let given = Value::deserialize(deserializer)?;
    Ok(Hotkey::deserialize(given).unwrap_or_else(|_| Hotkey::open_default()))
}
