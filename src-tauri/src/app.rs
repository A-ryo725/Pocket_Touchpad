//! The desktop app around the server: settings window, tray and notifications.

mod alert;
mod arrow;
mod autohide;
mod controller;
mod hotkey;
mod saver;
mod startup;
#[cfg(windows)]
mod toast;
mod view;

use std::error::Error;
use std::sync::{Arc, Mutex, TryLockError};
use std::time::Duration;

use serde::Deserialize;
use tauri::async_runtime::{block_on, spawn, spawn_blocking};
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::menu::{CheckMenuItem, Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::webview::PageLoadEvent;
use tauri::window::Color;
use tauri::{
    generate_handler, AppHandle, Emitter, Manager, RunEvent, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_global_shortcut::{Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;
use tokio::sync::{watch, Notify};
use tokio::time::sleep;

use self::arrow::Arrow;
use self::autohide::{ask_later, AutoHide, Opening};
use self::controller::{Controller, PlatformInstaller};
use self::hotkey::PluginHotkeys;
use self::saver::Saver;
use self::view::{AppState, License};
use crate::apps::{self, Opener};
use crate::config::{
    Hotkey, ImageId, ImageStore, Settings, SettingsStore, ThemeMode, MAX_IMAGE_BYTES,
};
use crate::display::platform_monitors;
use crate::input::{platform_backend, InputEngine};
use crate::network::candidates;
use crate::server::{self, Hub, Status};

const WINDOW: &str = "main";
const TRAY: &str = "main";
/// With the title bar and the taskbar, the default fits 1920x1080 at 150%; the
/// minimum also fits 1366x768 at 125% and 1920x1080 at 200%.
const WINDOW_SIZE: (f64, f64) = (1080.0, 640.0);
const MIN_WINDOW_SIZE: (f64, f64) = (820.0, 460.0);
/// How often the addresses are looked up while the window exists.
const NETWORK_INTERVAL: Duration = Duration::from_secs(5);
/// The window is sent the state at most this often.
const EMIT_INTERVAL: Duration = Duration::from_millis(500);

struct App {
    controller: Controller,
    images: Arc<ImageStore>,
    /// Something the window shows has changed.
    changed: Notify,
    autohide: Mutex<AutoHide>,
}

type Shared<'a> = tauri::State<'a, Arc<App>>;

#[tauri::command]
async fn get_state(app: AppHandle) -> AppState {
    let shared = app.state::<Arc<App>>().inner().clone();
    // The window has just opened, so look the addresses up now, and at what
    // Windows holds and what there is of the driver. All of it blocks, so not on
    // the main thread.
    if let Ok(found) = spawn_blocking(candidates).await {
        shared.controller.set_network(found);
    }
    let looked = shared.clone();
    // Only a panic fails this, and the next look tries again.
    let _ = spawn_blocking(move || {
        looked.controller.refresh_launch();
        looked.controller.refresh_driver();
    })
    .await;
    shared.controller.state()
}

/// Runs a change to what Windows holds off the main thread, as it waits for the
/// registry and the shell. The error is what the window says.
async fn change_launch(
    app: AppHandle,
    change: impl FnOnce(&Controller) -> Result<(), String> + Send + 'static,
) -> Result<AppState, String> {
    let shared = app.state::<Arc<App>>().inner().clone();
    spawn_blocking(move || change(&shared.controller).map(|()| shared.controller.state()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn set_autostart(app: AppHandle, on: bool) -> Result<AppState, String> {
    change_launch(app, move |controller| controller.set_autostart(on)).await
}

#[tauri::command]
async fn set_start_menu(app: AppHandle, on: bool) -> Result<AppState, String> {
    change_launch(app, move |controller| controller.set_start_menu(on)).await
}

#[tauri::command]
async fn answer_offer(
    app: AppHandle,
    autostart: bool,
    start_menu: bool,
) -> Result<AppState, String> {
    change_launch(app, move |controller| {
        controller.answer_offer(autostart, start_menu)
    })
    .await
}

/// Installs or removes the driver off the main thread, as it waits for the user
/// and for Windows. It runs on should the window be closed meanwhile.
async fn change_display(
    app: AppHandle,
    change: fn(&Controller) -> Result<(), String>,
) -> Result<AppState, String> {
    let shared = app.state::<Arc<App>>().inner().clone();
    spawn_blocking(move || {
        let done = change(&shared.controller);
        // A window opened meanwhile hears of the end from this.
        shared.changed.notify_one();
        done.map(|()| shared.controller.state())
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_display(app: AppHandle) -> Result<AppState, String> {
    change_display(app, Controller::install_display).await
}

#[tauri::command]
async fn remove_display(app: AppHandle) -> Result<AppState, String> {
    change_display(app, Controller::remove_display).await
}

/// The body of `add_image`: the image itself, which arrives as a list of
/// numbers where the window cannot use the custom protocol. One too long is
/// turned down before it is copied.
fn sent_image(body: &InvokeBody) -> Option<Vec<u8>> {
    sent_image_within(body, MAX_IMAGE_BYTES)
}

fn sent_image_within(body: &InvokeBody, max_bytes: usize) -> Option<Vec<u8>> {
    match body {
        InvokeBody::Raw(bytes) => (bytes.len() <= max_bytes).then(|| bytes.clone()),
        InvokeBody::Json(list) if list.as_array()?.len() <= max_bytes => {
            Vec::deserialize(list).ok()
        }
        InvokeBody::Json(_) => None,
    }
}

/// Keeps an image the window has shrunk, and gives its number. The window has
/// its own words for a failure.
#[tauri::command]
async fn add_image(app: AppHandle, request: Request<'_>) -> Result<ImageId, ()> {
    let images = app.state::<Arc<App>>().images.clone();
    let bytes = sent_image(request.body()).ok_or(())?;
    match spawn_blocking(move || images.add(&bytes)).await {
        Ok(Ok(id)) => Ok(id),
        _ => Err(()),
    }
}

/// An image as it is kept, for the window to show.
#[tauri::command]
async fn get_image(app: AppHandle, id: ImageId) -> Result<Response, ()> {
    let images = app.state::<Arc<App>>().images.clone();
    match spawn_blocking(move || images.read(&id)).await {
        Ok(Ok(bytes)) => Ok(Response::new(bytes)),
        _ => Err(()),
    }
}

/// The apps there are to choose from. Reading them waits for the shell.
#[tauri::command]
async fn list_apps() -> Result<Vec<apps::App>, ()> {
    match spawn_blocking(apps::list).await {
        Ok(Ok(found)) => Ok(found),
        _ => Err(()),
    }
}

/// An app's icon, as `Icon::to_bytes` puts it.
#[tauri::command]
async fn app_icon(mut app: apps::App, side: u32) -> Result<Response, ()> {
    if !app.tidy() {
        return Err(());
    }
    let side = side.clamp(16, 256);
    match spawn_blocking(move || apps::icon(&app, side)).await {
        Ok(Ok(icon)) => Ok(Response::new(icon.to_bytes())),
        _ => Err(()),
    }
}

/// Has the user choose an app's file in Windows' own box; None if cancelled.
#[tauri::command]
async fn choose_app(window: WebviewWindow) -> Result<Option<apps::App>, ()> {
    // Asking for the handle waits for the main thread too, so not on a thread
    // that carries the input.
    let chosen = spawn_blocking(move || {
        #[cfg(windows)]
        let owner = window.hwnd().map_err(drop)?.0 as isize;
        // There is no box to own elsewhere.
        #[cfg(not(windows))]
        let owner = {
            drop(window);
            0
        };
        apps::choose(owner).map_err(drop)
    });
    chosen.await.map_err(drop)?
}

#[tauri::command]
fn licenses() -> Vec<License> {
    view::licenses()
}

#[tauri::command]
fn update_settings(handle: AppHandle, app: Shared, settings: Settings) -> AppState {
    app.controller.update_settings(settings);
    let state = app.controller.state();
    if let Some(window) = handle.get_webview_window(WINDOW) {
        apply_window_theme(&window, state.settings.theme);
    }
    state
}

#[tauri::command]
fn reset_shortcuts(app: Shared) -> AppState {
    app.controller.reset_shortcuts();
    app.controller.state()
}

#[tauri::command]
fn reset_layout(app: Shared, index: usize) -> AppState {
    app.controller.reset_layout(index);
    app.controller.state()
}

#[tauri::command]
fn set_paused(app: Shared, paused: bool) -> AppState {
    app.controller.hub.set_paused(paused);
    app.controller.state()
}

/// Sent while the window records a key combination: the hotkey is let go of,
/// so that pressing it is recorded. On the main thread, as below.
#[tauri::command]
fn set_recording(handle: AppHandle, app: Shared, recording: bool) {
    let os = PluginHotkeys(handle);
    if recording {
        app.controller.suspend_hotkey(&os);
    } else {
        app.controller.resume_hotkey(&os);
        // Another program may have taken it, which the window says.
        app.changed.notify_one();
    }
}

/// Takes the hotkey back when the window cannot say that it is done with it.
fn resume_hotkey(app: &AppHandle) {
    if let Some(shared) = app.try_state::<Arc<App>>() {
        shared.controller.resume_hotkey(&PluginHotkeys(app.clone()));
        shared.changed.notify_one();
    }
}

/// Not async, so that it runs on the main thread, where the OS takes hotkeys.
#[tauri::command]
fn set_hotkey(handle: AppHandle, app: Shared, hotkey: Hotkey) -> AppState {
    app.controller.set_hotkey(&PluginHotkeys(handle), hotkey);
    app.changed.notify_one();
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

/// The window has been clicked, scrolled or typed in, so it stays.
#[tauri::command]
fn touched(app: Shared) {
    autohide::lock(&app.autohide).keep();
}

/// The window's answer to `auto-hide`: nothing in it stands in the way.
#[tauri::command]
fn auto_hide(handle: AppHandle, app: Shared) {
    if autohide::lock(&app.autohide).close() {
        if let Some(window) = handle.get_webview_window(WINDOW) {
            // As the close button does, so the app stays in the tray. A window
            // that will not close is left to the user.
            let _ = window.close();
        }
    }
}

const START_FAILED: &str = "PocketPadを起動できませんでした。";

pub fn run() {
    let launch =
        Opening::of_launch(std::env::args_os().map(|arg| arg.to_string_lossy().into_owned()));
    let app = tauri::Builder::default()
        // First, so a second launch exits before it starts a server.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Windows starting it again must not bring the window to the front.
            if Opening::of_launch(&args) == Opening::ByHand {
                reopen_window(app, Opening::ByHand);
            }
        }))
        .plugin(tauri_plugin_notification::init())
        // Used from here only: the window has no permission for it.
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        hotkey_pressed(app, shortcut);
                    }
                })
                .build(),
        )
        .invoke_handler(generate_handler![
            get_state,
            update_settings,
            reset_shortcuts,
            reset_layout,
            regenerate,
            select_ip,
            set_paused,
            set_hotkey,
            set_recording,
            set_autostart,
            set_start_menu,
            answer_offer,
            touched,
            auto_hide,
            install_display,
            remove_display,
            licenses,
            add_image,
            get_image,
            list_apps,
            app_icon,
            choose_app
        ])
        .setup(move |app| {
            // A returned error would only make Tauri panic, with nothing shown.
            if let Err(error) = start(app, launch) {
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
    if let Some(shared) = app.try_state::<Arc<App>>() {
        shared
            .controller
            .release_hotkey(&PluginHotkeys(app.clone()));
        shared.controller.shutdown();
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

fn start(app: &tauri::App, launch: Opening) -> Result<(), Box<dyn Error>> {
    let (store, settings, images) = match app.path().app_config_dir() {
        Ok(dir) => {
            let (mut store, settings) = SettingsStore::load(dir.join("settings.json"));
            let images = Arc::new(ImageStore::new(dir.join("images")));
            if let Some(cleanup) = store.image_cleanup(&settings) {
                let images = images.clone();
                spawn_blocking(move || cleanup(&images));
            }
            (Some(store), settings, images)
        }
        Err(_) => (None, Settings::default(), Arc::default()),
    };
    let engine = InputEngine::new(platform_backend(), &settings);
    let hub = Hub::new(engine, settings);
    // Only a hint for the user: without it the app carries on.
    if let Some(arrow) = Arrow::start() {
        let arrow = Arc::new(arrow);
        app.manage(arrow.clone());
        hub.on_navigation(move |direction| arrow.show(direction));
    }
    let handle = app.handle().clone();
    let opener = Opener::start(apps::platform_launcher(), move |failed, code| {
        toast(&handle, &not_opened(&failed.name, code));
    });
    hub.on_open(move |asked| opener.open(asked));
    let saver = Saver::new(store);

    let bound =
        block_on(server::bind()).and_then(|listener| Ok((listener.local_addr()?.port(), listener)));
    let (port, listener) = match bound {
        Ok((port, listener)) => (Ok(port), Some(listener)),
        Err(error) => (Err(error.to_string()), None),
    };
    let startup = startup::platform(&app.config().identifier);
    let shared = Arc::new(App {
        controller: Controller::new(
            hub.clone(),
            saver.clone(),
            port,
            startup,
            Box::new(PlatformInstaller),
        ),
        images: images.clone(),
        changed: Notify::new(),
        autohide: Mutex::default(),
    });
    app.manage(shared.clone());
    // Before serving, so the first tablet finds it.
    shared.controller.set_monitors(platform_monitors());
    let handle = app.handle().clone();
    let notify = Arc::downgrade(&shared);
    shared.controller.on_layout_switched(move |selected| {
        if handle.get_webview_window(WINDOW).is_some() {
            let _ = handle.emit("deck-layout", selected);
        }
        if let Some(shared) = notify.upgrade() {
            shared.changed.notify_one();
        }
    });
    let pause_item = build_tray(app)?;
    // After `manage`, which the hotkey's handler reads.
    shared
        .controller
        .start_hotkey(&PluginHotkeys(app.handle().clone()));
    // Windows drops the toasts of a sender it does not know. Without them the
    // app still works, so a failure is ignored.
    #[cfg(windows)]
    let _ = toast::register(&app.config().identifier);
    // The exe may have been moved since it was last run.
    shared.controller.repair_startup();
    look_at_driver(shared.clone());

    let handle = app.handle().clone();
    // Subscribed before serving, so the first phone is not missed.
    spawn(watch_status(
        handle.clone(),
        shared.clone(),
        hub.subscribe(),
        pause_item,
    ));
    spawn(send_changes(handle.clone(), shared.clone()));
    spawn(watch_network(handle.clone(), shared.clone()));
    let notify = shared.clone();
    spawn(saver.run(move || notify.changed.notify_one()));
    if let Some(listener) = listener {
        spawn(async move {
            if let Err(error) = server::serve(listener, hub, images).await {
                shared.controller.server_failed(error.to_string());
                shared.changed.notify_one();
            }
        });
    }

    open_window(&handle, launch)?;
    Ok(())
}

fn open_window(app: &AppHandle, by: Opening) -> tauri::Result<()> {
    let existing = app.get_webview_window(WINDOW);
    if let Some(shared) = app.try_state::<Arc<App>>() {
        let connected = shared.controller.hub.status().connected;
        autohide::lock(&shared.autohide).opened(by, existing.is_some(), connected);
    }
    if let Some(window) = existing {
        window.unminimize()?;
        window.show()?;
        return window.set_focus();
    }
    let mode = app
        .try_state::<Arc<App>>()
        .map(|shared| shared.controller.hub.settings().theme)
        .unwrap_or_default();
    let chosen = window_theme(mode);
    // In Auto mode no theme is set, so the title bar and the page follow the
    // system's. The window shows before the page paints, so it stays hidden
    // until it has the matching background.
    let window = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::default())
        .title("PocketPad")
        .theme(chosen)
        .inner_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
        .min_inner_size(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1)
        // On a small or scaled screen it would otherwise reach under the taskbar.
        .prevent_overflow()
        .visible(false)
        // A page loaded again has forgotten that it was recording.
        .on_page_load(|window, payload| {
            if payload.event() == PageLoadEvent::Started {
                resume_hotkey(window.app_handle());
            }
        })
        .build()?;
    // Only looks: a failure must not keep the window from opening.
    if let Some(theme) = chosen.or_else(|| window.theme().ok()) {
        let _ = window.set_background_color(Some(background(theme)));
    }
    let painted = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::ThemeChanged(theme) => {
            let _ = painted.set_background_color(Some(background(*theme)));
        }
        // Closed while recording.
        WindowEvent::Destroyed => {
            resume_hotkey(painted.app_handle());
            if let Some(shared) = painted.try_state::<Arc<App>>() {
                autohide::lock(&shared.autohide).keep();
            }
        }
        // It may have been to Task Manager and back.
        WindowEvent::Focused(true) => look_again(painted.app_handle()),
        _ => {}
    });
    window.show()?;
    // The window is open either way.
    let _ = window.set_focus();
    Ok(())
}

/// Looks again at what may have been changed in Windows: what starts by itself,
/// and the driver, which its Device Manager can take away.
fn look_again(app: &AppHandle) {
    let Some(shared) = app.try_state::<Arc<App>>() else {
        return;
    };
    let shared = shared.inner().clone();
    look_at_driver(shared.clone());
    spawn_blocking(move || {
        if shared.controller.refresh_launch() {
            shared.changed.notify_one();
        }
    });
}

fn look_at_driver(shared: Arc<App>) {
    spawn_blocking(move || {
        if shared.controller.refresh_driver() {
            shared.changed.notify_one();
        }
    });
}

fn window_theme(mode: ThemeMode) -> Option<Theme> {
    match mode {
        ThemeMode::Auto => None,
        ThemeMode::Dark => Some(Theme::Dark),
        ThemeMode::Light => Some(Theme::Light),
    }
}

fn apply_window_theme(window: &WebviewWindow, mode: ThemeMode) {
    let chosen = window_theme(mode);
    let _ = window.set_theme(chosen);
    if let Some(effective) = chosen.or_else(|| window.theme().ok()) {
        let _ = window.set_background_color(Some(background(effective)));
    }
}

/// The page's own background (`--window` in `style.css`).
fn background(theme: Theme) -> Color {
    match theme {
        Theme::Dark => Color(0x15, 0x16, 0x18, 0xff),
        _ => Color(0xf5, 0xf4, 0xf0, 0xff),
    }
}

fn hotkey_pressed(app: &AppHandle, pressed: &Shortcut) {
    let Some(shared) = app.try_state::<Arc<App>>() else {
        return;
    };
    if shared
        .controller
        .pressed(|combo| hotkey::global(combo).as_ref() == Some(pressed))
    {
        reopen_window(app, Opening::Hotkey);
    }
}

/// For event handlers: building a WebView inside one deadlocks on Windows.
fn reopen_window(app: &AppHandle, by: Opening) {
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
        if let Err(error) = open_window(&app, by) {
            report("設定画面を開けませんでした。", &error);
        }
    });
}

/// What the tray shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    connected: bool,
    paused: bool,
}

fn tooltip(shown: Shown) -> &'static str {
    match shown {
        Shown { paused: true, .. } => "PocketPad（一時停止中）",
        Shown {
            connected: true, ..
        } => "PocketPad（接続中）",
        _ => "PocketPad（接続待ち）",
    }
}

/// Returns the pause item, whose check `announce` keeps.
fn build_tray(app: &tauri::App) -> tauri::Result<CheckMenuItem<Wry>> {
    let item = |id, text| MenuItem::with_id(app, id, text, true, None::<&str>);
    let pause = CheckMenuItem::with_id(app, "pause", "入力を一時停止", true, false, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &item("open", "設定を開く")?,
            &pause,
            &item("regenerate", "切断してQRを更新")?,
            &item("quit", "終了")?,
        ],
    )?;
    let checked = pause.clone();
    let mut tray = TrayIconBuilder::with_id(TRAY)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .tooltip(tooltip(Shown::default()))
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "open" => reopen_window(app, Opening::ByHand),
            "pause" => toggle_from_tray(app, &checked),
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
                reopen_window(tray.app_handle(), Opening::ByHand);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(pause)
}

