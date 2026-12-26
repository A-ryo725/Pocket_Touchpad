//! What of the trial needs no Windows, so that it can be tested anywhere.

use std::fmt;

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

/// A frequency as Windows tells it, equal to any other way of writing it.
#[derive(Clone, Copy, Debug)]
pub struct Rate(pub u32, pub u32);

impl PartialEq for Rate {
    fn eq(&self, other: &Self) -> bool {
        match (self.1, other.1) {
            (0, _) | (_, 0) => (self.0, self.1) == (other.0, other.1),
            _ => u64::from(self.0) * u64::from(other.1) == u64::from(other.0) * u64::from(self.1),
        }
    }
}

impl fmt::Display for Rate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.1 {
            0 => write!(f, "指定なし"),
            _ => write!(f, "{:.3}Hz", f64::from(self.0) / f64::from(self.1)),
        }
    }
}

/// The signal that goes to a monitor, from its target mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Signal {
    pub pixel_rate: u64,
    pub h_sync: Rate,
    pub v_sync: Rate,
    pub active: (u32, u32),
    pub total: (u32, u32),
    pub scan_line: i32,
}

/// How a screen is set: what of the owner's screens must not change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setting {
    /// Which monitor it is: the adapter and the target.
    pub monitor: (u64, u32),
    pub at: Screen,
    pub pixel_format: i32,
    pub rotation: i32,
    pub scaling: i32,
    pub refresh: Rate,
    pub scan_line: i32,
    pub signal: Option<Signal>,
}

/// What became different between two lists of screens and their names, one line
/// for each screen. Nothing if all are set as they were.
pub fn changes(before: &[(String, Setting)], after: &[(String, Setting)]) -> Vec<String> {
    let find = |screens: &[(String, Setting)], monitor| {
        screens
            .iter()
            .find(|(_, setting)| setting.monitor == monitor)
            .map(|&(_, setting)| setting)
    };
    let new = after
        .iter()
        .filter(|(_, now)| find(before, now.monitor).is_none())
        .map(|(name, _)| format!("画面 {name}: 増えました"));
    before
        .iter()
        .filter_map(|(name, was)| {
            let Some(now) = find(after, was.monitor) else {
                return Some(format!("画面 {name}: なくなりました"));
            };
            let what = differences(was, &now);
            (!what.is_empty()).then(|| format!("画面 {name}: {}", what.join("、")))
        })
        .chain(new)
        .collect()
}

fn differences(was: &Setting, now: &Setting) -> Vec<String> {
    let place = |s: Screen| format!("({}, {}) {}x{}", s.x, s.y, s.width, s.height);
    let mut what = Vec::new();
    let mut note = |changed: bool, name: &str, was: String, now: String| {
        if changed {
            what.push(format!("{name} {was} → {now}"));
        }
    };
    note(
        was.at != now.at,
        "位置と大きさ",
        place(was.at),
        place(now.at),
    );
    note(
        was.refresh != now.refresh,
        "リフレッシュレート",
        was.refresh.to_string(),
        now.refresh.to_string(),
    );
    note(
        was.rotation != now.rotation,
        "向き",
        was.rotation.to_string(),
        now.rotation.to_string(),
    );
    note(
        was.scaling != now.scaling,
        "拡大縮小",
        was.scaling.to_string(),
        now.scaling.to_string(),
    );
    note(
        was.pixel_format != now.pixel_format,
        "色の形式",
        was.pixel_format.to_string(),
        now.pixel_format.to_string(),
    );
    note(
        was.scan_line != now.scan_line,
        "走査方式",
        was.scan_line.to_string(),
        now.scan_line.to_string(),
    );
    note(
        was.signal != now.signal,
        "画面への信号",
        format!("{:?}", was.signal),
        format!("{:?}", now.signal),
    );
    what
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

    fn main_screen() -> (String, Setting) {
        let signal = Signal {
            pixel_rate: 325_080_000,
            h_sync: Rate(157_500, 1),
            v_sync: Rate(144, 1),
            active: (1920, 1080),
            total: (2000, 1125),
            scan_line: 1,
        };
        let setting = Setting {
            monitor: (7, 0),
            at: screen(0, 0, 1920, 1080),
            pixel_format: 4,
            rotation: 1,
            scaling: 1,
            refresh: Rate(144, 1),
            scan_line: 1,
            signal: Some(signal),
        };
        ("A".into(), setting)
    }

    fn after_changing(change: impl FnOnce(&mut Setting)) -> Vec<String> {
        let mut now = main_screen();
        change(&mut now.1);
        changes(&[main_screen()], &[now])
    }

    fn assert_one_change(change: impl FnOnce(&mut Setting), of: &str) {
        let found = after_changing(change);
        assert!(found.len() == 1 && found[0].contains(of), "{of}: {found:?}");
    }

    #[test]
    fn a_screen_set_as_before_is_no_change() {
        assert_eq!(after_changing(|_| {}), [""; 0]);
        assert_eq!(after_changing(|s| s.refresh = Rate(144_000, 1000)), [""; 0]);
    }

    #[test]
    fn another_refresh_rate_rotation_or_position_is_each_a_change() {
        assert_one_change(|s| s.refresh = Rate(60, 1), "リフレッシュレート");
        assert_one_change(|s| s.rotation = 2, "向き");
        assert_one_change(|s| s.at.x = -1920, "位置と大きさ");
        assert_one_change(|s| s.at.height = 1200, "位置と大きさ");
        assert_one_change(|s| s.scaling = 3, "拡大縮小");
        assert_one_change(|s| s.pixel_format = 3, "色の形式");
        assert_one_change(|s| s.scan_line = 2, "走査方式");
        assert_one_change(|s| s.signal = None, "画面への信号");
        assert_one_change(
            |s| s.signal.as_mut().unwrap().v_sync = Rate(60_000, 1001),
            "画面への信号",
        );
    }

    #[test]
    fn a_screen_that_came_or_went_is_a_change() {
        let mut other = main_screen();
        (other.0, other.1.monitor) = ("B".into(), (7, 1));
        let both = [main_screen(), other];
        assert_eq!(changes(&both, &both[..1]), ["画面 B: なくなりました"]);
        assert_eq!(changes(&both[..1], &both), ["画面 B: 増えました"]);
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
