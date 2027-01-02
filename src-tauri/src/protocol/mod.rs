//! Binary frames between the phone and the PC. All integers are Little Endian.
//! Must match `src-mobile/src/protocol.ts`.

pub mod screen;

use crate::config::{LAYOUTS, MAX_ROLES, SLOTS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonState {
    Up,
    Down,
    Click,
}

/// A three finger gesture, numbered as `0x04` sends it. 0 is the pinch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    SwipeUp = 1,
    SwipeDown,
    SwipeLeft,
    SwipeRight,
    Tap,
}

impl Gesture {
    pub const ALL: [Self; 5] = [
        Self::SwipeUp,
        Self::SwipeDown,
        Self::SwipeLeft,
        Self::SwipeRight,
        Self::Tap,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PenPhase {
    /// Out of reach, or lifted off a tablet that cannot see a pen in the air.
    Leave,
    Hover,
    Contact,
}

/// Where the pen is. `x` and `y` run from 0 to 65535 across the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PenSample {
    pub phase: PenPhase,
    pub x: u16,
    pub y: u16,
    /// 1 to 1024 in contact, otherwise 0.
    pub pressure: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchPhase {
    /// Lifted off.
    Up,
    Down,
    Move,
    /// Taken back, as a palm is: it was not meant.
    Cancel,
}

/// How many fingers can touch at once.
pub const MAX_TOUCHES: usize = 10;

/// Where one finger is. `x` and `y` run from 0 to 65535 across the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TouchSample {
    /// Which finger, less than `MAX_TOUCHES`.
    pub id: u8,
    pub phase: TouchPhase,
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientEvent {
    Move {
        dx: i16,
        dy: i16,
    },
    Button {
        button: MouseButton,
        state: ButtonState,
    },
    Scroll {
        dx: i16,
        dy: i16,
    },
    /// ln(finger spacing now / spacing last sent) x 1000; positive zooms in.
    Pinch {
        value: i16,
    },
    Gesture {
        gesture: Gesture,
    },
    Pong {
        timestamp: u32,
    },
    Shortcut {
        id: u16,
    },
    Pen(PenSample),
    Touch(TouchSample),
    /// A button of a deck layout; the PC knows what keys it stands for.
    DeckButton {
        layout: u8,
        slot: u8,
        down: bool,
    },
    /// The dial turned while doing `role`; positive is to the right.
    Dial {
        layout: u8,
        role: u8,
        steps: i16,
    },
    /// The centre of the dial was tapped to switch layouts.
    DialCenter {
        layout: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Empty,
    UnknownType,
    Length,
    Value,
}

const MOVE: u8 = 0x01;
const BUTTON: u8 = 0x02;
const SCROLL: u8 = 0x03;
const GESTURE: u8 = 0x04;
const PING: u8 = 0x05;
const SHORTCUT: u8 = 0x06;
/// 0x07 is the config, which is sent as text.
const PEN: u8 = 0x08;
/// 0x09 is the video's setup, which is sent as text.
const TOUCH: u8 = 0x0A;
const DECK_BUTTON: u8 = 0x0B;
const DIAL: u8 = 0x0C;
const DIAL_CENTER: u8 = 0x0D;
/// The most steps one frame of the dial turns, either way.
pub const MAX_STEPS: i16 = 32;
const MAX_PRESSURE: u16 = 1024;
/// The longest frame.
const MAX_FRAME: usize = 8;
/// The gesture id of a pinch.
const PINCH: u8 = 0;

pub fn decode(frame: &[u8]) -> Result<ClientEvent, DecodeError> {
    let (&kind, payload) = frame.split_first().ok_or(DecodeError::Empty)?;
    match kind {
        MOVE => {
            let (dx, dy) = motion(payload)?;
            Ok(ClientEvent::Move { dx, dy })
        }
        SCROLL => {
            let (dx, dy) = motion(payload)?;
            Ok(ClientEvent::Scroll { dx, dy })
        }
        BUTTON => {
            let [button, state] = exact(payload)?;
            let button = match button {
                0 => MouseButton::Left,
                1 => MouseButton::Right,
                2 => MouseButton::Middle,
                3 => MouseButton::Back,
                4 => MouseButton::Forward,
                _ => return Err(DecodeError::Value),
            };
            let state = match state {
                0 => ButtonState::Up,
                1 => ButtonState::Down,
                2 => ButtonState::Click,
                _ => return Err(DecodeError::Value),
            };
            Ok(ClientEvent::Button { button, state })
        }
        GESTURE => {
            let [id, lo, hi] = exact(payload)?;
            let value = i16::from_le_bytes([lo, hi]);
            if id == PINCH {
                return Ok(ClientEvent::Pinch { value });
            }
            match Gesture::ALL.into_iter().find(|&g| g as u8 == id) {
                Some(gesture) if value == 0 => Ok(ClientEvent::Gesture { gesture }),
                _ => Err(DecodeError::Value),
            }
        }
        PING => Ok(ClientEvent::Pong {
            timestamp: u32::from_le_bytes(exact(payload)?),
        }),
        SHORTCUT => Ok(ClientEvent::Shortcut {
            id: u16::from_le_bytes(exact(payload)?),
        }),
        PEN => {
            let [phase, x0, x1, y0, y1, p0, p1] = exact(payload)?;
            let pressure = u16::from_le_bytes([p0, p1]);
            let phase = match (phase, pressure) {
                (0, 0) => PenPhase::Leave,
                (1, 0) => PenPhase::Hover,
                (2, 1..=MAX_PRESSURE) => PenPhase::Contact,
                _ => return Err(DecodeError::Value),
            };
            Ok(ClientEvent::Pen(PenSample {
                phase,
                x: u16::from_le_bytes([x0, x1]),
                y: u16::from_le_bytes([y0, y1]),
                pressure,
            }))
        }
        TOUCH => {
            let [id, phase, x0, x1, y0, y1] = exact(payload)?;
            if usize::from(id) >= MAX_TOUCHES {
                return Err(DecodeError::Value);
            }
            let phase = match phase {
                0 => TouchPhase::Up,
                1 => TouchPhase::Down,
                2 => TouchPhase::Move,
                3 => TouchPhase::Cancel,
                _ => return Err(DecodeError::Value),
            };
            Ok(ClientEvent::Touch(TouchSample {
                id,
                phase,
                x: u16::from_le_bytes([x0, x1]),
                y: u16::from_le_bytes([y0, y1]),
            }))
        }
        DECK_BUTTON => {
            let [layout, slot, state] = exact(payload)?;
            if usize::from(layout) >= LAYOUTS || usize::from(slot) >= SLOTS || state > 1 {
                return Err(DecodeError::Value);
            }
            Ok(ClientEvent::DeckButton {
                layout,
                slot,
                down: state == 1,
            })
        }
        DIAL => {
            let [layout, role, lo, hi] = exact(payload)?;
            let steps = i16::from_le_bytes([lo, hi]);
            // `abs` would overflow on `i16::MIN`.
            if usize::from(layout) >= LAYOUTS
                || usize::from(role) >= MAX_ROLES
                || !(1..=MAX_STEPS.unsigned_abs()).contains(&steps.unsigned_abs())
            {
                return Err(DecodeError::Value);
            }
            Ok(ClientEvent::Dial {
                layout,
                role,
                steps,
            })
        }
        DIAL_CENTER => {
            let [layout] = exact(payload)?;
            if usize::from(layout) >= LAYOUTS {
                return Err(DecodeError::Value);
            }
            Ok(ClientEvent::DialCenter { layout })
        }
        _ => Err(DecodeError::UnknownType),
    }
}

/// The frame is the first `len` bytes of the returned buffer.
pub fn encode(ev: &ClientEvent) -> ([u8; MAX_FRAME], usize) {
    let (kind, payload, len) = match *ev {
        ClientEvent::Move { dx, dy } => (MOVE, pair(dx, dy), 5),
        ClientEvent::Scroll { dx, dy } => (SCROLL, pair(dx, dy), 5),
        ClientEvent::Button { button, state } => (BUTTON, [button as u8, state as u8, 0, 0], 3),
        ClientEvent::Pinch { value } => {
            let [lo, hi] = value.to_le_bytes();
            (GESTURE, [PINCH, lo, hi, 0], 4)
        }
        ClientEvent::Gesture { gesture } => (GESTURE, [gesture as u8, 0, 0, 0], 4),
        ClientEvent::Pong { timestamp } => (PING, timestamp.to_le_bytes(), 5),
        ClientEvent::Shortcut { id } => {
            let [lo, hi] = id.to_le_bytes();
            (SHORTCUT, [lo, hi, 0, 0], 3)
        }
        ClientEvent::Pen(sample) => {
            let [x0, x1] = sample.x.to_le_bytes();
            let [y0, y1] = sample.y.to_le_bytes();
            let [p0, p1] = sample.pressure.to_le_bytes();
            return ([PEN, sample.phase as u8, x0, x1, y0, y1, p0, p1], 8);
        }
        ClientEvent::Touch(sample) => {
            let [x0, x1] = sample.x.to_le_bytes();
            let [y0, y1] = sample.y.to_le_bytes();
            let phase = sample.phase as u8;
            return ([TOUCH, sample.id, phase, x0, x1, y0, y1, 0], 7);
        }
        ClientEvent::DeckButton { layout, slot, down } => {
            (DECK_BUTTON, [layout, slot, u8::from(down), 0], 4)
        }
        ClientEvent::Dial {
            layout,
            role,
            steps,
        } => {
            let [lo, hi] = steps.to_le_bytes();
            (DIAL, [layout, role, lo, hi], 5)
        }
        ClientEvent::DialCenter { layout } => (DIAL_CENTER, [layout, 0, 0, 0], 2),
    };
    let [a, b, c, d] = payload;
    ([kind, a, b, c, d, 0, 0, 0], len)
}

fn exact<const N: usize>(payload: &[u8]) -> Result<[u8; N], DecodeError> {
    payload.try_into().map_err(|_| DecodeError::Length)
}

fn motion(payload: &[u8]) -> Result<(i16, i16), DecodeError> {
    let [a, b, c, d] = exact(payload)?;
    Ok((i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])))
}

fn pair(dx: i16, dy: i16) -> [u8; 4] {
    let [a, b] = dx.to_le_bytes();
    let [c, d] = dy.to_le_bytes();
    [a, b, c, d]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_event() -> Vec<ClientEvent> {
        let mut all = Vec::new();
        for (dx, dy) in [
            (0, 0),
            (i16::MIN, i16::MAX),
            (i16::MAX, i16::MIN),
            (-1, 300),
        ] {
            all.push(ClientEvent::Move { dx, dy });
            all.push(ClientEvent::Scroll { dx, dy });
        }
        for button in [
            MouseButton::Left,
            MouseButton::Right,
            MouseButton::Middle,
            MouseButton::Back,
            MouseButton::Forward,
        ] {
            for state in [ButtonState::Up, ButtonState::Down, ButtonState::Click] {
                all.push(ClientEvent::Button { button, state });
            }
        }
        for timestamp in [0, 1, u32::MAX] {
            all.push(ClientEvent::Pong { timestamp });
        }
        for id in [0, 258, u16::MAX] {
            all.push(ClientEvent::Shortcut { id });
        }
        for value in [0, 693, -693, i16::MIN, i16::MAX] {
            all.push(ClientEvent::Pinch { value });
        }
        for gesture in Gesture::ALL {
            all.push(ClientEvent::Gesture { gesture });
        }
        for (phase, x, y, pressure) in [
            (PenPhase::Leave, 0, u16::MAX, 0),
            (PenPhase::Hover, u16::MAX, 0, 0),
            (PenPhase::Contact, 0x8000, 1, 1),
            (PenPhase::Contact, 1, 0x8000, 1024),
        ] {
            all.push(ClientEvent::Pen(PenSample {
                phase,
                x,
                y,
                pressure,
            }));
        }
        for (id, phase, x, y) in [
            (0, TouchPhase::Up, 0, u16::MAX),
            (1, TouchPhase::Down, u16::MAX, 0),
            (2, TouchPhase::Move, 0, 0),
            (9, TouchPhase::Cancel, u16::MAX, u16::MAX),
        ] {
            all.push(ClientEvent::Touch(TouchSample { id, phase, x, y }));
        }
        for (layout, slot, down) in [(0, 0, true), (2, 11, false)] {
            all.push(ClientEvent::DeckButton { layout, slot, down });
        }
        for (layout, role, steps) in [(0, 0, 1), (2, 3, -32), (1, 2, 32)] {
            all.push(ClientEvent::Dial {
                layout,
                role,
                steps,
            });
        }
        for layout in 0..LAYOUTS as u8 {
            all.push(ClientEvent::DialCenter { layout });
        }
        all
    }

    #[test]
    fn round_trips_every_type() {
        for ev in every_event() {
            let (buf, len) = encode(&ev);
            assert_eq!(decode(&buf[..len]), Ok(ev), "{ev:?}");
        }
    }

    #[test]
    fn exact_bytes_are_little_endian() {
        let cases: [(&[u8], ClientEvent); 15] = [
            (&[4, 0, 0xb5, 0x02], ClientEvent::Pinch { value: 693 }),
            (&[4, 0, 0x00, 0x80], ClientEvent::Pinch { value: i16::MIN }),
            (
                &[4, 5, 0, 0],
                ClientEvent::Gesture {
                    gesture: Gesture::Tap,
                },
            ),
            (
                &[1, 0xff, 0xff, 0x2c, 0x01],
                ClientEvent::Move { dx: -1, dy: 300 },
            ),
            (
                &[2, 1, 2],
                ClientEvent::Button {
                    button: MouseButton::Right,
                    state: ButtonState::Click,
                },
            ),
            (
                &[2, 3, 2],
                ClientEvent::Button {
                    button: MouseButton::Back,
                    state: ButtonState::Click,
                },
            ),
            (
                &[2, 4, 2],
                ClientEvent::Button {
                    button: MouseButton::Forward,
                    state: ButtonState::Click,
                },
            ),
            (
                &[3, 0x00, 0x80, 0xff, 0x7f],
                ClientEvent::Scroll {
                    dx: i16::MIN,
                    dy: i16::MAX,
                },
            ),
            (
                &[5, 0x04, 0x03, 0x02, 0x01],
                ClientEvent::Pong {
                    timestamp: 0x0102_0304,
                },
            ),
            (&[6, 0x02, 0x01], ClientEvent::Shortcut { id: 0x0102 }),
            (
                &[8, 2, 0x34, 0x12, 0xff, 0xff, 0x00, 0x04],
                ClientEvent::Pen(PenSample {
                    phase: PenPhase::Contact,
                    x: 0x1234,
                    y: 65535,
                    pressure: 1024,
                }),
            ),
            (
                &[0x0a, 9, 1, 0x34, 0x12, 0xff, 0xff],
                ClientEvent::Touch(TouchSample {
                    id: 9,
                    phase: TouchPhase::Down,
                    x: 0x1234,
                    y: 65535,
                }),
            ),
            (
                &[0x0b, 2, 11, 1],
                ClientEvent::DeckButton {
                    layout: 2,
                    slot: 11,
                    down: true,
                },
            ),
            (
                &[0x0c, 1, 3, 0xe0, 0xff],
                ClientEvent::Dial {
                    layout: 1,
                    role: 3,
                    steps: -32,
                },
            ),
            (&[0x0d, 2], ClientEvent::DialCenter { layout: 2 }),
        ];
        for (bytes, ev) in cases {
            assert_eq!(decode(bytes), Ok(ev));
            let (buf, len) = encode(&ev);
            assert_eq!(&buf[..len], bytes);
        }
    }

    #[test]
    fn rejects_empty_and_wrong_lengths() {
        assert_eq!(decode(&[]), Err(DecodeError::Empty));
        for ev in every_event() {
            let (buf, len) = encode(&ev);
            assert_eq!(decode(&buf[..len - 1]), Err(DecodeError::Length), "{ev:?}");
            let mut long = buf[..len].to_vec();
            long.push(0);
            assert_eq!(decode(&long), Err(DecodeError::Length), "{ev:?}");
        }
    }

    #[test]
    fn rejects_unknown_types_and_bad_values() {
        for kind in [0x00, 0x07, 0xff] {
            assert_eq!(decode(&[kind, 0, 0]), Err(DecodeError::UnknownType));
        }
        assert_eq!(decode(&[2, 5, 0]), Err(DecodeError::Value));
        assert_eq!(decode(&[2, 0xff, 0]), Err(DecodeError::Value));
        assert_eq!(decode(&[2, 0, 3]), Err(DecodeError::Value));
    }

    #[test]
    fn a_pen_presses_in_contact_only_and_no_harder_than_1024() {
        for bad in [
            [8, 3, 0, 0, 0, 0, 0, 0],
            [8, 2, 0, 0, 0, 0, 0, 0],
            [8, 2, 0, 0, 0, 0, 1, 4],
            [8, 1, 0, 0, 0, 0, 1, 0],
            [8, 0, 0, 0, 0, 0, 1, 0],
        ] {
            assert_eq!(decode(&bad), Err(DecodeError::Value), "{bad:?}");
        }
    }

    #[test]
    fn a_touch_is_one_of_ten_fingers_in_one_of_four_phases() {
        assert_eq!(MAX_TOUCHES, 10);
        for bad in [
            [0x0a, 10, 1, 0, 0, 0, 0],
            [0x0a, 0xff, 1, 0, 0, 0, 0],
            [0x0a, 0, 4, 0, 0, 0, 0],
            [0x0a, 0, 0xff, 0, 0, 0, 0],
        ] {
            assert_eq!(decode(&bad), Err(DecodeError::Value), "{bad:?}");
        }
    }

    #[test]
    fn the_deck_has_three_layouts_of_twelve_buttons_and_four_roles() {
        for bad in [
            &[0x0b, 3, 0, 1][..],
            &[0x0b, 0, 12, 1],
            &[0x0b, 0, 0, 2],
            &[0x0c, 3, 0, 1, 0],
            &[0x0c, 0, 4, 1, 0],
            &[0x0c, 0, 0, 0, 0],
            &[0x0c, 0, 0, 33, 0],
            &[0x0c, 0, 0, 0xdf, 0xff],
            &[0x0c, 0, 0, 0, 0x80],
            &[0x0d, 3],
        ] {
            assert_eq!(decode(bad), Err(DecodeError::Value), "{bad:?}");
        }
    }

    #[test]
    fn gestures_are_numbered_one_to_five_and_carry_no_value() {
        assert_eq!(Gesture::ALL.map(|g| g as u8), [1, 2, 3, 4, 5]);
        for id in [6, 0xff] {
            assert_eq!(decode(&[4, id, 0, 0]), Err(DecodeError::Value));
        }
        for id in 1..=5 {
            assert_eq!(decode(&[4, id, 1, 0]), Err(DecodeError::Value));
            assert_eq!(decode(&[4, id, 0, 1]), Err(DecodeError::Value));
        }
    }
}