/// The click has already flipped the check, which shows what the user wants.
/// It is put back, so that only `announce` sets it and it cannot drift from
/// what the hub says.
fn toggle_from_tray(app: &AppHandle, item: &CheckMenuItem<Wry>) {
    // Both run at once, this being the main thread.
    if let Ok(wanted) = item.is_checked() {
        let _ = item.set_checked(!wanted);
        app.state::<Arc<App>>().controller.hub.set_paused(wanted);
    }
}

/// Keeps the tray and the window up to date with the connection.
async fn watch_status(
    app: AppHandle,
    shared: Arc<App>,
    status: watch::Receiver<Status>,
    pause: CheckMenuItem<Wry>,
) {
    follow_status(
        status,
        move |shown| announce(&app, &pause, shown),
        || shared.changed.notify_one(),
    )
    .await;
}

/// Calls `changed` for every status and `announce` when the phone comes or goes
/// or the pause changes. Tray and toast calls wait for the main thread while
/// these workers carry the input, so `announce` runs as a blocking job, one at a
/// time to stay in order.
async fn follow_status(
    mut status: watch::Receiver<Status>,
    announce: impl Fn(Shown) + Clone + Send + 'static,
    changed: impl Fn(),
) {
    let mut shown = Shown::default();
    while status.changed().await.is_ok() {
        let now = {
            let status = status.borrow_and_update();
            Shown {
                connected: status.connected,
                paused: status.paused,
            }
        };
        changed();
        if now != shown {
            shown = now;
            let announce = announce.clone();
            // Only a panic fails this, and the next change tries again.
            let _ = spawn_blocking(move || announce(now)).await;
        }
    }
}

