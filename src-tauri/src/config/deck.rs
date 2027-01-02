use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::images::{read_image, ImageId};
use super::{tidy_label, tidy_text, KeyCombo, MAX_LABEL_CHARS};
use crate::apps::App;
use crate::input::{Key, Modifier};

pub const LAYOUTS: usize = 3;
pub const SLOTS: usize = 12;
pub const COLUMNS: usize = 3;
pub const MAX_ROLES: usize = 4;
const MAX_NAME_CHARS: usize = 10;
const MAX_TEXT_CHARS: usize = 1000;

/// The neighbor a button joins with to cover two cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Join {
    Right,
    Below,
}

/// A `join` in the settings. A broken or unknown value is as none, so that the
/// button itself is kept.
fn read_join<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Join>, D::Error> {
    let given = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(given).ok())
}

/// Which layout a button or the dial's center switches to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutTarget {
    /// The next layout in order (0 -> 1 -> 2 -> 0).
    Next,
    /// A specific layout by index (0..LAYOUTS).
    Index(u8),
}

impl LayoutTarget {
    pub fn valid_from(self, current: usize) -> bool {
        match self {
            Self::Next => true,
            Self::Index(at) => usize::from(at) < LAYOUTS && usize::from(at) != current,
        }
    }

    pub fn resolve(self, current: u8) -> u8 {
        match self {
            Self::Next => (current + 1) % LAYOUTS as u8,
            Self::Index(at) => at,
        }
    }
}

impl Serialize for LayoutTarget {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match *self {
            Self::Next => serializer.serialize_str("next"),
            Self::Index(at) => serializer.serialize_u8(at),
        }
    }
}

impl<'de> Deserialize<'de> for LayoutTarget {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Value::deserialize(deserializer)? {
            Value::String(s) if s == "next" => Ok(Self::Next),
            Value::Number(n) => n
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .map(Self::Index)
                .ok_or_else(|| serde::de::Error::custom("invalid layout target")),
            _ => Err(serde::de::Error::custom("invalid layout target")),
        }
    }
}

/// The layouts of the left-hand device, of which the PC chooses one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Deck {
    /// The layout the phone shows, from 0.
    pub selected: u8,
    pub layouts: [DeckLayout; LAYOUTS],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeckLayout {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<ImageId>,
    /// What the dial can do, one role at a time.
    pub dial: Vec<Role>,
    /// What tapping the center of the dial switches to; `None` cycles dial roles.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dial_center: Option<LayoutTarget>,
    /// Row by row; the place in the list is the place on the screen.
    pub buttons: [Option<DeckButton>; SLOTS],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeckButton {
    pub label: String,
    #[serde(
        default,
        deserialize_with = "read_image",
        skip_serializing_if = "Option::is_none"
    )]
    pub image: Option<ImageId>,
    #[serde(
        default,
        deserialize_with = "read_join",
        skip_serializing_if = "Option::is_none"
    )]
    pub join: Option<Join>,
    #[serde(flatten)]
    pub press: Press,
}

/// What a button does. The file tells the four apart by their fields, and takes
/// one with the fields of several for the first of them here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Press {
    /// Opened once; never sent to the phone.
    App {
        /// Shared, so that pressing the button copies nothing.
        app: Arc<App>,
    },
    /// Pasted once; never sent to the phone.
    Text {
        /// Shared, so that pressing the button copies nothing.
        text: Arc<str>,
    },
    /// Switches the active deck layout once; never sent to the phone.
    SwitchLayout { layout: LayoutTarget },
    Keys {
        modifiers: Vec<Modifier>,
        key: Key,
        /// Down for as long as it is touched, instead of pressed once.
        hold: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Role {
    pub label: String,
    #[serde(
        default,
        deserialize_with = "read_image",
        skip_serializing_if = "Option::is_none"
    )]
    pub image: Option<ImageId>,
    #[serde(flatten)]
    pub turn: Turn,
}

/// What one step of the dial does.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Turn {
    Scroll,
    ScrollSideways,
    Zoom,
    Keys { right: KeyCombo, left: KeyCombo },
}

