//! The app's actions, apart from the Tauri glue.

use std::io;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::saver::Saver;
use super::view::{self, AppState, QrCache};
use crate::config::{default_shortcuts, Settings};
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
}

impl Controller {
    pub fn new(hub: Arc<Hub>, saver: Arc<Saver>, server: Result<u16, String>) -> Self {
        Self {
            hub,
            saver,
            server: Mutex::new(server),
            network: Mutex::new(Ok(Vec::new())),
            qr: Mutex::default(),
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
        // The address is chosen with `select_ip` only.
        let preferred_ip = self.hub.settings().preferred_ip;
        self.apply(Settings {
            preferred_ip,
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SettingsStore;
    use crate::input::{platform_backend, InputEngine};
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
