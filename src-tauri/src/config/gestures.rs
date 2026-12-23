use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::input::{Key, Modifier, TargetOs};
use crate::protocol::Gesture;

/// What a three finger gesture does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Action {
    #[serde(rename = "none")]
    Nothing,
    MiddleClick,
    /// Held by value, so it works on after leaving the shortcut list.
    Shortcut {
        label: String,
        modifiers: Vec<Modifier>,
        key: Key,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Gestures {
    pub swipe_up: Action,
    pub swipe_down: Action,
    pub swipe_left: Action,
    pub swipe_right: Action,
    pub tap: Action,
}

impl Gestures {
    pub fn for_os(os: TargetOs) -> Self {
        use Modifier::{Alt, Ctrl, Meta, Primary};

        let shortcut = |label: &str, modifiers: &[Modifier], key| Action::Shortcut {
            label: label.to_string(),
            modifiers: modifiers.to_vec(),
            key,
        };
        let (task_view, desktop, switch) = if os == TargetOs::MacOs {
            (
                shortcut("タスクビュー", &[Ctrl], Key::ArrowUp),
                shortcut("デスクトップ表示", &[], Key::F11),
                shortcut("アプリ切替", &[Primary], Key::Tab),
            )
        } else {
            (
                shortcut("タスクビュー", &[Meta], Key::Tab),
                shortcut("デスクトップ表示", &[Meta], Key::KeyD),
                shortcut("アプリ切替", &[Alt], Key::Tab),
            )
        };
        Self {
            swipe_up: task_view,
            swipe_down: desktop,
            // Both the same: once switches, and again switches back.
            swipe_left: switch.clone(),
            swipe_right: switch,
            tap: Action::MiddleClick,
        }
    }

    pub fn get(&self, gesture: Gesture) -> &Action {
        match gesture {
            Gesture::SwipeUp => &self.swipe_up,
            Gesture::SwipeDown => &self.swipe_down,
            Gesture::SwipeLeft => &self.swipe_left,
            Gesture::SwipeRight => &self.swipe_right,
            Gesture::Tap => &self.tap,
        }
    }

    pub(super) fn actions_mut(&mut self) -> [&mut Action; 5] {
        [
            &mut self.swipe_up,
            &mut self.swipe_down,
            &mut self.swipe_left,
            &mut self.swipe_right,
            &mut self.tap,
        ]
    }
}

impl Default for Gestures {
    fn default() -> Self {
        Self::for_os(TargetOs::current())
    }
}

/// An action that is missing or unknown, as one from a newer version would be,
/// takes its default, so that it does not cost the rest of the file.
impl<'de> Deserialize<'de> for Gestures {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let given = Value::deserialize(deserializer)?;
        let mut gestures = Self::default();
        let names = ["swipeUp", "swipeDown", "swipeLeft", "swipeRight", "tap"];
        for (name, action) in names.into_iter().zip(gestures.actions_mut()) {
            if let Some(Ok(known)) = given.get(name).map(Action::deserialize) {
                *action = known;
            }
        }
        Ok(gestures)
    }
}
