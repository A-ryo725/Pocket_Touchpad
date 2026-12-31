mod pen;
mod touch;

use std::mem::size_of;
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::Instant;

use ::windows::Win32::Foundation::POINT;
use ::windows::Win32::UI::Controls::{DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE};
use ::windows::Win32::UI::Input::KeyboardAndMouse::*;
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, XBUTTON1,
    XBUTTON2,
};

use super::apart::{Destroyed, Kind};
use super::clipboard::WindowsClipboard;
use super::{Aim, Clipboard, Contact, InputBackend, InputError, Key, MouseButton, PenSample};
use crate::display::Area;

static DESTROYED: Mutex<Destroyed> = Mutex::new(Destroyed::never());

/// The one way a pointer device is destroyed, as the other one may have gone
/// just now (see `apart`). `may_hold` says whether a contact of it may be down.
/// Only a refusal, a release or a change of screen comes to this, so the wait
/// is under the engine's lock.
fn destroy(kind: Kind, may_hold: bool, device: HSYNTHETICPOINTERDEVICE) {
    // Held over the wait, so that nothing is destroyed in between.
    let mut destroyed = DESTROYED.lock().unwrap_or_else(PoisonError::into_inner);
    sleep(destroyed.wait(kind, may_hold, Instant::now()));
    // SAFETY: made by `CreateSyntheticPointerDevice`, and given up by its owner.
    unsafe { DestroySyntheticPointerDevice(device) };
    destroyed.went(kind, Instant::now());
}

/// Input through `SendInput`, one event per call but for a zoom, and a pen and
/// fingers of its own.
#[derive(Default)]
pub struct WindowsBackend {
    pen: pen::Pen,
    touch: touch::Touch,
    aim: Option<Aim>,
}

impl InputBackend for WindowsBackend {
    fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        send(move_input(dx, dy))
    }

    fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError> {
        send(button_input(b, down))
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        scroll_inputs(dx, dy)
            .into_iter()
            .flatten()
            .try_for_each(send)
    }

    fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
        send(key_input(k, down))
    }

    fn zoom(&mut self, delta: i32) -> Result<(), InputError> {
        send_all(&zoom_inputs(delta))
    }

    fn aim(&mut self, aim: Option<Aim>) {
        // Each device is for one screen, and destroying it ends what it holds
        // as cancelled, where it is.
        self.touch.cancel();
        self.pen.cancel();
        self.aim = aim;
    }

    fn pen(&mut self, sample: PenSample) -> Result<(), InputError> {
        let aim = self.aim.ok_or(InputError::Rejected)?;
        self.pen.send(sample, aim)
    }

    fn pen_leave(&mut self) {
        self.pen.leave();
    }

    fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError> {
        let aim = self.aim.ok_or(InputError::Rejected)?;
        self.touch.send(contacts, || touch::Device::new(aim))
    }

    fn touch_cancel(&mut self) {
        self.touch.cancel();
    }

    fn clipboard(&self) -> Box<dyn Clipboard> {
        Box::new(WindowsClipboard)
    }
}

/// For CI's tests: one device is destroyed, and nothing else is done.
#[cfg(test)]
impl WindowsBackend {
    pub fn drop_pen(&mut self) {
        self.pen.cancel();
    }

    pub fn drop_touch(&mut self) {
        self.touch.cancel();
    }
}

/// Of the primary screen, in pixels.
pub fn screen_size() -> (i32, i32) {
    // SAFETY: only reads a value.
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

/// The main screen, unless Windows has none to tell of.
pub fn main_aim() -> Option<Aim> {
    let (width @ 1.., height @ 1..) = screen_size() else {
        return None;
    };
    Some(Aim {
        screen: Area {
            x: 0,
            y: 0,
            width: width as u32,
            height: height as u32,
        },
        origin: desktop_origin(),
    })
}

/// The top left corner of the desktop all screens make up, counted from that of
/// the main one.
fn desktop_origin() -> (i32, i32) {
    // SAFETY: only reads values.
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    }
}

