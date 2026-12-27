//! Sizes, turns and the cursor's picture, apart from any OS.

/// The largest picture sent.
const MAX: (u32, u32) = (1920, 1080);

/// How a screen is turned, clockwise. What is captured is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

/// The size of a screen as the user sees it.
pub fn upright((width, height): (u32, u32), turn: Turn) -> (u32, u32) {
    match turn {
        Turn::None | Turn::Half => (width, height),
        Turn::Quarter | Turn::ThreeQuarters => (height, width),
    }
}

/// The size to send, in even numbers.
pub fn fit(surface: (u32, u32), turn: Turn) -> (u32, u32) {
    let (width, height) = upright(surface, turn);
    let share = |most: u32, length: u32| f64::from(most) / f64::from(length);
    let scale = share(MAX.0, width).min(share(MAX.1, height)).min(1.0);
    let even = |length: u32| ((f64::from(length) * scale).round() as u32 & !1).max(2);
    (even(width), even(height))
}

/// Where on the captured surface a place of the picture comes from, both from
/// 0 to 1.
pub fn surface_at(turn: Turn, x: f32, y: f32) -> (f32, f32) {
    match turn {
        Turn::None => (x, y),
        Turn::Quarter => (y, 1.0 - x),
        Turn::Half => (1.0 - x, 1.0 - y),
        Turn::ThreeQuarters => (1.0 - y, x),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorKind {
    /// One bit a pixel: a mask to AND with the screen, then one to XOR.
    Monochrome,
    Color,
    /// An alpha of 255 means to XOR with the screen.
    MaskedColor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    /// 255 where the screen shows through inverted.
    pub invert: Vec<u8>,
}

/// Reads a cursor as Windows gives it, unless its sizes do not add up.
pub fn cursor(
    kind: CursorKind,
    width: u32,
    height: u32,
    pitch: u32,
    bytes: &[u8],
) -> Option<Cursor> {
    const CLEAR: [u8; 4] = [0; 4];
    let mono = kind == CursorKind::Monochrome;
    let (w, rows, pitch) = (width as usize, height as usize, pitch as usize);
    let row = if mono {
        w.div_ceil(8)
    } else {
        w.checked_mul(4)?
    };
    let height = if mono { height / 2 } else { height };
    if w == 0 || height == 0 || pitch < row || bytes.len() < pitch.checked_mul(rows)? {
        return None;
    }
    let (mut bgra, mut invert) = (vec![], vec![]);
    for y in 0..height as usize {
        for x in 0..w {
            let (color, inverted) = if mono {
                let bit = |row: usize| bytes[row * pitch + x / 8] << (x % 8) & 0x80 != 0;
                match (bit(y), bit(y + height as usize)) {
                    (false, false) => ([0, 0, 0, 255], false),
                    (false, true) => ([255; 4], false),
                    (true, inverted) => (CLEAR, inverted),
                }
            } else {
                let at = y * pitch + x * 4;
                let pixel: [u8; 4] = bytes[at..at + 4].try_into().ok()?;
                match (kind, pixel) {
                    (CursorKind::MaskedColor, [b, g, r, 0]) => ([b, g, r, 255], false),
                    (CursorKind::MaskedColor, [b, g, r, _]) => (CLEAR, [b, g, r] != [0; 3]),
                    _ => (pixel, false),
                }
            };
            bgra.extend(color);
            invert.push(if inverted { 255 } else { 0 });
        }
    }
    Some(Cursor {
        width,
        height,
        bgra,
        invert,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_is_shrunk_to_fit_in_its_own_shape() {
        for (surface, turn, size) in [
            ((1920, 1080), Turn::None, (1920, 1080)),
            ((3840, 2160), Turn::None, (1920, 1080)),
            ((2560, 1600), Turn::None, (1728, 1080)),
            ((1366, 768), Turn::Half, (1366, 768)),
            // A colour is shared by two pixels each way.
            ((1365, 767), Turn::None, (1364, 766)),
            ((1920, 1080), Turn::Quarter, (608, 1080)),
            ((1920, 1080), Turn::ThreeQuarters, (608, 1080)),
            ((3440, 1440), Turn::None, (1920, 804)),
        ] {
            assert_eq!(fit(surface, turn), size, "{surface:?} {turn:?}");
        }
    }

    #[test]
    fn a_turned_screen_is_read_the_right_way_round() {
        // Where the top left and the top right of the picture come from.
        for (turn, left, right) in [
            (Turn::None, (0.0, 0.0), (1.0, 0.0)),
            (Turn::Quarter, (0.0, 1.0), (0.0, 0.0)),
            (Turn::Half, (1.0, 1.0), (0.0, 1.0)),
            (Turn::ThreeQuarters, (1.0, 0.0), (1.0, 1.0)),
        ] {
            assert_eq!(surface_at(turn, 0.0, 0.0), left, "{turn:?}");
            assert_eq!(surface_at(turn, 1.0, 0.0), right, "{turn:?}");
        }
    }

    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    #[test]
    fn a_monochrome_cursor_is_black_white_clear_or_inverting() {
        // AND, then XOR; the pitch is longer than a row.
        let bytes = [0b0011_0000, 0xff, 0b0101_0000, 0xff];
        let cursor = cursor(CursorKind::Monochrome, 4, 2, 2, &bytes).unwrap();
        assert_eq!((cursor.width, cursor.height), (4, 1));
        let expected = [[0, 0, 0, 255], [255, 255, 255, 255], CLEAR, CLEAR];
        assert_eq!(cursor.bgra, expected.concat());
        assert_eq!(cursor.invert, [0, 0, 0, 255]);
    }

    #[test]
    fn a_colour_cursor_keeps_its_transparency() {
        let bytes = [1, 2, 3, 128, 4, 5, 6, 0, 9, 9, 9, 9];
        let cursor = cursor(CursorKind::Color, 2, 1, 12, &bytes).unwrap();
        assert_eq!(cursor.bgra, bytes[..8]);
        assert_eq!(cursor.invert, [0, 0]);
    }

    #[test]
    fn a_masked_cursor_covers_inverts_or_leaves_alone() {
        let bytes = [1, 2, 3, 0, 255, 255, 255, 255, 0, 0, 0, 255];
        let cursor = cursor(CursorKind::MaskedColor, 3, 1, 12, &bytes).unwrap();
        assert_eq!(cursor.bgra, [[1, 2, 3, 255], CLEAR, CLEAR].concat());
        assert_eq!(cursor.invert, [0, 255, 0]);
    }

    #[test]
    fn a_cursor_that_makes_no_sense_is_none() {
        for (kind, width, height, pitch, length) in [
            (CursorKind::Color, 2, 2, 8, 15),
            (CursorKind::Color, 2, 1, 4, 100),
            (CursorKind::Color, 0, 1, 4, 4),
            (CursorKind::Color, 1, 0, 4, 4),
            (CursorKind::Monochrome, 9, 2, 1, 100),
            (CursorKind::Monochrome, 8, 1, 1, 100),
            (CursorKind::Color, u32::MAX, u32::MAX, u32::MAX, 4),
        ] {
            let bytes = vec![0; length];
            assert!(
                cursor(kind, width, height, pitch, &bytes).is_none(),
                "{kind:?} {width}x{height}"
            );
        }
    }
}