impl Default for Deck {
    fn default() -> Self {
        use Key::*;
        use Modifier::{Alt, Ctrl, Meta, Primary, Shift};

        let keyed = |label: &str, modifiers: &[Modifier], key, hold| {
            Some(DeckButton {
                label: label.to_string(),
                image: None,
                join: None,
                press: Press::Keys {
                    modifiers: modifiers.to_vec(),
                    key,
                    hold,
                },
            })
        };
        let button = |label, modifiers, key| keyed(label, modifiers, key, false);
        let held = |label, key| keyed(label, &[], key, true);
        let role = |label: &str, turn| Role {
            label: label.to_string(),
            image: None,
            turn,
        };
        let combo = |modifiers: &[Modifier], key| KeyCombo {
            modifiers: modifiers.to_vec(),
            key,
        };
        let keys = |label, right, left| role(label, Turn::Keys { right, left });
        let zoom = role("ズーム", Turn::Zoom);
        let scroll = role("スクロール", Turn::Scroll);
        let volume = keys(
            "音量",
            combo(&[], AudioVolumeUp),
            combo(&[], AudioVolumeDown),
        );

        let drawing = DeckLayout {
            name: "お絵かき".to_string(),
            background: None,
            dial: vec![
                zoom.clone(),
                keys(
                    "ブラシサイズ",
                    combo(&[], BracketRight),
                    combo(&[], BracketLeft),
                ),
                keys(
                    "元に戻す／やり直す",
                    combo(&[Primary, Shift], KeyZ),
                    combo(&[Primary], KeyZ),
                ),
                scroll.clone(),
            ],
            dial_center: None,
            buttons: [
                button("元に戻す", &[Primary], KeyZ),
                button("やり直す", &[Primary, Shift], KeyZ),
                button("保存", &[Primary], KeyS),
                button("コピー", &[Primary], KeyC),
                button("貼り付け", &[Primary], KeyV),
                button("選択解除", &[Primary], KeyD),
                button("ブラシ", &[], KeyB),
                button("消しゴム", &[], KeyE),
                held("Alt", AltLeft),
                held("Space", Space),
                held("Shift", ShiftLeft),
                held("Ctrl", ControlLeft),
            ],
        };
        let video = DeckLayout {
            name: "動画編集".to_string(),
            background: None,
            dial: vec![
                keys("コマ送り", combo(&[], ArrowRight), combo(&[], ArrowLeft)),
                zoom.clone(),
                role("横スクロール", Turn::ScrollSideways),
                volume.clone(),
            ],
            dial_center: None,
            buttons: [
                button("元に戻す", &[Primary], KeyZ),
                button("やり直す", &[Primary, Shift], KeyZ),
                button("保存", &[Primary], KeyS),
                button("コピー", &[Primary], KeyC),
                button("貼り付け", &[Primary], KeyV),
                button("削除", &[], Delete),
                button("先頭へ", &[], Home),
                button("再生/停止", &[], Space),
                button("末尾へ", &[], End),
                held("Shift", ShiftLeft),
                held("Ctrl", ControlLeft),
                held("Alt", AltLeft),
            ],
        };
        let daily = DeckLayout {
            name: "普段使い".to_string(),
            background: None,
            dial: vec![
                volume,
                scroll,
                zoom,
                keys(
                    "元に戻す／やり直す",
                    combo(&[Primary], KeyY),
                    combo(&[Primary], KeyZ),
                ),
            ],
            dial_center: None,
            buttons: [
                button("元に戻す", &[Primary], KeyZ),
                button("やり直す", &[Primary], KeyY),
                button("切り取り", &[Primary], KeyX),
                button("コピー", &[Primary], KeyC),
                button("貼り付け", &[Primary], KeyV),
                button("画面の切り取り", &[Meta, Shift], KeyS),
                button("前のタブ", &[Ctrl, Shift], Tab),
                button("次のタブ", &[Ctrl], Tab),
                button("アプリ切替", &[Alt], Tab),
                button("デスクトップ", &[Meta], KeyD),
                button("再生/停止", &[], MediaPlayPause),
                button("ミュート", &[], AudioVolumeMute),
            ],
        };
        Self {
            selected: 0,
            layouts: [drawing, video, daily],
        }
    }
}

impl Deck {
    /// Brings values from a file or the UI within what there is room for.
    pub(super) fn sanitized(mut self) -> Self {
        let presets = Self::default().layouts;
        for (number, layout) in (1..).zip(&mut self.layouts) {
            tidy_text(&mut layout.name, MAX_NAME_CHARS, || format!("配置{number}"));
        }
        let names: [String; LAYOUTS] = std::array::from_fn(|i| self.layouts[i].name.clone());
        for ((index, layout), preset) in self.layouts.iter_mut().enumerate().zip(presets) {
            layout.dial.truncate(MAX_ROLES);
            // A dial that does nothing could not be turned to anything else.
            if layout.dial.is_empty() {
                layout.dial = preset.dial;
            }
            for role in &mut layout.dial {
                // The names of the settings window, not that of a key.
                let kind = match role.turn {
                    Turn::Keys { .. } => "キー",
                    Turn::Scroll => "スクロール",
                    Turn::ScrollSideways => "横スクロール",
                    Turn::Zoom => "ズーム",
                };
                tidy_text(&mut role.label, MAX_LABEL_CHARS, || kind.to_string());
            }
            if layout
                .dial_center
                .is_some_and(|target| !target.valid_from(index))
            {
                layout.dial_center = None;
            }
            for slot in &mut layout.buttons {
                if slot.as_mut().is_some_and(|button| !button.tidy(index, &names)) {
                    *slot = None;
                }
            }
            // Clear invalid joins in slot order without discarding covered button data.
            let mut hidden = [false; SLOTS];
            for at in 0..SLOTS {
                if hidden[at] {
                    if let Some(button) = &mut layout.buttons[at] {
                        button.join = None;
                    }
                    continue;
                }
                let Some(join) = layout.buttons[at].as_ref().and_then(|b| b.join) else {
                    continue;
                };
                let other = partner(at, join);
                let invalid = other.is_none_or(|other| {
                    hidden[other]
                        || layout.buttons[other]
                            .as_ref()
                            .is_some_and(|b| b.join.is_some())
                });
                if invalid {
                    layout.buttons[at].as_mut().unwrap().join = None;
                } else {
                    hidden[other.unwrap()] = true;
                }
            }
        }
        self
    }
}

