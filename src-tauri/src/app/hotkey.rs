//! The global hotkeys: the pause, and opening the window.

use serde::Deserialize;
use tauri::AppHandle;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

use crate::config::{Hotkey, KeyCombo, Settings};
use crate::input::{Key, TargetOs};

/// What a hotkey is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Pause,
    Open,
}

impl Role {
    pub const ALL: [Self; 2] = [Self::Pause, Self::Open];

    pub fn other(self) -> Self {
        match self {
            Self::Pause => Self::Open,
            Self::Open => Self::Pause,
        }
    }

    pub fn of(self, settings: &Settings) -> &Hotkey {
        match self {
            Self::Pause => &settings.pause_hotkey,
            Self::Open => &settings.open_hotkey,
        }
    }

    pub fn of_mut(self, settings: &mut Settings) -> &mut Hotkey {
        match self {
            Self::Pause => &mut settings.pause_hotkey,
            Self::Open => &mut settings.open_hotkey,
        }
    }
}

/// What the controller needs of the OS. Both calls are made on the main thread.
pub trait Hotkeys {
    /// Fails if another program has the combination.
    fn register(&self, combo: &KeyCombo) -> Result<(), String>;
    fn unregister(&self, combo: &KeyCombo);
}

/// The registration of the OS, through the plugin.
pub struct PluginHotkeys(pub AppHandle);

impl Hotkeys for PluginHotkeys {
    fn register(&self, combo: &KeyCombo) -> Result<(), String> {
        let shortcut = global(combo).ok_or("unknown key")?;
        self.0
            .global_shortcut()
            .register(shortcut)
            .map_err(|error| error.to_string())
    }

    fn unregister(&self, combo: &KeyCombo) {
        if let Some(shortcut) = global(combo) {
            // Failing means it is not registered, which is what was wanted.
            let _ = self.0.global_shortcut().unregister(shortcut);
        }
    }
}

/// The combination as the plugin names it. `Key` uses its names for the keys.
pub(super) fn global(combo: &KeyCombo) -> Option<Shortcut> {
    let code: Code = format!("{:?}", combo.key).parse().ok()?;
    let os = TargetOs::current();
    let mut modifiers = Modifiers::empty();
    for modifier in &combo.modifiers {
        modifiers |= match modifier.key(os) {
            Key::ControlLeft => Modifiers::CONTROL,
            Key::AltLeft => Modifiers::ALT,
            Key::ShiftLeft => Modifiers::SHIFT,
            _ => Modifiers::SUPER,
        };
    }
    Some(Shortcut::new(Some(modifiers), code))
}

#[cfg(test)]
mod tests {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

    use super::*;
    use crate::input::Modifier;

    fn combo(modifiers: &[Modifier], key: Key) -> KeyCombo {
        KeyCombo {
            modifiers: modifiers.to_vec(),
            key,
        }
    }

    #[test]
    fn combinations_are_named_to_the_os_as_the_window_records_them() {
        use Modifier::{Alt, Ctrl, Meta, Primary, Shift};
        let primary = if cfg!(target_os = "macos") {
            Modifiers::SUPER
        } else {
            Modifiers::CONTROL
        };
        for (given, modifiers, code) in [
            (
                combo(&[Ctrl, Alt], Key::KeyP),
                Some(Modifiers::CONTROL | Modifiers::ALT),
                Code::KeyP,
            ),
            (
                combo(&[Meta, Shift], Key::Digit1),
                Some(Modifiers::SUPER | Modifiers::SHIFT),
                Code::Digit1,
            ),
            (
                combo(&[Primary], Key::BracketLeft),
                Some(primary),
                Code::BracketLeft,
            ),
            (combo(&[], Key::F13), None, Code::F13),
        ] {
            assert_eq!(
                global(&given),
                Some(Shortcut::new(modifiers, code)),
                "{given:?}"
            );
        }
        for key in [
            Key::ArrowUp,
            Key::PageDown,
            Key::Space,
            Key::AudioVolumeUp,
            Key::MediaTrackPrevious,
            Key::BrowserBack,
        ] {
            assert!(global(&combo(&[Ctrl], key)).is_some(), "{key:?}");
        }
    }
}
