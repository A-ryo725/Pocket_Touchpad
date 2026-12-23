//! The desktop app around the server: settings window, tray and notifications.

mod alert;
mod arrow;
mod controller;
mod saver;
#[cfg(windows)]
mod toast;
mod view;

use std::error::Error;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use tauri::async_runtime::{block_on, spawn, spawn_blocking};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::window::Color;
use tauri::{
    generate_handler, AppHandle, Emitter, Manager, RunEvent, Theme, WebviewUrl,
    WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{watch, Notify};
use tokio::time::sleep;

use self::arrow::Arrow;
use self::controller::Controller;
use self::saver::Saver;
use self::view::AppState;
use crate::config::{Settings, SettingsStore};
use crate::input::{platform_backend, InputEngine};
use crate::network::candidates;
use crate::server::{self, Hub, Status};

const WINDOW: &str = "main";
const TRAY: &str = "main";
/// With the title bar and the taskbar, the default fits 1920x1080 at 150%; the
/// minimum also fits 1366x768 at 125% and 1920x1080 at 200%.
const WINDOW_SIZE: (f64, f64) = (960.0, 640.0);
const MIN_WINDOW_SIZE: (f64, f64) = (760.0, 460.0);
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
async fn get_state(app: AppHandle) -> AppState {
    let shared = app.state::<Arc<App>>().inner().clone();
    // The window has just opened, so look the addresses up now. Listing
    // adapters blocks, so not on the main thread.
    if let Ok(found) = spawn_blocking(candidates).await {
        shared.controller.set_network(found);
    }
    shared.controller.state()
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
    // So that an event still on its way is not the last word on the QR.
    app.changed.notify_one();
    app.controller.state()
}

#[tauri::command]
fn select_ip(app: Shared, ip: Option<std::net::Ipv4Addr>) -> AppState {
    app.controller.select_ip(ip);
    app.changed.notify_one();
    app.controller.state()
}

const START_FAILED: &str = "PocketPadを起動できませんでした。";

pub fn run() {
    let app = tauri::Builder::default()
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
        .setup(|app| {
            // A returned error would only make Tauri panic, with nothing shown.
            if let Err(error) = start(app) {
                give_up(app.handle(), error.as_ref());
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(error) => {
            report(START_FAILED, &error);
            std::process::exit(1);
        }
    };
    app.run(|app, event| match event {
        // Closing the window leaves the app in the tray; 終了 gives a code.
        RunEvent::ExitRequested {
            code: None, api, ..
        } => api.prevent_exit(),
        RunEvent::Exit => shut_down(app),
        _ => {}
    });
}

fn shut_down(app: &AppHandle) {
    if let Some(app) = app.try_state::<Arc<App>>() {
        app.controller.shutdown();
    }
    if let Some(arrow) = app.try_state::<Arc<Arrow>>() {
        arrow.close();
    }
}

fn give_up(app: &AppHandle, error: &(dyn Error + 'static)) -> ! {
    report(START_FAILED, error);
    shut_down(app);
    // Takes the tray icon away.
    app.cleanup_before_exit();
    std::process::exit(1);
}

fn report(what: &str, error: &(dyn Error + 'static)) {
    if let Some(text) = failure_message(what, error) {
        alert::show(&text);
    }
}

/// What to tell the user about `error`, unless Tauri has already told them.
fn failure_message(what: &str, error: &(dyn Error + 'static)) -> Option<String> {
    let no_runtime = matches!(
        error.downcast_ref::<tauri::Error>(),
        Some(tauri::Error::Runtime(
            tauri_runtime::Error::WebviewRuntimeNotInstalled
        ))
    );
    (!no_runtime).then(|| format!("{what}\n\n{error}"))
}

fn start(app: &tauri::App) -> Result<(), Box<dyn Error>> {
    let (store, settings) = match app.path().app_config_dir() {
        Ok(dir) => {
            let (store, settings) = SettingsStore::load(dir.join("settings.json"));
            (Some(store), settings)
        }
        Err(_) => (None, Settings::default()),
    };
    let engine = InputEngine::new(platform_backend(), &settings);
    let hub = Hub::new(engine, settings);
    // Only a hint for the user: without it the app carries on.
    if let Some(arrow) = Arrow::start() {
        let arrow = Arc::new(arrow);
        app.manage(arrow.clone());
        hub.on_navigation(move |direction| arrow.show(direction));
    }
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
    // Windows drops the toasts of a sender it does not know. Without them the
    // app still works, so a failure is ignored.
    #[cfg(windows)]
    let _ = toast::register(&app.config().identifier);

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
    // No theme is set, so the title bar and the page follow the system's. The
    // window shows before the page paints, so it stays hidden until it has the
    // matching background.
    let window = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::default())
        .title("PocketPad")
        .inner_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .min_inner_size(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1)
        // On a small or scaled screen it would otherwise reach under the taskbar.
        .prevent_overflow()
        .visible(false)
        .build()?;
    // Only looks: a failure must not keep the window from opening.
    if let Ok(theme) = window.theme() {
        let _ = window.set_background_color(Some(background(theme)));
    }
    let painted = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::ThemeChanged(theme) = event {
            let _ = painted.set_background_color(Some(background(*theme)));
        }
    });
    window.show()?;
    // The window is open either way.
    let _ = window.set_focus();
    Ok(())
}

/// The page's own background (`--window` in `style.css`).
fn background(theme: Theme) -> Color {
    match theme {
        Theme::Dark => Color(0x20, 0x20, 0x20, 0xff),
        _ => Color(0xf3, 0xf3, 0xf3, 0xff),
    }
}

/// For event handlers: building a WebView inside one deadlocks on Windows.
fn reopen_window(app: &AppHandle) {
    let app = app.clone();
    // A blocking thread, as both building the window and the box wait.
    spawn_blocking(move || {
        static OPENING: Mutex<()> = Mutex::new(());
        // A second click must not build the window twice or stack boxes.
        let _opening = match OPENING.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if let Err(error) = open_window(&app) {
            report("設定画面を開けませんでした。", &error);
        }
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
async fn watch_status(app: AppHandle, shared: Arc<App>, status: watch::Receiver<Status>) {
    follow_status(
        status,
        move |connected| announce(&app, connected),
        || shared.changed.notify_one(),
    )
    .await;
}

/// Calls `changed` for every status and `announce` when the phone comes or
/// goes. Tray and toast calls wait for the main thread while these workers
/// carry the input, so `announce` runs as a blocking job, one at a time to stay
/// in order.
async fn follow_status(
    mut status: watch::Receiver<Status>,
    announce: impl Fn(bool) + Clone + Send + 'static,
    changed: impl Fn(),
) {
    let mut connected = false;
    while status.changed().await.is_ok() {
        let now = status.borrow_and_update().connected;
        changed();
        if now != connected {
            connected = now;
            let announce = announce.clone();
            // Only a panic fails this, and the next change tries again.
            let _ = spawn_blocking(move || announce(now)).await;
        }
    }
}

fn announce(app: &AppHandle, connected: bool) {
    // Neither is essential: a failure leaves the window correct.
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(tooltip(connected)));
    }
    // Once per phone: it reconnects every time it wakes.
    if connected
        && app
            .state::<Arc<App>>()
            .controller
            .hub
            .take_unannounced_phone()
    {
        let _ = app
            .notification()
            .builder()
            .title("PocketPad")
            .body("スマホが接続しました")
            .show();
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
mod tests {
    use std::sync::{mpsc, Mutex};
    use std::time::Instant;

    use super::*;

    fn connected(connected: bool) -> Status {
        Status {
            connected,
            ..Status::default()
        }
    }

    /// Runs on one worker thread, as `announce` waiting for the main thread
    /// would otherwise stall whatever else that thread carries.
    #[tokio::test]
    async fn announcing_holds_up_no_worker_and_stays_in_order() {
        let (status, receiver) = watch::channel(Status::default());
        let (entered, entries) = mpsc::channel();
        let (release, released) = mpsc::channel::<()>();
        let released = Arc::new(Mutex::new(released));
        let announce = move |now| {
            entered.send(now).unwrap();
            // As long as the main thread is busy; bounded so a failure ends.
            let _ = released
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(3));
        };
        tokio::spawn(follow_status(receiver, announce, || {}));

        let start = Instant::now();
        status.send(connected(true)).unwrap();
        let next = || async {
            loop {
                if let Ok(now) = entries.try_recv() {
                    return now;
                }
                sleep(Duration::from_millis(5)).await;
            }
        };
        assert!(next().await);
        sleep(Duration::from_millis(20)).await;
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );

        // The disconnect waits its turn behind the connect.
        status.send(connected(false)).unwrap();
        sleep(Duration::from_millis(50)).await;
        assert!(entries.try_recv().is_err());
        release.send(()).unwrap();
        assert!(!next().await);
        release.send(()).unwrap();
    }

    #[test]
    fn failures_are_told_in_japanese_with_the_cause() {
        let error = tauri::Error::WindowLabelAlreadyExists("main".into());
        let text = failure_message("PocketPadを起動できませんでした。", &error).unwrap();
        assert!(
            text.starts_with("PocketPadを起動できませんでした。"),
            "{text}"
        );
        assert!(text.contains("already exists"), "{text}");
    }

    #[test]
    fn a_missing_webview_runtime_has_its_own_dialog() {
        let error = tauri::Error::Runtime(tauri_runtime::Error::WebviewRuntimeNotInstalled);
        assert_eq!(failure_message("x", &error), None);
        // Boxed, as the setup hook passes errors on.
        let error: Box<dyn Error> = Box::new(error);
        assert_eq!(failure_message("x", error.as_ref()), None);
    }
}
