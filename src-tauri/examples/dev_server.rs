//! Runs the server with a backend that prints instead of injecting input.
//!
//! cargo run --example dev_server -- [--show-buttons] [--show-bar] [--bar-top] [--ignore-palms] [--pen] [--monitor] [--extend] [--deck] [--screen FILE] [--port N] [--host IP]
//!
//! The first line of output is `URL http://...`, then one line per injected call,
//! `clipboard "..."` for a text put there, and `open "..."` for an app opened.
//! `--deck` gives the last button of the third layout such a text.
//! Typing `pause` or `resume` does what pausing in the app does,
//! `screen on` or `screen off` what the switch for showing the screen does,
//! `mode pen`, `mode monitor` or `mode deck` what the choice of use does, and
//! `layout 1` to `layout 3` what the choice of a layout of the deck does.
//! `rows 3` leaves the bottom row of that layout free, and `app` has its third
//! button open an app.
//! `images` puts an image on buttons 1, 2 and 10 (held) and on the first role of
//! the layout chosen, and on shortcuts 1 and 2; `images lost` removes their
//! files. A `screen`, `images` or `app` command is followed by the line
//! `set ...` once it is in.
//!
//! `--monitor` is the second monitor that shows the same as the main screen, and
//! `--extend` the one that widens the desktop: of a pretend PC with a 1920x1080
//! screen, which prints `display attach WxH at X,Y` and `display detach`.
//!
//! FILE holds H.264 to be shown in place of a screen, each picture after an
//! access unit delimiter. With it the screen is shown from the start.

use std::io::{self, BufRead, Write};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use pocketpad_lib::apps::{App, Failure, Launcher, Opener};
use pocketpad_lib::config::{
    BarPosition, DeckButton, ImageId, ImageStore, Join, Mode, MonitorKind, PalmRejection, Press,
    Settings,
};
use pocketpad_lib::display::{nearest, place, Area, Layout, Look, Monitors, Shown, Size, SIZES};
use pocketpad_lib::input::{
    Aim, Clipboard, Contact, InputBackend, InputEngine, InputError, Key, MouseButton, PenPhase,
    PenSample, TouchPhase, MAX_TOUCHES,
};
use pocketpad_lib::network::candidates;
use pocketpad_lib::screen::{Picture, Source};
use pocketpad_lib::server::{self, Hub};
use tokio::net::TcpListener;

fn line(text: std::fmt::Arguments) {
    let mut out = io::stdout().lock();
    // A closed pipe must not take the server down.
    let _ = writeln!(out, "{text}").and_then(|()| out.flush());
}

fn direction(down: bool) -> &'static str {
    if down {
        "down"
    } else {
        "up"
    }
}

/// Plays H.264 over and over at 60 pictures a second.
fn film(bytes: &[u8]) -> Source {
    let starts: Vec<_> = (0..bytes.len().saturating_sub(5))
        .filter(|&i| bytes[i..i + 5] == [0, 0, 0, 1, 9])
        .collect();
    let ends = starts.iter().skip(1).copied().chain([bytes.len()]);
    let pictures: Vec<_> = starts
        .iter()
        .zip(ends)
        .map(|(&start, end)| bytes[start..end].to_vec())
        .collect();
    Arc::new(move |wanted, out| {
        for data in pictures.iter().cycle() {
            let (data, at) = (data.clone(), Instant::now());
            if wanted.stopped() || !out.send(Picture { data, at }) {
                return Ok(());
            }
            thread::sleep(Duration::from_secs(1) / 60);
        }
        Err("映像がありません".into())
    })
}

struct PrintedLauncher;

impl Launcher for PrintedLauncher {
    fn open(&mut self, app: &App) -> Result<(), Failure> {
        line(format_args!("open {:?}", app.name));
        Ok(())
    }
}

#[derive(Default)]
struct Printer {
    /// Where each finger was last said to be.
    fingers: [Option<(u16, u16)>; MAX_TOUCHES],
}

struct PrintedClipboard;

impl Clipboard for PrintedClipboard {
    fn set_text(&mut self, text: &str) -> Result<(), InputError> {
        line(format_args!("clipboard {text:?}"));
        Ok(())
    }
}

