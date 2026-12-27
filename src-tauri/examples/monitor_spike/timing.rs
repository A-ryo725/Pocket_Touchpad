//! `drag` and `latency`: what reaches a window, and when, with PocketPad's own
//! backend. The window has a thread of its own that blocks in GetMessageW, so
//! that nothing waits for a poll.

use std::collections::BTreeMap;
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use pocketpad_lib::input::{
    platform_backend, Contact, InputBackend, PenPhase, PenSample, TouchPhase,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::StationsAndDesktops::{
    CreateDesktopW, GetThreadDesktop, SwitchDesktop, DESKTOP_CONTROL_FLAGS,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, GetKeyState, ReleaseCapture, SendInput, SetCapture, INPUT,
    INPUT_0, INPUT_MOUSE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT,
    MOUSE_EVENT_FLAGS,
};
use windows::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_INFO};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetSystemMetrics,
    RegisterClassW, SendMessageW, SetCursorPos, SetForegroundWindow, TranslateMessage, CS_DBLCLKS,
    MSG, SM_CXSCREEN, SM_CYSCREEN, WM_APP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_VISIBLE,
};

use crate::release::contact;
use crate::report::{Failure, Outcome};

#[derive(Clone)]
pub(crate) struct Event {
    at: Instant,
    kind: &'static str,
    detail: String,
}

static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = Instant::now();
    if message == WM_APP {
        // SAFETY: plain values; this is the window's own thread.
        let (down, captured) = unsafe { (GetKeyState(1) < 0, GetCapture() == window) };
        return LRESULT(isize::from(down) | (isize::from(captured) << 1));
    }
    let kind = match message {
        0x7B => "CONTEXTMENU",
        0x119 => "GESTURE",
        0x200 if w.0 & 1 != 0 => "MOUSEMOVE+L",
        0x200 => "MOUSEMOVE",
        0x201 => "LBUTTONDOWN",
        0x202 => "LBUTTONUP",
        0x203 => "LBUTTONDBLCLK",
        0x204 => "RBUTTONDOWN",
        0x205 => "RBUTTONUP",
        0x215 => "mouse CAPTURECHANGED",
        0x245 => "UPDATE",
        0x246 => "DOWN",
        0x247 => "UP",
        0x24C => "pointer CAPTURECHANGED",
        _ => "",
    };
    if !kind.is_empty() {
        let mut detail = kind.to_string();
        if (0x245..=0x24C).contains(&message) {
            let id = (w.0 & 0xFFFF) as u32;
            let mut info = POINTER_INFO::default();
            // SAFETY: the pointer outlives the call.
            if unsafe { GetPointerInfo(id, &mut info) }.is_ok() {
                detail += if info.pointerType.0 == 3 {
                    " pen"
                } else {
                    " touch"
                };
                detail += &format!("#{id}");
                if info.pointerFlags.0 & 0x2000 != 0 {
                    detail += " PRIMARY";
                }
                if info.pointerFlags.0 & 0x8000 != 0 {
                    detail += " CANCELED";
                }
            }
        } else if message == 0x119 {
            detail = format!("GESTURE {}", w.0);
        }
        if let Ok(mut events) = EVENTS.lock() {
            events.push(Event { at, kind, detail });
        }
    }
    // A window that drags holds the mouse, as an application's would.
    // SAFETY: the window is this thread's own.
    unsafe {
        match message {
            0x201 | 0x203 => {
                SetCapture(window);
            }
            0x202 => {
                let _ = ReleaseCapture();
            }
            _ => {}
        }
        DefWindowProcW(window, message, w, l)
    }
}

pub(crate) fn open() -> Outcome<HWND> {
    let (made, window) = mpsc::channel();
    thread::spawn(move || {
        let class = w!("PocketPadTiming");
        let described = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(receive),
            lpszClassName: class,
            ..Default::default()
        };
        // SAFETY: the names are static, the procedure lives as long as the
        // program, and the message outlives the calls.
        unsafe {
            RegisterClassW(&described);
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                class,
                w!("timing"),
                WS_POPUP | WS_VISIBLE,
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
                None,
                None,
                None,
                None,
            );
            let Ok(window) = window else { return };
            let _ = SetForegroundWindow(window);
            let _ = made.send(window.0 as isize);
            let mut message = MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    });
    let window = window
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| Failure::refused("no window"))?;
    sleep(Duration::from_millis(1000));
    take();
    Ok(HWND(window as *mut _))
}