fn partner(at: usize, join: Join) -> Option<usize> {
    match join {
        Join::Right => (!(at + 1).is_multiple_of(COLUMNS)).then_some(at + 1),
        Join::Below => (at + COLUMNS < SLOTS).then_some(at + COLUMNS),
    }
}

impl DeckButton {
    /// False if there is nothing left for it to do.
    fn tidy(&mut self, layout_index: usize, names: &[String; LAYOUTS]) -> bool {
        match &mut self.press {
            Press::App { app } => {
                let app = Arc::make_mut(app);
                if !app.tidy() {
                    return false;
                }
                // An icon that is gone is no longer the one to be replaced.
                app.icon &= self.image.is_some();
                tidy_text(&mut self.label, MAX_LABEL_CHARS, || {
                    let cut: String = app.name.chars().take(MAX_LABEL_CHARS).collect();
                    cut.trim_end().to_string()
                });
            }
            Press::SwitchLayout { layout } => {
                if !layout.valid_from(layout_index) {
                    return false;
                }
                let fallback = match *layout {
                    LayoutTarget::Next => "次の配置".to_string(),
                    LayoutTarget::Index(at) => names[usize::from(at)].clone(),
                };
                tidy_text(&mut self.label, MAX_LABEL_CHARS, || fallback);
            }
            Press::Keys { key, .. } => tidy_label(&mut self.label, *key),
            Press::Text { text } => {
                *text = clean_text(text).into();
                // The first line with something on it, if there is one.
                let Some(line) = text.lines().map(str::trim).find(|line| !line.is_empty()) else {
                    return false;
                };
                tidy_text(&mut self.label, MAX_LABEL_CHARS, || {
                    let cut: String = line.chars().take(MAX_LABEL_CHARS).collect();
                    cut.trim_end().to_string()
                });
            }
        }
        true
    }
}

/// With `\n` as the only line end, no other control character but the tab, and
/// no longer than there is room for.
fn clean_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|&c| matches!(c, '\n' | '\t') || !c.is_control())
        .take(MAX_TEXT_CHARS)
        .collect()
}

impl DeckLayout {
    /// Whether `slot` lies under a joined button beside or above it.
    pub fn is_hidden(&self, slot: usize) -> bool {
        let from_left = !slot.is_multiple_of(COLUMNS)
            && self
                .buttons
                .get(slot - 1)
                .and_then(Option::as_ref)
                .is_some_and(|b| b.join == Some(Join::Right));
        let from_above = slot >= COLUMNS
            && self
                .buttons
                .get(slot - COLUMNS)
                .and_then(Option::as_ref)
                .is_some_and(|b| b.join == Some(Join::Below));
        from_left || from_above
    }

    /// The button shown in `slot`, or `None` if free or hidden under a joined button.
    pub fn visible_button(&self, slot: usize) -> Option<&DeckButton> {
        (!self.is_hidden(slot))
            .then(|| self.buttons.get(slot)?.as_ref())
            .flatten()
    }

    /// Takes over what can be read of `given`; the rest stays as it is.
    fn read(&mut self, given: &Value) {
        if let Some(name) = given.get("name").and_then(Value::as_str) {
            self.name = name.to_string();
        }
        if let Some(background) = given.get("background") {
            self.background = background.as_str().and_then(ImageId::parse);
        }
        if let Some(dial) = given.get("dial").and_then(Value::as_array) {
            self.dial = dial
                .iter()
                .enumerate()
                .filter_map(|(at, role)| {
                    Role::deserialize(role)
                        .ok()
                        .or_else(|| self.dial.get(at).cloned())
                })
                .collect();
        }
        if let Some(center) = given.get("dialCenter") {
            self.dial_center = LayoutTarget::deserialize(center).ok();
        }
        for (slot, button) in self.buttons.iter_mut().enumerate() {
            let given = given.get("buttons").and_then(|buttons| buttons.get(slot));
            if let Some(Ok(known)) = given.map(Option::<DeckButton>::deserialize) {
                *button = known;
            }
        }
    }
}

/// A part that is missing or unknown, as one from a newer version would be,
/// takes its default, so that it does not cost the rest of the file.
impl<'de> Deserialize<'de> for Deck {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let given = Value::deserialize(deserializer)?;
        let selected = given.get("selected").and_then(Value::as_u64);
        let mut deck = Self {
            selected: selected
                .filter(|&at| at < LAYOUTS as u64)
                .map_or(0, |at| at as u8),
            ..Self::default()
        };
        for (at, layout) in deck.layouts.iter_mut().enumerate() {
            if let Some(given) = given.get("layouts").and_then(|layouts| layouts.get(at)) {
                layout.read(given);
            }
        }
        Ok(deck)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::apps::App;

    type Row = (&'static str, &'static [Modifier], Key, bool);

    fn assert_buttons(layout: &DeckLayout, rows: [Row; SLOTS]) {
        for (slot, (button, (label, modifiers, key, hold))) in
            layout.buttons.iter().zip(rows).enumerate()
        {
            let expected = DeckButton {
                label: label.into(),
                image: None,
                join: None,
                press: Press::Keys {
                    modifiers: modifiers.to_vec(),
                    key,
                    hold,
                },
            };
            let case = format!("{} {}", layout.name, slot + 1);
            assert_eq!(button.as_ref(), Some(&expected), "{case}");
        }
    }

