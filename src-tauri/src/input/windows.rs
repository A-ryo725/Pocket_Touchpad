use std::mem::size_of;

use ::windows::Win32::UI::Input::KeyboardAndMouse::*;

use super::{InputBackend, InputError, Key, MouseButton};

/// Input through `SendInput`, one event per call.
pub struct WindowsBackend;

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
}

fn send(input: INPUT) -> Result<(), InputError> {
    // SAFETY: the array and the size describe exactly one initialized INPUT.
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err(InputError::Rejected)
    }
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
    let (press, release) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    mouse_input(0, 0, 0, if down { press } else { release })
}

/// Vertical then horizontal wheel, for the axes that move.
fn scroll_inputs(dx: i32, dy: i32) -> [Option<INPUT>; 2] {
    let wheel = |delta, flags| (delta != 0).then(|| mouse_input(0, 0, delta, flags));
    [wheel(dy, MOUSEEVENTF_WHEEL), wheel(dx, MOUSEEVENTF_HWHEEL)]
}

fn key_input(key: Key, down: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if is_extended(key) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key(key),
                wScan: 0,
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

fn virtual_key(key: Key) -> VIRTUAL_KEY {
    match key {
        Key::KeyA => VK_A,
        Key::KeyB => VK_B,
        Key::KeyC => VK_C,
        Key::KeyD => VK_D,
        Key::KeyE => VK_E,
        Key::KeyF => VK_F,
        Key::KeyG => VK_G,
        Key::KeyH => VK_H,
        Key::KeyI => VK_I,
        Key::KeyJ => VK_J,
        Key::KeyK => VK_K,
        Key::KeyL => VK_L,
        Key::KeyM => VK_M,
        Key::KeyN => VK_N,
        Key::KeyO => VK_O,
        Key::KeyP => VK_P,
        Key::KeyQ => VK_Q,
        Key::KeyR => VK_R,
        Key::KeyS => VK_S,
        Key::KeyT => VK_T,
        Key::KeyU => VK_U,
        Key::KeyV => VK_V,
        Key::KeyW => VK_W,
        Key::KeyX => VK_X,
        Key::KeyY => VK_Y,
        Key::KeyZ => VK_Z,
        Key::Digit0 => VK_0,
        Key::Digit1 => VK_1,
        Key::Digit2 => VK_2,
        Key::Digit3 => VK_3,
        Key::Digit4 => VK_4,
        Key::Digit5 => VK_5,
        Key::Digit6 => VK_6,
        Key::Digit7 => VK_7,
        Key::Digit8 => VK_8,
        Key::Digit9 => VK_9,
        Key::F1 => VK_F1,
        Key::F2 => VK_F2,
        Key::F3 => VK_F3,
        Key::F4 => VK_F4,
        Key::F5 => VK_F5,
        Key::F6 => VK_F6,
        Key::F7 => VK_F7,
        Key::F8 => VK_F8,
        Key::F9 => VK_F9,
        Key::F10 => VK_F10,
        Key::F11 => VK_F11,
        Key::F12 => VK_F12,
        Key::F13 => VK_F13,
        Key::F14 => VK_F14,
        Key::F15 => VK_F15,
        Key::F16 => VK_F16,
        Key::F17 => VK_F17,
        Key::F18 => VK_F18,
        Key::F19 => VK_F19,
        Key::F20 => VK_F20,
        Key::F21 => VK_F21,
        Key::F22 => VK_F22,
        Key::F23 => VK_F23,
        Key::F24 => VK_F24,
        Key::ArrowUp => VK_UP,
        Key::ArrowDown => VK_DOWN,
        Key::ArrowLeft => VK_LEFT,
        Key::ArrowRight => VK_RIGHT,
        Key::Home => VK_HOME,
        Key::End => VK_END,
        Key::PageUp => VK_PRIOR,
        Key::PageDown => VK_NEXT,
        Key::Insert => VK_INSERT,
        Key::Delete => VK_DELETE,
        Key::Backspace => VK_BACK,
        Key::Tab => VK_TAB,
        Key::Enter => VK_RETURN,
        Key::Escape => VK_ESCAPE,
        Key::Space => VK_SPACE,
        Key::Minus => VK_OEM_MINUS,
        Key::Equal => VK_OEM_PLUS,
        Key::Comma => VK_OEM_COMMA,
        Key::Period => VK_OEM_PERIOD,
        Key::Slash => VK_OEM_2,
        Key::Semicolon => VK_OEM_1,
        Key::BracketLeft => VK_OEM_4,
        Key::BracketRight => VK_OEM_6,
        Key::AudioVolumeUp => VK_VOLUME_UP,
        Key::AudioVolumeDown => VK_VOLUME_DOWN,
        Key::AudioVolumeMute => VK_VOLUME_MUTE,
        Key::MediaPlayPause => VK_MEDIA_PLAY_PAUSE,
        Key::MediaTrackNext => VK_MEDIA_NEXT_TRACK,
        Key::MediaTrackPrevious => VK_MEDIA_PREV_TRACK,
        Key::BrowserBack => VK_BROWSER_BACK,
        Key::BrowserForward => VK_BROWSER_FORWARD,
        Key::ControlLeft => VK_LCONTROL,
        Key::ShiftLeft => VK_LSHIFT,
        Key::AltLeft => VK_LMENU,
        Key::MetaLeft => VK_LWIN,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(input: INPUT) -> (i32, i32, i32, MOUSE_EVENT_FLAGS) {
        assert_eq!(input.r#type, INPUT_MOUSE);
        // SAFETY: a mouse input holds `mi`.
        let mi = unsafe { input.Anonymous.mi };
        (mi.dx, mi.dy, mi.mouseData as i32, mi.dwFlags)
    }

    fn keyboard(input: INPUT) -> (u16, KEYBD_EVENT_FLAGS) {
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        // SAFETY: a keyboard input holds `ki`.
        let ki = unsafe { input.Anonymous.ki };
        (ki.wVk.0, ki.dwFlags)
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
            (Key::Semicolon, 0xBA),
            (Key::Equal, 0xBB),
            (Key::Slash, 0xBF),
            (Key::BracketLeft, 0xDB),
            (Key::BracketRight, 0xDD),
            (Key::AudioVolumeUp, 0xAF),
            (Key::MediaPlayPause, 0xB3),
            (Key::BrowserBack, 0xA6),
            (Key::ControlLeft, 0xA2),
            (Key::ShiftLeft, 0xA0),
            (Key::AltLeft, 0xA4),
            (Key::MetaLeft, 0x5B),
        ] {
            assert_eq!(keyboard(key_input(key, true)).0, code, "{key:?}");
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
                keyboard(key_input(key, true)).1,
                KEYEVENTF_EXTENDEDKEY,
                "{key:?}"
            );
            assert_eq!(
                keyboard(key_input(key, false)).1,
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
            assert_eq!(keyboard(key_input(key, true)).1, KEYBD_EVENT_FLAGS(0));
            assert_eq!(keyboard(key_input(key, false)).1, KEYEVENTF_KEYUP);
        }
    }
}