/// A place on the screen of `aim`, 0 to 65535 across and down it, as an
/// injected pointer takes it: in pixels from the corner of the whole desktop.
fn pixel_at(x: u16, y: u16, aim: Aim) -> POINT {
    let along = |at: u16, from: i32, length: u32| {
        let last = f64::from(length.saturating_sub(1));
        from + (f64::from(at) / f64::from(u16::MAX) * last).round() as i32
    };
    let Aim { screen, origin } = aim;
    POINT {
        x: along(x, screen.x, screen.width) - origin.0,
        y: along(y, screen.y, screen.height) - origin.1,
    }
}

fn send(input: INPUT) -> Result<(), InputError> {
    send_all(&[input])
}

/// One call, so that no other input gets in between.
fn send_all(inputs: &[INPUT]) -> Result<(), InputError> {
    // SAFETY: the slice and the size describe initialized INPUTs.
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
    batch_result(sent as usize, inputs.len())
}

fn batch_result(sent: usize, wanted: usize) -> Result<(), InputError> {
    match sent {
        _ if sent == wanted => Ok(()),
        0 => Err(InputError::Rejected),
        _ => Err(InputError::Partial),
    }
}

/// Ctrl down, a turn of the wheel, Ctrl up.
fn zoom_inputs(delta: i32) -> [INPUT; 3] {
    [
        key_input(Key::ControlLeft, true),
        mouse_input(0, 0, delta, MOUSEEVENTF_WHEEL),
        key_input(Key::ControlLeft, false),
    ]
}

fn mouse_input(dx: i32, dy: i32, data: i32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                // Wheel deltas are signed values in an unsigned field.
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn move_input(dx: i32, dy: i32) -> INPUT {
    mouse_input(dx, dy, 0, MOUSEEVENTF_MOVE)
}

fn button_input(button: MouseButton, down: bool) -> INPUT {
    // The two side buttons share their flags; the data says which is meant.
    let (press, release, data) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        MouseButton::Back => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1),
        MouseButton::Forward => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2),
    };
    mouse_input(0, 0, data.into(), if down { press } else { release })
}

/// Vertical then horizontal wheel, for the axes that move.
fn scroll_inputs(dx: i32, dy: i32) -> [Option<INPUT>; 2] {
    let wheel = |delta, flags| (delta != 0).then(|| mouse_input(0, 0, delta, flags));
    [wheel(dy, MOUSEEVENTF_WHEEL), wheel(dx, MOUSEEVENTF_HWHEEL)]
}

