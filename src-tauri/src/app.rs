//! The desktop app around the server: settings window, tray and notifications.

mod controller;
mod saver;
mod view;

use std::sync::Arc;
use std::time::Duration;

use tauri::async_runtime::{block_on, spawn, spawn_blocking};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{
    generate_handler, AppHandle, Emitter, Manager, RunEvent, Theme, WebviewUrl,
    WebviewWindowBuilder,
};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{watch, Notify};
use tokio::time::sleep;

use self::controller::Controller;
use self::saver::Saver;
use self::view::AppState;
use crate::config::{Settings, SettingsStore};
use crate::input::{platform_backend, InputEngine};
use crate::network::candidates;
use crate::server::{self, Hub, Status};

const WINDOW: &str = "main";
const TRAY: &str = "main";
const WINDOW_SIZE: (f64, f64) = (880.0, 640.0);
const MIN_WINDOW_SIZE: (f64, f64) = (720.0, 480.0);
/// The page's own background, so opening the window does not flash white.
const BACKGROUND: Color = Color(0x21, 0x25, 0x2b, 0xff);
/// How often the addresses are looked up while the window exists.
const NETWORK_INTERVAL: Duration = Duration::from_secs(5);
/// The window is sent the state at most this often.
const EMIT_INTERVAL: Duration = Duration::from_millis(500);

struct App {
    controller: Controller,
    /// Something the window shows has changed.
    changed: Notify,
}

type Shared<'a> = tauri::State<'a, Arc<App>>;

#[tauri::command]
fn get_state(app: Shared) -> AppState {
    // The window has just opened, so look the addresses up now.
    app.controller.set_network(candidates());
    app.controller.state()
}

#[tauri::command]
fn update_settings(app: Shared, settings: Settings) -> AppState {
    app.controller.update_settings(settings);
    app.controller.state()
}

#[tauri::command]
fn reset_shortcuts(app: Shared) -> AppState {
    app.controller.reset_shortcuts();
    app.controller.state()
}

#[tauri::command]
fn regenerate(app: Shared) -> AppState {
    app.controller.hub.regenerate();
    app.controller.state()
}

#[tauri::command]
fn select_ip(app: Shared, ip: Option<std::net::Ipv4Addr>) -> AppState {
    app.controller.select_ip(ip);
    app.controller.state()
}

pub fn run() {
    tauri::Builder::default()
        // First, so a second launch exits before it starts a server.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            reopen_window(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(generate_handler![
            get_state,
            update_settings,
            reset_shortcuts,
            regenerate,
            select_ip
        ])
        .setup(setup)
        .build(tauri::generate_context!())
        .expect("PocketPad could not start")
        .run(|app, event| match event {
            // Closing the window leaves the app in the tray; 終了 gives a code.
            RunEvent::ExitRequested {
                code: None, api, ..
            } => api.prevent_exit(),
            RunEvent::Exit => {
                if let Some(app) = app.try_state::<Arc<App>>() {
                    app.controller.shutdown();
                }
            }
            _ => {}
        });
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let (store, settings) = match app.path().app_config_dir() {
        Ok(dir) => {
            let (store, settings) = SettingsStore::load(dir.join("settings.json"));
            (Some(store), settings)
        }
        Err(_) => (None, Settings::default()),
    };
    let engine = InputEngine::new(platform_backend(), &settings);
    let hub = Hub::new(engine, settings);
    let saver = Saver::new(store);

    let bound =
        block_on(server::bind()).and_then(|listener| Ok((listener.local_addr()?.port(), listener)));
    let (port, listener) = match bound {
        Ok((port, listener)) => (Ok(port), Some(listener)),
        Err(error) => (Err(error.to_string()), None),
    };
    let shared = Arc::new(App {
        controller: Controller::new(hub.clone(), saver.clone(), port),
        changed: Notify::new(),
    });
    app.manage(shared.clone());
    build_tray(app)?;

    let handle = app.handle().clone();
    // Subscribed before serving, so the first phone is not missed.
    spawn(watch_status(
        handle.clone(),
        shared.clone(),
        hub.subscribe(),
    ));
    spawn(send_changes(handle.clone(), shared.clone()));
    spawn(watch_network(handle.clone(), shared.clone()));
    let notify = shared.clone();
    spawn(saver.run(move || notify.changed.notify_one()));
    if let Some(listener) = listener {
        spawn(async move {
            if let Err(error) = server::serve(listener, hub).await {
                shared.controller.server_failed(error.to_string());
                shared.changed.notify_one();
            }
        });
    }

    open_window(&handle)?;
    Ok(())
}

fn open_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(WINDOW) {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::default())
        .title("PocketPad")
        .inner_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .min_inner_size(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1)
        .theme(Some(Theme::Dark))
        .background_color(BACKGROUND)
        .build()?;
    Ok(())
}

/// For event handlers: building a WebView inside one deadlocks on Windows.
fn reopen_window(app: &AppHandle) {
    let app = app.clone();
    spawn(async move {
        // There is no window to report to, and the next click tries again.
        let _ = open_window(&app);
    });
}

fn tooltip(connected: bool) -> &'static str {
    if connected {
        "PocketPad（スマホ接続中）"
    } else {
        "PocketPad（接続待ち）"
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "設定を開く")?,
            &item("regenerate", "切断してQRを更新")?,
            &item("quit", "終了")?,
        ],
    )?;
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(tooltip(false))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => reopen_window(app),
            "regenerate" => {
                let shared = app.state::<Arc<App>>();
                shared.controller.hub.regenerate();
                shared.changed.notify_one();
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                reopen_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Keeps the tray and the window up to date with the connection.
async fn watch_status(app: AppHandle, shared: Arc<App>, mut status: watch::Receiver<Status>) {
    let mut connected = false;
    while status.changed().await.is_ok() {
        let now = status.borrow_and_update().connected;
        if now != connected {
            connected = now;
            // Neither is essential: a failure leaves the window correct.
            if let Some(tray) = app.tray_by_id(TRAY) {
                let _ = tray.set_tooltip(Some(tooltip(connected)));
            }
            if connected {
                let _ = app
                    .notification()
                    .builder()
                    .title("PocketPad")
                    .body("スマホが接続しました")
                    .show();
            }
        }
        shared.changed.notify_one();
    }
}

async fn send_changes(app: AppHandle, shared: Arc<App>) {
    loop {
        shared.changed.notified().await;
        // A window opened later asks for the state itself.
        if app.get_webview_window(WINDOW).is_some() {
            // The next change sends it all again.
            let _ = app.emit("state", shared.controller.state());
            sleep(EMIT_INTERVAL).await;
        }
    }
}

async fn watch_network(app: AppHandle, shared: Arc<App>) {
    loop {
        sleep(NETWORK_INTERVAL).await;
        if app.get_webview_window(WINDOW).is_none() {
            continue;
        }
        // Listing adapters blocks, and these threads also carry the input.
        if let Ok(found) = spawn_blocking(candidates).await {
            if shared.controller.set_network(found) {
                shared.changed.notify_one();
            }
        }
    }
}

#[cfg(test)]
mod testing {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh directory removed on drop.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let n = COUNT.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("pocketpad-app-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
