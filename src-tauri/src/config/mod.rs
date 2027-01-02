mod deck;
mod gestures;
mod hotkey;
mod images;
mod shortcuts;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use deck::{
    Deck, DeckButton, DeckLayout, Join, LayoutTarget, Press, Role, Turn, LAYOUTS, MAX_ROLES, SLOTS,
};
pub use gestures::{Action, Gestures};
pub use hotkey::{Hotkey, KeyCombo};
pub use images::{mime as image_mime, ImageId, ImageStore, MAX_IMAGE_BYTES};
pub use shortcuts::{default_shortcuts, Shortcut};

use crate::input::{Key, TargetOs};
use crate::protocol::Gesture;

/// タッチパッドのショートカットボタン機能を有効にするか。
/// 現在は廃止扱い（将来の再有効化に備えてコードと設定互換性は保持）。
/// 再有効化する場合は `true` に戻し、`src-desktop/src/features.ts` と
/// `src-mobile/src/ui.ts` の `TOUCHPAD_SHORTCUTS_ENABLED` も `true` にする。
pub const TOUCHPAD_SHORTCUTS_ENABLED: bool = false;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarPosition {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    Auto,
    Portrait,
    Landscape,
}

/// Whether the phone ignores touches as broad as a resting palm. `Auto` leaves
/// it to the phone, which does so on a tablet's screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PalmRejection {
    Auto,
    On,
    Off,
}

/// What the phone or tablet is used as.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Touchpad,
    /// It answers to a pen only, which draws on the screen.
    Pen,
    /// It shows the main screen, to be operated by touching it.
    Monitor,
    /// It shows a dial and buttons, to be worked with the left hand.
    Deck,
}

/// What a second monitor shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitorKind {
    /// A monitor of its own, which widens the desktop.
    #[default]
    Extend,
    /// The same as the main screen.
    Mirror,
}

/// Appearance theme for the desktop window and connected phone/tablet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub pointer_speed: f32,
    pub acceleration: f32,
    pub scroll_speed: f32,
    pub natural_scroll: bool,
    pub tap_click: bool,
    pub drag_lock: bool,
    pub show_buttons: bool,
    pub show_shortcut_bar: bool,
    pub shortcut_bar_position: BarPosition,
    pub orientation: Orientation,
    /// A quick sideways swipe of two fingers goes back or forward.
    pub swipe_navigation: bool,
    pub pinch_zoom: bool,
    pub palm_rejection: PalmRejection,
    pub mode: Mode,
    /// As a pen tablet, it shows the main screen in its frame.
    pub mirror_screen: bool,
    pub monitor_kind: MonitorKind,
    /// The top left of the extra monitor, where it was last.
    pub monitor_at: Option<(i32, i32)>,
    /// What three fingers do.
    pub gestures: Gestures,
    pub shortcuts: Vec<Shortcut>,
    /// What the left-hand device shows.
    pub deck: Deck,
    #[serde(
        default,
        deserialize_with = "images::read_image",
        skip_serializing_if = "Option::is_none"
    )]
    pub touchpad_background: Option<ImageId>,
    #[serde(
        default,
        deserialize_with = "images::read_image",
        skip_serializing_if = "Option::is_none"
    )]
    pub pen_background: Option<ImageId>,
    pub preferred_ip: Option<Ipv4Addr>,
    /// Opens the window with the QR code.
    #[serde(deserialize_with = "hotkey::read_open")]
    pub open_hotkey: Hotkey,
    /// Appearance theme synced to the desktop window and phone/tablet.
    pub theme: ThemeMode,
    /// The offer to start at sign-in and to add the Start menu entry has been
    /// answered. What was switched on is held by Windows, not here.
    pub start_offered: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            pointer_speed: 1.0,
            acceleration: 0.5,
            scroll_speed: 1.0,
            natural_scroll: true,
            tap_click: true,
            drag_lock: true,
            show_buttons: false,
            show_shortcut_bar: false,
            shortcut_bar_position: BarPosition::Bottom,
            orientation: Orientation::Auto,
            swipe_navigation: true,
            pinch_zoom: true,
            palm_rejection: PalmRejection::Off,
            mode: Mode::Touchpad,
            mirror_screen: false,
            monitor_kind: MonitorKind::Extend,
            monitor_at: None,
            gestures: Gestures::default(),
            shortcuts: default_shortcuts(TargetOs::current()),
            deck: Deck::default(),
            touchpad_background: None,
            pen_background: None,
            preferred_ip: None,
            open_hotkey: Hotkey::open_default(),
            theme: ThemeMode::Auto,
            start_offered: false,
        }
    }
}

const MAX_SHORTCUTS: usize = 24;
const MAX_LABEL_CHARS: usize = 20;
const SPEED_RANGE: (f32, f32) = (0.2, 5.0);
const ACCELERATION_RANGE: (f32, f32) = (0.0, 1.0);
/// A scanner or sync client may hold the settings file for a moment.
const READ_ATTEMPTS: u32 = 3;
const READ_RETRY_DELAY: Duration = Duration::from_millis(50);
const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

impl Settings {
    /// Brings values from a file or the UI into range.
    pub fn sanitized(mut self) -> Self {
        let default = Self::default();
        let clamp = |value: f32, (low, high): (f32, f32), fallback: f32| {
            if value.is_nan() {
                fallback
            } else {
                value.clamp(low, high)
            }
        };
        self.pointer_speed = clamp(self.pointer_speed, SPEED_RANGE, default.pointer_speed);
        self.scroll_speed = clamp(self.scroll_speed, SPEED_RANGE, default.scroll_speed);
        self.acceleration = clamp(self.acceleration, ACCELERATION_RANGE, default.acceleration);

        self.shortcuts.truncate(MAX_SHORTCUTS);
        let given: HashSet<u16> = self.shortcuts.iter().map(|s| s.id).collect();
        let mut used = HashSet::new();
        let mut spare = (1..=u16::MAX).filter(|id| !given.contains(id));
        for shortcut in &mut self.shortcuts {
            if !used.insert(shortcut.id) {
                // Far fewer shortcuts than ids, so there is always a spare one.
                shortcut.id = spare.next().expect("spare shortcut id");
            }
            tidy_label(&mut shortcut.label, shortcut.key);
        }
        for action in self.gestures.actions_mut() {
            if let Action::Shortcut { label, key, .. } = action {
                tidy_label(label, *key);
            }
        }
        self.deck = self.deck.sanitized();
        self.open_hotkey = self.open_hotkey.sanitized();
        self
    }

    /// The images in use, which are not to be removed.
    pub fn images(&self) -> impl Iterator<Item = ImageId> + '_ {
        let backgrounds = [self.touchpad_background, self.pen_background]
            .into_iter()
            .flatten();
        let shortcuts = self.shortcuts.iter().filter_map(|s| s.image);
        let deck = self.deck.layouts.iter().flat_map(|layout| {
            let background = layout.background.into_iter();
            let roles = layout.dial.iter().filter_map(|role| role.image);
            let buttons = layout.buttons.iter().flatten().filter_map(|b| b.image);
            background.chain(roles).chain(buttons)
        });
        backgrounds.chain(shortcuts).chain(deck)
    }

    /// Whether the tablet is to be a monitor of its own.
    pub fn extends(&self) -> bool {
        self.mode == Mode::Monitor && self.monitor_kind == MonitorKind::Extend
    }

    /// Whether the tablet is to show the screen while it is connected.
    pub fn shows_screen(&self, paused: bool) -> bool {
        match self.mode {
            Mode::Touchpad | Mode::Deck => false,
            Mode::Pen => self.mirror_screen && !paused,
            // A monitor is not to go blank: a pause stops its input only.
            Mode::Monitor => true,
        }
    }

    /// The config text frame sent to the phone, which is also told whether the
    /// PC is taking its input and of the shape of the screen a pen draws on.
    pub fn client_config_json(&self, paused: bool, screen_aspect: f64) -> String {
        self.config_json(paused, screen_aspect, self.shows_screen(paused))
    }

    /// As `client_config_json`, with `screen` false while there is none to show.
    pub fn config_json(&self, paused: bool, screen_aspect: f64, screen: bool) -> String {
        // Keyed on `mirror_screen`, not `screen`, so a paused or retrying mirrored
        // pen session never flashes its background image.
        let background = match self.mode {
            Mode::Touchpad => self.touchpad_background,
            Mode::Pen if !self.mirror_screen => self.pen_background,
            _ => None,
        };
        let config = ClientConfig {
            kind: "config",
            show_buttons: self.show_buttons,
            show_shortcut_bar: TOUCHPAD_SHORTCUTS_ENABLED && self.show_shortcut_bar,
            shortcut_bar_position: self.shortcut_bar_position,
            orientation: self.orientation,
            tap_click: self.tap_click,
            drag_lock: self.drag_lock,
            swipe_navigation: self.swipe_navigation,
            pinch_zoom: self.pinch_zoom,
            palm_rejection: self.palm_rejection,
            gestures: Gesture::ALL
                .into_iter()
                .filter(|&g| *self.gestures.get(g) != Action::Nothing)
                .map(|g| g as u8)
                .collect(),
            shortcuts: self
                .shortcuts
                .iter()
                .map(|s| ClientShortcut {
                    id: s.id,
                    label: &s.label,
                    image: s.image,
                })
                .collect(),
            layouts: self
                .deck
                .layouts
                .each_ref()
                .map(|layout| ClientLayout::from_deck(&self.deck, layout)),
            layout: self.deck.selected,
            paused,
            mode: self.mode,
            screen,
            screen_aspect,
            background,
            theme: self.theme,
        };
        serde_json::to_string(&config).expect("plain data serializes")
    }
}

