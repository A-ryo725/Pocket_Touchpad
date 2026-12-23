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

/// The global hotkey that pauses input and takes it up again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PauseHotkey {
    pub enabled: bool,
    #[serde(flatten)]
    pub combo: KeyCombo,
}

impl Default for PauseHotkey {
    fn default() -> Self {
        Self {
            enabled: true,
            combo: KeyCombo {
                modifiers: vec![Modifier::Ctrl, Modifier::Alt],
                key: Key::KeyP,
            },
        }
    }
}

impl PauseHotkey {
    pub(super) fn sanitized(mut self) -> Self {
        let mut seen = Vec::new();
        self.combo.modifiers.retain(|m| {
            let new = !seen.contains(m);
            seen.push(*m);
            new
        });
        if !self.combo.usable() {
            self.combo = Self::default().combo;
        }
        self
    }
}

/// One that cannot be read, as one from a newer version may not, takes the
/// default, so that it does not cost the rest of the file.
impl<'de> Deserialize<'de> for PauseHotkey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Given {
            enabled: bool,
            #[serde(flatten)]
            combo: KeyCombo,
        }
        let given = Value::deserialize(deserializer)?;
        Ok(match Given::deserialize(given) {
            Ok(Given { enabled, combo }) => Self { enabled, combo },
            Err(_) => Self::default(),
        })
    }
}
