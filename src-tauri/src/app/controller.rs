//! The app's actions, apart from the Tauri glue.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::hotkey::{Hotkeys, Role};
use super::saver::Saver;
use super::startup::{Autostart, LaunchState, Startup, BLOCKED};
use super::view::{
    self, AppState, DisplayState, HotkeyState, Hotkeys as HotkeyStates, Launch, QrCache,
};
use crate::config::{default_shortcuts, Hotkey, KeyCombo, Mode, MonitorKind, Settings};
use crate::display::driver::{Driver, Installed, Problem};
use crate::display::{self, Monitors};
use crate::input::TargetOs;
use crate::network::Candidate;
use crate::server::Hub;

/// The install was not allowed, in a prompt of Windows.
const NOT_INSTALLED: &str = "ドライバを入れませんでした。使い方は前のままです。";
const ALREADY_THERE: &str = "同じドライバがすでに入っています。そのまま使います。";
const SCREENS_CHANGED: &str = "ドライバは入りましたが、ほかの画面の設定が変わりました。\
                               Windowsの設定の「ディスプレイ」で確かめてください。";
const REMOVED: &str = "ドライバを削除しました。";
const TIDIED: &str = "途中の分を片付けました。";
const TIDY_AFTER_RESTART: &str = "PCを再起動してから、もう一度片付けてください。";
const REMOVE_AFTER_RESTART: &str = "PCを再起動してから、もう一度削除してください。";

/// The driver of the extra monitor, as the OS has it. Every call blocks, the
/// last two while Windows asks the user.
pub trait Installer: Send + Sync {
    fn driver(&self) -> Driver;
    fn install(&self) -> Result<Installed, Problem>;
    fn remove(&self) -> Result<Installed, Problem>;
}

pub struct PlatformInstaller;

impl Installer for PlatformInstaller {
    fn driver(&self) -> Driver {
        display::driver()
    }

    fn install(&self) -> Result<Installed, Problem> {
        display::install()
    }