/// Reads a settings file. One from before `mode` says `penMode` instead, which
/// is carried over before the rest is looked at. One that has chosen the second
/// monitor and says no kind is from when it could only mirror, and stays so.
fn parse(json: &[u8]) -> serde_json::Result<Settings> {
    let mut file: Value = serde_json::from_slice(json)?;
    if let Some(fields) = file.as_object_mut() {
        if !fields.contains_key("mode") && fields.get("penMode") == Some(&Value::Bool(true)) {
            fields.insert("mode".into(), "pen".into());
        }
        if fields.get("mode").is_some_and(|mode| mode == "monitor") {
            fields.entry("monitorKind").or_insert("mirror".into());
        }
    }
    serde_json::from_value(file)
}

/// Trimmed to length, and named after its key if nothing is left.
fn tidy_label(label: &mut String, key: Key) {
    tidy_text(label, MAX_LABEL_CHARS, || format!("{key:?}"));
}

/// Trimmed to `max` characters, and `fallback` if nothing is left.
fn tidy_text(text: &mut String, max: usize, fallback: impl FnOnce() -> String) {
    let cut: String = text.trim().chars().take(max).collect();
    *text = match cut.trim_end() {
        "" => fallback(),
        cut => cut.to_string(),
    };
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientConfig<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    show_buttons: bool,
    show_shortcut_bar: bool,
    shortcut_bar_position: BarPosition,
    orientation: Orientation,
    tap_click: bool,
    drag_lock: bool,
    swipe_navigation: bool,
    pinch_zoom: bool,
    palm_rejection: PalmRejection,
    /// The ids of the gestures that do something.
    gestures: Vec<u8>,
    shortcuts: Vec<ClientShortcut<'a>>,
    /// All of them: the phone keeps the dial's role of each, and its buttons in
    /// the page.
    layouts: [ClientLayout<'a>; LAYOUTS],
    /// The one to show.
    layout: u8,
    paused: bool,
    mode: Mode,
    /// Video of the screen may be shown.
    screen: bool,
    /// Width / height.
    screen_aspect: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<ImageId>,
    theme: ThemeMode,
}

#[derive(Serialize)]
struct ClientShortcut<'a> {
    id: u16,
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<ImageId>,
}

/// A layout as the phone shows it: names and images only, the keys stay on the
/// PC.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientLayout<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<ImageId>,
    dial: Vec<ClientRole<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dial_switch: Option<&'a str>,
    buttons: [Option<ClientButton<'a>>; SLOTS],
}

#[derive(Serialize)]
struct ClientRole<'a> {
    label: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<ImageId>,
}

#[derive(Serialize)]
struct ClientButton<'a> {
    label: &'a str,
    hold: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<ImageId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    join: Option<Join>,
}

impl<'a> ClientLayout<'a> {
    fn from_deck(deck: &'a Deck, layout: &'a DeckLayout) -> Self {
        Self {
            background: layout.background,
            dial: layout
                .dial
                .iter()
                .map(|role| ClientRole {
                    label: &role.label,
                    image: role.image,
                })
                .collect(),
            dial_switch: layout.dial_center.map(|target| match target {
                LayoutTarget::Next => "次の配置",
                LayoutTarget::Index(at) => deck
                    .layouts
                    .get(usize::from(at))
                    .map_or("次の配置", |other| other.name.as_str()),
            }),
            buttons: std::array::from_fn(|slot| {
                layout.visible_button(slot).map(|button| ClientButton {
                    label: &button.label,
                    hold: matches!(button.press, Press::Keys { hold: true, .. }),
                    image: button.image,
                    join: button.join,
                })
            }),
        }
    }
}

/// Why `load` fell back to the defaults although there was a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadProblem {
    Unreadable,
    Corrupt { backed_up: bool },
}

pub struct SettingsStore {
    path: PathBuf,
    /// The file on disk has neither been read nor copied to `.bak`.
    needs_backup: bool,
    load_problem: Option<LoadProblem>,
    /// The file as `load` read it, until `image_cleanup` takes it.
    read: Option<Vec<u8>>,
}

impl SettingsStore {
    /// What `load` could not do, for the window to say.
    pub fn load_problem(&self) -> Option<LoadProblem> {
        self.load_problem
    }

    /// An unparsable file is set aside as `.bak`; an unreadable one is left in
    /// place until `save` can back it up. Both give defaults.
    pub fn load(path: impl Into<PathBuf>) -> (Self, Settings) {
        let path = path.into();
        let mut needs_backup = false;
        let mut load_problem = None;
        let mut read = None;
        let settings = match read_with_retry(&path) {
            Ok(bytes) => {
                // Some Windows editors add a byte order mark.
                let json = bytes.strip_prefix(UTF8_BOM).unwrap_or(&bytes);
                let parsed = parse(json);
                read = Some(bytes);
                match parsed {
                    Ok(settings) => settings.sanitized(),
                    Err(_) => {
                        needs_backup = back_up(&path).is_err();
                        load_problem = Some(LoadProblem::Corrupt {
                            backed_up: !needs_backup,
                        });
                        Settings::default()
                    }
                }
            }
            Err(error) => {
                needs_backup = error.kind() != io::ErrorKind::NotFound;
                load_problem = needs_backup.then_some(LoadProblem::Unreadable);
                Settings::default()
            }
        };
        (
            Self {
                path,
                needs_backup,
                load_problem,
                read,
            },
            settings,
        )
    }

    /// What removes the images that neither `settings`, as loaded, nor the text
    /// of the files has a use for. None unless a settings file was read, as the
    /// images in use are then not known. It blocks, so it is to be run apart
    /// from the start.
    pub fn image_cleanup(
        &mut self,
        settings: &Settings,
    ) -> Option<impl FnOnce(&ImageStore) + Send + 'static> {
        let read = self.read.take()?;
        if self.load_problem.is_some() {
            return None;
        }
        let used: HashSet<ImageId> = settings.images().collect();
        let backup = with_suffix(&self.path, ".bak");
        Some(move |images: &ImageStore| {
            let backup = match fs::read(backup) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
                Err(_) => return,
            };
            // A number written in them stays, though the part that names it was
            // not taken. Without their zeros, UTF-16 from an editor reads too.
            let texts: Vec<Vec<u8>> = [read, backup]
                .into_iter()
                .flat_map(|text| {
                    let narrow = text.iter().copied().filter(|&byte| byte != 0).collect();
                    [text, narrow]
                })
                .collect();
            images.clean(|id| {
                let name = id.to_string();
                let written =
                    |text: &Vec<u8>| text.windows(name.len()).any(|part| part == name.as_bytes());
                used.contains(id) || texts.iter().any(written)
            });
        })
    }

    /// Replaces the file in one step, so a crash cannot leave half of it.
    /// Fails rather than lose a file that could not be read or backed up.
    pub fn save(&mut self, settings: &Settings) -> io::Result<()> {
        if self.needs_backup {
            if self.path.try_exists()? {
                back_up(&self.path)?;
            }
            self.needs_backup = false;
        }
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temp = with_suffix(&self.path, ".tmp");
        let mut file = File::create(&temp)?;
        file.write_all(&serde_json::to_vec_pretty(&settings.clone().sanitized())?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &self.path)
    }
}

fn read_with_retry(path: &Path) -> io::Result<Vec<u8>> {
    for _ in 1..READ_ATTEMPTS {
        match fs::read(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                thread::sleep(READ_RETRY_DELAY);
            }
            result => return result,
        }
    }
    fs::read(path)
}