    fn role(label: &str, turn: Turn) -> Role {
        Role {
            label: label.into(),
            image: None,
            turn,
        }
    }

    fn combo(modifiers: &[Modifier], key: Key) -> KeyCombo {
        KeyCombo {
            modifiers: modifiers.to_vec(),
            key,
        }
    }

    fn keys(right: KeyCombo, left: KeyCombo) -> Turn {
        Turn::Keys { right, left }
    }

    #[test]
    fn defaults_are_the_three_of_the_design() {
        use Key::*;
        use Modifier::{Alt, Ctrl, Meta, Primary, Shift};

        let deck = Deck::default();
        let [drawing, video, daily] = &deck.layouts;
        assert_eq!(
            [&drawing.name, &video.name, &daily.name],
            ["お絵かき", "動画編集", "普段使い"]
        );
        assert_buttons(
            drawing,
            [
                ("元に戻す", &[Primary], KeyZ, false),
                ("やり直す", &[Primary, Shift], KeyZ, false),
                ("保存", &[Primary], KeyS, false),
                ("コピー", &[Primary], KeyC, false),
                ("貼り付け", &[Primary], KeyV, false),
                ("選択解除", &[Primary], KeyD, false),
                ("ブラシ", &[], KeyB, false),
                ("消しゴム", &[], KeyE, false),
                ("Alt", &[], AltLeft, true),
                ("Space", &[], Space, true),
                ("Shift", &[], ShiftLeft, true),
                ("Ctrl", &[], ControlLeft, true),
            ],
        );
        assert_buttons(
            video,
            [
                ("元に戻す", &[Primary], KeyZ, false),
                ("やり直す", &[Primary, Shift], KeyZ, false),
                ("保存", &[Primary], KeyS, false),
                ("コピー", &[Primary], KeyC, false),
                ("貼り付け", &[Primary], KeyV, false),
                ("削除", &[], Delete, false),
                ("先頭へ", &[], Home, false),
                ("再生/停止", &[], Space, false),
                ("末尾へ", &[], End, false),
                ("Shift", &[], ShiftLeft, true),
                ("Ctrl", &[], ControlLeft, true),
                ("Alt", &[], AltLeft, true),
            ],
        );
        assert_buttons(
            daily,
            [
                ("元に戻す", &[Primary], KeyZ, false),
                ("やり直す", &[Primary], KeyY, false),
                ("切り取り", &[Primary], KeyX, false),
                ("コピー", &[Primary], KeyC, false),
                ("貼り付け", &[Primary], KeyV, false),
                ("画面の切り取り", &[Meta, Shift], KeyS, false),
                ("前のタブ", &[Ctrl, Shift], Tab, false),
                ("次のタブ", &[Ctrl], Tab, false),
                ("アプリ切替", &[Alt], Tab, false),
                ("デスクトップ", &[Meta], KeyD, false),
                ("再生/停止", &[], MediaPlayPause, false),
                ("ミュート", &[], AudioVolumeMute, false),
            ],
        );

        let zoom = role("ズーム", Turn::Zoom);
        let scroll = role("スクロール", Turn::Scroll);
        let volume = role(
            "音量",
            keys(combo(&[], AudioVolumeUp), combo(&[], AudioVolumeDown)),
        );
        assert_eq!(
            drawing.dial,
            [
                zoom.clone(),
                role(
                    "ブラシサイズ",
                    keys(combo(&[], BracketRight), combo(&[], BracketLeft)),
                ),
                role(
                    "元に戻す／やり直す",
                    keys(combo(&[Primary, Shift], KeyZ), combo(&[Primary], KeyZ)),
                ),
                scroll.clone(),
            ]
        );
        assert_eq!(
            video.dial,
            [
                role(
                    "コマ送り",
                    keys(combo(&[], ArrowRight), combo(&[], ArrowLeft)),
                ),
                zoom.clone(),
                role("横スクロール", Turn::ScrollSideways),
                volume.clone(),
            ]
        );
        assert_eq!(
            daily.dial,
            [
                volume,
                scroll,
                zoom,
                role(
                    "元に戻す／やり直す",
                    keys(combo(&[Primary], KeyY), combo(&[Primary], KeyZ)),
                ),
            ]
        );
        assert_eq!(Deck::default().sanitized(), Deck::default());
    }

    #[test]
    fn the_file_holds_a_role_flat_and_a_free_slot_as_null() {
        let mut deck = Deck::default();
        deck.layouts[0].buttons[2] = None;
        let value = serde_json::to_value(&deck).unwrap();
        let drawing = &value["layouts"][0];
        assert_eq!(drawing["name"], json!("お絵かき"));
        assert_eq!(
            drawing["buttons"][1],
            json!({
                "label": "やり直す",
                "modifiers": ["primary", "shift"],
                "key": "KeyZ",
                "hold": false,
            })
        );
        assert_eq!(drawing["buttons"][2], json!(null));
        assert_eq!(
            drawing["dial"][0],
            json!({"label": "ズーム", "type": "zoom"})
        );
        assert_eq!(
            drawing["dial"][1],
            json!({
                "label": "ブラシサイズ",
                "type": "keys",
                "right": {"modifiers": [], "key": "BracketRight"},
                "left": {"modifiers": [], "key": "BracketLeft"},
            })
        );
        assert_eq!(
            value["layouts"][1]["dial"][2]["type"],
            json!("scrollSideways")
        );
        assert_eq!(Deck::deserialize(value).unwrap(), deck);
    }