pub(crate) fn take() -> Vec<Event> {
    std::mem::take(&mut *EVENTS.lock().expect("the window thread is alive"))
}

fn ms(milliseconds: u64) {
    sleep(Duration::from_millis(milliseconds));
}

fn show(label: &str, since: Instant) {
    let mut lines: Vec<(u128, String, u32)> = Vec::new();
    for event in take() {
        match lines.last_mut() {
            Some((_, last, count)) if *last == event.detail => *count += 1,
            _ => lines.push((
                event.at.saturating_duration_since(since).as_millis(),
                event.detail,
                1,
            )),
        }
    }
    if lines.is_empty() {
        println!("  SAW {label}: nothing");
    }
    for (at, text, count) in lines {
        println!("  SAW {label}: +{at}ms {text} x{count}");
    }
}

fn state(window: HWND, label: &str) {
    // SAFETY: takes plain values; the window is alive.
    let (physical, answer) = unsafe {
        (
            GetAsyncKeyState(1) < 0,
            SendMessageW(window, WM_APP, None, None).0,
        )
    };
    println!(
        "  STATE {label}: async left down {physical}, window's left down {}, window holds capture {}",
        answer & 1 != 0,
        answer & 2 != 0
    );
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32) {
    let input = [INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }];
    // SAFETY: the array outlives the call.
    if unsafe { SendInput(&input, size_of::<INPUT>() as i32) } != 1 {
        println!("  SendInput refused");
    }
}

fn say(backend: &mut dyn InputBackend, contacts: &[Contact]) {
    if let Err(error) = backend.touch(contacts) {
        println!("  REFUSED touch: {error:?}");
    }
}

/// Is the button up after a drag ends each way, and does the next click work?
pub fn drag() -> Outcome {
    use TouchPhase::{Cancel, Down, Move, Up};
    let window = open()?;
    let mut backend = platform_backend();
    for name in [
        "control: an Up",
        "touch_cancel",
        "a cancel-only frame",
        "a frame on another desktop",
        "a second finger, then touch_cancel",
        "held 1.5 s without moving, then touch_cancel",
        "control: held 1.5 s without moving, then an Up",
    ] {
        let held = name.contains("held");
        println!("CASE drag: {name}");
        take();
        let since = Instant::now();
        say(&mut *backend, &[contact(0, 300, Down)]);
        ms(40);
        let mut x = 300;
        for step in 0..if held { 37 } else { 3 } {
            if !held && step < 2 {
                x += 40;
            }
            say(&mut *backend, &[contact(0, x, Move)]);
            ms(40);
        }
        show("drag", since);
        state(window, "during");
        match name {
            "control: an Up" | "control: held 1.5 s without moving, then an Up" => {
                say(&mut *backend, &[contact(0, x, Up)]);
            }
            "a cancel-only frame" => say(&mut *backend, &[contact(0, x, Cancel)]),
            "a frame on another desktop" => refused_elsewhere(&mut *backend, x),
            "a second finger, then touch_cancel" => {
                say(&mut *backend, &[contact(0, x, Move), contact(1, 500, Down)]);
                ms(40);
                say(&mut *backend, &[contact(0, x, Move), contact(1, 500, Move)]);
                ms(40);
                show("second finger", since);
                backend.touch_cancel();
            }
            _ => backend.touch_cancel(),
        }
        ms(1000);
        show("release", since);
        state(window, "after");

        // SAFETY: takes plain values.
        let _ = unsafe { SetCursorPos(600, 500) };
        mouse(MOUSEEVENTF_MOVE, 2);
        ms(100);
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        ms(50);
        mouse(MOUSEEVENTF_LEFTUP, 0);
        ms(300);
        show("mouse click afterwards", since);
        state(window, "after the click");

        backend.touch_cancel();
        say(&mut *backend, &[contact(0, 700, Down)]);
        ms(40);
        say(&mut *backend, &[contact(0, 700, Up)]);
        ms(400);
        show("tap afterwards", since);
        ms(800);
    }
    Ok(())
}