fn key_input(key: Key, down: bool) -> INPUT {
    let (vk, scan, mut flags) = match key_code(key) {
        Code::Virtual(vk) if is_extended(key) => (vk, 0, KEYEVENTF_EXTENDEDKEY),
        Code::Virtual(vk) => (vk, 0, KEYBD_EVENT_FLAGS(0)),
        Code::Scan(scan) => (VIRTUAL_KEY(0), scan, KEYEVENTF_SCANCODE),
    };
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn is_extended(key: Key) -> bool {
    use Key::*;
    matches!(
        key,
        ArrowUp
            | ArrowDown
            | ArrowLeft
            | ArrowRight
            | Home
            | End
            | PageUp
            | PageDown
            | Insert
            | Delete
            | AudioVolumeUp
            | AudioVolumeDown
            | AudioVolumeMute
            | MediaPlayPause
            | MediaTrackNext
            | MediaTrackPrevious
            | BrowserBack
            | BrowserForward
            | MetaLeft
    )
}

/// How a key is named to `SendInput`.
enum Code {
    Virtual(VIRTUAL_KEY),
    /// A physical position, for keys whose virtual code depends on the layout.
    Scan(u16),
}

fn key_code(key: Key) -> Code {
    use Code::{Scan, Virtual};
    match key {
        Key::KeyA => Virtual(VK_A),
        Key::KeyB => Virtual(VK_B),
        Key::KeyC => Virtual(VK_C),
        Key::KeyD => Virtual(VK_D),
        Key::KeyE => Virtual(VK_E),
        Key::KeyF => Virtual(VK_F),
        Key::KeyG => Virtual(VK_G),
        Key::KeyH => Virtual(VK_H),
        Key::KeyI => Virtual(VK_I),
        Key::KeyJ => Virtual(VK_J),
        Key::KeyK => Virtual(VK_K),
        Key::KeyL => Virtual(VK_L),
        Key::KeyM => Virtual(VK_M),
        Key::KeyN => Virtual(VK_N),
        Key::KeyO => Virtual(VK_O),
        Key::KeyP => Virtual(VK_P),
        Key::KeyQ => Virtual(VK_Q),
        Key::KeyR => Virtual(VK_R),
        Key::KeyS => Virtual(VK_S),
        Key::KeyT => Virtual(VK_T),
        Key::KeyU => Virtual(VK_U),
        Key::KeyV => Virtual(VK_V),
        Key::KeyW => Virtual(VK_W),
        Key::KeyX => Virtual(VK_X),
        Key::KeyY => Virtual(VK_Y),
        Key::KeyZ => Virtual(VK_Z),
        Key::Digit0 => Virtual(VK_0),
        Key::Digit1 => Virtual(VK_1),
        Key::Digit2 => Virtual(VK_2),
        Key::Digit3 => Virtual(VK_3),
        Key::Digit4 => Virtual(VK_4),
        Key::Digit5 => Virtual(VK_5),
        Key::Digit6 => Virtual(VK_6),
        Key::Digit7 => Virtual(VK_7),
        Key::Digit8 => Virtual(VK_8),
        Key::Digit9 => Virtual(VK_9),
        Key::F1 => Virtual(VK_F1),
        Key::F2 => Virtual(VK_F2),
        Key::F3 => Virtual(VK_F3),
        Key::F4 => Virtual(VK_F4),
        Key::F5 => Virtual(VK_F5),
        Key::F6 => Virtual(VK_F6),
        Key::F7 => Virtual(VK_F7),
        Key::F8 => Virtual(VK_F8),
        Key::F9 => Virtual(VK_F9),
        Key::F10 => Virtual(VK_F10),
        Key::F11 => Virtual(VK_F11),
        Key::F12 => Virtual(VK_F12),
        Key::F13 => Virtual(VK_F13),
        Key::F14 => Virtual(VK_F14),
        Key::F15 => Virtual(VK_F15),
        Key::F16 => Virtual(VK_F16),
        Key::F17 => Virtual(VK_F17),
        Key::F18 => Virtual(VK_F18),
        Key::F19 => Virtual(VK_F19),
        Key::F20 => Virtual(VK_F20),
        Key::F21 => Virtual(VK_F21),
        Key::F22 => Virtual(VK_F22),
        Key::F23 => Virtual(VK_F23),
        Key::F24 => Virtual(VK_F24),
        Key::ArrowUp => Virtual(VK_UP),
        Key::ArrowDown => Virtual(VK_DOWN),
        Key::ArrowLeft => Virtual(VK_LEFT),
        Key::ArrowRight => Virtual(VK_RIGHT),
        Key::Home => Virtual(VK_HOME),
        Key::End => Virtual(VK_END),
        Key::PageUp => Virtual(VK_PRIOR),
        Key::PageDown => Virtual(VK_NEXT),
        Key::Insert => Virtual(VK_INSERT),
        Key::Delete => Virtual(VK_DELETE),
        Key::Backspace => Virtual(VK_BACK),
        Key::Tab => Virtual(VK_TAB),
        Key::Enter => Virtual(VK_RETURN),
        Key::Escape => Virtual(VK_ESCAPE),
        Key::Space => Virtual(VK_SPACE),
        Key::Minus => Scan(0x0C),
        Key::Equal => Scan(0x0D),
        Key::Comma => Scan(0x33),
        Key::Period => Scan(0x34),
        Key::Slash => Scan(0x35),
        Key::Semicolon => Scan(0x27),
        Key::BracketLeft => Scan(0x1A),
        Key::BracketRight => Scan(0x1B),
        Key::AudioVolumeUp => Virtual(VK_VOLUME_UP),
        Key::AudioVolumeDown => Virtual(VK_VOLUME_DOWN),
        Key::AudioVolumeMute => Virtual(VK_VOLUME_MUTE),
        Key::MediaPlayPause => Virtual(VK_MEDIA_PLAY_PAUSE),
        Key::MediaTrackNext => Virtual(VK_MEDIA_NEXT_TRACK),
        Key::MediaTrackPrevious => Virtual(VK_MEDIA_PREV_TRACK),
        Key::BrowserBack => Virtual(VK_BROWSER_BACK),
        Key::BrowserForward => Virtual(VK_BROWSER_FORWARD),
        Key::ControlLeft => Virtual(VK_LCONTROL),
        Key::ShiftLeft => Virtual(VK_LSHIFT),
        Key::AltLeft => Virtual(VK_LMENU),
        Key::MetaLeft => Virtual(VK_LWIN),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MAIN;

    fn mouse(input: INPUT) -> (i32, i32, i32, MOUSE_EVENT_FLAGS) {
        assert_eq!(input.r#type, INPUT_MOUSE);
        // SAFETY: a mouse input holds `mi`.
        let mi = unsafe { input.Anonymous.mi };
        (mi.dx, mi.dy, mi.mouseData as i32, mi.dwFlags)
    }

    fn keyboard(input: INPUT) -> (u16, u16, KEYBD_EVENT_FLAGS) {
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        // SAFETY: a keyboard input holds `ki`.
        let ki = unsafe { input.Anonymous.ki };
        (ki.wVk.0, ki.wScan, ki.dwFlags)
    }

    fn at(x: u16, y: u16, origin: (i32, i32)) -> (i32, i32) {
        let point = pixel_at(x, y, Aim { origin, ..MAIN });
        (point.x, point.y)
    }

    #[test]
    fn the_edges_are_the_first_and_last_pixel() {
        assert_eq!(at(0, 0, (0, 0)), (0, 0));
        assert_eq!(at(u16::MAX, u16::MAX, (0, 0)), (1919, 1079));
        assert_eq!(at(32768, 32768, (0, 0)), (960, 540));
    }

    #[test]
    fn places_are_counted_from_the_corner_of_the_whole_desktop() {
        // Screens left of and above the main one.
        assert_eq!(at(0, 0, (-1280, -200)), (1280, 200));
        assert_eq!(at(u16::MAX, u16::MAX, (-1280, -200)), (3199, 1279));
    }

    /// The first pixel of the screen, the one right of it, the one below it and
    /// the last.
    fn corners(x: i32, y: i32, width: u32, height: u32, origin: (i32, i32)) -> [(i32, i32); 4] {
        let screen = Area {
            x,
            y,
            width,
            height,
        };
        [(0, 0), (u16::MAX, 0), (0, u16::MAX), (u16::MAX, u16::MAX)].map(|(x, y)| {
            let point = pixel_at(x, y, Aim { screen, origin });
            (point.x, point.y)
        })
    }

    #[test]
    fn an_extra_monitor_on_either_side_is_reached_to_its_corners() {
        assert_eq!(
            corners(1920, 0, 1440, 1080, (0, 0)),
            [(1920, 0), (3359, 0), (1920, 1079), (3359, 1079)]
        );
        // On the left its places are negative, and the desktop starts there.
        assert_eq!(
            corners(-1440, 0, 1440, 1080, (-1440, 0)),
            [(0, 0), (1439, 0), (0, 1079), (1439, 1079)]
        );
    }

    #[test]
    fn a_screen_away_from_the_corner_of_the_desktop_keeps_its_place() {
        assert_eq!(corners(1920, 100, 1280, 800, (-1280, 0))[2], (3200, 899));
    }

    #[test]
    fn movement_is_relative() {
        assert_eq!(mouse(move_input(-3, 40)), (-3, 40, 0, MOUSEEVENTF_MOVE));
    }

    #[test]
    fn button_flags() {
        use MouseButton::{Left, Middle, Right};
        for (button, down, flags) in [
            (Left, true, MOUSEEVENTF_LEFTDOWN),
            (Left, false, MOUSEEVENTF_LEFTUP),
            (Right, true, MOUSEEVENTF_RIGHTDOWN),
            (Right, false, MOUSEEVENTF_RIGHTUP),
            (Middle, true, MOUSEEVENTF_MIDDLEDOWN),
            (Middle, false, MOUSEEVENTF_MIDDLEUP),
        ] {
            assert_eq!(mouse(button_input(button, down)), (0, 0, 0, flags));
        }
    }

    #[test]
    fn back_and_forward_are_x_buttons() {
        for (button, down, data, flags) in [
            (MouseButton::Back, true, 1, MOUSEEVENTF_XDOWN),
            (MouseButton::Back, false, 1, MOUSEEVENTF_XUP),
            (MouseButton::Forward, true, 2, MOUSEEVENTF_XDOWN),
            (MouseButton::Forward, false, 2, MOUSEEVENTF_XUP),
        ] {
            assert_eq!(mouse(button_input(button, down)), (0, 0, data, flags));
        }
    }

    #[test]
    fn scroll_sends_one_wheel_per_moving_axis() {
        let data = |dx, dy| scroll_inputs(dx, dy).map(|i| i.map(mouse));
        assert_eq!(
            data(-40, 120),
            [
                Some((0, 0, 120, MOUSEEVENTF_WHEEL)),
                Some((0, 0, -40, MOUSEEVENTF_HWHEEL)),
            ]
        );
        assert_eq!(data(0, -5), [Some((0, 0, -5, MOUSEEVENTF_WHEEL)), None]);
        assert_eq!(data(5, 0), [None, Some((0, 0, 5, MOUSEEVENTF_HWHEEL))]);
    }

    #[test]
    fn a_zoom_is_ctrl_down_wheel_ctrl_up_in_one_batch() {
        let [down, wheel, up] = zoom_inputs(-120);
        assert_eq!(keyboard(down), (0xA2, 0, KEYBD_EVENT_FLAGS(0)));
        assert_eq!(mouse(wheel), (0, 0, -120, MOUSEEVENTF_WHEEL));
        assert_eq!(keyboard(up), (0xA2, 0, KEYEVENTF_KEYUP));
    }

    #[test]
    fn a_batch_tells_refused_from_partly_sent() {
        assert_eq!(batch_result(3, 3), Ok(()));
        assert_eq!(batch_result(0, 3), Err(InputError::Rejected));
        assert_eq!(batch_result(1, 3), Err(InputError::Partial));
        assert_eq!(batch_result(2, 3), Err(InputError::Partial));
    }

    #[test]
    fn virtual_key_codes() {
        for (key, code) in [
            (Key::KeyA, 0x41),
            (Key::KeyZ, 0x5A),
            (Key::Digit0, 0x30),
            (Key::Digit9, 0x39),
            (Key::F1, 0x70),
            (Key::F24, 0x87),
            (Key::ArrowUp, 0x26),
            (Key::ArrowLeft, 0x25),
            (Key::PageDown, 0x22),
            (Key::Enter, 0x0D),
            (Key::AudioVolumeUp, 0xAF),
            (Key::MediaPlayPause, 0xB3),
            (Key::BrowserBack, 0xA6),
            (Key::ControlLeft, 0xA2),
            (Key::ShiftLeft, 0xA0),
            (Key::AltLeft, 0xA4),
            (Key::MetaLeft, 0x5B),
        ] {
            let (vk, scan, _) = keyboard(key_input(key, true));
            assert_eq!((vk, scan), (code, 0), "{key:?}");
        }
    }

    #[test]
    fn punctuation_is_sent_by_physical_position() {
        for (key, scan) in [
            (Key::Minus, 0x0C),
            (Key::Equal, 0x0D),
            (Key::BracketLeft, 0x1A),
            (Key::BracketRight, 0x1B),
            (Key::Semicolon, 0x27),
            (Key::Comma, 0x33),
            (Key::Period, 0x34),
            (Key::Slash, 0x35),
        ] {
            assert_eq!(
                keyboard(key_input(key, true)),
                (0, scan, KEYEVENTF_SCANCODE),
                "{key:?}"
            );
            assert_eq!(
                keyboard(key_input(key, false)),
                (0, scan, KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP),
                "{key:?}"
            );
        }
    }

    #[test]
    fn navigation_media_and_win_keys_are_extended() {
        for key in [
            Key::ArrowDown,
            Key::Home,
            Key::End,
            Key::PageUp,
            Key::Insert,
            Key::Delete,
            Key::AudioVolumeMute,
            Key::MediaTrackNext,
            Key::BrowserForward,
            Key::MetaLeft,
        ] {
            assert_eq!(
                keyboard(key_input(key, true)).2,
                KEYEVENTF_EXTENDEDKEY,
                "{key:?}"
            );
            assert_eq!(
                keyboard(key_input(key, false)).2,
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                "{key:?}"
            );
        }
        for key in [
            Key::KeyA,
            Key::Enter,
            Key::Tab,
            Key::ControlLeft,
            Key::AltLeft,
        ] {
            assert_eq!(keyboard(key_input(key, true)).2, KEYBD_EVENT_FLAGS(0));
            assert_eq!(keyboard(key_input(key, false)).2, KEYEVENTF_KEYUP);
        }
    }
}