    fn text_button(label: &str, text: &str) -> DeckButton {
        DeckButton {
            label: label.into(),
            image: None,
            join: None,
            press: Press::Text { text: text.into() },
        }
    }

    /// What is left of a text button once a file holding it has been read.
    fn tidied(label: &str, text: &str) -> Option<DeckButton> {
        let mut deck = Deck::default();
        deck.layouts[0].buttons[0] = Some(text_button(label, text));
        deck.sanitized().layouts[0].buttons[0].take()
    }

    #[test]
    fn a_text_button_is_a_label_and_a_text_in_the_file() {
        let mut deck = Deck::default();
        deck.layouts[2].buttons[11] = Some(text_button("あいさつ", "一行目\n二行目"));
        let value = serde_json::to_value(&deck).unwrap();
        assert_eq!(
            value["layouts"][2]["buttons"][11],
            json!({"label": "あいさつ", "text": "一行目\n二行目"})
        );
        assert_eq!(Deck::deserialize(value).unwrap(), deck);
    }

    #[test]
    fn a_button_with_both_a_text_and_a_key_is_a_text() {
        let mut value = serde_json::to_value(Deck::default()).unwrap();
        value["layouts"][0]["buttons"][0]["text"] = json!("こんにちは");
        let deck = Deck::deserialize(value).unwrap();
        assert_eq!(
            deck.layouts[0].buttons[0],
            Some(text_button("元に戻す", "こんにちは"))
        );
    }

    #[test]
    fn a_text_keeps_its_lines_and_tabs_and_no_other_control_characters() {
        assert_eq!(
            tidied("x", " a\r\nb\rc\n\n\td\0e\u{7}f\u{7f}g\u{85}h \n"),
            Some(text_button("x", " a\nb\nc\n\n\tdefgh \n"))
        );
    }

    #[test]
    fn a_text_is_cut_to_1000_characters() {
        let longest = "😀".repeat(1000);
        assert_eq!(tidied("x", &longest), Some(text_button("x", &longest)));
        assert_eq!(
            tidied("x", &format!("{longest}a")),
            Some(text_button("x", &longest))
        );
        // Counted after what is dropped.
        assert_eq!(
            tidied("x", &format!("\0\r\n{}", "あ".repeat(999))),
            Some(text_button("x", &format!("\n{}", "あ".repeat(999))))
        );
    }

    #[test]
    fn a_text_of_nothing_to_see_frees_the_slot() {
        for blank in ["", "   ", "\r\n\t\n", "\u{3000}\n ", "\0\u{1b}"] {
            assert_eq!(tidied("あいさつ", blank), None, "{blank:?}");
        }
    }

    #[test]
    fn a_text_button_without_a_name_is_named_after_its_first_line() {
        let text = format!("\n \t\n  {}  \nnext", "あ".repeat(30));
        assert_eq!(
            tidied(" ", &text),
            Some(text_button(&"あ".repeat(20), &text))
        );
        assert_eq!(tidied("", "短い "), Some(text_button("短い", "短い ")));
        assert_eq!(
            tidied(&"い".repeat(30), "x"),
            Some(text_button(&"い".repeat(20), "x"))
        );
    }

    #[test]
    fn a_selected_layout_that_is_none_of_the_three_is_the_first() {
        let mut deck = Deck::default();
        deck.layouts[1].name = "x".into();
        for given in [
            None,
            Some(json!(3)),
            Some(json!(9)),
            Some(json!(-1)),
            Some(json!("x")),
        ] {
            let mut value = serde_json::to_value(&deck).unwrap();
            match &given {
                Some(selected) => value["selected"] = selected.clone(),
                None => {
                    value.as_object_mut().unwrap().remove("selected");
                }
            }
            assert_eq!(Deck::deserialize(value).unwrap(), deck, "{given:?}");
        }

        deck.selected = 2;
        let value = serde_json::to_value(&deck).unwrap();
        assert_eq!(value["selected"], json!(2));
        assert_eq!(Deck::deserialize(value).unwrap(), deck);
    }

