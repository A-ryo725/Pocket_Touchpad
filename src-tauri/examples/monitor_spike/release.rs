//! `release` and `real`: is anything left pressed? A window of our own covers
//! the main screen and prints every pointer message it is sent. Needs no
//! driver. `release` injects with devices of its own, `real` through
//! PocketPad's own backend.

use std::cell::RefCell;
use std::thread::sleep;
use std::time::{Duration, Instant};

use pocketpad_lib::input::{platform_backend, Contact, PenPhase, PenSample, TouchPhase};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::Pointer::{
    GetPointerInfo, InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_CANCELED,
    POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP,
    POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_PEN_INFO, POINTER_TOUCH_INFO,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetSystemMetrics, PeekMessageW,
    RegisterClassW, TranslateMessage, MSG, PEN_MASK_PRESSURE, PM_REMOVE, PT_PEN, PT_TOUCH,
    SM_CXSCREEN, SM_CYSCREEN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};

use crate::report::{step, Outcome};

thread_local! {
    static SEEN: RefCell<Vec<(Instant, String)>> = const { RefCell::new(Vec::new()) };
}

fn flag_names(flags: u32) -> String {
    let named = [
        (0x1, "NEW"),
        (0x2, "INRANGE"),
        (0x4, "INCONTACT"),
        (0x10, "BUTTON1"),
        (0x2000, "PRIMARY"),
        (0x4000, "CONFIDENCE"),
        (0x8000, "CANCELED"),
        (0x10000, "DOWN"),
        (0x20000, "UPDATE"),
        (0x40000, "UP"),
        (0x200000, "CAPTURECHANGED"),
    ];
    let names: Vec<_> = named
        .iter()
        .filter(|&&(bit, _)| flags & bit != 0)
        .map(|&(_, name)| name)
        .collect();
    names.join("|")
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let name = match message {
        0x201 => Some("mouse LBUTTONDOWN"),
        0x202 => Some("mouse LBUTTONUP"),
        0x204 => Some("mouse RBUTTONDOWN"),
        0x205 => Some("mouse RBUTTONUP"),
        0x215 => Some("mouse CAPTURECHANGED"),
        0x245 => Some("UPDATE"),
        0x246 => Some("DOWN"),
        0x247 => Some("UP"),
        0x249 => Some("ENTER"),
        0x24A => Some("LEAVE"),
        0x24C => Some("CAPTURECHANGED"),
        _ => None,
    };
    if let Some(name) = name {
        let text = if (0x245..=0x24C).contains(&message) {
            let id = (w.0 & 0xFFFF) as u32;
            let mut info = POINTER_INFO::default();
            // SAFETY: the pointer outlives the call.
            match unsafe { GetPointerInfo(id, &mut info) } {
                Ok(()) => format!(
                    "{name} {}#{id} {}",
                    match info.pointerType.0 {
                        2 => "touch",
                        3 => "pen",
                        _ => "other",
                    },
                    flag_names(info.pointerFlags.0)
                ),
                Err(_) => format!("{name} #{id} (no info)"),
            }
        } else {
            name.to_string()
        };
        SEEN.with_borrow_mut(|seen| seen.push((Instant::now(), text)));
    }
    // SAFETY: passed on as received.
    unsafe { DefWindowProcW(window, message, w, l) }
}

fn pump(milliseconds: u64) {
    let until = Instant::now() + Duration::from_millis(milliseconds);
    loop {
        let mut message = MSG::default();
        // SAFETY: the message outlives the calls.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if Instant::now() >= until {
            break;
        }
        sleep(Duration::from_millis(5));
    }
}

/// Prints what the window was sent since the last time, repeats counted.
fn show(label: &str, since: Instant) {
    let mut lines: Vec<(u128, String, u32)> = Vec::new();
    for (at, text) in SEEN.take() {
        match lines.last_mut() {
            Some((_, last, count)) if *last == text => *count += 1,
            _ => lines.push((at.saturating_duration_since(since).as_millis(), text, 1)),
        }
    }
    if lines.is_empty() {
        println!("  SAW {label}: nothing");
    }
    for (at, text, count) in lines {
        println!("  SAW {label}: +{at}ms {text} x{count}");
    }
}

fn state(label: &str) {
    // SAFETY: takes plain values.
    let (left, right) = unsafe { (GetAsyncKeyState(1) < 0, GetAsyncKeyState(2) < 0) };
    println!("  STATE {label}: left button down {left}, right button down {right}");
}