/// Windows takes no input for a desktop that is not shown, as with a UAC
/// prompt or a locked PC: a way to have a frame refused.
fn refused_elsewhere(backend: &mut dyn InputBackend, x: i32) {
    // SAFETY: plain values and static names. The first desktop is shown again
    // before anything else is done.
    unsafe {
        let home = GetThreadDesktop(GetCurrentThreadId());
        let other = CreateDesktopW(
            w!("PocketPadTrial"),
            PCWSTR::null(),
            None,
            DESKTOP_CONTROL_FLAGS(0),
            0x1000_0000,
            None,
        );
        let (Ok(home), Ok(other)) = (home, other) else {
            println!("  no second desktop");
            backend.touch_cancel();
            return;
        };
        if let Err(error) = SwitchDesktop(other) {
            println!("  cannot switch desktop: {error}");
            backend.touch_cancel();
            return;
        }
        ms(100);
        let moved = backend.touch(&[contact(0, x + 20, TouchPhase::Move)]);
        ms(100);
        let back = SwitchDesktop(home);
        println!("  CALL touch [0:Move] while another desktop is shown: {moved:?}; back: {back:?}");
        if moved.is_ok() {
            println!("  (not refused)");
            ms(100);
            backend.touch_cancel();
        }
    }
}

type Frames = Vec<(u64, Vec<Contact>)>;

/// Injects each frame after its wait, and tells when each call began.
fn inject(backend: &mut dyn InputBackend, frames: &Frames) -> Vec<Instant> {
    frames
        .iter()
        .map(|(wait, contacts)| {
            if *wait > 0 {
                ms(*wait);
            }
            let at = Instant::now();
            say(backend, contacts);
            at
        })
        .collect()
}

pub(crate) fn after(events: &[Event], kind: &str, from: Instant) -> Option<f64> {
    events
        .iter()
        .find(|event| event.kind == kind && event.at >= from)
        .map(|event| event.at.duration_since(from).as_secs_f64() * 1000.0)
}

#[derive(Default)]
struct Table(BTreeMap<String, Vec<Option<f64>>>);

impl Table {
    fn add(&mut self, what: &str, value: Option<f64>) {
        self.0.entry(what.to_string()).or_default().push(value);
    }

    fn print(&self, label: &str) {
        for (what, values) in &self.0 {
            let mut seen: Vec<f64> = values.iter().flatten().copied().collect();
            seen.sort_by(f64::total_cmp);
            let missing = values.len() - seen.len();
            match (seen.first(), seen.get(seen.len() / 2), seen.last()) {
                (Some(min), Some(median), Some(max)) => println!(
                    "  {label} | {what}: min {min:.1} median {median:.1} max {max:.1} ms (n={}, none {missing})",
                    seen.len()
                ),
                _ => println!("  {label} | {what}: never ({missing})"),
            }
        }
    }
}

const REPEATS: usize = 15;

pub fn latency() -> Outcome {
    use TouchPhase::{Down, Move, Up};
    open()?;
    let mut backend = platform_backend();
    let one = |x, phase| vec![contact(0, x, phase)];

    for (label, gap) in [
        ("(a) next frame after 20 ms", Some(20)),
        ("(a) next frame after 40 ms", Some(40)),
        ("(a) next frame after 100 ms", Some(100)),
        ("(a) next frame after 300 ms", Some(300)),
        ("(a) no next frame", None),
        ("(b) Move at once", Some(0)),
        ("Move after 1 ms", Some(1)),
        ("Move after 8 ms", Some(8)),
    ] {
        let mut table = Table::default();
        for _ in 0..REPEATS {
            let mut frames: Frames = vec![(0, one(300, Down))];
            if let Some(gap) = gap {
                frames.push((gap, one(300, Move)));
                frames.push((100, one(300, Up)));
            }
            take();
            let at = inject(&mut *backend, &frames);
            ms(900);
            let events = take();
            table.add("1 DOWN from the Down frame", after(&events, "DOWN", at[0]));
            if at.len() == 3 {
                table.add(
                    "2 DOWN from the second frame",
                    after(&events, "DOWN", at[1]),
                );
                table.add("3 UP from the Up frame", after(&events, "UP", at[2]));
                table.add(
                    "4 LBUTTONDOWN from the Up frame",
                    after(&events, "LBUTTONDOWN", at[2]),
                );
                table.add(
                    "5 LBUTTONUP from the Up frame",
                    after(&events, "LBUTTONUP", at[2]),
                );
            } else {
                table.add("3 UP from the Down frame", after(&events, "UP", at[0]));
            }
            backend.touch_cancel();
            ms(100);
        }
        table.print(label);
    }

    // Is every frame held until the next, or only the first?
    let mut table = Table::default();
    for _ in 0..REPEATS {
        let frames: Frames = vec![
            (0, one(300, Down)),
            (40, one(300, Move)),
            (100, one(360, Move)),
            (100, one(420, Move)),
            (100, one(480, Move)),
            (100, one(480, Up)),
        ];
        take();
        let at = inject(&mut *backend, &frames);
        ms(900);
        let events = take();
        for &moved in &at[2..5] {
            table.add(
                "1 UPDATE from its Move frame",
                after(&events, "UPDATE", moved),
            );
        }
        table.add(
            "2 LBUTTONDOWN from the first far Move",
            after(&events, "LBUTTONDOWN", at[2]),
        );
        table.add("3 UP from the Up frame", after(&events, "UP", at[5]));
        table.add(
            "4 LBUTTONUP from the Up frame",
            after(&events, "LBUTTONUP", at[5]),
        );
    }
    table.print("moves 100 ms apart");

    let mut table = Table::default();
    for _ in 0..REPEATS {
        take();
        let down = Instant::now();
        mouse(MOUSEEVENTF_LEFTDOWN, 0);
        ms(100);
        let up = Instant::now();
        mouse(MOUSEEVENTF_LEFTUP, 0);
        ms(600);
        let events = take();
        table.add("1 LBUTTONDOWN", after(&events, "LBUTTONDOWN", down));
        table.add("2 LBUTTONUP", after(&events, "LBUTTONUP", up));
    }
    table.print("control: mouse by SendInput");

    let mut table = Table::default();
    let pen = |backend: &mut dyn InputBackend, x| {
        let sample = PenSample {
            phase: PenPhase::Contact,
            x,
            y: 30000,
            pressure: 500,
        };
        if let Err(error) = backend.pen(sample) {
            println!("  REFUSED pen: {error:?}");
        }
    };
    for _ in 0..REPEATS {
        take();
        let down = Instant::now();
        pen(&mut *backend, 20000);
        ms(100);
        let next = Instant::now();
        pen(&mut *backend, 24000);
        ms(100);
        let up = Instant::now();
        backend.pen_leave();
        ms(600);
        let events = take();
        table.add(
            "1 DOWN from the first contact",
            after(&events, "DOWN", down),
        );
        table.add("2 UPDATE from the second", after(&events, "UPDATE", next));
        table.add("3 UP from pen_leave", after(&events, "UP", up));
    }
    table.print("control: pen");
    Ok(())
}