/// Asks a window that is to close by itself whether it can, shortly after the
/// phone has arrived.
fn hide_when_due(app: &AppHandle, connected: bool) {
    let shared = app.state::<Arc<App>>().inner().clone();
    let Some(ticket) = autohide::lock(&shared.autohide).phone(connected) else {
        return;
    };
    let app = app.clone();
    spawn(async move {
        // One that does not hear this stays open.
        ask_later(&shared.autohide, ticket, || {
            let _ = app.emit("auto-hide", ());
        })
        .await;
    });
}

fn announce(app: &AppHandle, pause: &CheckMenuItem<Wry>, shown: Shown) {
    hide_when_due(app, shown.connected);
    // None is essential: a failure leaves the window correct.
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_tooltip(Some(tooltip(shown)));
    }
    let _ = pause.set_checked(shown.paused);
    // Once per phone: it reconnects every time it wakes.
    if shown.connected
        && app
            .state::<Arc<App>>()
            .controller
            .hub
            .take_unannounced_phone()
    {
        toast(app, "端末が接続しました");
    }
}

/// Shows a notification. One that fails is not missed enough to matter.
fn toast(app: &AppHandle, body: &str) {
    let _ = app
        .notification()
        .builder()
        .title("PocketPad")
        .body(body)
        .show();
}