fn main_size() -> (i32, i32) {
    // SAFETY: only reads values.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

fn cover() -> Outcome {
    let class = w!("PocketPadRelease");
    let described = WNDCLASSW {
        lpfnWndProc: Some(receive),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the name is static and the procedure lives as long as the program.
    unsafe { RegisterClassW(&described) };
    let (width, height) = main_size();
    // SAFETY: the class is registered, and the names are static.
    let made = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            w!("release"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            width,
            height,
            None,
            None,
            None,
            None,
        )
    };
    step("make the window", made)?;
    pump(500);
    SEEN.take();
    Ok(())
}

struct Device(HSYNTHETICPOINTERDEVICE, bool);

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `Device::new` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

impl Device {
    fn new(pen: bool) -> Outcome<Self> {
        // SAFETY: takes plain values.
        let made = unsafe {
            CreateSyntheticPointerDevice(
                if pen { PT_PEN } else { PT_TOUCH },
                if pen { 1 } else { 10 },
                POINTER_FEEDBACK_DEFAULT,
            )
        };
        Ok(Self(step("make the device", made)?, pen))
    }

    fn info(&self, id: u32, (x, y): (i32, i32), flags: POINTER_FLAGS) -> POINTER_TYPE_INFO {
        let pointer = POINTER_INFO {
            pointerType: if self.1 { PT_PEN } else { PT_TOUCH },
            pointerId: id,
            pointerFlags: flags,
            ptPixelLocation: POINT { x, y },
            ..Default::default()
        };
        if self.1 {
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
        }
    }

    fn inject(&self, what: &str, frame: &[POINTER_TYPE_INFO]) -> bool {
        // SAFETY: the device is alive, and each union holds what `type` says.
        match unsafe { InjectSyntheticPointerInput(self.0, frame) } {
            Ok(()) => true,
            Err(error) => {
                println!("  REFUSED {what}: {error}");
                false
            }
        }
    }
}

const THERE: POINTER_FLAGS = POINTER_FLAG_INRANGE;
const DOWN: POINTER_FLAGS =
    POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_DOWN.0);
const DRAW: POINTER_FLAGS =
    POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_UPDATE.0);
const HOVER: POINTER_FLAGS = POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UPDATE.0);
const PEN_UP: POINTER_FLAGS = POINTER_FLAGS(THERE.0 | POINTER_FLAG_UP.0);
const AWAY: POINTER_FLAGS = POINTER_FLAG_UPDATE;

/// A tap with a new device: its DOWN says PRIMARY only if Windows holds no
/// other contact to be down.
fn tap_after(label: &str) -> Outcome {
    let device = Device::new(false)?;
    let since = Instant::now();
    device.inject("tap down", &[device.info(0, (700, 500), DOWN)]);
    pump(40);
    device.inject("tap up", &[device.info(0, (700, 500), POINTER_FLAG_UP)]);
    pump(200);
    show(&format!("{label}, a tap afterwards"), since);
    Ok(())
}

/// (a): what is sent when a device goes while something is down.
fn destroyed() -> Outcome {
    let cases: [(&str, bool, u32, POINTER_FLAGS, bool); 6] = [
        ("touch, one finger, destroyed", false, 1, DOWN, true),
        ("touch, two fingers, destroyed", false, 2, DOWN, true),
        ("pen in contact, destroyed", true, 1, DOWN, true),
        ("pen hovering, destroyed", true, 1, HOVER, true),
        (
            "control: touch, one finger, left alone",
            false,
            1,
            DOWN,
            false,
        ),
        ("control: pen in contact, left alone", true, 1, DOWN, false),
    ];
    for (name, pen, count, first, destroy) in cases {
        println!("CASE a: {name}");
        let device = Device::new(pen)?;
        let since = Instant::now();
        let mut frame = Vec::new();
        for id in 0..count {
            let at = (200 + 100 * id as i32, 300);
            frame.push(device.info(id, at, first));
            device.inject("down", &frame);
            let last = frame.len() - 1;
            frame[last] = device.info(id, at, if first == DOWN { DRAW } else { HOVER });
            pump(20);
        }
        device.inject("update", &frame);
        pump(40);
        show("before", since);
        state("before");
        let gone = Instant::now();
        let kept = if destroy {
            drop(device);
            None
        } else {
            Some(device)
        };
        pump(2500);
        show("after", gone);
        state("after");
        drop(kept);
        pump(500);
        if !destroy {
            show("after destroying it at last", gone);
        }
        tap_after(name)?;
    }
    Ok(())
}