/// Waits without giving up the processor, so that the wait is exact.
fn spin(from: Instant, milliseconds: u64) {
    while from.elapsed() < Duration::from_millis(milliseconds) {
        std::hint::spin_loop();
    }
}

/// Sends a frame, and with `again` follows one that holds a Down, that long
/// after it, by the same contacts as Moves.
fn send(backend: &mut dyn InputBackend, again: Option<u64>, contacts: &[Contact]) {
    let sent = Instant::now();
    say(backend, contacts);
    let holds_a_down = contacts.iter().any(|c| c.phase == TouchPhase::Down);
    if let (Some(wait), true) = (again, holds_a_down) {
        spin(sent, wait);
        let moved: Vec<Contact> = contacts
            .iter()
            .map(|&c| Contact {
                phase: TouchPhase::Move,
                ..c
            })
            .collect();
        say(backend, &moved);
    }
}

fn gesture(backend: &mut dyn InputBackend, again: Option<u64>, name: &str) {
    use TouchPhase::{Down, Move, Up};
    let tap = |backend: &mut dyn InputBackend| {
        send(backend, again, &[contact(0, 300, Down)]);
        ms(40);
        send(backend, again, &[contact(0, 300, Move)]);
        ms(30);
        send(backend, again, &[contact(0, 300, Up)]);
    };
    match name {
        "tap" => tap(backend),
        "quick tap (no refresh)" => {
            send(backend, again, &[contact(0, 300, Down)]);
            ms(30);
            send(backend, again, &[contact(0, 300, Up)]);
        }
        "double tap" => {
            tap(backend);
            ms(100);
            tap(backend);
        }
        "long press" => {
            send(backend, again, &[contact(0, 300, Down)]);
            for _ in 0..40 {
                ms(40);
                send(backend, again, &[contact(0, 300, Move)]);
            }
            send(backend, again, &[contact(0, 300, Up)]);
        }
        "drag" => {
            send(backend, again, &[contact(0, 300, Down)]);
            for step in 1..=12 {
                ms(16);
                send(backend, again, &[contact(0, 300 + 20 * step, Move)]);
            }
            ms(16);
            send(backend, again, &[contact(0, 540, Up)]);
        }
        _ => {
            send(backend, again, &[contact(0, 450, Down)]);
            ms(16);
            send(
                backend,
                again,
                &[contact(0, 450, Move), contact(1, 550, Down)],
            );
            for step in 1..=12 {
                ms(16);
                send(
                    backend,
                    again,
                    &[
                        contact(0, 450 - 20 * step, Move),
                        contact(1, 550 + 20 * step, Move),
                    ],
                );
            }
            ms(16);
            send(
                backend,
                again,
                &[contact(0, 210, Up), contact(1, 790, Move)],
            );
            ms(16);
            send(backend, again, &[contact(1, 790, Up)]);
        }
    }
}