    #[test]
    fn counts_and_names_are_put_right() {
        let read = |value: Value| Deck::deserialize(value).unwrap().sanitized();
        let default = Deck::default();
        let button = json!({"label": "x", "modifiers": [], "key": "KeyA", "hold": false});
        let zoom = json!({"label": "z", "type": "zoom"});

        let deck = read(json!({"layouts": [
            {"name": "  あいうえおかきくけこさ ", "buttons": vec![button.clone(); 20], "dial": []},
            {"name": "  ", "dial": vec![zoom; 6]},
        ]}));
        let [first, second, third] = &deck.layouts;
        assert_eq!(first.name, "あいうえおかきくけこ");
        assert_eq!(second.name, "配置2");
        assert_eq!(third, &default.layouts[2]);
        assert!(first.buttons.iter().flatten().all(|b| b.label == "x"));
        assert_eq!(first.buttons.iter().flatten().count(), SLOTS);
        assert_eq!(first.dial, default.layouts[0].dial);
        assert_eq!(second.dial, vec![role("z", Turn::Zoom); MAX_ROLES]);
        assert_eq!(second.buttons, default.layouts[1].buttons);

        let many = read(json!({"layouts": vec![json!({"name": "a"}); 5]}));
        assert!(many.layouts.iter().all(|layout| layout.name == "a"));
        for not_a_deck in [json!(null), json!("all"), json!({"layouts": 3})] {
            assert_eq!(read(not_a_deck), default);
        }
    }

    #[test]
    fn buttons_and_roles_are_never_without_a_name() {
        let mut deck = Deck::default();
        let [drawing, video, _] = &mut deck.layouts;
        drawing.buttons[0].as_mut().unwrap().label = "  ".into();
        drawing.buttons[1].as_mut().unwrap().label = "あ".repeat(30);
        for role in drawing.dial.iter_mut().chain(&mut video.dial) {
            role.label = " ".into();
        }
        let deck = deck.sanitized();
        let [drawing, video, _] = &deck.layouts;
        assert_eq!(drawing.buttons[0].as_ref().unwrap().label, "KeyZ");
        assert_eq!(drawing.buttons[1].as_ref().unwrap().label, "あ".repeat(20));
        let labels = |layout: &DeckLayout| {
            layout
                .dial
                .iter()
                .map(|role| role.label.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(drawing), ["ズーム", "キー", "キー", "スクロール"]);
        assert_eq!(labels(video)[2], "横スクロール");
    }

    #[test]
    fn a_role_of_keys_without_a_name_is_not_named_after_a_key() {
        let mut deck = Deck::default();
        deck.layouts[0].dial[1].label = String::new();
        deck.layouts[2].dial[0].label = "\u{3000}".into();
        let deck = deck.sanitized();
        assert_eq!(deck.layouts[0].dial[1].label, "キー");
        assert_eq!(deck.layouts[2].dial[0].label, "キー");
    }

    #[test]
    fn join_and_background_are_omitted_when_absent_and_round_trip_when_present() {
        let mut deck = Deck::default();
        let bg = ImageId::parse(&"a".repeat(32)).unwrap();
        let first = &mut deck.layouts[0];
        first.background = Some(bg);
        first.buttons[0].as_mut().unwrap().join = Some(Join::Right);
        first.buttons[2].as_mut().unwrap().join = Some(Join::Below);
        let value = serde_json::to_value(&deck).unwrap();
        assert_eq!(value["layouts"][0]["background"], json!("a".repeat(32)));
        assert_eq!(value["layouts"][0]["buttons"][0]["join"], json!("right"));
        assert_eq!(value["layouts"][0]["buttons"][2]["join"], json!("below"));
        assert!(value["layouts"][0]["buttons"][1].get("join").is_none());
        assert!(value["layouts"][1].get("background").is_none());
        assert_eq!(Deck::deserialize(value).unwrap(), deck);
    }

    #[test]
    fn unknown_or_broken_join_and_background_become_none_without_losing_the_rest() {
        let original = Deck::default();
        for bad in [json!("left"), json!(5), json!(null), json!([])] {
            let mut value = serde_json::to_value(&original).unwrap();
            value["layouts"][0]["background"] = bad.clone();
            value["layouts"][0]["buttons"][0]["join"] = bad.clone();
            let loaded = Deck::deserialize(value).unwrap();
            assert_eq!(loaded, original, "{bad}");
        }
        // Invalid background also clears an existing default without dropping the layout.
        let mut value = serde_json::to_value(&original).unwrap();
        value["layouts"][0]["name"] = json!("custom");
        value["layouts"][0]["background"] = json!("not-an-id");
        let loaded = Deck::deserialize(value).unwrap();
        assert_eq!(loaded.layouts[0].name, "custom");
        assert_eq!(loaded.layouts[0].background, None);
    }

    #[test]
    fn invalid_joins_are_cleared_in_slot_order_keeping_hidden_contents() {
        let mut deck = Deck::default();
        let layout = &mut deck.layouts[0];
        for b in layout.buttons.iter_mut().flatten() {
            b.join = None;
        }
        // Right edge and bottom row joins overflow.
        for slot in [2, 5, 8, 11] {
            layout.buttons[slot].as_mut().unwrap().join = Some(Join::Right);
        }
        for slot in [9, 10] {
            layout.buttons[slot].as_mut().unwrap().join = Some(Join::Below);
        }
        let cleaned = deck.sanitized();
        for slot in [2, 5, 8, 9, 10, 11] {
            assert_eq!(
                cleaned.layouts[0].buttons[slot].as_ref().unwrap().join,
                None,
                "slot {slot}"
            );
        }

        // Partner already hidden: slot 1 Below hides 4, so slot 3 Right targeting 4 is cleared.
        let mut deck = Deck::default();
        let layout = &mut deck.layouts[0];
        layout.buttons[1].as_mut().unwrap().join = Some(Join::Below);
        layout.buttons[3].as_mut().unwrap().join = Some(Join::Right);
        let kept_4 = layout.buttons[4].clone();
        // Partner itself is joined: slot 6 Right targets 7 which is Right -> slot 6 cleared, 7 kept.
        layout.buttons[6].as_mut().unwrap().join = Some(Join::Right);
        layout.buttons[7].as_mut().unwrap().join = Some(Join::Right);
        let kept_8 = layout.buttons[8].clone();
        let cleaned = deck.sanitized();
        let layout = &cleaned.layouts[0];
        assert_eq!(layout.buttons[1].as_ref().unwrap().join, Some(Join::Below));
        assert_eq!(layout.buttons[3].as_ref().unwrap().join, None);
        assert_eq!(layout.buttons[4], kept_4);
        assert_eq!(layout.buttons[6].as_ref().unwrap().join, None);
        assert_eq!(layout.buttons[7].as_ref().unwrap().join, Some(Join::Right));
        assert_eq!(layout.buttons[8], kept_8);
        assert!(layout.is_hidden(4));
        assert!(layout.is_hidden(8));
        assert!(!layout.is_hidden(6));
        assert!(layout.visible_button(4).is_none());
        assert!(layout.visible_button(1).is_some());

        // Vertical partner is joined: slot 1 Below targets 4 which is Below -> slot 1 cleared, 4 kept.
        let mut deck = Deck::default();
        let layout = &mut deck.layouts[0];
        layout.buttons[1].as_mut().unwrap().join = Some(Join::Below);
        layout.buttons[4].as_mut().unwrap().join = Some(Join::Below);
        let cleaned = deck.sanitized();
        let layout = &cleaned.layouts[0];
        assert_eq!(layout.buttons[1].as_ref().unwrap().join, None);
        assert_eq!(layout.buttons[4].as_ref().unwrap().join, Some(Join::Below));
        assert!(!layout.is_hidden(4));
        assert!(layout.is_hidden(7));
    }

    #[test]
    fn joining_an_empty_slot_stays_and_blank_text_join_frees_its_partner() {
        let mut deck = Deck::default();
        let layout = &mut deck.layouts[0];
        layout.buttons[0].as_mut().unwrap().join = Some(Join::Right);
        layout.buttons[1] = None;
        layout.buttons[3] = Some(DeckButton {
            label: "blank".into(),
            image: None,
            join: Some(Join::Right),
            press: Press::Text { text: "   ".into() },
        });
        let cleaned = deck.sanitized();
        let layout = &cleaned.layouts[0];
        assert_eq!(layout.buttons[0].as_ref().unwrap().join, Some(Join::Right));
        assert_eq!(layout.buttons[1], None);
        assert!(layout.is_hidden(1));
        assert_eq!(layout.buttons[3], None);
        assert!(!layout.is_hidden(4));
        assert!(layout.visible_button(4).is_some());
    }

    fn app_button(label: &str, app: App) -> DeckButton {
        DeckButton {
            label: label.into(),
            image: None,
            join: None,
            press: Press::App { app: app.into() },
        }
    }

    fn notepad() -> App {
        App {
            name: "メモ帳".into(),
            id: Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()),
            path: None,
            icon: false,
        }
    }