/// One thing the pen or the finger does.
#[derive(Clone, Copy)]
enum Act {
    Pen(POINTER_FLAGS, i32),
    Finger(POINTER_FLAGS, i32),
}

/// (b): both at once, what rests being said again after each step, as
/// PocketPad's 40 ms refresh does.
fn together() -> Outcome {
    use Act::{Finger, Pen};
    let cases: [(&str, &[Act]); 4] = [
        (
            "pen hovering, then a finger",
            &[
                Pen(HOVER, 200),
                Pen(HOVER, 210),
                Finger(DOWN, 600),
                Finger(DRAW, 620),
                Pen(HOVER, 220),
                Finger(DRAW, 640),
                Finger(POINTER_FLAG_UP, 640),
                Pen(AWAY, 220),
            ],
        ),
        (
            "pen in contact, then a finger",
            &[
                Pen(DOWN, 200),
                Pen(DRAW, 210),
                Finger(DOWN, 600),
                Finger(DRAW, 620),
                Pen(DRAW, 220),
                Finger(DRAW, 640),
                Finger(POINTER_FLAG_UP, 640),
                Pen(DRAW, 230),
                Pen(PEN_UP, 230),
                Pen(AWAY, 230),
            ],
        ),
        (
            "a finger, then a pen hovering and drawing",
            &[
                Finger(DOWN, 600),
                Finger(DRAW, 610),
                Pen(HOVER, 200),
                Finger(DRAW, 620),
                Pen(DOWN, 210),
                Finger(DRAW, 630),
                Pen(DRAW, 220),
                Finger(DRAW, 640),
                Finger(POINTER_FLAG_UP, 640),
                Pen(PEN_UP, 220),
                Pen(AWAY, 220),
            ],
        ),
        (
            "a finger, then a pen straight into contact, lifted first",
            &[
                Finger(DOWN, 600),
                Pen(DOWN, 200),
                Finger(DRAW, 620),
                Pen(DRAW, 220),
                Pen(PEN_UP, 220),
                Pen(AWAY, 220),
                Finger(DRAW, 640),
                Finger(POINTER_FLAG_UP, 640),
            ],
        ),
    ];
    for (name, acts) in cases {
        println!("CASE b: {name}");
        let pen = Device::new(true)?;
        let finger = Device::new(false)?;
        let since = Instant::now();
        // What to say again for each while it rests.
        let (mut pen_rests, mut finger_rests) = (None, None);
        for (number, &act) in acts.iter().enumerate() {
            let what = format!("step {number}");
            match act {
                Pen(flags, x) => {
                    println!(" STEP {number}: pen {} at {x}", flag_names(flags.0));
                    pen.inject(&what, &[pen.info(0, (x, 300), flags)]);
                    pen_rests = match flags {
                        DOWN | DRAW => Some((DRAW, x)),
                        HOVER | PEN_UP => Some((HOVER, x)),
                        _ => None,
                    };
                    if let Some((flags, x)) = finger_rests {
                        finger.inject("finger refresh", &[finger.info(0, (x, 400), flags)]);
                    }
                }
                Finger(flags, x) => {
                    println!(" STEP {number}: finger {} at {x}", flag_names(flags.0));
                    finger.inject(&what, &[finger.info(0, (x, 400), flags)]);
                    finger_rests = matches!(flags, DOWN | DRAW).then_some((DRAW, x));
                    if let Some((flags, x)) = pen_rests {
                        pen.inject("pen refresh", &[pen.info(0, (x, 300), flags)]);
                    }
                }
            }
            pump(30);
            show(&what, since);
        }
        state("at the end");
        drop((pen, finger));
        pump(500);
        show("after destroying both", since);
        tap_after(name)?;
    }
    Ok(())
}

pub fn release() -> Outcome {
    cover()?;
    destroyed()?;
    together()
}

pub(crate) fn contact(id: u8, x: i32, phase: TouchPhase) -> Contact {
    let (width, height) = main_size();
    Contact {
        id,
        x: (x * 65535 / (width - 1)) as u16,
        y: (400 * 65535 / (height - 1)) as u16,
        phase,
    }
}

