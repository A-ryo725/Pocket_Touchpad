//! What of the trial needs no Windows, so that it can be tested anywhere.

/// Where a screen is on the desktop, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Right of every screen, level with the top of the one there, so that they
/// touch. Windows moves a screen that touches none.
pub fn right_of(screens: &[Screen]) -> (i32, i32) {
    screens
        .iter()
        .map(|screen| (screen.x + screen.width as i32, screen.y))
        .max_by_key(|&(right, top)| (right, -top))
        .unwrap_or((0, 0))
}

/// 100 pixels in from each corner, and the middle.
pub fn touch_points(width: u32, height: u32) -> [(&'static str, (i32, i32)); 5] {
    let (w, h) = (width as i32, height as i32);
    [
        ("左上", (100, 100)),
        ("右上", (w - 100, 100)),
        ("左下", (100, h - 100)),
        ("右下", (w - 100, h - 100)),
        ("中央", (w / 2, h / 2)),
    ]
}

/// A position on the desktop, counted from its top left corner instead of the
/// main screen's, which is what injected pointers take.
pub fn relative(at: (i32, i32), origin: (i32, i32)) -> (i32, i32) {
    (at.0 - origin.0, at.1 - origin.1)
}

/// Why the virtual screen is not to be taken away, given where the screens are
/// that would stay.
pub fn detach_refusal(staying: &[(i32, i32)]) -> Option<&'static str> {
    if staying.is_empty() {
        Some("画面が仮想モニターしかないので、外しません。")
    } else if !staying.contains(&(0, 0)) {
        Some("仮想モニターがメインの画面になっています。Windowsの設定で、ほかの画面をメインにしてから外してください。")
    } else {
        None
    }
}

/// The modes that are still referred to, renumbered.
pub struct Kept<M> {
    pub modes: Vec<M>,
    from: Vec<u32>,
}

impl<M: Copy> Kept<M> {
    pub fn new() -> Self {
        Self {
            modes: Vec::new(),
            from: Vec::new(),
        }
    }

    /// The new number of mode `index` of `all`. A number that is none stays.
    pub fn take(&mut self, all: &[M], index: u32) -> u32 {
        let Some(&mode) = all.get(index as usize) else {
            return index;
        };
        let at = self.from.iter().position(|&from| from == index);
        at.unwrap_or_else(|| {
            self.from.push(index);
            self.modes.push(mode);
            self.modes.len() - 1
        }) as u32
    }
}

/// Whether a list of hardware ids, each ended by a zero, holds `id`.
pub fn has_id(list: &[u16], id: &str) -> bool {
    list.split(|&unit| unit == 0)
        .any(|one| String::from_utf16_lossy(one).eq_ignore_ascii_case(id))
}

/// What `install` leaves behind, so that `uninstall` removes that and no more.
#[derive(Debug, Default, PartialEq)]
pub struct Marker {
    /// The instance id of the device that was made.
    pub device: Option<String>,
    /// Copies of the same INF that Windows held before, which are not ours.
    pub before: Vec<String>,
}

impl Marker {
    pub fn to_text(&self) -> String {
        let device = self.device.iter().map(|id| format!("device={id}\n"));
        let before = self.before.iter().map(|inf| format!("before={inf}\n"));
        device.chain(before).collect()
    }

    pub fn from_text(text: &str) -> Self {
        let mut marker = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            match name {
                "device" => marker.device = Some(value.into()),
                "before" => marker.before.push(value.into()),
                _ => {}
            }
        }
        marker
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: i32, y: i32, width: u32, height: u32) -> Screen {
        Screen {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_new_screen_goes_right_of_all_others() {
        assert_eq!(right_of(&[]), (0, 0));
        assert_eq!(right_of(&[screen(0, 0, 1920, 1080)]), (1920, 0));
        let left_and_above = [screen(0, 0, 1920, 1080), screen(-1280, -200, 1280, 720)];
        assert_eq!(right_of(&left_and_above), (1920, 0));
        let second = [screen(0, 0, 1920, 1080), screen(1920, 300, 2560, 1440)];
        assert_eq!(right_of(&second), (4480, 300));
        let stacked = [screen(0, 0, 1920, 1080), screen(0, -1080, 1920, 1080)];
        assert_eq!(right_of(&stacked), (1920, -1080));
    }

    #[test]
    fn touches_are_in_from_the_corners_and_in_the_middle() {
        let points = touch_points(1440, 1080).map(|(_, at)| at);
        assert_eq!(
            points,
            [(100, 100), (1340, 100), (100, 980), (1340, 980), (720, 540)]
        );
    }

    #[test]
    fn injected_positions_count_from_the_corner_of_the_desktop() {
        assert_eq!(relative((100, 100), (0, 0)), (100, 100));
        assert_eq!(relative((2020, 100), (-1280, -200)), (3300, 300));
        assert_eq!(relative((-1180, 100), (-1440, 0)), (260, 100));
    }

    #[test]
    fn the_last_or_the_main_screen_is_not_taken_away() {
        assert!(detach_refusal(&[]).is_some());
        assert!(detach_refusal(&[(-1920, 0)]).is_some());
        assert_eq!(detach_refusal(&[(-1920, 0), (0, 0)]), None);
    }

    #[test]
    fn modes_left_behind_are_dropped_and_shared_ones_stay_shared() {
        let all = ['a', 'b', 'c', 'd'];
        let mut kept = Kept::new();
        let numbers = [2, 3, 2, u32::MAX, 0].map(|index| kept.take(&all, index));
        assert_eq!(numbers, [0, 1, 0, u32::MAX, 2]);
        assert_eq!(kept.modes, ['c', 'd', 'a']);
    }

    #[test]
    fn a_hardware_id_is_found_whatever_its_case() {
        let list: Vec<u16> = "ROOT\\MTTVDD\0Other\0\0".encode_utf16().collect();
        assert!(has_id(&list, "Root\\MttVDD"));
        assert!(!has_id(&list, "MttVDD"));
        assert!(!has_id(&[0, 0], "Root\\MttVDD"));
    }

    #[test]
    fn the_marker_is_read_back() {
        let marker = Marker {
            device: Some("ROOT\\DISPLAY\\0000".into()),
            before: vec!["oem3.inf".into(), "oem7.inf".into()],
        };
        assert_eq!(Marker::from_text(&marker.to_text()), marker);
        assert_eq!(Marker::from_text(""), Marker::default());
    }
}
