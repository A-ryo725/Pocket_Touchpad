//! `touch`: five taps on the virtual screen, to see whether they land there.

use std::thread::sleep;
use std::time::Duration;

use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_INFO, POINTER_TOUCH_INFO,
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

/// `probe`: what Windows takes of the frames PocketPad would send it. Nothing
/// here fails the run; each answer is printed to be read.
pub fn probe() -> Outcome {
    const DOWN: POINTER_FLAGS =
        POINTER_FLAGS(POINTER_FLAG_DOWN.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0);
    const MOVE: POINTER_FLAGS =
        POINTER_FLAGS(POINTER_FLAG_UPDATE.0 | POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0);
    const UP: POINTER_FLAGS = POINTER_FLAG_UP;
    const CANCEL: POINTER_FLAGS = POINTER_FLAGS(POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0);

    fn contact(id: u32, x: i32, y: i32, flags: POINTER_FLAGS) -> POINTER_TYPE_INFO {
        let touch = POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerId: id,
                pointerFlags: flags,
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            ..Default::default()
        };
        POINTER_TYPE_INFO {
            r#type: PT_TOUCH,
            Anonymous: POINTER_TYPE_INFO_0 { touchInfo: touch },
        }
    }

    // Each case is a gesture of its own, on a device of its own.
    let case = |name: &str, frames: &[Vec<POINTER_TYPE_INFO>], pause: u64| -> Outcome {
        // SAFETY: takes plain values.
        let made = unsafe { CreateSyntheticPointerDevice(PT_TOUCH, 10, POINTER_FEEDBACK_DEFAULT) };
        let device = Device(step("タッチの装置を作る", made)?);
        for (number, frame) in frames.iter().enumerate() {
            // SAFETY: the device is alive, and each union holds what `type` says.
            if let Err(error) = unsafe { InjectSyntheticPointerInput(device.0, frame) } {
                println!("PROBE {name}: {}番目のフレームで失敗 {error}", number + 1);
                sleep(Duration::from_millis(500));
                return Ok(());
            }
            if pause > 0 {
                sleep(Duration::from_millis(pause));
            }
        }
        println!("PROBE {name}: {}フレームすべて成功", frames.len());
        sleep(Duration::from_millis(500));
        Ok(())
    };

    let down = vec![contact(0, 200, 200, DOWN)];
    let second = vec![contact(0, 200, 200, MOVE), contact(1, 400, 200, DOWN)];
    case(
        "同じ場所で離す（対照）",
        &[down.clone(), vec![contact(0, 200, 200, UP)]],
        20,
    )?;
    case(
        "別の場所で離す",
        &[down.clone(), vec![contact(0, 240, 260, UP)]],
        20,
    )?;
    case(
        "別の場所で取り消す",
        &[down.clone(), vec![contact(0, 240, 260, CANCEL)]],
        20,
    )?;
    case(
        "2本のうち0を別の場所で離し、1は動く",
        &[
            down.clone(),
            second.clone(),
            vec![contact(0, 240, 260, UP), contact(1, 410, 200, MOVE)],
            vec![contact(1, 420, 200, MOVE)],
            vec![contact(1, 420, 200, UP)],
        ],
        20,
    )?;
    case(
        "2本のうち1を取り消し、0は残る",
        &[
            down.clone(),
            second.clone(),
            vec![contact(0, 200, 200, MOVE), contact(1, 400, 200, CANCEL)],
            vec![contact(0, 210, 200, MOVE)],
            vec![contact(0, 210, 200, UP)],
        ],
        20,
    )?;
    let ten = |flags| -> Vec<_> {
        (0..10)
            .map(|id| contact(id, 100 + 60 * id as i32, 300, flags))
            .collect()
    };
    // Fingers come down one after another, so each frame adds one.
    let mut frames: Vec<Vec<_>> = (0..10usize)
        .map(|count| {
            let mut frame = ten(MOVE)[..=count].to_vec();
            frame[count] = contact(count as u32, 100 + 60 * count as i32, 300, DOWN);
            frame
        })
        .collect();
    frames.push(ten(MOVE));
    frames.push(ten(UP));
    case("10本", &frames, 20)?;
    let mut fast = vec![down.clone()];
    fast.extend((0..500).map(|i| vec![contact(0, 200 + i % 100, 200, MOVE)]));
    fast.push(vec![contact(0, 299, 200, UP)]);
    case("間を空けずに500回動かす", &fast, 0)?;
    let taps: Vec<_> = (0..50)
        .flat_map(|_| [down.clone(), vec![contact(0, 200, 200, UP)]])
        .collect();
    case("間を空けずに50回タップ", &taps, 0)?;
    case(
        "触れたまま1秒何も送らずに動かす",
        &[down.clone(), vec![contact(0, 210, 200, MOVE)]],
        1000,
    )?;
    Ok(())
}
