//! The app's actions, apart from the Tauri glue.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::hotkey::{Hotkeys, Role};
use super::saver::Saver;
use super::view::{self, AppState, HotkeyState, Hotkeys as HotkeyStates, QrCache};
use crate::config::{default_shortcuts, Hotkey, KeyCombo, Settings};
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
    /// In the order of `Role::ALL`.
    hotkeys: Mutex<[Registration; 2]>,
}

/// What the OS has been asked for.
#[derive(Default)]
struct Registration {
    registered: Option<KeyCombo>,
    refused: Option<KeyCombo>,
    /// `refused` is the other hotkey's combination.
    clash: bool,
    /// The OS has been told to let go of `registered` for a while.
    suspended: bool,
}

impl Registration {
    /// Registers `wanted` in place of what there was. If the OS will not give
    /// it, what there was stays.
    fn change(&mut self, os: &dyn Hotkeys, wanted: Option<KeyCombo>) -> bool {
        self.resume(os);
        self.refused = None;
        self.clash = false;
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
                self.clash = false;
            }
        }
    }

    /// Leaves what there is, and says that `wanted` is the other hotkey's.
    fn clashes(&mut self, os: &dyn Hotkeys, wanted: KeyCombo) {
        self.resume(os);
        self.refused = Some(wanted);
        self.clash = true;
    }

    fn state(&self) -> HotkeyState {
        HotkeyState {
            active: self.registered.is_some(),
            refused: self.refused.clone(),
            clash: self.clash,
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
            hotkeys: Mutex::default(),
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
            hotkeys: self.hotkey_states(),
        }
    }

    fn hotkey_states(&self) -> HotkeyStates {
        let [pause, open] = &*lock(&self.hotkeys);
        HotkeyStates {
            pause: pause.state(),
            open: open.state(),
        }
    }

    /// Registers the saved hotkeys. A refusal is left for the window to say.
    pub fn start_hotkeys(&self, os: &dyn Hotkeys) {
        let settings = self.hub.settings();
        let mut hotkeys = lock(&self.hotkeys);
        for role in Role::ALL {
            register_saved(&mut hotkeys, os, &settings, role);
        }
    }

    /// A hotkey chosen in the window. It is saved only if it can be had, so
    /// that the settings keep the one that works.
    pub fn set_hotkey(&self, os: &dyn Hotkeys, role: Role, hotkey: Hotkey) {
        let mut settings = self.hub.settings();
        *role.of_mut(&mut settings) = hotkey;
        let settings = settings.sanitized();
        let chosen = role.of(&settings);
        // Not held over `apply`, which takes the hub's lock.
        let given = {
            let mut hotkeys = lock(&self.hotkeys);
            // The recording is over, for both.
            for registration in hotkeys.iter_mut() {
                registration.resume(os);
            }
            match wanted(chosen) {
                Some(combo) if clashes(&settings, role, &combo) => {
                    hotkeys[role as usize].clashes(os, combo);
                    false
                }
                wanted => hotkeys[role as usize].change(os, wanted),
            }
        };
        if given {
            self.apply(settings.clone());
            // The other may have been waiting for these keys to be free.
            let mut hotkeys = lock(&self.hotkeys);
            let other = role.other();
            if hotkeys[other as usize].clash {
                register_saved(&mut hotkeys, os, &settings, other);
            }
        }
    }

    /// Which hotkey has the combination `is` accepts.
    pub fn pressed(&self, is: impl Fn(&KeyCombo) -> bool) -> Option<Role> {
        let hotkeys = lock(&self.hotkeys);
        Role::ALL
            .into_iter()
            .find(|&role| hotkeys[role as usize].registered.as_ref().is_some_and(&is))
    }

    pub fn release_hotkeys(&self, os: &dyn Hotkeys) {
        for registration in lock(&self.hotkeys).iter_mut() {
            registration.change(os, None);
        }
    }

    /// While the window records a key, the hotkeys must not act on it.
    pub fn suspend_hotkeys(&self, os: &dyn Hotkeys) {
        for registration in lock(&self.hotkeys).iter_mut() {
            registration.suspend(os);
        }
    }

    pub fn resume_hotkeys(&self, os: &dyn Hotkeys) {
        for registration in lock(&self.hotkeys).iter_mut() {
            registration.resume(os);
        }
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
        // The address is chosen with `select_ip` only, the hotkeys with
        // `set_hotkey`.
        let current = self.hub.settings();
        self.apply(Settings {
            preferred_ip: current.preferred_ip,
            pause_hotkey: current.pause_hotkey,
            open_hotkey: current.open_hotkey,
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

fn wanted(hotkey: &Hotkey) -> Option<KeyCombo> {
    hotkey.enabled.then(|| hotkey.combo.clone())
}

/// Whether the other hotkey is on with the same keys.
fn clashes(settings: &Settings, role: Role, combo: &KeyCombo) -> bool {
    let other = role.other().of(settings);
    other.enabled && other.combo.same_keys(combo, TargetOs::current())
}

/// Registers what the settings say for `role`. Of two saved with the same
/// keys, the pause keeps them.
fn register_saved(
    hotkeys: &mut [Registration; 2],
    os: &dyn Hotkeys,
    settings: &Settings,
    role: Role,
) {
    let registration = &mut hotkeys[role as usize];
    match wanted(role.of(settings)) {
        Some(combo) if role == Role::Open && clashes(settings, role, &combo) => {
            registration.clashes(os, combo);
        }
        wanted => {
            registration.change(os, wanted);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::config::{Hotkey, KeyCombo, SettingsStore};
    use crate::input::{platform_backend, InputEngine, Key, Modifier};
    use crate::testing::TempDir;

    fn controller(dir: &TempDir) -> Controller {
        let (store, settings) = SettingsStore::load(dir.0.join("settings.json"));
        let engine = InputEngine::new(platform_backend(), &settings);
        let hub = Hub::new(engine, settings);
        Controller::new(hub, Saver::new(Some(store)), Ok(47800))
    }

    /// With the hotkey that opens the window off, for the pause hotkey's tests.
    fn pause_only(dir: &TempDir) -> Controller {
        let app = controller(dir);
        app.hub.update_settings(Settings {
            open_hotkey: off(Key::KeyO),
            ..app.hub.settings()
        });
        app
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

    fn on(key: Key) -> Hotkey {
        Hotkey {
            enabled: true,
            combo: combo(key),
        }
    }

    fn off(key: Key) -> Hotkey {
        Hotkey {
            enabled: false,
            combo: combo(key),
        }
    }

    fn shown(app: &Controller) -> (bool, Option<KeyCombo>) {
        let hotkey = app.state().hotkeys.pause;
        (hotkey.active, hotkey.refused)
    }

    #[test]
    fn the_saved_hotkey_is_registered_at_the_start_and_let_go_at_exit() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(shown(&app), (true, None));
        app.release_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn a_hotkey_that_is_off_is_not_registered() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        app.hub.update_settings(Settings {
            pause_hotkey: off(Key::KeyP),
            ..app.hub.settings()
        });
        let os = Fake::default();
        app.start_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
    }

    #[test]
    fn a_hotkey_taken_at_the_start_stays_in_the_settings_and_is_told() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyP)],
            ..Fake::default()
        };
        app.start_hotkeys(&os);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyP))));

        // Another one is tried when chosen.
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyL)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn changing_the_hotkey_moves_the_registration_and_is_saved() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyL)]);
        app.shutdown();
        assert_eq!(on_disk(&dir).pause_hotkey, on(Key::KeyL));
    }

    #[test]
    fn a_refused_change_keeps_the_hotkey_there_was() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyL)],
            ..Fake::default()
        };
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        assert_eq!(shown(&app), (true, Some(combo(Key::KeyL))));

        // The next change takes the warning away.
        app.set_hotkey(&os, Role::Pause, on(Key::KeyM));
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn the_hotkey_can_be_turned_off_and_on_and_changed_while_off() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake {
            taken: vec![combo(Key::KeyL)],
            ..Fake::default()
        };
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Pause, off(Key::KeyP));
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyP));

        // Nothing to register, so nothing can refuse it.
        app.set_hotkey(&os, Role::Pause, off(Key::KeyL));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyL));
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyL));
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyL))));

        app.set_hotkey(&os, Role::Pause, on(Key::KeyM));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyM)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn a_hotkey_without_a_modifier_is_never_registered() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.set_hotkey(
            &os,
            Role::Pause,
            Hotkey {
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
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        // The window may still hold settings from before the change.
        app.update_settings(Settings::default());
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyL));
    }

    /// While the window records a key, the hotkey must reach the window.
    #[test]
    fn suspending_lets_go_of_the_hotkey_until_resumed() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.suspend_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
        // It is still the hotkey, so the window says nothing of it.
        assert_eq!(shown(&app), (true, None));
        app.suspend_hotkeys(&os);
        app.resume_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        app.resume_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));
        app.release_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn with_no_hotkey_suspending_and_resuming_register_nothing() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.suspend_hotkeys(&os);
        app.resume_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
        assert_eq!(shown(&app), (false, None));
    }

    #[test]
    fn a_hotkey_taken_while_suspended_is_told() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let mut os = Fake::default();
        app.start_hotkeys(&os);
        app.suspend_hotkeys(&os);
        os.taken = vec![combo(Key::KeyP)];
        app.resume_hotkeys(&os);
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyP))));
        // It is tried again when chosen again.
        os.taken.clear();
        app.set_hotkey(&os, Role::Pause, on(Key::KeyP));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(shown(&app), (true, None));
    }

    #[test]
    fn a_change_while_suspended_ends_the_suspension() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        for (chosen, held) in [
            (on(Key::KeyL), vec![combo(Key::KeyL)]),
            (off(Key::KeyL), Vec::new()),
            (on(Key::KeyM), vec![combo(Key::KeyM)]),
            // The same one again must not stay let go.
            (on(Key::KeyM), vec![combo(Key::KeyM)]),
        ] {
            app.suspend_hotkeys(&os);
            app.set_hotkey(&os, Role::Pause, chosen.clone());
            assert_eq!(*os.held.borrow(), held, "{chosen:?}");
            app.resume_hotkeys(&os);
            assert_eq!(*os.held.borrow(), held, "{chosen:?}");
        }
    }

    #[test]
    fn exiting_while_suspended_leaves_nothing_registered() {
        let dir = TempDir::new();
        let app = pause_only(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.suspend_hotkeys(&os);
        app.release_hotkeys(&os);
        app.resume_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
    }

    fn open_state(app: &Controller) -> (bool, Option<KeyCombo>, bool) {
        let open = app.state().hotkeys.open;
        (open.active, open.refused, open.clash)
    }

    #[test]
    fn both_hotkeys_are_registered_at_the_start_and_let_go_at_exit() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP), combo(Key::KeyO)]);
        assert_eq!(open_state(&app), (true, None, false));
        app.release_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
    }

    #[test]
    fn a_press_is_told_apart_by_its_combination() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        let pressed = |key| app.pressed(|held| *held == combo(key));
        assert_eq!(pressed(Key::KeyP), None, "nothing registered yet");
        app.start_hotkeys(&os);
        assert_eq!(pressed(Key::KeyP), Some(Role::Pause));
        assert_eq!(pressed(Key::KeyO), Some(Role::Open));
        assert_eq!(pressed(Key::KeyL), None);
        app.set_hotkey(&os, Role::Open, off(Key::KeyO));
        assert_eq!(pressed(Key::KeyO), None);
    }

    #[test]
    fn the_open_hotkey_is_changed_saved_and_turned_off() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Open, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP), combo(Key::KeyL)]);
        app.set_hotkey(&os, Role::Open, off(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        app.shutdown();
        assert_eq!(on_disk(&dir).open_hotkey, off(Key::KeyL));
        assert_eq!(on_disk(&dir).pause_hotkey, on(Key::KeyP));
    }

    #[test]
    fn the_two_hotkeys_cannot_be_given_the_same_keys() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Open, on(Key::KeyP));
        assert_eq!(open_state(&app), (true, Some(combo(Key::KeyP)), true));
        assert_eq!(app.state().settings.open_hotkey, on(Key::KeyO));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP), combo(Key::KeyO)]);

        app.set_hotkey(&os, Role::Pause, on(Key::KeyO));
        assert_eq!(shown(&app), (true, Some(combo(Key::KeyO))));
        assert!(app.state().hotkeys.pause.clash);
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyP));

        // The same keys written another way.
        let mut other_way = on(Key::KeyP);
        other_way.combo.modifiers = vec![Modifier::Alt, Modifier::Primary];
        if cfg!(not(target_os = "macos")) {
            app.set_hotkey(&os, Role::Open, other_way);
            assert!(app.state().hotkeys.open.clash);
        }

        app.set_hotkey(&os, Role::Open, on(Key::KeyL));
        assert_eq!(open_state(&app), (true, None, false));
    }

    #[test]
    fn keys_of_a_hotkey_that_is_off_are_free_for_the_other() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.set_hotkey(&os, Role::Pause, off(Key::KeyP));
        app.set_hotkey(&os, Role::Open, on(Key::KeyP));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP)]);
        assert_eq!(app.pressed(|_| true), Some(Role::Open));
        // Turning the other on again would share them.
        app.set_hotkey(&os, Role::Pause, on(Key::KeyP));
        assert_eq!(shown(&app), (false, Some(combo(Key::KeyP))));
        assert!(app.state().hotkeys.pause.clash);
        assert_eq!(app.state().settings.pause_hotkey, off(Key::KeyP));
    }

    /// As in a file written when there was only the pause, or edited by hand.
    #[test]
    fn saved_hotkeys_that_clash_leave_the_pause_and_say_so() {
        let dir = TempDir::new();
        let app = controller(&dir);
        app.hub.update_settings(Settings {
            pause_hotkey: on(Key::KeyO),
            ..app.hub.settings()
        });
        let os = Fake::default();
        app.start_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyO)]);
        assert_eq!(app.pressed(|_| true), Some(Role::Pause));
        assert_eq!(open_state(&app), (false, Some(combo(Key::KeyO)), true));
        assert_eq!(app.state().settings.pause_hotkey, on(Key::KeyO));
        assert_eq!(app.state().settings.open_hotkey, on(Key::KeyO));

        // Moving the pause away frees them.
        app.set_hotkey(&os, Role::Pause, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyL), combo(Key::KeyO)]);
        assert_eq!(open_state(&app), (true, None, false));
    }

    #[test]
    fn recording_lets_go_of_both() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.start_hotkeys(&os);
        app.suspend_hotkeys(&os);
        assert!(os.held.borrow().is_empty());
        app.resume_hotkeys(&os);
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP), combo(Key::KeyO)]);
        // A choice made while suspended takes both back.
        app.suspend_hotkeys(&os);
        app.set_hotkey(&os, Role::Open, on(Key::KeyL));
        assert_eq!(*os.held.borrow(), [combo(Key::KeyP), combo(Key::KeyL)]);
    }

    #[test]
    fn only_set_hotkey_changes_the_open_hotkey() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let os = Fake::default();
        app.set_hotkey(&os, Role::Open, on(Key::KeyL));
        app.update_settings(Settings::default());
        assert_eq!(app.state().settings.open_hotkey, on(Key::KeyL));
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