impl InputBackend for Printer {
    fn clipboard(&self) -> Box<dyn Clipboard> {
        Box::new(PrintedClipboard)
    }

    fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        line(format_args!("move {dx} {dy}"));
        Ok(())
    }

    fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError> {
        let name = match b {
            MouseButton::Left => "left",
            MouseButton::Right => "right",
            MouseButton::Middle => "middle",
            MouseButton::Back => "back",
            MouseButton::Forward => "forward",
        };
        line(format_args!("button {name} {}", direction(down)));
        Ok(())
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        line(format_args!("scroll {dx} {dy}"));
        Ok(())
    }

    fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
        line(format_args!("key {k:?} {}", direction(down)));
        Ok(())
    }

    fn zoom(&mut self, delta: i32) -> Result<(), InputError> {
        line(format_args!("zoom {delta}"));
        Ok(())
    }

    fn aim(&mut self, _: Option<Aim>) {}

    fn pen(&mut self, s: PenSample) -> Result<(), InputError> {
        if s.phase == PenPhase::Contact {
            line(format_args!("pen contact {} {} {}", s.x, s.y, s.pressure));
        } else {
            line(format_args!("pen hover {} {}", s.x, s.y));
        }
        Ok(())
    }

    fn pen_leave(&mut self) {
        line(format_args!("pen leave"));
    }

    /// Only the fingers that did something: the rest are there on every call.
    fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError> {
        for &Contact { id, x, y, phase } in contacts {
            let finger = &mut self.fingers[usize::from(id)];
            let name = match phase {
                TouchPhase::Down => "down",
                TouchPhase::Move if *finger == Some((x, y)) => continue,
                TouchPhase::Move => "move",
                TouchPhase::Up => "up",
                TouchPhase::Cancel => "cancel",
            };
            let gone = matches!(phase, TouchPhase::Up | TouchPhase::Cancel);
            *finger = (!gone).then_some((x, y));
            line(format_args!("touch {id} {name} {x} {y}"));
        }
        Ok(())
    }

    fn touch_cancel(&mut self) {
        self.fingers = Default::default();
        line(format_args!("touch cancel"));
    }
}

/// The screens of a PC with one of 1920x1080, which can take one more.
#[derive(Default)]
struct Desk(Option<Shown>);

const MAIN: Area = Area {
    x: 0,
    y: 0,
    width: 1920,
    height: 1080,
};

impl Monitors for Desk {
    fn attach(&mut self, view: Size, at: Option<(i32, i32)>) -> Result<Shown, String> {
        let size = nearest(view, &SIZES).ok_or("大きさがありません")?;
        let (x, y) = place(size, &[MAIN], at);
        let Size { width, height } = size;
        line(format_args!("display attach {width}x{height} at {x},{y}"));
        let shown = Shown {
            name: Some(r"\\.\DISPLAY2".into()),
            area: Area {
                x,
                y,
                width,
                height,
            },
        };
        self.0 = Some(shown.clone());
        Ok(shown)
    }

    fn detach(&mut self) -> Result<(), String> {
        if self.0.take().is_some() {
            line(format_args!("display detach"));
        }
        Ok(())
    }