/// Moves the file to `.bak`, or copies it there if it cannot be moved.
fn back_up(path: &Path) -> io::Result<()> {
    let backup = with_suffix(path, ".bak");
    fs::rename(path, &backup).or_else(|_| fs::copy(path, &backup).map(drop))
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::apps::App;
    use crate::input::Modifier;
    use crate::testing::TempDir;

    fn changed() -> Settings {
        Settings {
            pointer_speed: 2.5,
            acceleration: 0.25,
            scroll_speed: 0.4,
            natural_scroll: false,
            tap_click: false,
            drag_lock: false,
            show_buttons: true,
            show_shortcut_bar: true,
            shortcut_bar_position: BarPosition::Top,
            orientation: Orientation::Landscape,
            swipe_navigation: false,
            pinch_zoom: false,
            palm_rejection: PalmRejection::Auto,
            mode: Mode::Pen,
            mirror_screen: true,
            monitor_kind: MonitorKind::Mirror,
            monitor_at: Some((-1440, 120)),
            gestures: Gestures {
                swipe_up: Action::Nothing,
                swipe_down: Action::MiddleClick,
                swipe_left: action("閉じる", Key::KeyW),
                swipe_right: Action::Nothing,
                tap: Action::Nothing,
            },
            shortcuts: vec![shortcut(3, "閉じる", Key::KeyW)],
            preferred_ip: Some(Ipv4Addr::new(192, 168, 1, 20)),
            open_hotkey: Hotkey {
                enabled: false,
                combo: hotkey(&[Modifier::Alt], Key::F3),
            },
            theme: ThemeMode::Dark,
            start_offered: true,
            deck: changed_deck(),
            touchpad_background: None,
            pen_background: None,
        }
    }

    /// Unlike the default one wherever a test breaks or empties something.
    fn changed_deck() -> Deck {
        let mut deck = Deck::default();
        let [first, second, third] = &mut deck.layouts;
        first.name = "下書き".into();
        first.dial[0] = Role {
            label: "横".into(),
            image: None,
            turn: Turn::ScrollSideways,
        };
        first.buttons[0] = None;
        second.buttons[3] = Some(DeckButton {
            label: "全選択".into(),
            image: None,
            join: None,
            press: Press::Keys {
                modifiers: vec![Modifier::Primary],
                key: Key::KeyA,
                hold: true,
            },
        });
        second.buttons[5] = Some(DeckButton {
            label: "あいさつ".into(),
            image: None,
            join: None,
            press: Press::Text {
                text: "お世話になっております。\n".into(),
            },
        });
        second.dial.truncate(2);
        third.name = "会議".into();
        deck.selected = 2;
        deck
    }

    fn hotkey(modifiers: &[Modifier], key: Key) -> KeyCombo {
        KeyCombo {
            modifiers: modifiers.to_vec(),
            key,
        }
    }

    fn action(label: &str, key: Key) -> Action {
        Action::Shortcut {
            label: label.into(),
            modifiers: vec![Modifier::Primary],
            key,
        }
    }

    fn shortcut(id: u16, label: &str, key: Key) -> Shortcut {
        Shortcut {
            id,
            label: label.into(),
            modifiers: vec![Modifier::Primary],
            key,
            image: None,
        }
    }

    #[test]
    fn saves_and_loads_the_same_settings() {
        let dir = TempDir::new();
        let path = dir.0.join("sub").join("settings.json");
        let (mut store, first) = SettingsStore::load(&path);
        assert_eq!(first, Settings::default());
        store.save(&Settings::default()).unwrap();
        store.save(&changed()).unwrap();
        assert_eq!(SettingsStore::load(&path).1, changed());
        let names: Vec<_> = fs::read_dir(dir.0.join("sub")).unwrap().collect();
        assert_eq!(names.len(), 1, "temp file left behind");
    }

    #[test]
    fn file_uses_camel_case_and_code_names() {
        let value = serde_json::to_value(changed()).unwrap();
        assert_eq!(value["pointerSpeed"], json!(2.5));
        assert_eq!(value["showShortcutBar"], json!(true));
        assert_eq!(value["shortcutBarPosition"], json!("top"));
        assert_eq!(value["orientation"], json!("landscape"));
        assert_eq!(value["preferredIp"], json!("192.168.1.20"));
        assert_eq!(value["palmRejection"], json!("auto"));
        assert_eq!(value["theme"], json!("dark"));
        assert_eq!(
            value["shortcuts"][0],
            json!({"id": 3, "label": "閉じる", "modifiers": ["primary"], "key": "KeyW"})
        );
    }

    #[test]
    fn missing_fields_take_defaults() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, r#"{"pointerSpeed": 2}"#).unwrap();
        let expected = Settings {
            pointer_speed: 2.0,
            ..Settings::default()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn a_file_from_before_swipe_navigation_turns_it_on() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        older.as_object_mut().unwrap().remove("swipeNavigation");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            swipe_navigation: true,
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn a_file_from_before_pinch_and_gestures_takes_their_defaults() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        let fields = older.as_object_mut().unwrap();
        fields.remove("pinchZoom");
        fields.remove("gestures");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            pinch_zoom: true,
            gestures: Gestures::default(),
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn a_file_from_before_palm_rejection_takes_off() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        older.as_object_mut().unwrap().remove("palmRejection");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            palm_rejection: PalmRejection::Off,
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn the_screen_is_not_shown_by_default_nor_in_older_files() {
        assert!(!Settings::default().mirror_screen);
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        assert_eq!(older["mirrorScreen"], json!(true));
        older.as_object_mut().unwrap().remove("mirrorScreen");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            mirror_screen: false,
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn the_screen_is_shown_as_the_mode_asks() {
        for mode in [Mode::Touchpad, Mode::Pen, Mode::Monitor, Mode::Deck] {
            for bits in 0..4 {
                let [mirror_screen, paused] = [1, 2].map(|bit| bits & bit != 0);
                let settings = Settings {
                    mode,
                    mirror_screen,
                    ..Settings::default()
                };
                let expected = match mode {
                    Mode::Touchpad | Mode::Deck => false,
                    Mode::Pen => mirror_screen && !paused,
                    Mode::Monitor => true,
                };
                let case = format!("{mode:?}, mirror {mirror_screen}, paused {paused}");
                assert_eq!(settings.shows_screen(paused), expected, "{case}");
                let text = settings.client_config_json(paused, 1.6);
                let sent: Value = serde_json::from_str(&text).unwrap();
                assert_eq!(sent["screen"], json!(expected), "{case}");
            }
        }
    }

    /// Only mirroring was to be had when such a file was written.
    #[test]
    fn a_file_with_a_sub_monitor_and_no_kind_stays_a_mirror() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, r#"{"mode":"monitor"}"#).unwrap();
        let (mut store, settings) = SettingsStore::load(&path);
        assert_eq!(settings.monitor_kind, MonitorKind::Mirror);
        assert!(!settings.extends());
        store.save(&settings).unwrap();
        assert_eq!(SettingsStore::load(&path).1, settings);
    }

    #[test]
    fn a_new_file_extends() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let extending = |json: Option<&str>| {
            if let Some(json) = json {
                fs::write(&path, json).unwrap();
            }
            let settings = SettingsStore::load(&path).1;
            assert_eq!(settings.monitor_kind, MonitorKind::Extend, "{json:?}");
            settings
        };
        assert!(!extending(None).extends(), "a touchpad shows no screen");
        // Chosen later, by someone who never had the second monitor.
        for file in [r#"{}"#, r#"{"mode":"pen"}"#, r#"{"penMode":true}"#] {
            let chosen = Settings {
                mode: Mode::Monitor,
                ..extending(Some(file))
            };
            assert!(chosen.extends(), "{file}");
        }
        let kind = r#"{"mode":"monitor","monitorKind":"extend"}"#;
        assert!(extending(Some(kind)).extends());
    }

    #[test]
    fn where_the_monitor_was_is_saved_and_read_again() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let (mut store, settings) = SettingsStore::load(&path);
        assert_eq!(settings.monitor_at, None);
        let moved = Settings {
            monitor_at: Some((-1544, -20)),
            ..settings
        };
        store.save(&moved).unwrap();
        assert_eq!(SettingsStore::load(&path).1, moved);
        let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(value["monitorAt"], json!([-1544, -20]));
        assert_eq!(value["monitorKind"], json!("extend"));
    }

    /// The phone takes the last picture away when told there is no screen.
    #[test]
    fn the_phone_is_told_of_no_screen_while_there_is_none_to_show() {
        let settings = Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        };
        for screen in [false, true] {
            let text = settings.config_json(false, 1.6, screen);
            let sent: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(sent["screen"], json!(screen));
            assert_eq!(sent["screenAspect"], json!(1.6));
        }
    }

    #[test]
    fn palm_rejection_is_off_by_default_and_named_in_lower_case() {
        assert_eq!(Settings::default().palm_rejection, PalmRejection::Off);
        for (value, name) in [
            (PalmRejection::Auto, "auto"),
            (PalmRejection::On, "on"),
            (PalmRejection::Off, "off"),
        ] {
            let settings = Settings {
                palm_rejection: value,
                ..Settings::default()
            };
            let text = settings.client_config_json(false, 1.6);
            let sent: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(sent["palmRejection"], json!(name));
        }
    }

    #[test]
    fn the_mode_is_the_touchpad_by_default_and_named_in_lower_case() {
        assert_eq!(Settings::default().mode, Mode::Touchpad);
        for (mode, name) in [
            (Mode::Touchpad, "touchpad"),
            (Mode::Pen, "pen"),
            (Mode::Monitor, "monitor"),
            (Mode::Deck, "deck"),
        ] {
            let settings = Settings {
                mode,
                ..Settings::default()
            };
            assert_eq!(serde_json::to_value(&settings).unwrap()["mode"], name);
            let text = settings.client_config_json(false, 1.6);
            let sent: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(sent["mode"], name);
        }
    }

    /// `penMode` is what `mode` was before there were three.
    #[test]
    fn a_file_from_before_the_modes_keeps_its_pen_mode() {
        for (file, mode, speed) in [
            (r#"{"penMode":true,"pointerSpeed":2.0}"#, Mode::Pen, 2.0),
            (r#"{"penMode":false}"#, Mode::Touchpad, 1.0),
            (r#"{}"#, Mode::Touchpad, 1.0),
            (r#"{"penMode":true,"mode":"monitor"}"#, Mode::Monitor, 1.0),
        ] {
            let dir = TempDir::new();
            let path = dir.0.join("settings.json");
            fs::write(&path, file).unwrap();
            let (mut store, settings) = SettingsStore::load(&path);
            assert_eq!(
                (settings.mode, settings.pointer_speed),
                (mode, speed),
                "{file}"
            );
            assert_eq!(store.load_problem(), None, "{file}");
            assert_eq!(dir.files(), ["settings.json"], "{file}");
            store.save(&settings).unwrap();
            let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(saved.get("penMode"), None, "{file}");
            assert_eq!(SettingsStore::load(&path).1, settings, "{file}");
        }
    }

    #[test]
    fn a_file_from_before_the_modes_loses_nothing_else() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        let fields = older.as_object_mut().unwrap();
        fields.remove("mode");
        fields.insert("penMode".into(), json!(true));
        fs::write(&path, older.to_string()).unwrap();
        assert_eq!(SettingsStore::load(&path).1, changed());
        assert_eq!(dir.files(), ["settings.json"]);
    }

    /// Loads `changed()` with its gestures replaced.
    fn load_gestures(gestures: Value) -> Gestures {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut file = serde_json::to_value(changed()).unwrap();
        file["gestures"] = gestures;
        fs::write(&path, file.to_string()).unwrap();
        let (_, settings) = SettingsStore::load(&path);
        assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
        assert_eq!(settings.pointer_speed, changed().pointer_speed);
        assert_eq!(settings.shortcuts, changed().shortcuts);
        settings.gestures
    }

    #[test]
    fn an_action_it_does_not_know_keeps_the_rest_of_the_file() {
        let loaded = load_gestures(json!({
            "swipeUp": {"type": "launch"},
            "swipeDown": {"type": "shortcut", "label": "x", "modifiers": [], "key": "Nope"},
            "swipeLeft": {"type": "none"},
            "swipeRight": 3,
        }));
        assert_eq!(
            loaded,
            Gestures {
                swipe_left: Action::Nothing,
                ..Gestures::default()
            }
        );
        assert_eq!(load_gestures(json!("all")), Gestures::default());
    }

    #[test]
    fn gesture_labels_are_trimmed_and_never_empty() {
        let s = Settings {
            gestures: Gestures {
                swipe_up: action(&"あ".repeat(30), Key::KeyA),
                swipe_down: action("  ", Key::KeyB),
                swipe_left: action(" 保存 ", Key::KeyS),
                ..Gestures::default()
            },
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.gestures.swipe_up, action(&"あ".repeat(20), Key::KeyA));
        assert_eq!(s.gestures.swipe_down, action("KeyB", Key::KeyB));
        assert_eq!(s.gestures.swipe_left, action("保存", Key::KeyS));
    }

    fn preset(label: &str, modifiers: &[Modifier], key: Key) -> Action {
        Action::Shortcut {
            label: label.into(),
            modifiers: modifiers.to_vec(),
            key,
        }
    }

    #[test]
    fn default_gestures() {
        use Modifier::{Alt, Meta};
        let switch = preset("アプリ切替", &[Alt], Key::Tab);
        assert_eq!(
            Gestures::for_os(TargetOs::Windows),
            Gestures {
                swipe_up: preset("タスクビュー", &[Meta], Key::Tab),
                swipe_down: preset("デスクトップ表示", &[Meta], Key::KeyD),
                swipe_left: switch.clone(),
                swipe_right: switch,
                tap: Action::MiddleClick,
            }
        );
        assert!(Settings::default().pinch_zoom);
    }

    #[test]
    fn file_holds_each_gesture_by_value() {
        let value = serde_json::to_value(changed()).unwrap();
        assert_eq!(value["pinchZoom"], json!(false));
        assert_eq!(
            value["gestures"],
            json!({
                "swipeUp": {"type": "none"},
                "swipeDown": {"type": "middleClick"},
                "swipeLeft": {
                    "type": "shortcut",
                    "label": "閉じる",
                    "modifiers": ["primary"],
                    "key": "KeyW",
                },
                "swipeRight": {"type": "none"},
                "tap": {"type": "none"},
            })
        );
    }

    #[test]
    fn corrupt_file_gives_defaults_and_is_kept() {
        for broken in [
            &b"{\"pointerSpeed\": "[..],
            b"\xff\xfe",
            br#"{"shortcuts":[{"id":1,"label":"x","modifiers":[],"key":"Nope"}]}"#,
        ] {
            let dir = TempDir::new();
            let path = dir.0.join("settings.json");
            fs::write(&path, broken).unwrap();
            assert_eq!(SettingsStore::load(&path).1, Settings::default());
            assert_eq!(dir.files(), ["settings.json.bak"]);
            assert_eq!(fs::read(dir.0.join("settings.json.bak")).unwrap(), broken);
        }
    }

    #[test]
    fn loaded_values_are_clamped() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, r#"{"pointerSpeed": 100, "scrollSpeed": -1}"#).unwrap();
        let (_, settings) = SettingsStore::load(&path);
        assert_eq!((settings.pointer_speed, settings.scroll_speed), (5.0, 0.2));
    }

    #[test]
    fn clamps_speeds_and_acceleration() {
        let run = |v: f32| {
            let s = Settings {
                pointer_speed: v,
                scroll_speed: v,
                acceleration: v,
                ..Settings::default()
            }
            .sanitized();
            (s.pointer_speed, s.scroll_speed, s.acceleration)
        };
        assert_eq!(run(-3.0), (0.2, 0.2, 0.0));
        assert_eq!(run(9.0), (5.0, 5.0, 1.0));
        assert_eq!(run(f32::INFINITY), (5.0, 5.0, 1.0));
        assert_eq!(run(0.5), (0.5, 0.5, 0.5));
    }

    #[test]
    fn nan_becomes_default() {
        let s = Settings {
            pointer_speed: f32::NAN,
            scroll_speed: f32::NAN,
            acceleration: f32::NAN,
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s, Settings::default());
    }

    #[test]
    fn labels_are_trimmed_and_never_empty() {
        let s = Settings {
            shortcuts: vec![
                shortcut(1, &"あ".repeat(30), Key::KeyA),
                shortcut(2, "  ", Key::KeyB),
                shortcut(3, " 保存 ", Key::KeyS),
            ],
            ..Settings::default()
        }
        .sanitized();
        let labels: Vec<_> = s.shortcuts.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(labels, ["あ".repeat(20).as_str(), "KeyB", "保存"]);
    }

    #[test]
    fn duplicate_ids_are_reassigned() {
        let s = Settings {
            shortcuts: [2, 2, 1, 2].map(|id| shortcut(id, "x", Key::KeyA)).to_vec(),
            ..Settings::default()
        }
        .sanitized();
        let ids: Vec<_> = s.shortcuts.iter().map(|s| s.id).collect();
        // The first owner of an id keeps it, so a later unique one is not taken.
        assert_eq!(ids, [2, 3, 1, 4]);
    }

    #[test]
    fn keeps_at_most_24_shortcuts() {
        let s = Settings {
            shortcuts: (0..40).map(|id| shortcut(id, "x", Key::KeyA)).collect(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(s.shortcuts.len(), 24);
        assert_eq!(s.shortcuts[23].id, 23);
    }

    fn summary(os: TargetOs) -> Vec<(u16, String, Vec<Modifier>, Key)> {
        default_shortcuts(os)
            .into_iter()
            .map(|s| (s.id, s.label, s.modifiers, s.key))
            .collect()
    }

    fn expected(rows: [(&str, &[Modifier], Key); 11]) -> Vec<(u16, String, Vec<Modifier>, Key)> {
        (1..)
            .zip(rows)
            .map(|(id, (label, m, key))| (id, label.to_string(), m.to_vec(), key))
            .collect()
    }

    #[test]
    fn windows_presets() {
        use Modifier::{Alt, Ctrl, Meta, Primary};
        assert_eq!(
            summary(TargetOs::Windows),
            expected([
                ("コピー", &[Primary], Key::KeyC),
                ("貼り付け", &[Primary], Key::KeyV),
                ("元に戻す", &[Primary], Key::KeyZ),
                ("戻る", &[Alt], Key::ArrowLeft),
                ("進む", &[Alt], Key::ArrowRight),
                ("次のタブ", &[Ctrl], Key::Tab),
                ("アプリ切替", &[Alt], Key::Tab),
                ("デスクトップ", &[Meta], Key::KeyD),
                ("音量＋", &[], Key::AudioVolumeUp),
                ("音量−", &[], Key::AudioVolumeDown),
                ("再生/停止", &[], Key::MediaPlayPause),
            ])
        );
    }

    #[test]
    fn mac_presets() {
        use Modifier::{Ctrl, Primary};
        assert_eq!(
            summary(TargetOs::MacOs),
            expected([
                ("コピー", &[Primary], Key::KeyC),
                ("貼り付け", &[Primary], Key::KeyV),
                ("元に戻す", &[Primary], Key::KeyZ),
                ("戻る", &[Primary], Key::BracketLeft),
                ("進む", &[Primary], Key::BracketRight),
                ("次のタブ", &[Ctrl], Key::Tab),
                ("アプリ切替", &[Primary], Key::Tab),
                ("デスクトップ", &[], Key::F11),
                ("音量＋", &[], Key::AudioVolumeUp),
                ("音量−", &[], Key::AudioVolumeDown),
                ("再生/停止", &[], Key::MediaPlayPause),
            ])
        );
    }

    #[test]
    fn the_phone_turns_its_screen_by_itself_until_told_otherwise() {
        assert_eq!(Settings::default().orientation, Orientation::Auto);
        assert_eq!(parse(b"{}").unwrap().orientation, Orientation::Auto);
    }

    #[test]
    fn a_file_from_before_the_deck_takes_the_default_one() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        assert!(older.as_object_mut().unwrap().remove("deck").is_some());
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            deck: Deck::default(),
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn one_broken_part_costs_only_itself() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut file = serde_json::to_value(changed()).unwrap();
        file["deck"]["layouts"][1]["buttons"][3] = json!({"key": "NoSuchKey"});
        file["deck"]["layouts"][0]["dial"][0] = json!({"type": "spin"});
        fs::write(&path, file.to_string()).unwrap();

        let mut expected = changed();
        let default = Deck::default();
        expected.deck.layouts[1].buttons[3] = default.layouts[1].buttons[3].clone();
        expected.deck.layouts[0].dial[0] = default.layouts[0].dial[0].clone();
        assert_eq!(expected.deck.layouts[0].buttons[0], None);
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
    }

    #[test]
    fn the_phone_is_told_names_and_no_keys() {
        let mut settings = Settings {
            mode: Mode::Deck,
            mirror_screen: true,
            ..Settings::default()
        };
        settings.deck.layouts[1].buttons[4] = None;
        settings.deck.layouts[0].buttons[7] = Some(DeckButton {
            label: "あいさつ".into(),
            image: None,
            join: None,
            press: Press::Text {
                text: "ひみつの文章".into(),
            },
        });
        settings.deck.selected = 1;
        let text = settings.client_config_json(false, 1.6);
        assert!(!text.contains("\"modifiers\""), "{text}");
        assert!(!text.contains("\"key\""), "{text}");
        assert!(!text.contains("\"text\""), "{text}");
        assert!(!text.contains("ひみつの文章"), "{text}");

        let sent: Value = serde_json::from_str(&text).unwrap();
        let button = |label: &str, hold: bool| json!({"label": label, "hold": hold});
        let role = |label: &str| json!({"label": label});
        assert_eq!(
            sent["layouts"][0],
            json!({
                "dial": [
                    role("ズーム"),
                    role("ブラシサイズ"),
                    role("元に戻す／やり直す"),
                    role("スクロール"),
                ],
                "buttons": [
                    button("元に戻す", false),
                    button("やり直す", false),
                    button("保存", false),
                    button("コピー", false),
                    button("貼り付け", false),
                    button("選択解除", false),
                    button("ブラシ", false),
                    button("あいさつ", false),
                    button("Alt", true),
                    button("Space", true),
                    button("Shift", true),
                    button("Ctrl", true),
                ],
            })
        );
        assert_eq!(sent["layouts"].as_array().map(Vec::len), Some(LAYOUTS));
        assert_eq!(sent["layouts"][1]["buttons"][4], json!(null));
        assert_eq!(sent["layout"], json!(1));
        assert_eq!(sent["mode"], json!("deck"));
        assert_eq!(sent["screen"], json!(false));
    }

    #[test]
    fn the_phone_is_told_nothing_of_the_app_of_a_button() {
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        let image = ImageId::parse(&"a".repeat(32));
        let app = |id: Option<&str>, path: Option<&str>| Press::App {
            app: App {
                name: "ひみつの名前".into(),
                id: id.map(Into::into),
                path: path.map(Into::into),
                icon: true,
            }
            .into(),
        };
        let buttons = &mut settings.deck.layouts[0].buttons;
        buttons[0] = Some(DeckButton {
            label: "道具".into(),
            image,
            join: Some(Join::Right),
            press: app(Some("Secret.Id!App"), None),
        });
        buttons[2] = Some(DeckButton {
            label: "別の道具".into(),
            image,
            join: None,
            press: app(None, Some(r"C:\secret\tool.exe")),
        });
        let text = settings.client_config_json(false, 1.6);
        for secret in ["\"app\"", "\"path\"", "Secret", "secret", "ひみつの名前"] {
            assert!(!text.contains(secret), "{secret}: {text}");
        }
        let sent: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            sent["layouts"][0]["buttons"][0],
            json!({"label": "道具", "hold": false, "image": "a".repeat(32), "join": "right"})
        );
        assert_eq!(
            sent["layouts"][0]["buttons"][2],
            json!({"label": "別の道具", "hold": false, "image": "a".repeat(32)})
        );
    }

    /// What has since been taken away must cost nothing that is still there.
    #[test]
    fn a_file_from_an_earlier_version_keeps_every_setting_there_still_is() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        older["haptics"] = json!(false);
        older["pauseHotkey"] =
            json!({"enabled": true, "modifiers": ["ctrl", "alt"], "key": "KeyP"});
        fs::write(&path, older.to_string()).unwrap();
        let (mut store, loaded) = SettingsStore::load(&path);
        assert_eq!(loaded, changed());
        assert_eq!(store.load_problem(), None);
        assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
        store.save(&loaded).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.get("haptics"), None);
        assert_eq!(saved.get("pauseHotkey"), None);
    }

    #[test]
    fn client_config_has_only_what_the_phone_needs() {
        let text = changed().client_config_json(false, 1.6);
        let mut value: Value = serde_json::from_str(&text).unwrap();
        // What is in it is checked by `the_phone_is_told_names_and_no_keys`.
        assert!(value.as_object_mut().unwrap().remove("layouts").is_some());
        assert_eq!(
            value,
            json!({
                "type": "config",
                "showButtons": true,
                "showShortcutBar": TOUCHPAD_SHORTCUTS_ENABLED,
                "shortcutBarPosition": "top",
                "orientation": "landscape",
                "tapClick": false,
                "dragLock": false,
                "swipeNavigation": false,
                "pinchZoom": false,
                "palmRejection": "auto",
                "gestures": [2, 3],
                "shortcuts": [{"id": 3, "label": "閉じる"}],
                "paused": false,
                "mode": "pen",
                "screen": true,
                "screenAspect": 1.6,
                "layout": 2,
                "theme": "dark",
            })
        );
    }

    #[test]
    fn retired_shortcut_bar_is_hidden_in_client_config_but_kept_on_disk() {
        let settings = Settings {
            show_shortcut_bar: true,
            ..Settings::default()
        };
        let disk: Value = serde_json::to_value(&settings).unwrap();
        assert_eq!(disk["showShortcutBar"], json!(true));
        let client: Value = serde_json::from_str(&settings.client_config_json(false, 1.6)).unwrap();
        assert_eq!(client["showShortcutBar"], json!(TOUCHPAD_SHORTCUTS_ENABLED));
    }

    #[test]
    fn theme_defaults_to_auto_and_round_trips() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, r#"{"pointerSpeed": 1.25}"#).unwrap();
        let (_, loaded) = SettingsStore::load(&path);
        assert_eq!(loaded.theme, ThemeMode::Auto);

        for (mode, expected) in [
            (ThemeMode::Auto, "auto"),
            (ThemeMode::Dark, "dark"),
            (ThemeMode::Light, "light"),
        ] {
            let settings = Settings {
                theme: mode,
                ..Settings::default()
            };
            let disk: Value = serde_json::to_value(&settings).unwrap();
            assert_eq!(disk["theme"], json!(expected));
            let client: Value =
                serde_json::from_str(&settings.client_config_json(false, 1.6)).unwrap();
            assert_eq!(client["theme"], json!(expected));
        }
    }

    #[test]
    fn client_config_says_when_input_is_paused() {
        let value: Value = serde_json::from_str(&changed().client_config_json(true, 1.6)).unwrap();
        assert_eq!(value["paused"], json!(true));
    }

    #[test]
    fn file_holds_the_hotkey_but_never_the_pause() {
        let value = serde_json::to_value(changed()).unwrap();
        assert_eq!(
            value["openHotkey"],
            json!({"enabled": false, "modifiers": ["alt"], "key": "F3"})
        );
        assert_eq!(value.get("paused"), None);
    }

    #[test]
    fn a_hotkey_needs_a_modifier_unless_it_is_a_function_key() {
        let sanitized = |enabled, modifiers: &[Modifier], key| {
            Settings {
                open_hotkey: Hotkey {
                    enabled,
                    combo: hotkey(modifiers, key),
                },
                ..Settings::default()
            }
            .sanitized()
            .open_hotkey
        };
        let kept = |modifiers: &[Modifier], key| {
            assert_eq!(
                sanitized(true, modifiers, key).combo,
                hotkey(modifiers, key)
            );
        };
        kept(&[], Key::F1);
        kept(&[], Key::F24);
        kept(&[Modifier::Shift], Key::KeyA);
        kept(&[Modifier::Meta], Key::Space);

        let default = Hotkey::open_default().combo;
        for (modifiers, key) in [
            (&[] as &[Modifier], Key::KeyP),
            (&[], Key::Escape),
            (&[], Key::MediaPlayPause),
            (&[Modifier::Ctrl], Key::ControlLeft),
        ] {
            let tamed = sanitized(false, modifiers, key);
            assert_eq!(tamed.combo, default, "{modifiers:?} {key:?}");
            assert!(!tamed.enabled, "off stays off");
        }
        // Each modifier once.
        assert_eq!(
            sanitized(true, &[Modifier::Alt, Modifier::Alt], Key::KeyQ).combo,
            hotkey(&[Modifier::Alt], Key::KeyQ)
        );
    }

    #[test]
    fn the_open_hotkey_is_ctrl_alt_o_by_default() {
        assert_eq!(
            Settings::default().open_hotkey,
            Hotkey {
                enabled: true,
                combo: hotkey(&[Modifier::Ctrl, Modifier::Alt], Key::KeyO),
            }
        );
    }

    #[test]
    fn a_file_from_before_the_open_hotkey_keeps_everything_else() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        older.as_object_mut().unwrap().remove("openHotkey");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            open_hotkey: Hotkey::open_default(),
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn an_open_hotkey_it_cannot_use_takes_its_own_default() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        for broken in [
            json!({"enabled": true, "modifiers": [], "key": "Nope"}),
            json!("Ctrl+P"),
            json!(null),
            // Readable, but a key typed by itself.
            json!({"enabled": true, "modifiers": [], "key": "KeyA"}),
        ] {
            let mut file = serde_json::to_value(changed()).unwrap();
            file["openHotkey"] = broken;
            fs::write(&path, file.to_string()).unwrap();
            let (_, loaded) = SettingsStore::load(&path);
            assert_eq!(loaded.open_hotkey.combo, Hotkey::open_default().combo);
            assert_eq!(loaded.pointer_speed, changed().pointer_speed);
            assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
        }
    }

    /// Those who already have settings are asked once too.
    #[test]
    fn a_file_from_before_the_offer_has_not_answered_it() {
        assert!(!Settings::default().start_offered);
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut older = serde_json::to_value(changed()).unwrap();
        assert_eq!(older["startOffered"], json!(true));
        older.as_object_mut().unwrap().remove("startOffered");
        fs::write(&path, older.to_string()).unwrap();
        let expected = Settings {
            start_offered: false,
            ..changed()
        };
        assert_eq!(SettingsStore::load(&path).1, expected);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    fn image(digit: char) -> Option<ImageId> {
        ImageId::parse(&digit.to_string().repeat(32))
    }

    /// `changed()` with an image on every kind of thing that can have one.
    fn pictured() -> Settings {
        let mut settings = changed();
        settings.shortcuts[0].image = image('1');
        let [first, second, third] = &mut settings.deck.layouts;
        first.dial[0].image = image('2');
        second.buttons[3].as_mut().unwrap().image = image('3');
        second.buttons[5].as_mut().unwrap().image = image('4');
        third.buttons[0].as_mut().unwrap().image = image('5');
        settings
    }

    #[test]
    fn images_are_saved_and_read_again() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let (mut store, _) = SettingsStore::load(&path);
        store.save(&pictured()).unwrap();
        assert_eq!(SettingsStore::load(&path).1, pictured());

        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            file["shortcuts"][0],
            json!({
                "id": 3, "label": "閉じる", "modifiers": ["primary"], "key": "KeyW",
                "image": "1".repeat(32),
            })
        );
        let layouts = &file["deck"]["layouts"];
        assert_eq!(
            layouts[0]["dial"][0],
            json!({"label": "横", "type": "scrollSideways", "image": "2".repeat(32)})
        );
        assert_eq!(
            layouts[1]["buttons"][3],
            json!({
                "label": "全選択", "modifiers": ["primary"], "key": "KeyA", "hold": true,
                "image": "3".repeat(32),
            })
        );
        // A text button.
        assert_eq!(
            layouts[1]["buttons"][5],
            json!({
                "label": "あいさつ", "text": "お世話になっております。\n",
                "image": "4".repeat(32),
            })
        );
    }

    #[test]
    fn without_an_image_nothing_about_one_is_written() {
        let settings = changed();
        for text in [
            serde_json::to_string(&settings).unwrap(),
            settings.client_config_json(false, 1.6),
        ] {
            assert!(!text.contains("\"image\""), "{text}");
        }
    }

    #[test]
    fn a_broken_image_costs_only_the_image() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        for broken in [
            json!("x"),
            json!(5),
            json!(null),
            json!([]),
            json!("A".repeat(32)),
        ] {
            let mut file = serde_json::to_value(pictured()).unwrap();
            file["shortcuts"][0]["image"] = broken.clone();
            let layouts = &mut file["deck"]["layouts"];
            layouts[0]["dial"][0]["image"] = broken.clone();
            layouts[1]["buttons"][3]["image"] = broken.clone();
            layouts[1]["buttons"][5]["image"] = broken.clone();
            fs::write(&path, file.to_string()).unwrap();

            let mut expected = pictured();
            expected.shortcuts[0].image = None;
            let [first, second, _] = &mut expected.deck.layouts;
            first.dial[0].image = None;
            second.buttons[3].as_mut().unwrap().image = None;
            second.buttons[5].as_mut().unwrap().image = None;
            assert_eq!(SettingsStore::load(&path).1, expected, "{broken}");
            assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
        }
    }

    #[test]
    fn a_hide_name_left_in_the_file_is_ignored() {
        // Written by builds that were never released.
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let mut file = serde_json::to_value(pictured()).unwrap();
        for at in [
            "/shortcuts/0",
            "/deck/layouts/0/dial/0",
            "/deck/layouts/1/buttons/3",
            "/deck/layouts/1/buttons/5",
        ] {
            file.pointer_mut(at).unwrap()["hideName"] = json!(true);
        }
        fs::write(&path, file.to_string()).unwrap();

        let loaded = SettingsStore::load(&path).1;
        assert_eq!(loaded, pictured());
        assert_eq!(dir.files(), ["settings.json"], "the file was set aside");
        for text in [
            serde_json::to_string(&loaded).unwrap(),
            loaded.client_config_json(false, 1.6),
        ] {
            assert!(!text.contains("hideName"), "{text}");
        }
    }

    #[test]
    fn every_image_in_use_is_listed() {
        let mut listed: Vec<_> = pictured().images().map(|id| id.to_string()).collect();
        listed.sort();
        assert_eq!(
            listed,
            ['1', '2', '3', '4', '5'].map(|d| d.to_string().repeat(32))
        );
        assert_eq!(changed().images().count(), 0);
    }

    #[test]
    fn the_phone_is_told_which_images_to_show() {
        let text = pictured().client_config_json(false, 1.6);
        let sent: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            sent["shortcuts"],
            json!([{"id": 3, "label": "閉じる", "image": "1".repeat(32)}])
        );
        let layouts = &sent["layouts"];
        assert_eq!(
            layouts[0]["dial"][0],
            json!({"label": "横", "image": "2".repeat(32)})
        );
        assert_eq!(layouts[0]["dial"][1], json!({"label": "ブラシサイズ"}));
        assert_eq!(
            layouts[1]["buttons"][3],
            json!({"label": "全選択", "hold": true, "image": "3".repeat(32)})
        );
        assert_eq!(
            layouts[1]["buttons"][5],
            json!({"label": "あいさつ", "hold": false, "image": "4".repeat(32)})
        );
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nimage";

    /// Images left by an earlier run.
    fn kept_images<const N: usize>(dir: &TempDir) -> [ImageId; N] {
        std::array::from_fn(|_| ImageStore::new(dir.0.join("images")).add(PNG).unwrap())
    }

    /// The start of the app: what it loads, and what it then removes.
    fn start(dir: &TempDir) {
        let (mut store, settings) = SettingsStore::load(dir.0.join("settings.json"));
        if let Some(cleanup) = store.image_cleanup(&settings) {
            cleanup(&ImageStore::new(dir.0.join("images")));
        }
    }

    fn there(dir: &TempDir, id: ImageId) -> bool {
        dir.0.join("images").join(id.to_string()).is_file()
    }

    #[test]
    fn a_start_removes_the_images_nothing_uses() {
        let dir = TempDir::new();
        let [used, backed_up, unused] = kept_images(&dir);
        let mut settings = changed();
        settings.deck.layouts[0].dial[0].image = Some(used);
        let (mut store, _) = SettingsStore::load(dir.0.join("settings.json"));
        store.save(&settings).unwrap();
        // Not even JSON, as what is set aside is.
        let backup = format!("{{\"image\": \"{backed_up}\", oops");
        fs::write(dir.0.join("settings.json.bak"), backup).unwrap();
        let memo = dir.0.join("images").join("memo.txt");
        fs::write(&memo, "x").unwrap();

        start(&dir);
        assert!(there(&dir, used));
        assert!(there(&dir, backed_up));
        assert!(!there(&dir, unused));
        assert!(memo.is_file());
    }

    #[test]
    fn a_start_that_could_not_read_the_settings_removes_no_image() {
        for broken in ["{oops", ""] {
            let dir = TempDir::new();
            let [first, second] = kept_images(&dir);
            let path = dir.0.join("settings.json");
            if broken.is_empty() {
                // Reading a directory fails with something other than NotFound.
                fs::create_dir_all(&path).unwrap();
            } else {
                fs::write(&path, broken).unwrap();
            }
            start(&dir);
            assert!(there(&dir, first) && there(&dir, second), "{broken:?}");
        }
    }

    #[test]
    fn a_start_that_cannot_read_the_backup_removes_no_image() {
        let dir = TempDir::new();
        let [id] = kept_images(&dir);
        fs::write(dir.0.join("settings.json"), "{}").unwrap();
        fs::create_dir_all(dir.0.join("settings.json.bak")).unwrap();
        start(&dir);
        assert!(there(&dir, id));
    }

    /// As when the file has been moved away for a while.
    #[test]
    fn a_start_without_a_settings_file_removes_no_image() {
        let dir = TempDir::new();
        let [first, second] = kept_images(&dir);
        start(&dir);
        assert!(there(&dir, first) && there(&dir, second));
    }

    /// A button as a newer version might write one.
    fn unknown_button(image: ImageId) -> Value {
        json!({"label": "x", "open": "app", "image": image})
    }

    #[test]
    fn an_image_the_file_names_stays_though_its_part_was_not_taken() {
        let dir = TempDir::new();
        let [button, role, shortcut, unused] = kept_images(&dir);
        let mut file = serde_json::to_value(changed()).unwrap();
        let layout = &mut file["deck"]["layouts"][0];
        layout["buttons"][1] = unknown_button(button);
        // One role and one shortcut more than there is room for.
        let zoom = json!({"label": "z", "type": "zoom"});
        let mut roles = vec![zoom.clone(); MAX_ROLES];
        roles.push(json!({"label": "z", "type": "zoom", "image": role}));
        layout["dial"] = roles.into();
        let plain = json!({"id": 1, "label": "x", "modifiers": [], "key": "KeyA"});
        let mut shortcuts = vec![plain.clone(); MAX_SHORTCUTS];
        shortcuts.push(plain);
        shortcuts[MAX_SHORTCUTS]["image"] = json!(shortcut);
        file["shortcuts"] = shortcuts.into();
        let path = dir.0.join("settings.json");
        fs::write(&path, file.to_string()).unwrap();
        assert_eq!(SettingsStore::load(&path).1.images().count(), 0);

        start(&dir);
        assert!(there(&dir, button));
        assert!(there(&dir, role));
        assert!(there(&dir, shortcut));
        assert!(!there(&dir, unused));
    }

    /// A save may have replaced the file by the time it is looked through.
    #[test]
    fn what_is_looked_through_is_the_file_as_it_was_read() {
        let dir = TempDir::new();
        let [id] = kept_images(&dir);
        let mut file = serde_json::to_value(changed()).unwrap();
        file["deck"]["layouts"][0]["buttons"][1] = unknown_button(id);
        let path = dir.0.join("settings.json");
        fs::write(&path, file.to_string()).unwrap();
        let (mut store, settings) = SettingsStore::load(&path);
        store.save(&settings).unwrap();
        let cleanup = store.image_cleanup(&settings).unwrap();
        cleanup(&ImageStore::new(dir.0.join("images")));
        assert!(there(&dir, id));
    }

    /// An editor may save it so, which cannot be read and is set aside.
    #[test]
    fn an_image_named_in_a_backup_in_utf_16_stays() {
        for bytes in [u16::to_le_bytes, u16::to_be_bytes] {
            let dir = TempDir::new();
            let [named, unused] = kept_images(&dir);
            fs::write(dir.0.join("settings.json"), "{}").unwrap();
            let backup: Vec<u8> = format!("\u{feff}{{\"image\": \"{named}\"}}")
                .encode_utf16()
                .flat_map(bytes)
                .collect();
            fs::write(dir.0.join("settings.json.bak"), backup).unwrap();
            start(&dir);
            assert!(there(&dir, named));
            assert!(!there(&dir, unused));
        }
    }

    #[test]
    fn a_start_without_images_or_a_file_does_nothing() {
        let dir = TempDir::new();
        start(&dir);
        assert!(dir.files().is_empty());
    }

    /// Makes `.bak` impossible to write, so no backup can succeed.
    fn block_backup(dir: &TempDir) -> PathBuf {
        let bak = dir.0.join("settings.json.bak");
        fs::create_dir_all(bak.join("occupied")).unwrap();
        bak
    }

    #[test]
    fn unread_file_is_not_overwritten_without_a_backup() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        // Reading a directory fails with something other than NotFound.
        fs::create_dir_all(path.join("original")).unwrap();
        let bak = block_backup(&dir);

        let (mut store, settings) = SettingsStore::load(&path);
        assert_eq!(settings, Settings::default());
        assert!(store.save(&changed()).is_err());
        assert!(path.join("original").is_dir());

        fs::remove_dir_all(&bak).unwrap();
        store.save(&changed()).unwrap();
        assert!(bak.join("original").is_dir());
        assert_eq!(SettingsStore::load(&path).1, changed());
    }

    #[test]
    fn corrupt_file_is_not_overwritten_without_a_backup() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, b"{oops").unwrap();
        let bak = block_backup(&dir);

        let (mut store, settings) = SettingsStore::load(&path);
        assert_eq!(settings, Settings::default());
        assert!(store.save(&changed()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{oops");

        fs::remove_dir_all(&bak).unwrap();
        store.save(&changed()).unwrap();
        assert_eq!(fs::read(&bak).unwrap(), b"{oops");
        store.save(&Settings::default()).unwrap();
        assert_eq!(fs::read(&bak).unwrap(), b"{oops");
    }

    #[test]
    fn leading_bom_is_accepted() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        fs::write(&path, "\u{feff}{\"pointerSpeed\": 2}").unwrap();
        assert_eq!(SettingsStore::load(&path).1.pointer_speed, 2.0);
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn saved_values_are_sanitized() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let (mut store, _) = SettingsStore::load(&path);
        store
            .save(&Settings {
                pointer_speed: f32::NAN,
                scroll_speed: 100.0,
                ..Settings::default()
            })
            .unwrap();
        let (_, loaded) = SettingsStore::load(&path);
        assert_eq!((loaded.pointer_speed, loaded.scroll_speed), (1.0, 5.0));
        assert_eq!(dir.files(), ["settings.json"]);
    }

    #[test]
    fn load_tells_what_went_wrong() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        assert_eq!(SettingsStore::load(&path).0.load_problem(), None);

        fs::write(&path, "{}").unwrap();
        assert_eq!(SettingsStore::load(&path).0.load_problem(), None);

        fs::write(&path, b"{oops").unwrap();
        assert_eq!(
            SettingsStore::load(&path).0.load_problem(),
            Some(LoadProblem::Corrupt { backed_up: true })
        );

        fs::write(&path, b"{oops").unwrap();
        fs::remove_file(dir.0.join("settings.json.bak")).unwrap();
        block_backup(&dir);
        assert_eq!(
            SettingsStore::load(&path).0.load_problem(),
            Some(LoadProblem::Corrupt { backed_up: false })
        );

        // Reading a directory fails with something other than NotFound.
        fs::remove_file(&path).unwrap();
        fs::create_dir_all(&path).unwrap();
        assert_eq!(
            SettingsStore::load(&path).0.load_problem(),
            Some(LoadProblem::Unreadable)
        );
    }

    #[test]
    fn backgrounds_round_trip_are_omitted_when_absent_and_broken_values_become_none() {
        let dir = TempDir::new();
        let path = dir.0.join("settings.json");
        let (mut store, _) = SettingsStore::load(&path);
        let mut settings = changed();
        settings.touchpad_background = image('6');
        settings.pen_background = image('7');
        settings.deck.layouts[0].background = image('8');
        store.save(&settings).unwrap();
        assert_eq!(SettingsStore::load(&path).1, settings);

        let file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(file["touchpadBackground"], json!("6".repeat(32)));
        assert_eq!(file["penBackground"], json!("7".repeat(32)));
        assert_eq!(
            file["deck"]["layouts"][0]["background"],
            json!("8".repeat(32))
        );
        assert!(file["deck"]["layouts"][1].get("background").is_none());

        for bad in [json!("x"), json!(5), json!(null), json!("A".repeat(32))] {
            let mut broken = file.clone();
            broken["touchpadBackground"] = bad.clone();
            broken["penBackground"] = bad.clone();
            broken["deck"]["layouts"][0]["background"] = bad.clone();
            fs::write(&path, broken.to_string()).unwrap();
            let loaded = SettingsStore::load(&path).1;
            assert_eq!(loaded.touchpad_background, None, "{bad}");
            assert_eq!(loaded.pen_background, None, "{bad}");
            assert_eq!(loaded.deck.layouts[0].background, None, "{bad}");
            assert_eq!(dir.files(), ["settings.json"]);
        }

        let plain = serde_json::to_string(&changed()).unwrap();
        assert!(!plain.contains("touchpadBackground"), "{plain}");
        assert!(!plain.contains("penBackground"), "{plain}");
        assert!(!plain.contains("\"background\""), "{plain}");
    }

    #[test]
    fn client_config_background_depends_on_mode_and_mirror_screen_not_paused() {
        let pad_bg = image('1');
        let pen_bg = image('2');
        let deck_bg = image('3');
        for mode in [Mode::Touchpad, Mode::Pen, Mode::Monitor, Mode::Deck] {
            for mirror_screen in [false, true] {
                for paused in [false, true] {
                    let mut settings = Settings {
                        mode,
                        mirror_screen,
                        touchpad_background: pad_bg,
                        pen_background: pen_bg,
                        ..Settings::default()
                    };
                    settings.deck.layouts[0].background = deck_bg;
                    let sent: Value =
                        serde_json::from_str(&settings.client_config_json(paused, 1.6)).unwrap();
                    let expected = match mode {
                        Mode::Touchpad => pad_bg.map(|id| json!(id)),
                        Mode::Pen if !mirror_screen => pen_bg.map(|id| json!(id)),
                        _ => None,
                    };
                    let case = format!("{mode:?} mirror={mirror_screen} paused={paused}");
                    assert_eq!(sent.get("background"), expected.as_ref(), "{case}");
                    assert_eq!(sent["layouts"][0]["background"], json!("3".repeat(32)));
                    assert!(sent["layouts"][1].get("background").is_none());
                }
            }
        }
        // Explicitly verify paused=false and screen=false still omits pen background when mirroring.
        let mirrored_pen = Settings {
            mode: Mode::Pen,
            mirror_screen: true,
            pen_background: pen_bg,
            ..Settings::default()
        };
        let sent: Value =
            serde_json::from_str(&mirrored_pen.config_json(false, 1.6, false)).unwrap();
        assert!(sent.get("background").is_none());
    }

    #[test]
    fn client_config_sends_join_and_null_for_hidden_slots() {
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        let layout = &mut settings.deck.layouts[0];
        layout.buttons[0].as_mut().unwrap().join = Some(Join::Right);
        layout.buttons[2].as_mut().unwrap().join = Some(Join::Below);
        assert!(layout.buttons[1].is_some());
        assert!(layout.buttons[5].is_some());
        let sent: Value = serde_json::from_str(&settings.client_config_json(false, 1.6)).unwrap();
        let buttons = &sent["layouts"][0]["buttons"];
        assert_eq!(buttons[0]["join"], json!("right"));
        assert_eq!(buttons[1], json!(null));
        assert_eq!(buttons[2]["join"], json!("below"));
        assert_eq!(buttons[5], json!(null));
        assert!(buttons[3].get("join").is_none());
    }

    #[test]
    fn background_and_hidden_button_images_are_kept_by_cleanup() {
        let dir = TempDir::new();
        let [pad_bg, pen_bg, deck_bg, hidden_img, unused] = kept_images(&dir);
        let mut settings = changed();
        settings.touchpad_background = Some(pad_bg);
        settings.pen_background = Some(pen_bg);
        settings.deck.layouts[0].background = Some(deck_bg);
        let layout = &mut settings.deck.layouts[1];
        layout.buttons[3].as_mut().unwrap().join = Some(Join::Right);
        layout.buttons[4].as_mut().unwrap().image = Some(hidden_img);
        let (mut store, _) = SettingsStore::load(dir.0.join("settings.json"));
        store.save(&settings).unwrap();

        let listed: HashSet<_> = settings.images().collect();
        for id in [pad_bg, pen_bg, deck_bg, hidden_img] {
            assert!(listed.contains(&id), "{id}");
        }
        start(&dir);
        for id in [pad_bg, pen_bg, deck_bg, hidden_img] {
            assert!(there(&dir, id), "{id}");
        }
        assert!(!there(&dir, unused));
    }

    #[test]
    fn client_config_sends_dial_switch_label_and_hides_layout_target() {
        let mut settings = Settings {
            mode: Mode::Deck,
            ..Settings::default()
        };
        settings.deck.layouts[0].dial_center = Some(LayoutTarget::Next);
        settings.deck.layouts[1].dial_center = Some(LayoutTarget::Index(2));
        settings.deck.layouts[2].name = "カスタム".into();
        settings.deck.layouts[0].buttons[0] = Some(DeckButton {
            label: "切り替え".into(),
            image: None,
            join: None,
            press: Press::SwitchLayout {
                layout: LayoutTarget::Index(2),
            },
        });
        let sent: Value = serde_json::from_str(&settings.client_config_json(false, 1.6)).unwrap();
        assert_eq!(sent["layouts"][0]["dialSwitch"], json!("次の配置"));
        assert_eq!(sent["layouts"][1]["dialSwitch"], json!("カスタム"));
        assert!(sent["layouts"][2].get("dialSwitch").is_none());
        assert_eq!(
            sent["layouts"][0]["buttons"][0],
            json!({"label": "切り替え", "hold": false})
        );
    }
}