    /// What is left of a button once a file holding it has been read.
    fn put_right(button: DeckButton) -> Option<DeckButton> {
        let mut deck = Deck::default();
        deck.layouts[0].buttons[0] = Some(button);
        deck.sanitized().layouts[0].buttons[0].take()
    }

    #[test]
    fn an_app_button_is_a_label_and_an_app_in_the_file() {
        let listed = format!(
            r#"{{"label":"メモ帳","image":"{}","join":"right","app":{{"name":"メモ帳","id":"Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"}}}}"#,
            "a".repeat(32)
        );
        let filed =
            r#"{"label":"道具","app":{"name":"tool","path":"C:\\Tools\\tool.exe"}}"#.to_string();
        let iconed = format!(
            r#"{{"label":"x","image":"{}","app":{{"name":"x","id":"y","icon":true}}}}"#,
            "b".repeat(32)
        );
        for file in [listed, filed, iconed] {
            let button: DeckButton = serde_json::from_str(&file).unwrap();
            assert!(matches!(button.press, Press::App { .. }), "{file}");
            assert_eq!(serde_json::to_string(&button).unwrap(), file);
            assert_eq!(put_right(button.clone()), Some(button), "{file}");
        }
    }

    #[test]
    fn a_button_with_an_app_and_a_text_or_a_key_is_an_app() {
        let mut value = serde_json::to_value(Deck::default()).unwrap();
        let button = &mut value["layouts"][0]["buttons"][0];
        button["text"] = json!("こんにちは");
        button["app"] = serde_json::to_value(notepad()).unwrap();
        let deck = Deck::deserialize(value).unwrap();
        assert_eq!(
            deck.layouts[0].buttons[0],
            Some(app_button("元に戻す", notepad()))
        );
    }