/// (c): PocketPad's own backend.
pub fn real() -> Outcome {
    use TouchPhase::{Cancel, Down, Move, Up};
    cover()?;
    cancels()?;
    refusals()?;
    /// `None` is `touch_cancel`.
    type Calls = Vec<Option<Vec<Contact>>>;
    let down = || Some(vec![contact(0, 300, Down)]);
    let both = || Some(vec![contact(0, 300, Move), contact(1, 500, Down)]);
    let rest = || Some(vec![contact(0, 300, Move)]);
    let cases: [(&str, Calls); 13] = [
        ("touch_cancel with one resting", vec![down(), rest(), None]),
        (
            "a resting finger cancelled by its frame",
            vec![down(), rest(), Some(vec![contact(0, 300, Cancel)])],
        ),
        ("refused?: no contacts", vec![down(), rest(), Some(vec![])]),
        (
            "refused?: contact 255",
            vec![down(), both(), Some(vec![contact(255, 500, Down)])],
        ),
        (
            "refused?: an up of a finger never down",
            vec![down(), both(), Some(vec![contact(5, 500, Up)])],
        ),
        (
            "refused?: a down of a finger already down",
            vec![down(), rest(), down()],
        ),
        (
            "down, move, up",
            vec![
                down(),
                Some(vec![contact(0, 340, Move)]),
                Some(vec![contact(0, 340, Up)]),
            ],
        ),
        (
            "two fingers, one lifted, the other cancelled by its frame",
            vec![
                down(),
                both(),
                Some(vec![contact(0, 320, Up), contact(1, 500, Move)]),
                Some(vec![contact(1, 520, Cancel)]),
            ],
        ),
        ("touch_cancel with two down", vec![down(), both(), None]),
        (
            "refused: the same finger twice",
            vec![
                down(),
                Some(vec![contact(0, 300, Move), contact(0, 500, Down)]),
            ],
        ),
        (
            "refused: a move of a finger never down",
            vec![
                down(),
                Some(vec![contact(0, 300, Move), contact(5, 500, Move)]),
            ],
        ),
        (
            "a frame without the finger that is down",
            vec![down(), Some(vec![contact(1, 500, Down)]), None],
        ),
        (
            "refused: two down, then an up of a finger never down",
            vec![
                down(),
                both(),
                Some(vec![
                    contact(0, 300, Move),
                    contact(1, 500, Move),
                    contact(7, 600, Up),
                ]),
            ],
        ),
    ];
    let mut backend = platform_backend();
    for (name, calls) in cases {
        println!("CASE c: {name}");
        let since = Instant::now();
        for (number, call) in calls.iter().enumerate() {
            match call {
                Some(contacts) => {
                    let told: Vec<_> = contacts
                        .iter()
                        .map(|c| format!("{}:{:?}", c.id, c.phase))
                        .collect();
                    let result = backend.touch(contacts);
                    println!(" CALL {number} touch [{}]: {result:?}", told.join(", "));
                }
                None => {
                    backend.touch_cancel();
                    println!(" CALL {number} touch_cancel");
                }
            }
            pump(40);
            show(&format!("call {number}"), since);
        }
        pump(1500);
        show("1.5 s later", since);
        state("at the end");
        backend.touch_cancel();
        pump(200);
        show("after a last touch_cancel", since);
        tap_after(name)?;
    }
    println!("CASE c: the pen, down, draw, leave");
    let since = Instant::now();
    let sample = |phase, x: u16| PenSample {
        phase,
        x,
        y: 20000,
        pressure: 500,
    };
    for x in [20000, 21000] {
        let result = backend.pen(sample(PenPhase::Contact, x));
        println!(" CALL pen contact: {result:?}");
        pump(40);
    }
    backend.pen_leave();
    pump(500);
    show("pen", since);
    state("at the end");
    tap_after("the pen")?;
    Ok(())
}

