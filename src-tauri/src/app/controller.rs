//! The app's actions, apart from the Tauri glue.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::hotkey::Hotkeys;
use super::saver::Saver;
use super::view::{self, AppState, HotkeyState, QrCache};
use crate::config::{default_shortcuts, KeyCombo, PauseHotkey, Settings};
use crate::input::TargetOs;
use crate::network::Candidate;
use crate::server::Hub;

pub struct Controller {
    pub hub: Arc<Hub>,
    pub saver: Arc<Saver>,
    /// The port being served, or why none is.
    server: Mutex<Result<u16, String>>,
    /// The latest address lookup.
    network: Mutex<Result<Vec<Candidate>, String>>,
    qr: Mutex<QrCache>,
    hotkey: Mutex<Registration>,
}

/// What the OS has been asked for.
#[derive(Default)]
struct Registration {
    registered: Option<KeyCombo>,
    refused: Option<KeyCombo>,
    /// The OS has been told to let go of `registered` for a while.
    suspended: bool,
}

impl Registration {
    /// Registers `wanted` in place of what there was. If the OS will not give
    /// it, what there was stays.
    fn change(&mut self, os: &dyn Hotkeys, wanted: Option<KeyCombo>) -> bool {
        self.resume(os);
        self.refused = None;
        if wanted == self.registered {
            return true;
        }
        if let Some(combo) = &wanted {
            if os.register(combo).is_err() {
                self.refused = wanted;
                return false;
            }
        }
        if let Some(old) = std::mem::replace(&mut self.registered, wanted) {
            os.unregister(&old);
        }
        true
    }

    /// Lets go of the combination for now, so that its keys reach the window.
    fn suspend(&mut self, os: &dyn Hotkeys) {
        if !self.suspended {
            self.suspended = true;
            if let Some(combo) = &self.registered {
                os.unregister(combo);
            }
        }
    }

    /// Takes it back. Another program may have taken it meanwhile.
    fn resume(&mut self, os: &dyn Hotkeys) {
        if !std::mem::take(&mut self.suspended) {
            return;
        }
        if let Some(combo) = &self.registered {
            if os.register(combo).is_err() {
                self.refused = self.registered.take();
            }
        }
    }
}

impl Controller {
    pub fn new(hub: Arc<Hub>, saver: Arc<Saver>, server: Result<u16, String>) -> Self {
        Self {
            hub,
            saver,
            server: Mutex::new(server),
            network: Mutex::new(Ok(Vec::new())),
            qr: Mutex::default(),
            hotkey: Mutex::default(),
        }
    }

    pub fn state(&self) -> AppState {
        let settings = self.hub.settings();
        let connection = view::connection(
            &lock(&self.server),
            &lock(&self.network),
            settings.preferred_ip,
            &self.hub.token(),
            &mut lock(&self.qr),
        );
        AppState {
            connection,
            settings,
            status: self.hub.status(),
            os: TargetOs::current(),
            notices: self.saver.notices(),
            hotkey: self.hotkey_state(),
        }
    }

    fn hotkey_state(&self) -> HotkeyState {
        let hotkey = lock(&self.hotkey);
        HotkeyState {
            active: hotkey.registered.is_some(),
            refused: hotkey.refused.clone(),
        }
    }

    /// Registers the saved hotkey. A refusal is left for the window to say.
    pub fn start_hotkey(&self, os: &dyn Hotkeys) {
        let wanted = wanted(&self.hub.settings().pause_hotkey);
        lock(&self.hotkey).change(os, wanted);
    }

    /// The hotkey chosen in the window. It is saved only if the OS gives it, so
    /// that the settings keep the one that works.
    pub fn set_hotkey(&self, os: &dyn Hotkeys, hotkey: PauseHotkey) {
        let settings = Settings {
            pause_hotkey: hotkey,
            ..self.hub.settings()
        }
        .sanitized();
        // Not held over `apply`, which takes the hub's lock.
        let given = lock(&self.hotkey).change(os, wanted(&settings.pause_hotkey));
        if given {
            self.apply(settings);
        }
    }

    pub fn release_hotkey(&self, os: &dyn Hotkeys) {
        lock(&self.hotkey).change(os, None);
    }

    /// While the window records a key, the hotkey must not act on it.
    pub fn suspend_hotkey(&self, os: &dyn Hotkeys) {
        lock(&self.hotkey).suspend(os);
    }

    pub fn resume_hotkey(&self, os: &dyn Hotkeys) {
        lock(&self.hotkey).resume(os);
    }

    /// Stores an address lookup. True if it differs from the last one.
    pub fn set_network(&self, found: io::Result<Vec<Candidate>>) -> bool {
        let found = found.map_err(|error| error.to_string());
        let mut current = lock(&self.network);
        let changed = *current != found;
        *current = found;
        changed
    }

    pub fn server_failed(&self, error: String) {
        *lock(&self.server) = Err(error);
    }