    fn remove(&self) -> Result<Installed, Problem> {
        display::remove()
    }
}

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
    startup: Startup,
    /// What Windows held when last looked at, which is not for twice a second.
    launch: Mutex<LaunchState>,
    /// What could not be repaired at the start.
    launch_problems: Mutex<Vec<String>>,
    installer: Box<dyn Installer>,
    /// The driver as last read, and what was last done with it.
    display: Mutex<DisplayState>,
    /// Held while the driver is read and the answer kept, so that an older
    /// answer cannot come after a newer one.
    reading: Mutex<()>,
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
    pub fn new(
        hub: Arc<Hub>,
        saver: Arc<Saver>,
        server: Result<u16, String>,
        startup: Startup,
        installer: Box<dyn Installer>,
    ) -> Self {
        let launch = startup.state();
        Self {
            hub,
            saver,
            server: Mutex::new(server),
            network: Mutex::new(Ok(Vec::new())),
            qr: Mutex::default(),
            hotkeys: Mutex::default(),
            startup,
            launch: Mutex::new(launch),
            launch_problems: Mutex::default(),
            installer,
            display: Mutex::default(),
            reading: Mutex::default(),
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
        let launch = lock(&self.launch).clone();
        let mut notices = self.saver.notices();
        notices.extend(lock(&self.launch_problems).iter().cloned());
        AppState {
            connection,
            launch: Launch {
                autostart: launch.autostart,
                start_menu: launch.start_menu,
                temporary: launch.temporary,
                offer: launch.offerable && !settings.start_offered,
            },
            settings,
            status: self.hub.status(),
            os: TargetOs::current(),
            notices,
            hotkeys: self.hotkey_states(),
            display: lock(&self.display).clone(),
        }
    }

    /// Looks at what Windows holds. True if it has changed.
    pub fn refresh_launch(&self) -> bool {
        let found = self.startup.state();
        let mut current = lock(&self.launch);
        let changed = *current != found;
        *current = found;
        changed
    }

    /// Makes what is switched on point at where the exe is now.
    pub fn repair_startup(&self) {
        *lock(&self.launch_problems) = self.startup.repair();
        self.refresh_launch();
    }

    pub fn set_autostart(&self, on: bool) -> Result<(), String> {
        self.switched(self.startup.set_autostart(on))
    }

    pub fn set_start_menu(&self, on: bool) -> Result<(), String> {
        self.switched(self.startup.set_start_menu(on))
    }

    /// The answer to the offer of the first run. What is not ticked is left as
    /// it is; either way the offer is not made again.
    pub fn answer_offer(&self, autostart: bool, start_menu: bool) -> Result<(), String> {
        self.remember_answer();
        let mut problems = Vec::new();
        if autostart {
            problems.extend(self.startup.set_autostart(true).err());
        }
        if start_menu {
            problems.extend(self.startup.set_start_menu(true).err());
        }
        self.refresh_launch();
        // Its switch is further down, so why it stays off is said here too.
        if autostart && lock(&self.launch).autostart == Autostart::Blocked {
            problems.push(BLOCKED.to_string());
        }
        match problems.is_empty() {
            true => Ok(()),
            false => Err(problems.join(" ")),
        }
    }

    /// After a switch in the window: one that worked answers the offer.
    fn switched(&self, result: Result<(), String>) -> Result<(), String> {
        if result.is_ok() {
            // What could not be repaired has been dealt with by hand.
            lock(&self.launch_problems).clear();
            self.remember_answer();
        }
        self.refresh_launch();
        result
    }

    fn remember_answer(&self) {
        if !self.hub.settings().start_offered {
            self.apply(Settings {
                start_offered: true,
                ..self.hub.settings()
            });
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

    /// Reads what there is of the driver. True if that has changed, and then a
    /// tablet that waits for a monitor is asked for again. Blocks.
    pub fn refresh_driver(&self) -> bool {
        let before = {
            let display = lock(&self.display);
            // Half done is not something to show, and it is read once done.
            if display.busy {
                return false;
            }
            display.driver
        };
        let changed = self.read_driver() != before;
        if changed {
            self.hub.want_again();
        }
        changed
    }

    fn read_driver(&self) -> Driver {
        let _reading = lock(&self.reading);
        let found = self.installer.driver();
        lock(&self.display).driver = found;
        found
    }

    /// Installs the driver and then widens the desktop. Only for the user's
    /// press of the button. Blocks while Windows asks the user and installs, so
    /// not for the main thread. The error is what the window says.
    pub fn install_display(&self) -> Result<(), String> {
        let _turn = self.take_turn()?;
        let done = self.holding_the_screens(|| self.installer.install());
        let driver = self.read_driver();
        // Turning the use to widening asks for the monitor by itself.
        let mut turned = false;
        let done = done.and_then(|ended| {
            let note = match ended {
                Ok(Installed::Done | Installed::Restart) => None,
                Err(Problem::Existing) => Some(ALREADY_THERE),
                // The one code says both; what is there tells them apart.
                Err(Problem::Screens) if matches!(driver, Driver::Ours | Driver::Other) => {
                    Some(SCREENS_CHANGED)
                }
                Err(Problem::Declined) => return Err(NOT_INSTALLED.to_string()),
                Err(problem) => return Err(problem.text()),
            };
            turned = !self.hub.settings().extends();
            self.apply(Settings {
                mode: Mode::Monitor,
                monitor_kind: MonitorKind::Extend,
                ..self.hub.settings()
            });
            Ok((ended == Ok(Installed::Restart), note))
        });
        self.came_of_it(done, turned)
    }

    /// Takes out what `install_display` put there, or what was left of it.
    /// Blocks as that does.
    pub fn remove_display(&self) -> Result<(), String> {
        let _turn = self.take_turn()?;
        let before = self.read_driver();
        // Turned to the main screen first, which takes the monitor off.
        let in_use = before == Driver::Ours && self.hub.settings().extends();
        if in_use {
            self.use_kind(MonitorKind::Mirror);
        }
        let done = self.holding_the_screens(|| self.installer.remove());
        let driver = self.read_driver();
        let done = done.and_then(|ended| match ended {
            Ok(Installed::Done) if before == Driver::Unfinished => Ok((false, Some(TIDIED))),
            Ok(Installed::Done) => Ok((false, Some(REMOVED))),
            // Gone by what is there now: a restart finishes it. What is still
            // there it does not take out, so that has to be asked for again.
            Ok(Installed::Restart) => Ok(match driver {
                Driver::Unfinished => (false, Some(TIDY_AFTER_RESTART)),
                Driver::Ours => (false, Some(REMOVE_AFTER_RESTART)),
                Driver::None | Driver::Other | Driver::Unsupported => (true, None),
            }),
            Err(problem) => Err(problem.text()),
        });
        // Nothing was taken out, so the use is as it was again.
        let turned = done.is_err() && in_use && driver == Driver::Ours;
        if turned {
            self.use_kind(MonitorKind::Extend);
        }
        self.came_of_it(done, turned)
    }

    /// The turn of one install or removal, unless one is at work.
    fn take_turn(&self) -> Result<Turn<'_>, String> {
        let mut display = lock(&self.display);
        if display.busy {
            return Err(Problem::Busy.text());
        }
        display.busy = true;
        display.message = None;
        Ok(Turn(self))
    }

    /// Runs `work` while the app leaves the screens alone, or says why it could
    /// not and does not run it.
    fn holding_the_screens<T>(&self, work: impl FnOnce() -> T) -> Result<T, String> {
        let _hold = self.hub.hold_display()?;
        Ok(work())
    }

    fn use_kind(&self, monitor_kind: MonitorKind) {
        self.apply(Settings {
            monitor_kind,
            ..self.hub.settings()
        });
    }

    /// Keeps for the window whether Windows has to restart and what there is to
    /// say, and has a tablet that waits for a monitor asked for again, unless
    /// the use has just been `turned` to widening, which has asked already: a
    /// second wish would have a failing attach tried twice.
    fn came_of_it(
        &self,
        done: Result<(bool, Option<&str>), String>,
        turned: bool,
    ) -> Result<(), String> {
        {
            let mut display = lock(&self.display);
            match &done {
                Ok((restart, note)) => {
                    display.restart = *restart;
                    display.message = note.map(Into::into);
                }
                Err(why) => display.message = Some(why.clone()),
            }
        }
        if !turned {
            self.hub.want_again();
        }
        done.map(drop)
    }

    /// Settings sent by the window.
    pub fn update_settings(&self, settings: Settings) {
        // The address is chosen with `select_ip` only, the hotkeys with
        // `set_hotkey`.
        let current = self.hub.settings();
        // While the driver is worked on, its choices are not to be had in the
        // window, so another one is from before the work turned it.
        let monitor_kind = if lock(&self.display).busy {
            current.monitor_kind
        } else {
            settings.monitor_kind
        };
        self.apply(Settings {
            monitor_kind,
            preferred_ip: current.preferred_ip,
            pause_hotkey: current.pause_hotkey,
            open_hotkey: current.open_hotkey,
            start_offered: current.start_offered,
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

    /// Has the desktop widened by `monitors`, and saves where the monitor is
    /// moved to.
    pub fn set_monitors(&self, monitors: Box<dyn Monitors>) {
        // Weakly, as the hub holds what is told.
        let (hub, saver) = (Arc::downgrade(&self.hub), self.saver.clone());
        self.hub.on_monitor_moved(move |_| {
            if let Some(hub) = hub.upgrade() {
                saver.schedule(|| hub.settings());
            }
        });
        self.hub.set_monitors(monitors);
    }

    /// Releases all input and writes what is still unsaved.
    pub fn shutdown(&self) {
        self.hub.shutdown();
        self.saver.flush();
    }

    fn apply(&self, settings: Settings) {
        self.hub.update_settings(settings);
        // Read back, as the hub keeps what only it knows, such as where the
        // monitor is.
        self.saver.schedule(|| self.hub.settings());
    }
}

/// See `Controller::take_turn`. Dropped on every way out, a panic too.
struct Turn<'a>(&'a Controller);

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        lock(&self.0.display).busy = false;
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
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Arc;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::app::startup::tests::Fake as Windows;
    use crate::config::{Hotkey, KeyCombo, Mode, MonitorKind, SettingsStore};
    use crate::display::{Area, Layout, Look, Shown, Size};
    use crate::input::{platform_backend, InputEngine, Key, Modifier};
    use crate::server::Timing;
    use crate::testing::TempDir;

    fn controller(dir: &TempDir) -> Controller {
        let (store, settings) = SettingsStore::load(dir.0.join("settings.json"));
        let engine = InputEngine::new(platform_backend(), &settings);
        let hub = Hub::new(engine, settings);
        let startup = Windows::default().startup(EXE);
        let pc = Box::new(Pc::default());
        Controller::new(hub, Saver::new(Some(store)), Ok(47800), startup, pc)
    }

    const EXE: &str = "/apps/PocketPad.exe";

    /// A controller on the settings of `dir`, over what `windows` holds.
    fn over(dir: &TempDir, windows: &Windows, exe: &str) -> Controller {
        let (store, settings) = SettingsStore::load(dir.0.join("settings.json"));
        let engine = InputEngine::new(platform_backend(), &settings);
        let hub = Hub::new(engine, settings);
        Controller::new(
            hub,
            Saver::new(Some(store)),
            Ok(47800),
            windows.startup(exe),
            Box::new(Pc::default()),
        )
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

    fn written(windows: &Windows) -> (bool, bool) {
        let held = windows.0.lock().unwrap();
        (held.command.is_some(), held.shortcut.is_some())
    }

    #[test]
    fn the_offer_is_made_once_and_switches_nothing_on_by_itself() {
        let dir = TempDir::new();
        let windows = Windows::default();
        let app = over(&dir, &windows, EXE);
        app.repair_startup();
        assert!(app.state().launch.offer);
        assert_eq!(windows.0.lock().unwrap().writes, 0);

        app.answer_offer(false, false).unwrap();
        assert!(!app.state().launch.offer);
        assert_eq!(windows.0.lock().unwrap().writes, 0);
        app.shutdown();
        assert!(on_disk(&dir).start_offered);
        assert!(!over(&dir, &windows, EXE).state().launch.offer);
    }

    #[test]
    fn accepting_the_offer_switches_on_what_is_ticked() {
        for ticked in [(true, true), (true, false), (false, true), (false, false)] {
            let dir = TempDir::new();
            let windows = Windows::default();
            let app = over(&dir, &windows, EXE);
            app.answer_offer(ticked.0, ticked.1).unwrap();
            assert_eq!(written(&windows), ticked);
            assert!(!app.state().launch.offer, "{ticked:?}");
            let launch = app.state().launch;
            assert_eq!(launch.autostart == Autostart::On, ticked.0);
            assert_eq!(launch.start_menu, ticked.1);
        }
    }

    #[test]
    fn an_answer_is_remembered_even_if_windows_will_not_do_it() {
        let dir = TempDir::new();
        let windows = Windows::default();
        windows.0.lock().unwrap().approval = Some(vec![3; 12]);
        let app = over(&dir, &windows, EXE);
        assert_eq!(app.answer_offer(true, true), Err(BLOCKED.to_string()));
        let launch = app.state().launch;
        assert_eq!(launch.autostart, Autostart::Blocked);
        assert!(launch.start_menu && !launch.offer, "{launch:?}");

        let windows = Windows::default();
        let app = over(&TempDir::new(), &windows, EXE);
        windows.0.lock().unwrap().broken = true;
        let error = app.answer_offer(true, true).unwrap_err();
        assert!(
            error.contains("自動起動") && error.contains("スタートメニュー"),
            "{error}"
        );
        assert!(app.state().settings.start_offered);
    }

    #[test]
    fn using_a_switch_answers_the_offer_too() {
        let dir = TempDir::new();
        let windows = Windows::default();
        let app = over(&dir, &windows, EXE);
        app.set_start_menu(true).unwrap();
        assert_eq!(written(&windows), (false, true));
        assert!(!app.state().launch.offer);
        app.set_autostart(true).unwrap();
        app.set_autostart(false).unwrap();
        assert_eq!(written(&windows), (false, true));
    }

    #[test]
    fn from_the_temporary_folder_nothing_is_offered_or_switched_on() {
        let dir = TempDir::new();
        let windows = Windows::default();
        let app = over(
            &dir,
            &windows,
            "/Users/me/AppData/Local/Temp/x/PocketPad.exe",
        );
        let launch = app.state().launch;
        assert!(launch.temporary && !launch.offer, "{launch:?}");
        assert!(app.set_autostart(true).is_err());
        assert!(app.set_start_menu(true).is_err());
        assert_eq!(written(&windows), (false, false));
        // Still asked once it has been put somewhere to stay.
        assert!(!app.state().settings.start_offered);
    }

    #[test]
    fn what_is_on_already_is_not_offered() {
        let dir = TempDir::new();
        let windows = Windows::default();
        {
            let mut held = windows.0.lock().unwrap();
            held.command = Some("old".into());
            held.shortcut = Some("old".into());
        }
        let app = over(&dir, &windows, EXE);
        app.repair_startup();
        assert!(!app.state().launch.offer);
        assert!(app.state().notices.is_empty());
    }

    #[test]
    fn a_change_made_in_windows_shows_after_looking_again() {
        let dir = TempDir::new();
        let windows = Windows::default();
        let app = over(&dir, &windows, EXE);
        app.set_autostart(true).unwrap();
        assert!(!app.refresh_launch());
        windows.0.lock().unwrap().approval = Some(vec![3; 12]);
        assert!(app.refresh_launch());
        assert_eq!(app.state().launch.autostart, Autostart::Blocked);
    }

    #[test]
    fn a_path_that_could_not_be_repaired_is_told_until_a_switch_works() {
        let dir = TempDir::new();
        let windows = Windows::default();
        windows.0.lock().unwrap().command = Some("old".into());
        // Too long for Windows to run, but the shortcut can be had.
        let exe = format!("/{}/PocketPad.exe", "a".repeat(300));
        windows.0.lock().unwrap().shortcut = Some("old".into());
        let app = over(&dir, &windows, &exe);
        app.repair_startup();
        let notices = app.state().notices;
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("自動起動"), "{notices:?}");
        app.set_autostart(false).unwrap();
        assert!(app.state().notices.is_empty());
    }

    #[test]
    fn the_window_cannot_take_the_answer_back() {
        let dir = TempDir::new();
        let app = controller(&dir);
        app.answer_offer(false, false).unwrap();
        // The window may still hold settings from before the answer.
        app.update_settings(Settings::default());
        assert!(app.state().settings.start_offered);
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

    /// What a pretend PC has of the driver, and what was done with it.
    struct Machine {
        driver: Driver,
        /// Installs, removals, attaches and detaches, in order.
        done: Vec<&'static str>,
        /// What the next install or removal ends with, and the driver there is
        /// then. Without one it works.
        next: Option<(Result<Installed, Problem>, Driver)>,
        /// Installing and removing wait for word here.
        gate: Option<Receiver<()>>,
        /// So does attaching.
        attach_gate: Option<Receiver<()>>,
        /// Attaching is refused, once it has waited.
        attach_fails: bool,
    }

    #[derive(Clone)]
    struct Pc(Arc<Mutex<Machine>>);

    impl Default for Pc {
        fn default() -> Self {
            Self::with(Driver::Ours)
        }
    }

    const PATIENCE: Duration = Duration::from_secs(5);

    impl Pc {
        fn with(driver: Driver) -> Self {
            Self(Arc::new(Mutex::new(Machine {
                driver,
                done: Vec::new(),
                next: None,
                gate: None,
                attach_gate: None,
                attach_fails: false,
            })))
        }

        fn machine(&self) -> MutexGuard<'_, Machine> {
            lock(&self.0)
        }

        /// A copy, so a failing assert does not poison the PC.
        fn done(&self) -> Vec<&'static str> {
            self.machine().done.clone()
        }

        fn count(&self, what: &str) -> usize {
            self.done().iter().filter(|one| **one == what).count()
        }

        fn change(&self, what: &'static str, usual: Driver) -> Result<Installed, Problem> {
            let gate = {
                let mut machine = self.machine();
                machine.done.push(what);
                machine.gate.take()
            };
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(PATIENCE);
            }
            let mut machine = self.machine();
            let (outcome, driver) = machine.next.take().unwrap_or((Ok(Installed::Done), usual));
            machine.driver = driver;
            outcome
        }
    }

    impl Installer for Pc {
        fn driver(&self) -> Driver {
            self.machine().driver
        }

        fn install(&self) -> Result<Installed, Problem> {
            self.change("install", Driver::Ours)
        }

        fn remove(&self) -> Result<Installed, Problem> {
            self.change("remove", Driver::None)
        }
    }

    /// The screens of that PC, whose monitor, once attached, is at the right of
    /// the main screen.
    struct Desk {
        pc: Pc,
        shown: Option<Shown>,
    }

    impl Desk {
        fn area(x: i32, width: u32) -> Area {
            Area {
                x,
                y: 0,
                width,
                height: 1080,
            }
        }
    }

    impl Monitors for Desk {
        fn attach(&mut self, _: Size, _: Option<(i32, i32)>) -> Result<Shown, String> {
            let (gate, fails, driver) = {
                let mut machine = self.pc.machine();
                machine.done.push("attach");
                let fails = machine.attach_fails;
                (machine.attach_gate.take(), fails, machine.driver)
            };
            if let Some(gate) = gate {
                let _ = gate.recv_timeout(PATIENCE);
            }
            if fails {
                return Err("仮想モニターを加えられません。".into());
            }
            if !matches!(driver, Driver::Ours | Driver::Other) {
                return Err("ドライバがありません。".into());
            }
            let shown = Shown {
                name: None,
                area: Self::area(1920, 1440),
            };
            self.shown = Some(shown.clone());
            Ok(shown)
        }

        fn detach(&mut self) -> Result<(), String> {
            self.pc.machine().done.push("detach");
            self.shown = None;
            Ok(())
        }

        fn tidy(&mut self) -> Result<(), String> {
            Ok(())
        }

        fn look(&self) -> Option<Look> {
            Some(Look {
                layout: Layout {
                    main: Self::area(0, 1920),
                    origin: (0, 0),
                    extra: self.shown.clone(),
                },
                ours: self.shown.is_some(),
            })
        }

        fn watch(&mut self, _: Box<dyn Fn() + Send>) {}
    }

    #[test]
    fn where_the_monitor_is_moved_to_is_saved_and_the_window_leaves_it() {
        let dir = TempDir::new();
        let app = controller(&dir);
        let pc = Pc::default();
        app.set_monitors(Box::new(Desk { pc, shown: None }));
        app.update_settings(Settings {
            mode: Mode::Monitor,
            ..app.hub.settings()
        });
        let _tablet = app.hub.pretend_tablet(Size {
            width: 1024,
            height: 768,
        });
        let saved = || {
            app.saver.flush();
            SettingsStore::load(dir.0.join("settings.json"))
                .1
                .monitor_at
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while saved() != Some((1920, 0)) {
            assert!(std::time::Instant::now() < until, "not saved");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // The window does not say where it was.
        app.update_settings(Settings {
            monitor_at: None,
            pointer_speed: 2.0,
            ..app.hub.settings()
        });
        assert_eq!(saved(), Some((1920, 0)));
        assert_eq!(app.hub.settings().monitor_at, Some((1920, 0)));
    }

    /// The app on the PC `pc`, used as `before` says.
    fn on_pc(dir: &TempDir, pc: &Pc, before: Settings, timing: Timing) -> Arc<Controller> {
        let (store, _) = SettingsStore::load(dir.0.join("settings.json"));
        let engine = InputEngine::new(platform_backend(), &before);
        let hub = Hub::with_timing(engine, before, timing);
        let app = Controller::new(
            hub,
            Saver::new(Some(store)),
            Ok(47800),
            Windows::default().startup(EXE),
            Box::new(pc.clone()),
        );
        app.set_monitors(Box::new(Desk {
            pc: pc.clone(),
            shown: None,
        }));
        app.refresh_driver();
        Arc::new(app)
    }

    fn used_as(mode: Mode) -> Settings {
        Settings {
            mode,
            ..Settings::default()
        }
    }

    fn mirrored() -> Settings {
        Settings {
            monitor_kind: MonitorKind::Mirror,
            ..used_as(Mode::Monitor)
        }
    }

    fn use_of(app: &Controller) -> (Mode, MonitorKind) {
        let settings = app.hub.settings();
        (settings.mode, settings.monitor_kind)
    }

    fn said(app: &Controller) -> Option<String> {
        app.state().display.message
    }

    fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let until = Instant::now() + PATIENCE;
        while !done() {
            assert!(Instant::now() < until, "{what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    const TABLET: Size = Size {
        width: 1024,
        height: 768,
    };

    #[test]
    fn saying_no_to_the_install_leaves_the_use_and_it_can_be_pressed_again() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::None);
        let app = on_pc(&dir, &pc, used_as(Mode::Pen), Timing::default());
        pc.machine().next = Some((Err(Problem::Declined), Driver::None));
        let no = "ドライバを入れませんでした。使い方は前のままです。";
        assert_eq!(app.install_display(), Err(no.to_string()));
        assert_eq!(use_of(&app), (Mode::Pen, MonitorKind::Extend));
        assert_eq!(
            app.state().display,
            DisplayState {
                driver: Driver::None,
                busy: false,
                restart: false,
                message: Some(no.into()),
            }
        );

        assert_eq!(app.install_display(), Ok(()));
        assert_eq!(use_of(&app), (Mode::Monitor, MonitorKind::Extend));
        assert_eq!(app.state().display.driver, Driver::Ours);
        assert_eq!(said(&app), None);
        app.shutdown();
        assert_eq!(on_disk(&dir).mode, Mode::Monitor);
    }

    #[test]
    fn an_install_that_leaves_the_driver_there_widens_the_desktop() {
        let existing = "同じドライバがすでに入っています。そのまま使います。";
        let screens = "ドライバは入りましたが、ほかの画面の設定が変わりました。\
                       Windowsの設定の「ディスプレイ」で確かめてください。";
        for (ends, driver, message, restart) in [
            (Ok(Installed::Done), Driver::Ours, None, false),
            (Ok(Installed::Restart), Driver::Ours, None, true),
            (Err(Problem::Existing), Driver::Other, Some(existing), false),
            (Err(Problem::Screens), Driver::Ours, Some(screens), false),
        ] {
            let dir = TempDir::new();
            let pc = Pc::with(Driver::None);
            // It was the same as the main screen, which is changed too.
            let app = on_pc(&dir, &pc, mirrored(), Timing::default());
            pc.machine().next = Some((ends, driver));
            assert_eq!(app.install_display(), Ok(()), "{ends:?}");
            assert_eq!(
                use_of(&app),
                (Mode::Monitor, MonitorKind::Extend),
                "{ends:?}"
            );
            let display = app.state().display;
            assert_eq!(display.driver, driver, "{ends:?}");
            assert_eq!(display.message.as_deref(), message, "{ends:?}");
            assert_eq!(display.restart, restart, "{ends:?}");
            app.shutdown();
            assert_eq!(on_disk(&dir).monitor_kind, MonitorKind::Extend);
            assert_eq!(on_disk(&dir).mode, Mode::Monitor);
        }
    }

    #[test]
    fn an_install_that_failed_says_why_and_what_is_there_now() {
        for (problem, driver) in [
            (Problem::Screens, Driver::None),
            (Problem::Leftover, Driver::Unfinished),
            (Problem::Busy, Driver::None),
            (Problem::Folder, Driver::None),
            (Problem::Failed(5), Driver::Unfinished),
        ] {
            let dir = TempDir::new();
            let pc = Pc::with(Driver::None);
            let app = on_pc(&dir, &pc, used_as(Mode::Touchpad), Timing::default());
            pc.machine().next = Some((Err(problem), driver));
            assert_eq!(app.install_display(), Err(problem.text()), "{problem:?}");
            assert_eq!(use_of(&app), (Mode::Touchpad, MonitorKind::Extend));
            let display = app.state().display;
            assert_eq!(display.driver, driver, "{problem:?}");
            assert_eq!(display.message, Some(problem.text()), "{problem:?}");
            assert!(!display.busy && !display.restart, "{display:?}");
        }
    }

    #[test]
    fn a_second_press_starts_nothing_while_one_is_at_work() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::None);
        let app = on_pc(&dir, &pc, used_as(Mode::Touchpad), Timing::default());
        let (release, gate) = channel();
        pc.machine().gate = Some(gate);
        let first = app.clone();
        let first = thread::spawn(move || first.install_display());
        eventually("at work", || pc.count("install") == 1);
        assert!(app.state().display.busy);

        assert_eq!(app.install_display(), Err(Problem::Busy.text()));
        assert_eq!(app.remove_display(), Err(Problem::Busy.text()));
        assert_eq!(pc.done(), ["install"]);
        // Half done is not something to show.
        pc.machine().driver = Driver::Unfinished;
        assert!(!app.refresh_driver());
        assert_eq!(app.state().display.driver, Driver::None);
        // The refused press is not the end of the first.
        assert!(app.state().display.busy);

        release.send(()).unwrap();
        assert_eq!(first.join().unwrap(), Ok(()));
        assert!(!app.state().display.busy);
        assert_eq!(app.state().display.driver, Driver::Ours);
    }

    #[test]
    fn the_driver_is_read_when_asked() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::Ours);
        let app = on_pc(&dir, &pc, Settings::default(), Timing::default());
        assert_eq!(app.state().display.driver, Driver::Ours);
        assert!(!app.refresh_driver());
        // Removed in Windows' Device Manager.
        pc.machine().driver = Driver::Unfinished;
        assert_eq!(app.state().display.driver, Driver::Ours);
        assert!(app.refresh_driver());
        assert_eq!(app.state().display.driver, Driver::Unfinished);
    }

    /// Put there by something else while the tablet waited.
    #[test]
    fn a_driver_that_has_come_meanwhile_is_tried_for_a_waiting_tablet() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::None);
        let app = on_pc(&dir, &pc, used_as(Mode::Monitor), Timing::default());
        let _tablet = app.hub.pretend_tablet(TABLET);
        eventually("said", || app.hub.status().screen_problem.is_some());
        assert!(!app.refresh_driver());
        pc.machine().driver = Driver::Other;
        assert!(app.refresh_driver());
        eventually("widened", || app.hub.settings().monitor_at.is_some());
        assert_eq!(app.hub.status().screen_problem, None);
        assert_eq!(pc.done(), ["attach", "attach"]);
    }

    #[test]
    fn a_tablet_that_comes_during_the_install_gets_its_monitor() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::None);
        let app = on_pc(&dir, &pc, used_as(Mode::Monitor), Timing::default());
        let (release, gate) = channel();
        pc.machine().gate = Some(gate);
        let installing = app.clone();
        let installing = thread::spawn(move || installing.install_display());
        eventually("at work", || pc.count("install") == 1);
        let _tablet = app.hub.pretend_tablet(TABLET);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(pc.done(), ["install"], "the screens are not to be touched");

        release.send(()).unwrap();
        assert_eq!(installing.join().unwrap(), Ok(()));
        eventually("widened", || app.hub.settings().monitor_at.is_some());
        assert_eq!(app.hub.status().screen_problem, None);
    }

    #[test]
    fn a_tablet_that_was_waiting_gets_its_monitor_after_the_install() {
        for before in [used_as(Mode::Monitor), used_as(Mode::Touchpad)] {
            let dir = TempDir::new();
            let pc = Pc::with(Driver::None);
            let waits = before.extends();
            let app = on_pc(&dir, &pc, before, Timing::default());
            let _tablet = app.hub.pretend_tablet(TABLET);
            if waits {
                eventually("said", || app.hub.status().screen_problem.is_some());
            }
            assert_eq!(app.install_display(), Ok(()));
            eventually("widened", || app.hub.settings().monitor_at.is_some());
            assert_eq!(app.hub.status().screen_problem, None);
        }
    }

    /// Turning the use to widening asks for the monitor already. Asked for again
    /// while that attach is failing, it would be tried, and fail, twice.
    #[test]
    fn a_use_turned_to_widening_asks_for_the_monitor_once() {
        // By an install, and by a removal that was not allowed.
        for before in [used_as(Mode::Touchpad), mirrored(), used_as(Mode::Monitor)] {
            let removal = before.extends();
            let dir = TempDir::new();
            let pc = Pc::with(if removal { Driver::Ours } else { Driver::None });
            let app = on_pc(&dir, &pc, before, Timing::default());
            let _tablet = app.hub.pretend_tablet(TABLET);
            if removal {
                eventually("widened", || app.hub.settings().monitor_at.is_some());
                pc.machine().next = Some((Err(Problem::Declined), Driver::Ours));
            }
            let attached = pc.count("attach");

            let (release, gate) = channel();
            pc.machine().attach_gate = Some(gate);
            pc.machine().attach_fails = true;
            let done = match removal {
                true => app.remove_display().is_err(),
                false => app.install_display().is_ok(),
            };
            assert!(done, "removal: {removal}");
            eventually("attaching", || pc.count("attach") == attached + 1);
            release.send(()).unwrap();
            eventually("said", || app.hub.status().screen_problem.is_some());
            thread::sleep(Duration::from_millis(200));
            assert_eq!(pc.count("attach"), attached + 1, "{:?}", pc.done());
        }
    }

    /// The app, widening for a tablet with a driver of its own.
    fn widened(dir: &TempDir, pc: &Pc) -> (Arc<Controller>, impl Drop) {
        let app = on_pc(dir, pc, used_as(Mode::Monitor), Timing::default());
        let tablet = app.hub.pretend_tablet(TABLET);
        eventually("widened", || app.hub.settings().monitor_at.is_some());
        (app, tablet)
    }

    #[test]
    fn removing_takes_the_monitor_off_first() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::Ours);
        let (app, _tablet) = widened(&dir, &pc);
        assert_eq!(app.remove_display(), Ok(()));
        assert_eq!(pc.done(), ["attach", "detach", "remove"]);
        assert_eq!(use_of(&app), (Mode::Monitor, MonitorKind::Mirror));
        assert_eq!(app.state().display.driver, Driver::None);
        assert_eq!(said(&app).as_deref(), Some("ドライバを削除しました。"));
        app.shutdown();
        assert_eq!(on_disk(&dir).monitor_kind, MonitorKind::Mirror);
    }

    #[test]
    fn a_change_sent_during_a_removal_does_not_widen_again() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::Ours);
        let (app, _tablet) = widened(&dir, &pc);
        // As the window has them before the removal turns the use.
        let stale = app.hub.settings();
        let (release, gate) = channel();
        pc.machine().gate = Some(gate);
        let removing = app.clone();
        let removing = thread::spawn(move || removing.remove_display());
        eventually("at work", || pc.count("remove") == 1);
        app.update_settings(Settings {
            pointer_speed: 2.0,
            ..stale
        });
        release.send(()).unwrap();
        assert_eq!(removing.join().unwrap(), Ok(()));
        assert_eq!(app.hub.settings().pointer_speed, 2.0);
        assert_eq!(use_of(&app), (Mode::Monitor, MonitorKind::Mirror));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(pc.done(), ["attach", "detach", "remove"]);
    }

    #[test]
    fn a_removal_that_leaves_the_driver_leaves_the_use() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::Ours);
        let (app, _tablet) = widened(&dir, &pc);
        pc.machine().next = Some((Err(Problem::Declined), Driver::Ours));
        assert_eq!(app.remove_display(), Err(Problem::Declined.text()));
        assert_eq!(use_of(&app), (Mode::Monitor, MonitorKind::Extend));
        assert_eq!(said(&app), Some(Problem::Declined.text()));
        eventually("back", || pc.count("attach") == 2);
        assert_eq!(pc.done(), ["attach", "detach", "remove", "attach"]);
    }

    #[test]
    fn what_a_removal_comes_to() {
        // A restart finishes nothing of ours that is still there: it has to be
        // taken out again after it.
        let left = "PCを再起動してから、もう一度片付けてください。";
        let kept = "PCを再起動してから、もう一度削除してください。";
        let again = |why: &str| Some(why.to_string());
        for (ends, driver, result, message, restart) in [
            (
                Ok(Installed::Restart),
                Driver::Unfinished,
                true,
                again(left),
                false,
            ),
            (
                Ok(Installed::Restart),
                Driver::Ours,
                true,
                again(kept),
                false,
            ),
            // A device that waits only for the restart can still be listed.
            (Ok(Installed::Restart), Driver::Other, true, None, true),
            (Ok(Installed::Restart), Driver::None, true, None, true),
            (
                Err(Problem::Screens),
                Driver::None,
                false,
                Some(Problem::Screens.text()),
                false,
            ),
            (
                Err(Problem::Failed(5)),
                Driver::Unfinished,
                false,
                Some(Problem::Failed(5).text()),
                false,
            ),
        ] {
            let dir = TempDir::new();
            let pc = Pc::with(Driver::Ours);
            let (app, _tablet) = widened(&dir, &pc);
            pc.machine().next = Some((ends, driver));
            assert_eq!(app.remove_display().is_ok(), result, "{ends:?}");
            // It cannot widen now, so the use is not put back.
            assert_eq!(
                use_of(&app),
                (Mode::Monitor, MonitorKind::Mirror),
                "{ends:?}"
            );
            let display = app.state().display;
            assert_eq!(display.driver, driver, "{ends:?}");
            assert_eq!(display.message, message, "{ends:?}");
            assert_eq!(display.restart, restart, "{ends:?}");
        }
    }

    #[test]
    fn removing_changes_no_use_that_has_no_need_of_the_driver() {
        for (before, driver, message) in [
            (
                used_as(Mode::Touchpad),
                Driver::Ours,
                "ドライバを削除しました。",
            ),
            // What was half done is tidied, to be installed again.
            (
                used_as(Mode::Monitor),
                Driver::Unfinished,
                "途中の分を片付けました。",
            ),
        ] {
            let dir = TempDir::new();
            let pc = Pc::with(driver);
            let used = (before.mode, before.monitor_kind);
            let app = on_pc(&dir, &pc, before, Timing::default());
            assert_eq!(app.remove_display(), Ok(()));
            assert_eq!(use_of(&app), used);
            assert_eq!(said(&app).as_deref(), Some(message));
        }
    }

    #[test]
    fn a_tablet_that_comes_during_the_removal_gets_no_monitor() {
        let dir = TempDir::new();
        let pc = Pc::with(Driver::Ours);
        let app = on_pc(&dir, &pc, used_as(Mode::Monitor), Timing::default());
        let (release, gate) = channel();
        pc.machine().gate = Some(gate);
        let removing = app.clone();
        let removing = thread::spawn(move || removing.remove_display());
        eventually("at work", || pc.count("remove") == 1);
        let _tablet = app.hub.pretend_tablet(TABLET);
        release.send(()).unwrap();
        assert_eq!(removing.join().unwrap(), Ok(()));
        thread::sleep(Duration::from_millis(100));
        assert_eq!(pc.done(), ["remove"]);
        assert_eq!(app.hub.status().screen_problem, None);
    }

    #[test]
    fn with_the_screens_not_to_be_held_nothing_is_installed_or_removed() {
        let impatient = Timing {
            monitor_hold: Duration::from_millis(100),
            ..Timing::default()
        };
        for driver in [Driver::None, Driver::Ours] {
            let dir = TempDir::new();
            let pc = Pc::with(driver);
            let (release, gate) = channel();
            pc.machine().attach_gate = Some(gate);
            let app = on_pc(&dir, &pc, used_as(Mode::Monitor), impatient);
            let _tablet = app.hub.pretend_tablet(TABLET);
            eventually("attaching", || pc.count("attach") == 1);
            let done = match driver {
                Driver::None => app.install_display(),
                _ => app.remove_display(),
            };
            let why = done.expect_err("held while the screens were being changed");
            assert!(why.ends_with('。'), "{why}");
            assert_eq!(said(&app), Some(why));
            assert_eq!(pc.done(), ["attach"]);
            assert_eq!(use_of(&app), (Mode::Monitor, MonitorKind::Extend));
            assert!(!app.state().display.busy);
            release.send(()).unwrap();
        }
    }
}