/// Which frame tells a window that a finger was cancelled rather than lifted,
/// and does the device take the next finger afterwards?
fn cancels() -> Outcome {
    const C: u32 = POINTER_FLAG_CANCELED.0;
    let variants: [(&str, Option<POINTER_FLAGS>); 6] = [
        ("control: UP", Some(POINTER_FLAG_UP)),
        ("UP|CANCELED", Some(POINTER_FLAGS(POINTER_FLAG_UP.0 | C))),
        (
            "UPDATE|CANCELED",
            Some(POINTER_FLAGS(POINTER_FLAG_UPDATE.0 | C)),
        ),
        (
            "INRANGE|INCONTACT|UPDATE|CANCELED",
            Some(POINTER_FLAGS(DRAW.0 | C)),
        ),
        ("INRANGE|UP|CANCELED", Some(POINTER_FLAGS(PEN_UP.0 | C))),
        ("left out of the frame", None),
    ];
    for (name, flags) in variants {
        // One finger, resting: a lift would be a click.
        println!("CASE d: one resting finger, {name}");
        let device = Device::new(false)?;
        let since = Instant::now();
        device.inject("down", &[device.info(0, (200, 300), DOWN)]);
        pump(30);
        device.inject("rest", &[device.info(0, (200, 300), DRAW)]);
        pump(60);
        show("before", since);
        match flags {
            Some(flags) => {
                device.inject("cancel", &[device.info(0, (200, 300), flags)]);
            }
            // Alone there is no frame left to send.
            None => {
                device.inject("an empty frame", &[]);
            }
        }
        pump(150);
        show("cancel", since);
        device.inject("next down", &[device.info(0, (600, 300), DOWN)]);
        pump(30);
        device.inject("next up", &[device.info(0, (600, 300), POINTER_FLAG_UP)]);
        pump(150);
        show("next finger on the same device", since);
        state("at the end");
        drop(device);
        pump(200);
        show("after destroying", since);

        // Two fingers, the second cancelled, the first goes on.
        println!("CASE d: two fingers, the second {name}");
        let device = Device::new(false)?;
        let since = Instant::now();
        let first = |x, flags| device.info(0, (x, 300), flags);
        let second = |flags| device.info(1, (500, 300), flags);
        device.inject("down 0", &[first(200, DOWN)]);
        pump(30);
        device.inject("down 1", &[first(200, DRAW), second(DOWN)]);
        pump(30);
        device.inject("rest", &[first(200, DRAW), second(DRAW)]);
        pump(60);
        show("before", since);
        match flags {
            Some(flags) => device.inject("cancel", &[first(220, DRAW), second(flags)]),
            None => device.inject("cancel", &[first(220, DRAW)]),
        };
        pump(100);
        show("cancel", since);
        device.inject("first goes on", &[first(260, DRAW)]);
        pump(60);
        device.inject("first up", &[first(260, POINTER_FLAG_UP)]);
        pump(100);
        show("first goes on", since);
        state("at the end");
        drop(device);
        pump(200);
        show("after destroying", since);
    }
    Ok(())
}

/// Which frames are refused, and whether the others can still be cancelled on
/// that device afterwards.
fn refusals() -> Outcome {
    for name in [
        "no contacts",
        "contact 255",
        "up of a finger never down",
        "cancel of a finger never down",
        "down of a finger already down",
        "eleven contacts",
    ] {
        println!("CASE e: two down, then {name}");
        let device = Device::new(false)?;
        let since = Instant::now();
        let at = |id: u32, flags| device.info(id, (200 + 40 * id as i32, 300), flags);
        device.inject("down 0", &[at(0, DOWN)]);
        pump(30);
        device.inject("down 1", &[at(0, DRAW), at(1, DOWN)]);
        pump(30);
        let frame = match name {
            "no contacts" => vec![],
            "contact 255" => vec![at(0, DRAW), at(1, DRAW), at(255, DOWN)],
            "up of a finger never down" => vec![at(5, POINTER_FLAG_UP)],
            "cancel of a finger never down" => {
                vec![at(
                    5,
                    POINTER_FLAGS(POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0),
                )]
            }
            "down of a finger already down" => vec![at(0, DOWN), at(1, DRAW)],
            _ => (0..11)
                .map(|id| at(id, if id < 2 { DRAW } else { DOWN }))
                .collect(),
        };
        let taken = device.inject("the frame", &frame);
        println!("  taken {taken}");
        pump(60);
        show("the frame", since);
        if !taken {
            let cancel = POINTER_FLAGS(POINTER_FLAG_UP.0 | POINTER_FLAG_CANCELED.0);
            let cancelled = device.inject("cancel after it", &[at(0, cancel), at(1, cancel)]);
            println!("  cancel after the refusal taken {cancelled}");
            pump(100);
            show("cancel after it", since);
        }
        drop(device);
        pump(200);
        show("after destroying", since);
        tap_after(name)?;
    }
    Ok(())
}
