//! For CI: do injected pens and fingers arrive where they are aimed? A window of
//! our own covers the screen and keeps what it is told, so that neither the
//! cursor nor another program's window has a part in the answer.

use std::cell::RefCell;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_FLAG_CANCELED, POINTER_INFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    MSG, PM_REMOVE, POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_POINTERDOWN, WM_POINTERUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::display::Area;
use crate::input::{Aim, Contact, InputBackend, PenPhase, PenSample, TouchPhase};

/// What the window was told.
#[derive(Clone, Copy, Debug)]
enum Heard {
    /// A pointer went down or came up, at a place on the desktop.
    Pointer {
        down: bool,
        kind: POINTER_INPUT_TYPE,
        at: (i32, i32),
        cancelled: bool,
    },
    /// What Windows makes of pointers for programs that only know a mouse.
    Mouse { down: bool },
}

thread_local! {
    static LOG: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static IDS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static HEARD: RefCell<Vec<Heard>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if (0x245..=0x24C).contains(&message) {
        let id = (w.0 & 0xFFFF) as u32;
        let mut info = POINTER_INFO::default();
        // SAFETY: the pointer outlives the call.
        let read = unsafe { GetPointerInfo(id, &mut info) };
        let text = match read {
            Ok(()) => format!(
                "{message:#x} id {id} kind {} flags {:#x} at ({}, {})",
                info.pointerType.0,
                info.pointerFlags.0,
                info.ptPixelLocation.x,
                info.ptPixelLocation.y
            ),
            Err(error) => format!("{message:#x} id {id} no info: {error}"),
        };
        LOG.with_borrow_mut(|log| log.push(text));
        if message == 0x246 {
            IDS.with_borrow_mut(|ids| ids.push(id));
        }
    } else if (0x201..=0x205).contains(&message) || message == 0x215 {
        LOG.with_borrow_mut(|log| log.push(format!("mouse {message:#x}")));
    }
    let heard = match message {
        WM_POINTERDOWN | WM_POINTERUP => {
            let mut info = POINTER_INFO::default();
            // SAFETY: the pointer outlives the call.
            let read = unsafe { GetPointerInfo((w.0 & 0xFFFF) as u32, &mut info) };
            read.is_ok().then(|| Heard::Pointer {
                down: message == WM_POINTERDOWN,
                kind: info.pointerType,
                at: (info.ptPixelLocation.x, info.ptPixelLocation.y),
                cancelled: (info.pointerFlags & POINTER_FLAG_CANCELED).0 != 0,
            })
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => Some(Heard::Mouse {
            down: message == WM_LBUTTONDOWN,
        }),
        _ => None,
    };
    if let Some(heard) = heard {
        HEARD.with_borrow_mut(|all| all.push(heard));
    }
    // SAFETY: passed on as received.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Hands the window its messages for `milliseconds`.
fn pump(milliseconds: u64) {
    let until = Instant::now() + Duration::from_millis(milliseconds);
    while Instant::now() < until {
        let mut message = MSG::default();
        // SAFETY: the message outlives the calls.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
        }
        sleep(Duration::from_millis(5));
    }
}

/// A topmost window over all of `screen`, gone when dropped.
struct Cover(HWND);

impl Cover {
    fn over(screen: Area) -> Self {
        let class = w!("PocketPadLanding");
        let described = WNDCLASSW {
            lpfnWndProc: Some(receive),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: the name is static and the procedure lives as long as the
        // program. Registering it a second time fails, and the first stands.
        unsafe { RegisterClassW(&described) };
        // SAFETY: the class is registered, and the names are static.
        let made = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class,
                w!("landing"),
                WS_POPUP | WS_VISIBLE,
                screen.x,
                screen.y,
                screen.width as i32,
                screen.height as i32,
                None,
                None,
                None,
                None,
            )
        };
        let window = Self(made.expect("a window"));
        pump(500);
        HEARD.take();
        window
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        // SAFETY: made by `over` and destroyed only here.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Where `(x, y)` of the screen of `aim` is, as the phone says it: 0 to 65535
/// from the first pixel to the last.
fn said(aim: Aim, (x, y): (i32, i32)) -> (u16, u16) {
    let along = |at: i32, length: u32| {
        (f64::from(at) / f64::from(length - 1) * f64::from(u16::MAX)).round() as u16
    };
    (along(x, aim.screen.width), along(y, aim.screen.height))
}

fn finger(backend: &mut dyn InputBackend, (x, y): (u16, u16), phase: TouchPhase) {
    let contact = Contact { id: 0, x, y, phase };
    backend.touch(&[contact]).expect("touch");
}

fn pen_down(backend: &mut dyn InputBackend, (x, y): (u16, u16)) {
    let sample = PenSample {
        phase: PenPhase::Contact,
        pressure: 512,
        x,
        y,
    };
    backend.pen(sample).expect("pen");
}

fn near(at: (i32, i32), aimed: (i32, i32)) -> bool {
    (at.0 - aimed.0).abs() <= 1 && (at.1 - aimed.1).abs() <= 1
}

/// Aims `backend` at `aim`, touches its screen, then puts a pen on it, 100 px in
/// from each corner and in the middle, and sees each arrive within a pixel and
/// lift as usual.
pub fn lands(backend: &mut dyn InputBackend, aim: Aim) {
    let screen = aim.screen;
    let (width, height) = (screen.width as i32, screen.height as i32);
    let _window = Cover::over(screen);
    backend.aim(Some(aim));
    let places = [
        (100, 100),
        (width - 100, 100),
        (100, height - 100),
        (width - 100, height - 100),
        (width / 2, height / 2),
    ];
    for kind in [PT_TOUCH, PT_PEN] {
        for (x, y) in places {
            HEARD.take();
            let to = said(aim, (x, y));
            if kind == PT_TOUCH {
                // Windows tells of a first finger once a second frame has come.
                for phase in [TouchPhase::Down, TouchPhase::Move, TouchPhase::Up] {
                    finger(backend, to, phase);
                    pump(40);
                }
            } else {
                for _ in 0..2 {
                    pen_down(backend, to);
                    pump(40);
                }
                backend.pen_leave();
            }
            pump(200);
            let aimed = (screen.x + x, screen.y + y);
            let heard = HEARD.take();
            let pointer = |wanted| {
                heard.iter().find_map(|&told| match told {
                    Heard::Pointer {
                        down,
                        kind,
                        at,
                        cancelled,
                    } if down == wanted => Some((kind, at, cancelled)),
                    _ => None,
                })
            };
            let came = pointer(true);
            println!("{kind:?} aimed at {aimed:?}, came {came:?}");
            assert!(
                came.is_some_and(|(told, at, _)| told == kind && near(at, aimed)),
                "{kind:?} aimed at {aimed:?}, came {came:?}"
            );
            // What a lift looks like, which a cancel is told apart from.
            assert!(
                pointer(false).is_some_and(|(told, _, cancelled)| told == kind && !cancelled),
                "no ordinary lift: {heard:?}"
            );
        }
    }
}

/// Holds a finger and a pen down on the screen of `from`, aims `backend` at `to`
/// meanwhile, and sees both end as cancelled where they were, with no click.
pub fn held_through(backend: &mut dyn InputBackend, from: Aim, to: Aim) {
    let screen = from.screen;
    let (width, height) = (screen.width as i32, screen.height as i32);
    let _window = Cover::over(screen);
    backend.aim(Some(from));
    let places = [(width / 4, height / 2), (width * 3 / 4, height / 2)];
    let [touched, drawn] = places.map(|place| said(from, place));
    finger(backend, touched, TouchPhase::Down);
    pump(40);
    finger(backend, touched, TouchPhase::Move);
    pump(40);
    pen_down(backend, drawn);
    pump(40);
    // Both said again, as Windows ends what it has not heard of for a while.
    finger(backend, touched, TouchPhase::Move);
    pen_down(backend, drawn);
    pump(40);
    let before = HEARD.take();
    println!("held before the change: {before:?}");

    backend.aim(Some(to));
    // Long enough for Windows to end by itself whatever was left behind.
    pump(1500);
    let after = HEARD.take();
    println!("after the change: {after:?}");

    for (kind, (x, y)) in [PT_TOUCH, PT_PEN].into_iter().zip(places) {
        let held = (screen.x + x, screen.y + y);
        let of_it = |heard: &[Heard], wanted| -> Vec<((i32, i32), bool)> {
            let found = heard.iter().filter_map(|&told| match told {
                Heard::Pointer {
                    down,
                    kind: of,
                    at,
                    cancelled,
                } if of == kind && down == wanted => Some((at, cancelled)),
                _ => None,
            });
            found.collect()
        };
        assert_eq!(of_it(&before, true).len(), 1, "{kind:?} went down");
        assert_eq!(of_it(&before, false).len(), 0, "{kind:?} stayed down");
        let ups = of_it(&after, false);
        assert!(
            matches!(ups[..], [(at, true)] if near(at, held)),
            "{kind:?} held at {held:?} ended {ups:?}"
        );
    }
    let clicked = after
        .iter()
        .any(|told| matches!(told, Heard::Mouse { down: false }));
    assert!(!clicked, "a mouse button came up: {after:?}");
}

/// Temporary: how two held pointers can both be heard to end.
pub fn probe(backend: &mut dyn InputBackend, from: Aim, to: Aim) {
    let screen = from.screen;
    let (width, height) = (screen.width as i32, screen.height as i32);
    let _window = Cover::over(screen);
    let places = [(width / 4, height / 2), (width * 3 / 4, height / 2)];
    let [touched, drawn] = places.map(|place| said(from, place));
    let cases: [(&str, Option<u64>, bool); 8] = [
        ("gap 0", Some(0), false),
        ("gap 1", Some(1), false),
        ("gap 5", Some(5), false),
        ("gap 15", Some(15), false),
        ("gap 30", Some(30), false),
        ("gap 60", Some(60), false),
        ("disconnect: touch_cancel then pen_leave", None, false),
        ("disconnect again", None, false),
    ];
    for (name, gap, _) in cases {
        backend.aim(Some(from));
        pump(300);
        LOG.take();
        IDS.take();
        finger(backend, touched, TouchPhase::Down);
        pump(40);
        finger(backend, touched, TouchPhase::Move);
        pump(40);
        pen_down(backend, drawn);
        pump(40);
        finger(backend, touched, TouchPhase::Move);
        pen_down(backend, drawn);
        pump(40);
        LOG.take();
        backend.touch_cancel();
        match gap {
            Some(gap) => {
                if gap > 0 {
                    sleep(Duration::from_millis(gap));
                }
                backend.aim(Some(to));
            }
            None => backend.pen_leave(),
        }
        pump(1500);
        println!("PROBE {name}: after {:?}", LOG.take());
        for id in IDS.take() {
            let mut info = POINTER_INFO::default();
            // SAFETY: the pointer outlives the call.
            let read = unsafe { GetPointerInfo(id, &mut info) };
            println!(
                "PROBE {name}: id {id} afterwards {:?} flags {:#x}",
                read.map_err(|error| error.code()),
                info.pointerFlags.0
            );
        }
        // SAFETY: takes a plain value. The left button, as the system has it.
        let held = unsafe { GetAsyncKeyState(1) };
        println!("PROBE {name}: left button {held:#x}");
    }
}