    fn tidy(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn look(&self) -> Option<Look> {
        let at = self.0.as_ref().map_or((0, 0), |e| (e.area.x, e.area.y));
        Some(Look {
            layout: Layout {
                main: MAIN,
                origin: (at.0.min(0), at.1.min(0)),
                extra: self.0.clone(),
            },
            ours: self.0.is_some(),
        })
    }

    fn watch(&mut self, _: Box<dyn Fn() + Send>) {}
}

/// Each place gets an image of its own, so that it shows which were asked for.
fn add_images(settings: &mut Settings, images: &ImageStore) -> io::Result<()> {
    let add = || -> io::Result<Option<ImageId>> {
        images.add(include_bytes!("../icons/icon.png")).map(Some)
    };
    let layout = &mut settings.deck.layouts[usize::from(settings.deck.selected)];
    for slot in [0, 1, 9] {
        let Some(button) = &mut layout.buttons[slot] else {
            continue;
        };
        button.image = add()?;
        if slot == 9 {
            if let Press::Keys { hold, .. } = &mut button.press {
                *hold = true;
            }
        }
    }
    if let Some(role) = layout.dial.first_mut() {
        role.image = add()?;
    }
    for shortcut in settings.shortcuts.iter_mut().take(2) {
        shortcut.image = add()?;
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = Settings::default();
    let mut port: Option<u16> = None;
    let mut screen = None;
    let mut host: Option<IpAddr> = None;
    let mut extend = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--show-buttons" => settings.show_buttons = true,
            "--show-bar" => settings.show_shortcut_bar = true,
            "--bar-top" => settings.shortcut_bar_position = BarPosition::Top,
            "--ignore-palms" => settings.palm_rejection = PalmRejection::Auto,
            "--pen" => settings.mode = Mode::Pen,
            "--deck" => {
                settings.mode = Mode::Deck;
                settings.deck.layouts[2].buttons[11] = Some(DeckButton {
                    label: "あいさつ".into(),
                    image: None,
                    join: None,
                    press: Press::Text {
                        text: "お世話になっております。\nよろしくお願いします。".into(),
                    },
                });
            }
            "--monitor" => {
                settings.mode = Mode::Monitor;
                settings.monitor_kind = MonitorKind::Mirror;
            }
            "--extend" => {
                settings.mode = Mode::Monitor;
                settings.monitor_kind = MonitorKind::Extend;
                extend = true;
            }
            "--screen" => {
                let file = args.next().ok_or("--screen needs a file")?;
                screen = Some(film(&std::fs::read(file)?));
                settings.mirror_screen = true;
            }
            "--port" => port = Some(args.next().ok_or("--port needs a number")?.parse()?),
            "--host" => host = Some(args.next().ok_or("--host needs an IP address")?.parse()?),
            _ => return Err(format!("unknown argument: {arg}").into()),
        }
    }