    /// Settings sent by the window.
    pub fn update_settings(&self, settings: Settings) {
        // The address is chosen with `select_ip` only, the hotkey with
        // `set_hotkey`.
        let current = self.hub.settings();
        self.apply(Settings {
            preferred_ip: current.preferred_ip,
            pause_hotkey: current.pause_hotkey,
            ..settings
        });
    }

    pub fn reset_shortcuts(&self) {
        self.apply(Settings {
            shortcuts: default_shortcuts(TargetOs::current()),
            ..self.hub.settings()
        });
    }

    pub fn select_ip(&self, ip: Option<Ipv4Addr>) {
        self.apply(Settings {
            preferred_ip: ip,
            ..self.hub.settings()
        });
    }

    /// Releases all input and writes what is still unsaved.
    pub fn shutdown(&self) {
        self.hub.shutdown();
        self.saver.flush();
    }

    fn apply(&self, settings: Settings) {
        let settings = settings.sanitized();
        self.hub.update_settings(settings.clone());
        self.saver.schedule(settings);
    }
}

fn wanted(hotkey: &PauseHotkey) -> Option<KeyCombo> {
    hotkey.enabled.then(|| hotkey.combo.clone())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::config::{KeyCombo, PauseHotkey, SettingsStore};
    use crate::input::{platform_backend, InputEngine, Key, Modifier};
    use crate::testing::TempDir;

    fn controller(dir: &TempDir) -> Controller {
        let (store, settings) = SettingsStore::load(dir.0.join("settings.json"));
        let engine = InputEngine::new(platform_backend(), &settings);
        let hub = Hub::new(engine, settings);
        Controller::new(hub, Saver::new(Some(store)), Ok(47800))
    }

    fn on_disk(dir: &TempDir) -> Settings {
        SettingsStore::load(dir.0.join("settings.json")).1
    }

    fn address() -> Candidate {
        Candidate {
            ip: Ipv4Addr::new(192, 168, 1, 2),
            name: "eth0".into(),
            is_virtual: false,
        }
    }

    #[test]
    fn one_sanitized_value_reaches_phone_disk_and_window() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let mut sent = Settings {
            pointer_speed: 100.0,
            ..Settings::default()
        };
        sent.shortcuts[0].label = "  ".into();
        app.update_settings(sent);
        app.shutdown();

        let applied = app.hub.settings();
        assert_eq!(applied.pointer_speed, 5.0);
        assert_eq!(applied.shortcuts[0].label, "KeyC");
        assert_eq!(on_disk(&dir), applied);
        assert_eq!(app.state().settings, applied);
    }

    #[test]
    fn only_select_ip_changes_the_address() {
        let dir = TempDir::new();
        let app = controller(&dir);
        app.set_network(Ok(vec![address()]));
        app.select_ip(Some(address().ip));
        // The window may still hold settings from before the choice.
        app.update_settings(Settings::default());
        assert_eq!(app.state().settings.preferred_ip, Some(address().ip));
        app.select_ip(None);
        app.shutdown();
        assert_eq!(on_disk(&dir).preferred_ip, None);
    }

    #[test]
    fn reset_restores_only_the_shortcuts() {
        let dir = TempDir::new();
        let app = controller(&dir);
        app.update_settings(Settings {
            pointer_speed: 2.0,
            shortcuts: Vec::new(),
            ..Settings::default()
        });
        app.reset_shortcuts();
        app.shutdown();
        let saved = on_disk(&dir);
        assert_eq!(saved.pointer_speed, 2.0);
        assert_eq!(saved.shortcuts, default_shortcuts(TargetOs::current()));
    }

    /// Stands for the OS, where another program may have a combination.
    #[derive(Default)]
    struct Fake {
        held: RefCell<Vec<KeyCombo>>,
        taken: Vec<KeyCombo>,
    }

    impl Hotkeys for Fake {
        fn register(&self, combo: &KeyCombo) -> Result<(), String> {
            let mut held = self.held.borrow_mut();
            if self.taken.contains(combo) || held.contains(combo) {
                return Err("already registered".into());
            }
            held.push(combo.clone());
            Ok(())
        }

        fn unregister(&self, combo: &KeyCombo) {
            self.held.borrow_mut().retain(|held| held != combo);
        }
    }

    fn combo(key: Key) -> KeyCombo {
        KeyCombo {
            modifiers: vec![Modifier::Ctrl, Modifier::Alt],
            key,
        }
    }

    fn on(key: Key) -> PauseHotkey {
        PauseHotkey {
            enabled: true,
            combo: combo(key),
        }
    }

    fn off(key: Key) -> PauseHotkey {
        PauseHotkey {
            enabled: false,
            combo: combo(key),
        }
    }

    fn shown(app: &Controller) -> (bool, Option<KeyCombo>) {
        let hotkey = app.state().hotkey;
        (hotkey.active, hotkey.refused)
    }

    #[test]
    fn the_saved_hotkey_is_registered_at_the_start_and_let_go_at_exit() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(shown(&app), (true, None));
        app.release_hotkey(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn a_hotkey_that_is_off_is_not_registered() {
        let dir = TempDir::new();
        let app = controller(&dir);
        app.hub.update_settings(Settings {
            pause_hotkey: off(Key::KeyP),
            ..Settings::default()
        });
        let os = Fake::default();
        app.start_hotkey(&os);
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
    }

    #[test]
    fn a_hotkey_taken_at_the_start_stays_in_the_settings_and_is_told() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyP)],
            ..Fake::default()
        };
        app.start_hotkey(&os);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyP))));

        // Another one is tried when chosen.
        app.set_hotkey(&os, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyL)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn changing_the_hotkey_moves_the_registration_and_is_saved() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        app.set_hotkey(&os, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyL)]);
        app.shutdown();
        assert_eq!(on_disk(&dir).pause_hotkey, on(Key::KeyL));
    }

    #[test]
    fn a_refused_change_keeps_the_hotkey_there_was() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyL)],
            ..Fake::default()
        };
        app.start_hotkey(&os);
        app.set_hotkey(&os, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        assert_eq!(shown(&app), (true, Some(combo(Key::KeyL))));

        // The next change takes the warning away.
        app.set_hotkey(&os, on(Key::KeyM));
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn the_hotkey_can_be_turned_off_and_on_and_changed_while_off() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyL)],
            ..Fake::default()
        };
        app.start_hotkey(&os);
        app.set_hotkey(&os, off(Key::KeyP));
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyP));

        // Nothing to register, so nothing can refuse it.
        app.set_hotkey(&os, off(Key::KeyL));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyL));
        app.set_hotkey(&os, on(Key::KeyL));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyL));
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyL))));

        app.set_hotkey(&os, on(Key::KeyM));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyM)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn a_hotkey_without_a_modifier_is_never_registered() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        app.set_hotkey(
            &os,
            PauseHotkey {
                enabled: true,
                combo: KeyCombo {
                    modifiers: Vec::new(),
                    key: Key::KeyA,
                },
            },
        );
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
    }

    #[test]
    fn only_set_hotkey_changes_the_hotkey() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.set_hotkey(&os, on(Key::KeyL));
        // The window may still hold settings from before the change.
        app.update_settings(Settings::default());
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyL));
    }

    /// While the window records a key, the hotkey must reach the window.
    #[test]
    fn suspending_lets_go_of_the_hotkey_until_resumed() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        app.suspend_hotkey(&os);
        assert!(os.held.borrow().is_empty());
        // It is still the hotkey, so the window says nothing of it.
        assert_eq!(shown(&app), (true, None));
        app.suspend_hotkey(&os);
        app.resume_hotkey(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        app.resume_hotkey(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        app.release_hotkey(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn with_no_hotkey_suspending_and_resuming_register_nothing() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.suspend_hotkey(&os);
        app.resume_hotkey(&os);
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
    }

    #[test]
    fn a_hotkey_taken_while_suspended_is_told() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let mut os = Fake::default();
        app.start_hotkey(&os);
        app.suspend_hotkey(&os);
        os.taken = vec![combo(Key::KeyP)];
        app.resume_hotkey(&os);
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyP))));
        // It is tried again when chosen again.
        os.taken.clear();
        app.set_hotkey(&os, on(Key::KeyP));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn a_change_while_suspended_ends_the_suspension() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        for (chosen, held) in [
            (on(Key::KeyL), vec![combo(Key::KeyL)]),
            (off(Key::KeyL), Vec::new()),
            (on(Key::KeyM), vec![combo(Key::KeyM)]),
            // The same one again must not stay let go.
            (on(Key::KeyM), vec![combo(Key::KeyM)]),
        ] {
            app.suspend_hotkey(&os);
            app.set_hotkey(&os, chosen.clone());
            assert_eq!(*os.held.borrow(), held, "{chosen:?}");
            app.resume_hotkey(&os);
            assert_eq!(*os.held.borrow(), held, "{chosen:?}");
        }
    }

    #[test]
    fn exiting_while_suspended_leaves_nothing_registered() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkey(&os);
        app.suspend_hotkey(&os);
        app.release_hotkey(&os);
        app.resume_hotkey(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn state_follows_network_and_server() {
        let dir = TempDir::new();
        let app = controller(&dir);
        assert!(app.state().connection.problem.is_some());

        assert!(app.set_network(Ok(vec![address()])));
        assert!(!app.set_network(Ok(vec![address()])));
        let url = app.state().connection.url.unwrap();
        assert!(url.ends_with(&app.hub.token()), "{url}");

        assert!(app.set_network(Err(io::Error::other("denied"))));
        let problem = app.state().connection.problem.unwrap();
        assert!(problem.detail.contains("denied"));

        app.set_network(Ok(vec![address()]));
        app.server_failed("stopped".into());
        assert_eq!(app.state().connection.url, None);
    }
}