/// The same gestures both ways, and what the window made of them.
fn side_effects(backend: &mut dyn InputBackend) {
    for name in [
        "tap",
        "quick tap (no refresh)",
        "double tap",
        "long press",
        "drag",
        "pinch",
    ] {
        for (label, again) in [
            ("as now", None),
            ("Move 10 ms after Down", Some(10)),
            ("Move 20 ms after Down", Some(20)),
        ] {
            let mut results: BTreeMap<String, usize> = BTreeMap::new();
            for _ in 0..3 {
                ms(700);
                take();
                gesture(backend, again, name);
                ms(1000);
                let mut counts: BTreeMap<String, usize> = BTreeMap::new();
                for event in take() {
                    let key = match event.kind {
                        "UPDATE" | "MOUSEMOVE" | "MOUSEMOVE+L" => continue,
                        "GESTURE" => event.detail.clone(),
                        kind if event.detail.ends_with("CANCELED") => format!("{kind} CANCELED"),
                        kind => kind.to_string(),
                    };
                    let count = counts.entry(key).or_default();
                    // A pan or zoom has as many of these as it happens to.
                    *count = if event.kind == "GESTURE" {
                        1
                    } else {
                        *count + 1
                    };
                }
                *results.entry(format!("{counts:?}")).or_default() += 1;
                backend.touch_cancel();
            }
            for (counts, times) in results {
                println!("  GESTURE {name} | {label} | {times}x {counts}");
            }
        }
    }
}

/// How soon after the Down does another frame have to come to let it through?
pub fn gaps() -> Outcome {
    use TouchPhase::{Down, Move, Up};
    open()?;
    let mut backend = platform_backend();
    let waits: [Option<u64>; 14] = [
        Some(0),
        Some(1),
        Some(2),
        Some(4),
        Some(6),
        Some(8),
        Some(10),
        Some(12),
        Some(14),
        Some(16),
        Some(18),
        Some(20),
        Some(30),
        None,
    ];
    for wait in waits {
        let mut table = Table::default();
        let mut through = 0;
        for repeat in 0..30u64 {
            // Not in step with any clock of Windows'.
            ms(30 + repeat % 17);
            take();
            let down = Instant::now();
            say(&mut *backend, &[contact(0, 300, Down)]);
            match wait {
                Some(wait) => spin(down, wait),
                None => {
                    // SAFETY: only reads a value.
                    let tick = unsafe { GetTickCount() };
                    // SAFETY: the same.
                    while unsafe { GetTickCount() } == tick {
                        std::hint::spin_loop();
                    }
                }
            }
            let second = Instant::now();
            say(&mut *backend, &[contact(0, 300, Move)]);
            spin(down, 100);
            say(&mut *backend, &[contact(0, 300, Up)]);
            ms(100);
            let events = take();
            let late = after(&events, "DOWN", down);
            let gap = second.duration_since(down).as_secs_f64() * 1000.0;
            if late.is_some_and(|late| late < gap + 5.0) {
                through += 1;
            }
            table.add("1 wait before the second frame", Some(gap));
            table.add("2 DOWN from the Down frame", late);
        }
        let label = match wait {
            Some(wait) => format!("second frame after {wait} ms"),
            None => "second frame when GetTickCount changes".to_string(),
        };
        table.print(&label);
        println!("  {label} | let through by the second frame: {through} of 30");
    }

    let mut table = Table::default();
    for _ in 0..30 {
        take();
        say(&mut *backend, &[contact(0, 300, Down)]);
        ms(40);
        say(&mut *backend, &[contact(0, 300, Move)]);
        ms(40);
        let second = Instant::now();
        say(
            &mut *backend,
            &[contact(0, 300, Move), contact(1, 500, Down)],
        );
        ms(100);
        let events = take();
        table.add(
            "DOWN of a finger that joins a resting one",
            after(&events, "DOWN", second),
        );
        backend.touch_cancel();
        ms(100);
    }
    table.print("second finger");

    side_effects(&mut *backend);
    Ok(())
}