/// What the toast says of an app that could not be opened. It ends with
/// Windows' error, by which one failure can be told from another.
fn not_opened(name: &str, code: Option<u32>) -> String {
    let code = code.map(|code| format!("（0x{code:08X}）"));
    format!("「{name}」を開けませんでした。{}", code.unwrap_or_default())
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

    use tokio::time::timeout;

    use super::*;

    #[test]
    fn the_toast_names_the_app_that_was_not_opened() {
        assert_eq!(not_opened("メモ帳", None), "「メモ帳」を開けませんでした。");
    }

    #[test]
    fn the_toast_ends_with_what_windows_said() {
        assert_eq!(
            not_opened("メモ帳", Some(0x8007_0002)),
            "「メモ帳」を開けませんでした。（0x80070002）"
        );
        // Eight digits, whatever the number.
        assert_eq!(
            not_opened("a", Some(0x2a)),
            "「a」を開けませんでした。（0x0000002A）"
        );
    }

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
        let announce = move |now: Shown| {
            entered.send(now.connected).unwrap();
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

    #[tokio::test]
    async fn the_tray_follows_the_connection_and_the_pause_only() {
        let (status, receiver) = watch::channel(Status::default());
        let (entered, mut entries) = tokio::sync::mpsc::unbounded_channel();
        let announce = move |shown| entered.send(shown).unwrap();
        tokio::spawn(follow_status(receiver, announce, || {}));
        let mut next = async |wanted: Status| {
            status.send(wanted).unwrap();
            timeout(Duration::from_millis(500), entries.recv()).await
        };
        let shown = |connected, paused| Some(Shown { connected, paused });
        let paused = Status {
            paused: true,
            ..Status::default()
        };
        assert_eq!(next(paused.clone()).await.unwrap(), shown(false, true));
        // Figures that change twice a second are not for the tray.
        let busy = Status {
            receive_rate: 120,
            rtt_median_ms: Some(4.0),
            ..paused
        };
        let quiet = next(busy).await;
        assert!(quiet.is_err(), "{quiet:?}");
        assert_eq!(next(connected(true)).await.unwrap(), shown(true, false));
    }

    #[test]
    fn the_tooltip_says_when_input_is_paused() {
        let tip = |connected, paused| tooltip(Shown { connected, paused });
        assert_eq!(tip(false, false), "PocketPad（接続待ち）");
        assert_eq!(tip(true, false), "PocketPad（接続中）");
        assert_eq!(tip(false, true), "PocketPad（一時停止中）");
        assert_eq!(tip(true, true), "PocketPad（一時停止中）");
    }

    /// The window's `invoke` falls back to JSON where the custom protocol is
    /// not to be had.
    #[test]
    fn an_image_arrives_as_bytes_or_as_a_list_of_numbers() {
        let bytes = vec![0, 137, 255];
        let raw = InvokeBody::Raw(bytes.clone());
        assert_eq!(sent_image(&raw), Some(bytes.clone()));
        let listed = InvokeBody::Json(serde_json::json!([0, 137, 255]));
        assert_eq!(sent_image(&listed), Some(bytes));
        for other in [serde_json::json!([256]), serde_json::json!({"0": 1})] {
            assert_eq!(sent_image(&InvokeBody::Json(other)), None);
        }
    }

    #[test]
    fn what_is_too_long_for_an_image_is_not_taken() {
        for (length, taken) in [(MAX_IMAGE_BYTES, true), (MAX_IMAGE_BYTES + 1, false)] {
            let raw = InvokeBody::Raw(vec![0; length]);
            assert_eq!(sent_image(&raw).is_some(), taken, "{length}");
        }
        // Keep the JSON boundary check small so the test does not allocate millions of Value nodes.
        for (length, taken) in [(16, true), (17, false)] {
            let listed = InvokeBody::Json(vec![0; length].into());
            assert_eq!(sent_image_within(&listed, 16).is_some(), taken, "{length}");
        }
    }

    #[test]
    fn the_window_may_only_listen_for_events() {
        let file: serde_json::Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        // Nothing of the hotkey plugin, or of any other.
        assert_eq!(
            file["permissions"],
            serde_json::json!(["core:event:allow-listen", "core:event:allow-unlisten"])
        );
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