    #[test]
    fn a_button_of_an_app_that_may_not_be_opened_frees_the_slot() {
        let relative = App {
            id: None,
            path: Some("tool.exe".into()),
            ..notepad()
        };
        assert_eq!(put_right(app_button("x", relative)), None);
        let mut value = serde_json::to_value(Deck::default()).unwrap();
        value["layouts"][0]["buttons"][0]["app"] = json!({});
        let deck = Deck::deserialize(value).unwrap().sanitized();
        assert_eq!(deck.layouts[0].buttons[0], None);
    }

    #[test]
    fn an_app_button_without_a_name_is_named_after_its_app() {
        let app = App {
            name: format!("{} b", "あ".repeat(19)),
            ..notepad()
        };
        assert_eq!(
            put_right(app_button(" ", app.clone())),
            Some(app_button(&"あ".repeat(19), app))
        );
        assert_eq!(
            put_right(app_button("", notepad())),
            Some(app_button("メモ帳", notepad()))
        );
        assert_eq!(
            put_right(app_button(&"い".repeat(30), notepad())),
            Some(app_button(&"い".repeat(20), notepad()))
        );
    }

    #[test]
    fn only_a_button_with_an_image_has_the_icon_of_its_app() {
        let iconed = App {
            icon: true,
            ..notepad()
        };
        assert_eq!(
            put_right(app_button("x", iconed.clone())),
            Some(app_button("x", notepad()))
        );
        let with_image = DeckButton {
            image: ImageId::parse(&"a".repeat(32)),
            ..app_button("x", iconed)
        };
        assert_eq!(put_right(with_image.clone()), Some(with_image));
    }

    fn switch_button(label: &str, layout: LayoutTarget) -> DeckButton {
        DeckButton {
            label: label.into(),
            image: None,
            join: None,
            press: Press::SwitchLayout { layout },
        }
    }

    #[test]
    fn a_switch_layout_button_serializes_and_deserializes_cleanly() {
        let next = r#"{"label":"次へ","layout":"next"}"#.to_string();
        let indexed = format!(
            r#"{{"label":"編集","image":"{}","join":"right","layout":1}}"#,
            "a".repeat(32)
        );
        for file in [next, indexed] {
            let button: DeckButton = serde_json::from_str(&file).unwrap();
            assert!(matches!(button.press, Press::SwitchLayout { .. }), "{file}");
            assert_eq!(serde_json::to_string(&button).unwrap(), file);
            assert_eq!(put_right(button.clone()), Some(button), "{file}");
        }
        // Unknown string target fails button deserialization, keeping the default slot on Deck::deserialize.
        let mut value = serde_json::to_value(Deck::default()).unwrap();
        value["layouts"][0]["buttons"][0] = json!({"label": "bad", "layout": "sideways"});
        let deck = Deck::deserialize(value).unwrap().sanitized();
        assert_eq!(deck.layouts[0].buttons[0], Deck::default().layouts[0].buttons[0]);
    }

    #[test]
    fn a_switch_layout_button_fills_empty_label_and_drops_invalid_targets() {
        let mut deck = Deck::default();
        deck.layouts[1].name = "  編集用  ".into();
        deck.layouts[0].buttons[0] = Some(switch_button("", LayoutTarget::Next));
        deck.layouts[0].buttons[1] = Some(switch_button(" ", LayoutTarget::Index(1)));
        deck.layouts[0].buttons[2] = Some(DeckButton {
            join: Some(Join::Below),
            ..switch_button("self", LayoutTarget::Index(0))
        });
        deck.layouts[0].buttons[3] = Some(switch_button("oob", LayoutTarget::Index(3)));
        let cleaned = deck.sanitized();
        let layout = &cleaned.layouts[0];
        assert_eq!(
            layout.buttons[0],
            Some(switch_button("次の配置", LayoutTarget::Next))
        );
        assert_eq!(
            layout.buttons[1],
            Some(switch_button("編集用", LayoutTarget::Index(1)))
        );
        assert_eq!(layout.buttons[2], None);
        assert!(!layout.is_hidden(5));
        assert_eq!(layout.buttons[3], None);
    }

    #[test]
    fn dial_center_round_trips_and_clears_invalid_targets() {
        let mut deck = Deck::default();
        assert!(serde_json::to_value(&deck.layouts[0])
            .unwrap()
            .get("dialCenter")
            .is_none());
        deck.layouts[0].dial_center = Some(LayoutTarget::Next);
        deck.layouts[1].dial_center = Some(LayoutTarget::Index(2));
        let json = serde_json::to_value(&deck).unwrap();
        assert_eq!(json["layouts"][0]["dialCenter"], json!("next"));
        assert_eq!(json["layouts"][1]["dialCenter"], json!(2));
        let loaded = Deck::deserialize(json).unwrap().sanitized();
        assert_eq!(loaded.layouts[0].dial_center, Some(LayoutTarget::Next));
        assert_eq!(loaded.layouts[1].dial_center, Some(LayoutTarget::Index(2)));
        assert_eq!(loaded.layouts[2].dial_center, None);

        for bad in [json!(0), json!(3), json!("invalid"), json!(null)] {
            let mut value = serde_json::to_value(Deck::default()).unwrap();
            value["layouts"][0]["dialCenter"] = bad.clone();
            let cleaned = Deck::deserialize(value).unwrap().sanitized();
            assert_eq!(cleaned.layouts[0].dial_center, None, "{bad}");
        }
    }
}
