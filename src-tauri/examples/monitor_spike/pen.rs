//! `pen`: where does an injected pen land? Every point is sent twice, with the
//! desktop's top left corner taken off (as touch needs it) and without, and the
//! cursor, which follows a pen, says where each went.

use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_PEN_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, SetCursorPos, PEN_MASK_PRESSURE, PT_PEN, SM_CXSCREEN,
    SM_CYSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::logic::{relative, touch_points};
use crate::report::{step, Failure, Outcome};
use crate::screens;

struct Device(HSYNTHETICPOINTERDEVICE);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `pen` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

impl Device {
    fn inject(&self, (x, y): (i32, i32), flags: POINTER_FLAGS) -> windows::core::Result<()> {
        let pen = POINTER_PEN_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_PEN,
                pointerFlags: flags,
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            penMask: PEN_MASK_PRESSURE,
            pressure: if (flags & POINTER_FLAG_INCONTACT).0 != 0 {
                512
            } else {
                0
            },
            ..Default::default()
        };
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        // SAFETY: the device is alive, and the union holds what `type` says.
        unsafe { InjectSyntheticPointerInput(self.0, &[info]) }
    }
}

fn cursor() -> String {
    let mut at = POINT::default();
    // SAFETY: the pointer outlives the call.
    match unsafe { GetCursorPos(&mut at) } {
        Ok(()) => format!("({}, {})", at.x, at.y),
        Err(error) => format!("読めない {error}"),
    }
}

/// Puts the cursor where no point is aimed, so that a pen that does not move
/// it is told apart from one that lands there.
fn park() {
    // SAFETY: takes plain values.
    if let Err(error) = unsafe { SetCursorPos(317, 433) } {
        println!("カーソルを置けませんでした {error}");
    }
    sleep(Duration::from_millis(100));
}

/// Hovers, touches down, lifts and takes the pen away again, as PocketPad does.
fn tap(device: &Device, sent: (i32, i32)) -> Outcome<(String, String)> {
    let there = POINTER_FLAG_INRANGE;
    let touching = there | POINTER_FLAG_INCONTACT;
    park();
    step("浮かせる", device.inject(sent, there | POINTER_FLAG_UPDATE))?;
    sleep(Duration::from_millis(100));
    let hovering = cursor();
    step("触れる", device.inject(sent, touching | POINTER_FLAG_DOWN))?;
    sleep(Duration::from_millis(60));
    step(
        "押したまま",
        device.inject(sent, touching | POINTER_FLAG_UPDATE),
    )?;
    sleep(Duration::from_millis(60));
    let pressed = cursor();
    step("上げる", device.inject(sent, there | POINTER_FLAG_UP))?;
    sleep(Duration::from_millis(60));
    step("離れる", device.inject(sent, POINTER_FLAG_UPDATE))?;
    sleep(Duration::from_millis(600));
    Ok((hovering, pressed))
}

pub fn pen() -> Outcome {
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
    println!(
        "仮想モニター {}: 位置 ({}, {}) 大きさ {}x{}",
        screen.name, at.x, at.y, at.width, at.height
    );
    println!("メインの画面の大きさ {}x{}", main.0, main.1);
    println!("デスクトップ全体の左上: ({}, {})", origin.0, origin.1);
    // SAFETY: takes plain values.
    let made = unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE) };
    let device = Device(step("ペンの装置を作る", made)?);
    let virtual_points = touch_points(at.width, at.height)
        .map(|(name, (x, y))| ("仮想", name, (at.x + x, at.y + y)));
    let main_points =
        touch_points(main.0 as u32, main.1 as u32).map(|(name, at)| ("メイン", name, at));
    for (on, name, aimed) in main_points.into_iter().chain(virtual_points) {
        for (how, sent) in [("左上を引く", relative(aimed, origin)), ("そのまま", aimed)] {
            let (hovering, pressed) = tap(&device, sent)?;
            println!(
                "PEN {on} {name} [{how}]: ねらう ({}, {}) / 送る ({}, {}) / 浮かせた後 {hovering} / 触れた後 {pressed}",
                aimed.0, aimed.1, sent.0, sent.1
            );
        }
    }
    Ok(())
}
