//! For CI: do injected pens and fingers arrive where they are aimed? A window of
//! our own covers the screen and keeps what it is told, so that neither the
//! cursor nor another program's window has a part in the answer.

use std::cell::RefCell;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_FLAG_CANCELED, POINTER_INFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    MSG, PM_REMOVE, POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_POINTERDOWN, WM_POINTERUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::config::{Mode, Settings};
use crate::display::Area;
use crate::input::{
    main_aim, Aim, Contact, InputBackend, InputEngine, PenPhase, PenSample, TouchPhase,
    TouchSample, WindowsBackend,
};
use crate::protocol::ClientEvent;

/// What the window was told.
#[derive(Clone, Copy, Debug)]
enum Heard {
    /// A pointer went down or came up, at a place on the desktop.
    Pointer {
        down: bool,
        kind: POINTER_INPUT_TYPE,
        /// Windows' own number for the contact.
        id: u32,
        at: (i32, i32),
        cancelled: bool,
    },
    /// What Windows makes of pointers for programs that only know a mouse.
    Mouse { down: bool },
}

thread_local! {
    static HEARD: RefCell<Vec<Heard>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let heard = match message {
        WM_POINTERDOWN | WM_POINTERUP => {
            let id = (w.0 & 0xFFFF) as u32;
            let mut info = POINTER_INFO::default();
            // SAFETY: the pointer outlives the call.
            let read = unsafe { GetPointerInfo(id, &mut info) };
            read.is_ok().then(|| Heard::Pointer {
                down: message == WM_POINTERDOWN,
                kind: info.pointerType,
                id,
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

fn clicked(heard: &[Heard]) -> bool {
    heard
        .iter()
        .any(|told| matches!(told, Heard::Mouse { down: false }))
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
                        ..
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
            // And the click of it, which `held_through` must not find.
            assert!(clicked(&heard), "no click: {heard:?}");
        }
    }
}

/// Where on a screen of this size each kind is held.
fn place(screen: Area, kind: POINTER_INPUT_TYPE) -> (i32, i32) {
    let (width, height) = (screen.width as i32, screen.height as i32);
    match kind {
        PT_TOUCH => (width / 4, height / 2),
        _ => (width * 3 / 4, height / 2),
    }
}

/// Puts down what `kinds` names on the screen of `aim`, and leaves it there.
/// Gives what the window heard of that.
fn hold(backend: &mut dyn InputBackend, aim: Aim, kinds: &[POINTER_INPUT_TYPE]) -> Vec<Heard> {
    // Said twice: Windows tells of a first finger once a second frame has come,
    // and ends what it has not heard of for a while.
    for phase in [TouchPhase::Down, TouchPhase::Move] {
        for &kind in kinds {
            let to = said(aim, place(aim.screen, kind));
            if kind == PT_TOUCH {
                finger(backend, to, phase);
            } else {
                pen_down(backend, to);
            }
        }
        pump(40);
    }
    HEARD.take()
}

/// How each contact of `kind` went down or came up: its number, where, and
/// whether cancelled.
fn of(heard: &[Heard], wanted: bool, kind: POINTER_INPUT_TYPE) -> Vec<(u32, (i32, i32), bool)> {
    let found = heard.iter().filter_map(|&told| match told {
        Heard::Pointer {
            down,
            kind: of,
            id,
            at,
            cancelled,
        } if of == kind && down == wanted => Some((id, at, cancelled)),
        _ => None,
    });
    found.collect()
}

/// Holds what `kinds` names down on the screen of `from`, changes to `to` as the
/// engine does, and sees each end as cancelled where it was, with no click.
pub fn held_through(
    backend: &mut dyn InputBackend,
    from: Aim,
    to: Aim,
    kinds: &[POINTER_INPUT_TYPE],
) {
    let screen = from.screen;
    let _window = Cover::over(screen);
    backend.aim(Some(from));
    let before = hold(backend, from, kinds);
    println!("held before the change: {before:?}");

    backend.touch_cancel();
    backend.aim(Some(to));
    // Long enough for Windows to end by itself whatever was left behind.
    pump(1500);
    let after = HEARD.take();
    println!("after the change: {after:?}");

    for &kind in kinds {
        let (x, y) = place(screen, kind);
        let held = (screen.x + x, screen.y + y);
        assert_eq!(of(&before, true, kind).len(), 1, "{kind:?} went down");
        assert_eq!(of(&before, false, kind).len(), 0, "{kind:?} stayed down");
        let ups = of(&after, false, kind);
        assert!(
            matches!(ups[..], [(_, at, true)] if near(at, held)),
            "{kind:?} held at {held:?} ended {ups:?}"
        );
    }
    assert!(!clicked(&after), "a mouse button came up: {after:?}");
}

/// Whether Windows still knows a contact by this number.
fn known(id: u32) -> Option<u32> {
    let mut info = POINTER_INFO::default();
    // SAFETY: the pointer outlives the call.
    let read = unsafe { GetPointerInfo(id, &mut info) };
    read.is_ok().then_some(info.pointerFlags.0)
}

/// What is wrong with how a held pen and finger ended. With `pen_lifts` the pen
/// is let go as usual, which is a lift and so a click.
fn ended_badly(before: &[Heard], after: &[Heard], screen: Area, pen_lifts: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    for kind in [PT_TOUCH, PT_PEN] {
        let (x, y) = place(screen, kind);
        let held = (screen.x + x, screen.y + y);
        let downs = of(before, true, kind);
        let [(id, _, _)] = downs[..] else {
            wrong.push(format!("{kind:?} went down {downs:?}"));
            continue;
        };
        let cancelled = !(pen_lifts && kind == PT_PEN);
        let ups = of(after, false, kind);
        if !matches!(ups[..], [(of, at, how)] if of == id && how == cancelled && near(at, held)) {
            wrong.push(format!("{kind:?} {id} held at {held:?} ended {ups:?}"));
        }
        if let Some(flags) = known(id) {
            wrong.push(format!("{kind:?} {id} is still known, flags {flags:#x}"));
        }
    }
    if !pen_lifts && clicked(after) {
        wrong.push("a mouse button came up".into());
    }
    wrong
}

/// A pen and a finger are held at once, and lose their devices one right after
/// the other, however that comes about. Each has to end.
#[test]
#[ignore = "puts a window over the screen and injects input: CI only"]
fn held_pointers_end_when_their_devices_go() {
    assert!(
        std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
        "this injects input into the PC it runs on, so it is for CI only"
    );
    // As the app is, so that places are in pixels.
    // SAFETY: a plain value.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let aim = main_aim().expect("a main screen");
    let screen = aim.screen;
    let kinds = [PT_TOUCH, PT_PEN];
    let _window = Cover::over(screen);
    let mut wrong = Vec::new();
    let mut check = |what: &str, before: &[Heard], after: &[Heard], pen_lifts: bool| {
        println!("{what}\n  held: {before:?}\n  then: {after:?}");
        let found = ended_badly(before, after, screen, pen_lifts);
        println!("  wrong: {found:?}");
        wrong.extend(found.into_iter().map(|why| format!("{what}: {why}")));
    };

    // As when a connection goes.
    {
        let settings = Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        };
        let backend = Box::<WindowsBackend>::default();
        let mut engine = InputEngine::new(backend, &settings);
        engine.aim(Some(aim));
        let session = engine.begin_session();
        for phase in [TouchPhase::Down, TouchPhase::Move] {
            let (x, y) = said(aim, place(screen, PT_TOUCH));
            let touch = ClientEvent::Touch(TouchSample { id: 0, phase, x, y });
            engine.handle(session, &touch, Instant::now());
            let (x, y) = said(aim, place(screen, PT_PEN));
            let pen = ClientEvent::Pen(PenSample {
                phase: PenPhase::Contact,
                pressure: 512,
                x,
                y,
            });
            engine.handle(session, &pen, Instant::now());
            pump(40);
        }
        let before = HEARD.take();
        assert!(engine.release_all());
        pump(1500);
        let after = HEARD.take();
        // Its pen has only left, and its device may keep it known.
        drop(engine);
        pump(1500);
        check("release_all", &before, &after, true);
    }

    // As when both devices are destroyed, whichever goes first.
    for (what, pen_first) in [
        ("the pen's device first", true),
        ("the finger's first", false),
    ] {
        let mut backend = WindowsBackend::default();
        backend.aim(Some(aim));
        let before = hold(&mut backend, aim, &kinds);
        if pen_first {
            backend.drop_pen();
            backend.drop_touch();
        } else {
            backend.drop_touch();
            backend.drop_pen();
        }
        pump(1500);
        check(what, &before, &HEARD.take(), false);
    }

    // As when Windows refuses a frame of the fingers and the pen goes at once.
    // It takes some frames that look wrong, such as a move of a finger never
    // put down, so these are tried until it refuses one.
    {
        let (x, y) = said(aim, place(screen, PT_TOUCH));
        let contact = |id, phase| Contact { id, x, y, phase };
        let held = contact(0, TouchPhase::Move);
        let new = contact(5, TouchPhase::Down);
        let frames: [(&str, &[Contact]); 4] = [
            ("the finger twice in one frame", &[held, held]),
            (
                "a down of the finger already down",
                &[contact(0, TouchPhase::Down)],
            ),
            (
                "an up of a finger never put down",
                &[contact(5, TouchPhase::Up)],
            ),
            ("a new finger twice in one frame", &[held, new, new]),
        ];
        let refused = frames.iter().any(|&(name, frame)| {
            let mut backend = WindowsBackend::default();
            backend.aim(Some(aim));
            let before = hold(&mut backend, aim, &kinds);
            let result = backend.touch(frame);
            backend.drop_pen();
            println!("the frame: {result:?}, {name}");
            if result.is_err() {
                pump(1500);
                check(
                    "a refused frame, then the pen",
                    &before,
                    &HEARD.take(),
                    false,
                );
            } else {
                // Nothing is to be left held for the next.
                backend.drop_touch();
                pump(1500);
                HEARD.take();
            }
            result.is_err()
        });
        if !refused {
            let names = frames.map(|(name, _)| name).join(", ");
            wrong.push(format!("Windows refused none of these frames: {names}"));
        }
    }

    assert!(wrong.is_empty(), "{wrong:#?}");
}
