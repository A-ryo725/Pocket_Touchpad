//! For CI: do injected pens and fingers arrive where they are aimed? A window of
//! our own covers the screen and keeps what it is told, so that neither the
//! cursor nor another program's window has a part in the answer.

use std::cell::RefCell;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_INFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW, RegisterClassW,
    MSG, PM_REMOVE, POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, WM_POINTERDOWN, WNDCLASSW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::input::{platform_backend, Aim, Contact, PenPhase, PenSample, TouchPhase};

/// What went down on the window: the kind of pointer and its place on the
/// desktop.
type Down = (POINTER_INPUT_TYPE, i32, i32);

thread_local! {
    static SEEN: RefCell<Vec<Down>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_POINTERDOWN {
        let mut info = POINTER_INFO::default();
        // SAFETY: the pointer outlives the call.
        if unsafe { GetPointerInfo((w.0 & 0xFFFF) as u32, &mut info) }.is_ok() {
            let at = info.ptPixelLocation;
            SEEN.with_borrow_mut(|seen| seen.push((info.pointerType, at.x, at.y)));
        }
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

/// Touches the screen of `aim`, then puts a pen on it, 100 px in from each
/// corner and in the middle, and sees each arrive within a pixel.
pub fn lands(aim: Aim) {
    let screen = aim.screen;
    let (width, height) = (screen.width as i32, screen.height as i32);
    let class = w!("PocketPadLanding");
    let described = WNDCLASSW {
        lpfnWndProc: Some(receive),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the name is static and the procedure lives as long as the program.
    // Registering it a second time fails, and the first stands.
    unsafe { RegisterClassW(&described) };
    // SAFETY: the class is registered, and the names are static.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("landing"),
            WS_POPUP | WS_VISIBLE,
            screen.x,
            screen.y,
            width,
            height,
            None,
            None,
            None,
            None,
        )
    }
    .expect("a window");
    pump(500);

    let mut backend = platform_backend();
    backend.aim(Some(aim));
    let places = [
        (100, 100),
        (width - 100, 100),
        (100, height - 100),
        (width - 100, height - 100),
        (width / 2, height / 2),
    ];
    // As the phone says it: 0 to 65535 from the first pixel to the last.
    let along = |at: i32, length: i32| {
        (f64::from(at) / f64::from(length - 1) * f64::from(u16::MAX)).round() as u16
    };
    for kind in [PT_TOUCH, PT_PEN] {
        for (x, y) in places {
            SEEN.with_borrow_mut(Vec::clear);
            let (to_x, to_y) = (along(x, width), along(y, height));
            if kind == PT_TOUCH {
                // Windows tells of a first finger once a second frame has come.
                for phase in [TouchPhase::Down, TouchPhase::Move, TouchPhase::Up] {
                    let contact = Contact {
                        id: 0,
                        x: to_x,
                        y: to_y,
                        phase,
                    };
                    backend.touch(&[contact]).expect("touch");
                    pump(40);
                }
            } else {
                for _ in 0..2 {
                    let sample = PenSample {
                        phase: PenPhase::Contact,
                        pressure: 512,
                        x: to_x,
                        y: to_y,
                    };
                    backend.pen(sample).expect("pen");
                    pump(40);
                }
                backend.pen_leave();
            }
            pump(200);
            let aimed = (screen.x + x, screen.y + y);
            let came = SEEN.with_borrow(|seen| seen.first().copied());
            println!("{kind:?} aimed at {aimed:?}, came {came:?}");
            let near = came.is_some_and(|(told, at_x, at_y)| {
                told == kind && (at_x - aimed.0).abs() <= 1 && (at_y - aimed.1).abs() <= 1
            });
            assert!(near, "{kind:?} aimed at {aimed:?}, came {came:?}");
        }
    }
    // SAFETY: made above and destroyed only here.
    let _ = unsafe { DestroyWindow(window) };
}
