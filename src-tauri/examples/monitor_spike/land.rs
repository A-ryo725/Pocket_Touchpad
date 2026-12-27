//! `land`: where do injected pens and fingers land? A window of our own covers
//! each screen and says what it was sent, so that neither the cursor nor
//! another program's window has a part in the answer.

use std::cell::RefCell;
use std::thread::sleep;
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    GetPointerInfo, InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_INFO, POINTER_PEN_INFO, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW, GetCursorPos,
    GetSystemMetrics, GetWindowTextW, GetWindowThreadProcessId, PeekMessageW, RegisterClassW,
    SetCursorPos, TranslateMessage, WindowFromPoint, MSG, PEN_MASK_PRESSURE, PM_REMOVE, PT_PEN,
    PT_TOUCH, SM_CXSCREEN, SM_CYSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WM_POINTERDOWN,
    WM_POINTERUPDATE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::logic::{relative, touch_points};
use crate::report::{step, Failure, Outcome};
use crate::screens;

thread_local! {
    static SEEN: RefCell<Vec<(u32, i32, i32)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_POINTERDOWN || message == WM_POINTERUPDATE {
        let mut info = POINTER_INFO::default();
        // SAFETY: the pointer outlives the call.
        if unsafe { GetPointerInfo((w.0 & 0xFFFF) as u32, &mut info) }.is_ok() {
            let at = info.ptPixelLocation;
            SEEN.with_borrow_mut(|seen| seen.push((message, at.x, at.y)));
        }
    }
    // SAFETY: passed on as received.
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn pump(milliseconds: u32) {
    for _ in 0..milliseconds / 10 {
        let mut message = MSG::default();
        // SAFETY: the message outlives the calls.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        sleep(Duration::from_millis(10));
    }
}

/// What is at a point of the desktop before our windows cover it.
fn under(at: (i32, i32)) -> String {
    // SAFETY: takes plain values and buffers that outlive the calls.
    unsafe {
        let window = WindowFromPoint(POINT { x: at.0, y: at.1 });
        let (mut class, mut title) = ([0u16; 128], [0u16; 128]);
        let class_length = GetClassNameW(window, &mut class).max(0) as usize;
        let title_length = GetWindowTextW(window, &mut title).max(0) as usize;
        let mut process = 0;
        GetWindowThreadProcessId(window, Some(&mut process));
        format!(
            "class={} title={} pid={process}",
            String::from_utf16_lossy(&class[..class_length]),
            String::from_utf16_lossy(&title[..title_length]),
        )
    }
}

struct Device(HSYNTHETICPOINTERDEVICE);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `land` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

impl Device {
    fn inject(&self, pen: bool, (x, y): (i32, i32), flags: POINTER_FLAGS) -> Outcome {
        let pointer = POINTER_INFO {
            pointerType: if pen { PT_PEN } else { PT_TOUCH },
            pointerFlags: flags,
            ptPixelLocation: POINT { x, y },
            ..Default::default()
        };
        let info = if pen {
            POINTER_TYPE_INFO {
                r#type: PT_PEN,
                Anonymous: POINTER_TYPE_INFO_0 {
                    penInfo: POINTER_PEN_INFO {
                        pointerInfo: pointer,
                        penMask: PEN_MASK_PRESSURE,
                        pressure: if (flags & POINTER_FLAG_INCONTACT).0 != 0 {
                            512
                        } else {
                            0
                        },
                        ..Default::default()
                    },
                },
            }
        } else {
            POINTER_TYPE_INFO {
                r#type: PT_TOUCH,
                Anonymous: POINTER_TYPE_INFO_0 {
                    touchInfo: POINTER_TOUCH_INFO {
                        pointerInfo: pointer,
                        ..Default::default()
                    },
                },
            }
        };
        // SAFETY: the device is alive, and the union holds what `type` says.
        let sent = unsafe { InjectSyntheticPointerInput(self.0, &[info]) };
        step("注入", sent)
    }
}

/// Parks the cursor, touches `sent`, and says what came of it.
fn tap(device: &Device, pen: bool, sent: (i32, i32)) -> Outcome<String> {
    let there = POINTER_FLAG_INRANGE;
    let touching = there | POINTER_FLAG_INCONTACT;
    // SAFETY: takes plain values.
    if let Err(error) = unsafe { SetCursorPos(317, 433) } {
        println!("カーソルを置けませんでした {error}");
    }
    pump(100);
    SEEN.with_borrow_mut(Vec::clear);
    device.inject(pen, sent, touching | POINTER_FLAG_DOWN)?;
    pump(60);
    device.inject(pen, sent, touching | POINTER_FLAG_UPDATE)?;
    pump(60);
    let mut cursor = POINT::default();
    // SAFETY: the pointer outlives the call.
    let read = unsafe { GetCursorPos(&mut cursor) };
    device.inject(pen, sent, POINTER_FLAG_UP)?;
    pump(60);
    if pen {
        device.inject(pen, sent, POINTER_FLAG_UPDATE)?;
    }
    pump(250);
    let window = SEEN.with_borrow(|seen| seen.first().map(|&(_, x, y)| (x, y)));
    let window = window.map_or("どの窓も受けていない".into(), |at| {
        format!("{at:?}")
    });
    let cursor = read.map_or("読めない".into(), |()| {
        format!("({}, {})", cursor.x, cursor.y)
    });
    Ok(format!("窓が受けた位置 {window} / カーソル {cursor}"))
}

pub fn land() -> Outcome {
    let Some(screen) = screens::attached()? else {
        return Err(Failure::refused(
            "仮想モニターがつながっていません。先に attach してください。",
        ));
    };
    let at = screen.setting.at;
    // SAFETY: only reads values.
    let (origin, main) = unsafe {
        (
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
            ),
            (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)),
        )
    };
    println!("デスクトップ全体の左上: ({}, {})", origin.0, origin.1);
    let virtual_points = touch_points(at.width, at.height)
        .map(|(name, (x, y))| ("仮想", name, (at.x + x, at.y + y)));
    let main_points =
        touch_points(main.0 as u32, main.1 as u32).map(|(name, at)| ("メイン", name, at));
    let points: Vec<_> = main_points.into_iter().chain(virtual_points).collect();
    for &(on, name, aimed) in &points {
        println!(
            "UNDER {on} {name} ({}, {}): {}",
            aimed.0,
            aimed.1,
            under(aimed)
        );
    }
    let class = w!("PocketPadLand");
    let described = WNDCLASSW {
        lpfnWndProc: Some(receive),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the name is static and the procedure lives as long as the program.
    unsafe { RegisterClassW(&described) };
    let mut windows = Vec::new();
    for (x, y, width, height) in [
        (0, 0, main.0, main.1),
        (at.x, at.y, at.width as i32, at.height as i32),
    ] {
        // SAFETY: the class is registered, and the names are static.
        let made = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class,
                w!("land"),
                WS_POPUP | WS_VISIBLE,
                x,
                y,
                width,
                height,
                None,
                None,
                None,
                None,
            )
        };
        windows.push(step("窓を作る", made)?);
    }
    pump(500);
    for pen in [true, false] {
        let kind = if pen { "PEN" } else { "TOUCH" };
        // SAFETY: takes plain values.
        let made = unsafe {
            CreateSyntheticPointerDevice(
                if pen { PT_PEN } else { PT_TOUCH },
                1,
                POINTER_FEEDBACK_NONE,
            )
        };
        let device = Device(step("装置を作る", made)?);
        for &(on, name, aimed) in &points {
            for (how, sent) in [("左上を引く", relative(aimed, origin)), ("そのまま", aimed)]
            {
                let came = tap(&device, pen, sent)?;
                println!(
                    "LAND {kind} {on} {name} [{how}]: ねらう ({}, {}) / 送る ({}, {}) / {came}",
                    aimed.0, aimed.1, sent.0, sent.1
                );
            }
        }
    }
    for window in windows {
        // SAFETY: made above and destroyed only here.
        let _ = unsafe { DestroyWindow(window) };
    }
    Ok(())
}