    let listener = match port {
        Some(port) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?,
        None => server::bind().await?,
    };
    let host = host.unwrap_or_else(|| {
        let best = candidates()
            .ok()
            .and_then(|list| list.first().map(|c| c.ip));
        best.unwrap_or(Ipv4Addr::LOCALHOST).into()
    });
    let engine = InputEngine::new(Box::<Printer>::default(), &settings);
    let hub = Hub::new(engine, settings);
    // The printing one cannot fail, so there is nothing to tell of that.
    let opener = Opener::start(Box::new(PrintedLauncher), |_, _| {});
    hub.on_open(move |app| opener.open(app));
    if extend {
        hub.set_monitors(Box::new(Desk::default()));
    }
    if let Some(screen) = screen {
        hub.set_screen_source(screen);
    }
    let address = std::net::SocketAddr::new(host, listener.local_addr()?.port());
    line(format_args!("URL http://{address}/?t={}", hub.token()));
    // Left to the system's temporary folder: this is only stopped by a kill.
    let folder = std::env::temp_dir().join(format!("pocketpad-dev-images-{}", std::process::id()));
    let images = Arc::new(ImageStore::new(&folder));
    // A thread of its own, as reading a line blocks.
    let control = hub.clone();
    let kept = images.clone();
    thread::spawn(move || {
        for command in io::stdin().lock().lines().map_while(Result::ok) {
            if let Some(path) = command.strip_prefix("bgfile ") {
                match std::fs::read(path).and_then(|bytes| kept.add(&bytes)) {
                    Ok(id) => {
                        let mut settings = control.settings();
                        settings.touchpad_background = Some(id);
                        settings.pen_background = Some(id);
                        settings.deck.layouts[0].background = Some(id);
                        control.update_settings(settings);
                    }
                    Err(error) => eprintln!("bgfile: {error}"),
                }
                line(format_args!("set bgfile"));
                continue;
            }
            match command.as_str() {
                "pause" => control.set_paused(true),
                "resume" => control.set_paused(false),
                "screen on" | "screen off" => {
                    let mut settings = control.settings();
                    settings.mirror_screen = command.ends_with("on");
                    control.update_settings(settings);
                    // A phone whose config this leaves as it was hears nothing.
                    line(format_args!("set {command}"));
                }
                "mode touchpad" | "mode pen" | "mode monitor" | "mode deck" => {
                    let mut settings = control.settings();
                    settings.mode = match command.as_str() {
                        "mode touchpad" => Mode::Touchpad,
                        "mode pen" => Mode::Pen,
                        "mode monitor" => Mode::Monitor,
                        _ => Mode::Deck,
                    };
                    control.update_settings(settings);
                }
                "layout 1" | "layout 2" | "layout 3" => {
                    let mut settings = control.settings();
                    settings.deck.selected = command.as_bytes()[7] - b'1';
                    control.update_settings(settings);
                }
                "rows 3" => {
                    let mut settings = control.settings();
                    let at = usize::from(settings.deck.selected);
                    settings.deck.layouts[at].buttons[9..].fill(None);
                    control.update_settings(settings);
                }
                "app" => {
                    let mut settings = control.settings();
                    let at = usize::from(settings.deck.selected);
                    let app = App {
                        name: "メモ帳".into(),
                        id: Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()),
                        path: None,
                        icon: false,
                    };
                    settings.deck.layouts[at].buttons[2] = Some(DeckButton {
                        label: "メモ帳".into(),
                        image: None,
                        join: None,
                        press: Press::App { app: app.into() },
                    });
                    control.update_settings(settings);
                    line(format_args!("set app"));
                }
                "joined" => {
                    let mut settings = control.settings();
                    let at = usize::from(settings.deck.selected);
                    let buttons = &mut settings.deck.layouts[at].buttons;
                    for button in buttons.iter_mut().flatten() {
                        button.join = None;
                    }
                    if let Some(button) = &mut buttons[0] {
                        button.join = Some(Join::Right);
                    }
                    if let Some(button) = &mut buttons[2] {
                        button.join = Some(Join::Below);
                    }
                    control.update_settings(settings);
                    line(format_args!("set joined"));
                }
                "joined tall" => {
                    let mut settings = control.settings();
                    let at = usize::from(settings.deck.selected);
                    let buttons = &mut settings.deck.layouts[at].buttons;
                    for button in buttons.iter_mut().flatten() {
                        button.join = None;
                    }
                    if let Some(button) = &mut buttons[6] {
                        button.join = Some(Join::Below);
                    }
                    buttons[9..].fill(None);
                    control.update_settings(settings);
                    line(format_args!("set joined tall"));
                }
                "backgrounds" => {
                    let mut settings = control.settings();
                    let add = || kept.add(include_bytes!("../icons/icon.png")).map(Some);
                    let added = (|| -> io::Result<()> {
                        settings.touchpad_background = add()?;
                        settings.pen_background = add()?;
                        settings.deck.layouts[0].background = add()?;
                        settings.deck.layouts[1].background = add()?;
                        settings.deck.layouts[2].background = None;
                        Ok(())
                    })();
                    match added {
                        Ok(()) => control.update_settings(settings),
                        Err(error) => eprintln!("backgrounds: {error}"),
                    }
                    line(format_args!("set backgrounds"));
                }
                "backgrounds clear" => {
                    let mut settings = control.settings();
                    settings.touchpad_background = None;
                    settings.pen_background = None;
                    for layout in &mut settings.deck.layouts {
                        layout.background = None;
                    }
                    control.update_settings(settings);
                    line(format_args!("set backgrounds clear"));
                }
                "images" => {
                    let mut settings = control.settings();
                    match add_images(&mut settings, &kept) {
                        Ok(()) => control.update_settings(settings),
                        Err(error) => eprintln!("images: {error}"),
                    }
                    line(format_args!("set {command}"));
                }
                "images lost" => {
                    // The settings keep their numbers.
                    if let Err(error) = std::fs::remove_dir_all(&folder) {
                        eprintln!("images lost: {error}");
                    }
                    line(format_args!("set {command}"));
                }
                _ => eprintln!("unknown command: {command}"),
            }
        }
    });
    server::serve(listener, hub, images).await?;
    Ok(())
}
