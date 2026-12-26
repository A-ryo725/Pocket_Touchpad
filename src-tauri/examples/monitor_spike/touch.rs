//! `touch`: five taps on the virtual screen, to see whether they land there.

use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_INFO, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, PT_TOUCH, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::logic::{relative, touch_points};
use crate::report::{step, Failure, Outcome};
use crate::screens;

struct Device(HSYNTHETICPOINTERDEVICE);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `touch` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

impl Device {
    fn inject(&self, (x, y): (i32, i32), flags: POINTER_FLAGS) -> windows::core::Result<()> {
        let touch = POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerFlags: flags,
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            ..Default::default()
        };
        let info = POINTER_TYPE_INFO {
            r#type: PT_TOUCH,
            Anonymous: POINTER_TYPE_INFO_0 { touchInfo: touch },
        };
        // SAFETY: the device is alive, and the union holds what `type` says.
        unsafe { InjectSyntheticPointerInput(self.0, &[info]) }
    }
}

pub fn touch() -> Outcome {
    let Some(screen) = screens::attached()? else {
        return Err(Failure::refused(
            "仮想モニターがつながっていません。先に attach してください。",
        ));
    };
    let at = screen.setting.at;
    // SAFETY: only reads values.
    let origin = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    };
    println!(
        "仮想モニター {}: 位置 ({}, {}) 大きさ {}x{}",
        screen.name, at.x, at.y, at.width, at.height
    );
    println!("デスクトップ全体の左上: ({}, {})", origin.0, origin.1);
    // With Windows' own circles, so that the touches can be seen.
    // SAFETY: takes plain values.
    let made = unsafe { CreateSyntheticPointerDevice(PT_TOUCH, 10, POINTER_FEEDBACK_DEFAULT) };
    let device = Device(step("タッチの装置を作る", made)?);
    for (name, (x, y)) in touch_points(at.width, at.height) {
        let on_desktop = (at.x + x, at.y + y);
        let sent = relative(on_desktop, origin);
        println!(
            "{name}: 画面内 ({x}, {y}) / ねらう位置 ({}, {}) / 送る座標 ({}, {})",
            on_desktop.0, on_desktop.1, sent.0, sent.1
        );
        let down = POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        step(&format!("{name}に触れる"), device.inject(sent, down))?;
        sleep(Duration::from_millis(60));
        step(
            &format!("{name}から離す"),
            device.inject(sent, POINTER_FLAG_UP),
        )?;
        sleep(Duration::from_millis(100));
        // Windows takes the cursor to a tap, which shows where it landed.
        let mut cursor = POINT::default();
        // SAFETY: the pointer outlives the call.
        match unsafe { GetCursorPos(&mut cursor) } {
            Ok(()) => println!(
                "  参考: タッチのあとのカーソルの位置 ({}, {})",
                cursor.x, cursor.y
            ),
            Err(error) => println!("  参考: カーソルの位置を読めませんでした {error}"),
        }
        sleep(Duration::from_millis(840));
    }
    Ok(())
}
