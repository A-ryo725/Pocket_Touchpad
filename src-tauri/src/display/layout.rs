//! Sizes and places of screens, and whether they are still set as they were.

use std::fmt;

use super::{Area, Size};

/// What the extra monitor can be, all at 60Hz. None is larger than what is
/// sent, so that nothing is scaled down.
pub const SIZES: [Size; 6] = [
    size(1440, 1080),
    size(1544, 1080),
    size(1616, 1080),
    size(1728, 1080),
    size(1920, 1080),
    size(1920, 888),
];

const fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

/// The one of `sizes` whose shape is closest to that of `view`. Long side by
/// short side, so that a tablet held upright still gets a wide monitor.
pub fn nearest(view: Size, sizes: &[Size]) -> Option<Size> {
    let shape = |s: Size| f64::from(s.width.max(s.height)) / f64::from(s.width.min(s.height));
    let off = |s: &Size| (shape(*s) - shape(view)).abs();
    sizes
        .iter()
        .copied()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
}

/// Where a new screen of this size goes: where it was last, if it still fits
/// there, and otherwise right of the others.
pub fn place(size: Size, others: &[Area], remembered: Option<(i32, i32)>) -> (i32, i32) {
    let fits = |&(x, y): &(i32, i32)| {
        // How far the two reach into each other, across and down.
        let into = |other: &Area| {
            (
                shared((x, size.width), (other.x, other.width)),
                shared((y, size.height), (other.y, other.height)),
            )
        };
        let covers = |other| matches!(into(other), (1.., 1..));
        // A corner alone is not enough: the pointer could not get across.
        let touches = |other| matches!(into(other), (0, 1..) | (1.., 0));
        !others.iter().any(covers) && others.iter().any(touches)
    };
    remembered.filter(fits).unwrap_or_else(|| right_of(others))
}

/// The length two stretches have in common: below zero if they are apart.
fn shared(a: (i32, u32), b: (i32, u32)) -> i64 {
    let end = |(from, length): (i32, u32)| i64::from(from) + i64::from(length);
    end(a).min(end(b)) - i64::from(a.0.max(b.0))
}

/// Right of every screen, level with the top of the one there, so that they
/// touch. Windows moves a screen that touches none.
fn right_of(screens: &[Area]) -> (i32, i32) {
    screens
        .iter()
        .map(|screen| (screen.x + screen.width as i32, screen.y))
        .max_by_key(|&(right, top)| (right, -top))
        .unwrap_or((0, 0))
}

/// The corner that is to be (0, 0), which makes its screen the main one, once
/// only `staying` are left.
pub fn new_origin(staying: &[Area]) -> (i32, i32) {
    let away = |&(x, y): &(i32, i32)| i64::from(x).pow(2) + i64::from(y).pow(2);
    staying
        .iter()
        .map(|screen| (screen.x, screen.y))
        .min_by_key(away)
        .unwrap_or((0, 0))
}

/// Moves `screens` together so that one of them is the main one, which is the
/// one at (0, 0). Nothing moves while one still is.
pub fn to_main(screens: &mut [Area]) {
    let (x, y) = new_origin(screens);
    for screen in screens {
        screen.x -= x;
        screen.y -= y;
    }
}

/// What is left to do about screens that were to stay as they were.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mending {
    Nothing,
    PutBack,
    /// Other monitors are there now: nothing of the old arrangement is put
    /// back, only the virtual screen is kept off.
    KeepOff,
}

/// `before` and `now` are the owner's monitors that were plugged in then and are
/// now.
pub fn mending(before: &[String], now: &[String], as_before: bool) -> Mending {
    let sorted = |names: &[String]| {
        let mut names = names.to_vec();
        names.sort();
        names
    };
    if sorted(before) != sorted(now) {
        Mending::KeepOff
    } else if as_before {
        Mending::Nothing
    } else {
        Mending::PutBack
    }
}

/// Which of two lists of paths holds the one to take to a monitor, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Shown(usize),
    Any(usize),
}

/// For each monitor of `wanted`, with where it is to be, the path that brings
/// it back. `shown` are the paths in use and `every` all there are, each told by
/// its monitor and its source. Monitors that were at the same place showed the
/// same, so they share a source. Each other one gets a source of its own: the
/// one it is on if no monitor before it took that.
pub fn ways<M: PartialEq, S: PartialEq + Copy>(
    wanted: &[(M, Area)],
    shown: &[(M, S)],
    every: &[(M, S)],
) -> Vec<Option<Way>> {
    let mut taken: Vec<(Area, S)> = Vec::new();
    wanted
        .iter()
        .map(|(monitor, at)| {
            let find = |fits: &dyn Fn(S) -> bool| {
                let to = |(other, source): &(M, S)| other == monitor && fits(*source);
                let current = shown.iter().position(to);
                let current = current.map(|i| (Way::Shown(i), shown[i].1));
                current.or_else(|| {
                    let any = every.iter().position(to);
                    any.map(|i| (Way::Any(i), every[i].1))
                })
            };
            let shared = taken.iter().find(|(other, _)| other == at);
            let found = shared
                .and_then(|&(_, same)| find(&|source| source == same))
                .or_else(|| find(&|source| taken.iter().all(|&(_, other)| other != source)));
            if let Some((_, source)) = found {
                taken.push((*at, source));
            }
            found.map(|(way, _)| way)
        })
        .collect()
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
    pub at: Area,
    pub rate: Rate,
    pub rotation: i32,
    pub scaling: i32,
    pub signal: Signal,
}

/// What became different between two lists of screens, one line for each
/// screen. Nothing if all are set as they were. A screen is known by its name,
/// which therefore has to stay with its monitor.
pub fn changes(before: &[(String, Setting)], after: &[(String, Setting)]) -> Vec<String> {
    let find = |screens: &[(String, Setting)], name: &str| {
        screens
            .iter()
            .find(|(other, _)| other == name)
            .map(|&(_, setting)| setting)
    };
    let new = after
        .iter()
        .filter(|(name, _)| find(before, name).is_none())
        .map(|(name, _)| format!("画面 {name}: 増えました"));
    before
        .iter()
        .filter_map(|(name, was)| {
            let Some(now) = find(after, name) else {
                return Some(format!("画面 {name}: なくなりました"));
            };
            let what = differences(was, &now);
            (!what.is_empty()).then(|| format!("画面 {name}: {}", what.join("、")))
        })
        .chain(new)
        .collect()
}

fn differences(was: &Setting, now: &Setting) -> Vec<String> {
    let place = |s: Area| format!("({}, {}) {}x{}", s.x, s.y, s.width, s.height);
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
        was.rate != now.rate,
        "リフレッシュレート",
        was.rate.to_string(),
        now.rate.to_string(),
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

impl<M: Copy> Default for Kept<M> {
    fn default() -> Self {
        Self::new()
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: u32, height: u32) -> Size {
        Size { width, height }
    }

    fn area(x: i32, y: i32, width: u32, height: u32) -> Area {
        Area {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_nearest_shape_is_chosen_whichever_way_it_is_held() {
        let of = |w, h| nearest(size(w, h), &SIZES).unwrap();
        assert_eq!(of(1024, 768), size(1440, 1080));
        assert_eq!(of(768, 1024), size(1440, 1080));
        assert_eq!(of(1194, 834), size(1544, 1080));
        assert_eq!(of(1280, 800), size(1728, 1080));
        assert_eq!(of(412, 915), size(1920, 888));
        assert_eq!(of(1, 16384), size(1920, 888));
        assert_eq!(nearest(size(4, 3), &[]), None);
    }

    #[test]
    fn the_new_screen_goes_right_of_all_others() {
        assert_eq!(right_of(&[]), (0, 0));
        assert_eq!(right_of(&[area(0, 0, 1920, 1080)]), (1920, 0));
        let left_and_above = [area(0, 0, 1920, 1080), area(-1280, -200, 1280, 720)];
        assert_eq!(right_of(&left_and_above), (1920, 0));
        let second = [area(0, 0, 1920, 1080), area(1920, 300, 2560, 1440)];
        assert_eq!(right_of(&second), (4480, 300));
        let stacked = [area(0, 0, 1920, 1080), area(0, -1080, 1920, 1080)];
        assert_eq!(right_of(&stacked), (1920, -1080));
    }

    #[test]
    fn a_remembered_place_is_used_only_while_it_fits() {
        let main = [area(0, 0, 1920, 1080)];
        let s = size(1440, 1080);
        assert_eq!(place(s, &main, None), (1920, 0));
        assert_eq!(place(s, &main, Some((-1440, 200))), (-1440, 200));
        assert_eq!(place(s, &main, Some((100, -1080))), (100, -1080));
        // Over another screen, apart from it, and touching only its corner.
        assert_eq!(place(s, &main, Some((100, 0))), (1920, 0));
        assert_eq!(place(s, &main, Some((5000, 0))), (1920, 0));
        assert_eq!(place(s, &main, Some((1920, 1080))), (1920, 0));
        assert_eq!(place(s, &main, Some((i32::MAX, i32::MIN))), (1920, 0));
    }

    #[test]
    fn a_remembered_place_may_touch_one_screen_but_cover_none() {
        let two = [area(0, 0, 1920, 1080), area(1920, 0, 1920, 1080)];
        let s = size(1440, 1080);
        assert_eq!(place(s, &two, Some((3840, 0))), (3840, 0));
        assert_eq!(place(s, &two, Some((-1440, 0))), (-1440, 0));
        assert_eq!(place(s, &two, Some((1000, 1080))), (1000, 1080));
        assert_eq!(place(s, &two, Some((3000, 500))), (3840, 0));
    }

    #[test]
    fn another_screen_becomes_the_main_one_if_the_virtual_one_was() {
        assert_eq!(new_origin(&[area(0, 0, 9, 9), area(-9, 0, 9, 9)]), (0, 0));
        assert_eq!(new_origin(&[area(-1920, 0, 1920, 1080)]), (-1920, 0));
        let both_away = [area(-3000, 0, 9, 9), area(1440, 100, 9, 9)];
        assert_eq!(new_origin(&both_away), (1440, 100));
    }

    #[test]
    fn screens_that_stay_are_moved_only_if_none_is_the_main_one() {
        let moved = |mut screens: Vec<Area>| {
            to_main(&mut screens);
            screens
        };
        let stays = vec![area(-9, 0, 9, 9), area(0, 0, 9, 9), area(9, 5, 9, 9)];
        assert_eq!(moved(stays.clone()), stays);
        assert_eq!(
            moved(vec![area(-1920, 100, 9, 9), area(1440, 0, 9, 9)]),
            [area(-3360, 100, 9, 9), area(0, 0, 9, 9)]
        );
        assert_eq!(moved(Vec::new()), []);
    }

    #[test]
    fn an_old_arrangement_is_only_for_the_same_monitors() {
        let of = |names: &[&str]| names.iter().map(|&n| n.to_string()).collect::<Vec<_>>();
        let (both, one) = (of(&["A", "B"]), of(&["A"]));
        assert_eq!(mending(&both, &of(&["B", "A"]), true), Mending::Nothing);
        assert_eq!(mending(&both, &both, false), Mending::PutBack);
        // Docked or undocked, whatever the screens look like.
        for as_before in [false, true] {
            assert_eq!(mending(&both, &one, as_before), Mending::KeepOff);
            assert_eq!(mending(&one, &both, as_before), Mending::KeepOff);
            assert_eq!(mending(&one, &of(&["B"]), as_before), Mending::KeepOff);
        }
    }

    /// Every way to reach A and B, each over either of two sources.
    const EVERY: [(char, u8); 4] = [('A', 0), ('A', 1), ('B', 0), ('B', 1)];

    fn sources(
        wanted: &[(char, Area)],
        shown: &[(char, u8)],
        every: &[(char, u8)],
    ) -> Vec<Option<(char, u8)>> {
        let found = ways(wanted, shown, every);
        let path = |way| match way {
            Way::Shown(index) => shown[index],
            Way::Any(index) => every[index],
        };
        found.into_iter().map(|way| way.map(path)).collect()
    }

    const LEFT: Area = Area {
        x: 0,
        y: 0,
        width: 9,
        height: 9,
    };
    const RIGHT: Area = Area {
        x: 9,
        y: 0,
        width: 9,
        height: 9,
    };

    #[test]
    fn a_monitor_that_was_dropped_gets_a_source_no_other_takes() {
        // A was dropped, and Windows moved B to the source A had.
        let found = sources(&[('A', LEFT), ('B', RIGHT)], &[('B', 0)], &EVERY);
        assert_eq!(found, [Some(('A', 0)), Some(('B', 1))]);
    }

    #[test]
    fn monitors_turned_into_clones_are_apart_again() {
        let clones = [('A', 0), ('B', 0)];
        let found = sources(&[('A', LEFT), ('B', RIGHT)], &clones, &EVERY);
        assert_eq!(found, [Some(('A', 0)), Some(('B', 1))]);
        // Those that showed the same before do so again.
        let apart = [('A', 1), ('B', 0)];
        let found = sources(&[('A', LEFT), ('B', LEFT)], &apart, &EVERY);
        assert_eq!(found, [Some(('A', 1)), Some(('B', 1))]);
    }

    #[test]
    fn a_path_in_use_is_kept_where_it_can_be() {
        let shown = [('A', 1), ('B', 0)];
        let found = ways(&[('A', LEFT), ('B', RIGHT)], &shown, &EVERY);
        assert_eq!(found, [Some(Way::Shown(0)), Some(Way::Shown(1))]);
    }

    #[test]
    fn a_monitor_that_cannot_be_reached_is_left_out() {
        let wanted = [('A', LEFT), ('C', RIGHT), ('B', RIGHT)];
        let one_source = [('A', 0), ('B', 0)];
        assert_eq!(
            sources(&wanted, &[], &one_source),
            [Some(('A', 0)), None, None]
        );
        // Wanted as a clone, but this one cannot show that source.
        let found = sources(&[('A', LEFT), ('B', LEFT)], &[], &[('A', 0), ('B', 1)]);
        assert_eq!(found, [Some(('A', 0)), Some(('B', 1))]);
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
            at: area(0, 0, 1920, 1080),
            rate: Rate(144, 1),
            rotation: 1,
            scaling: 1,
            signal,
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
        assert_eq!(after_changing(|s| s.rate = Rate(144_000, 1000)), [""; 0]);
    }

    #[test]
    fn another_refresh_rate_rotation_or_position_is_each_a_change() {
        assert_one_change(|s| s.rate = Rate(60, 1), "リフレッシュレート");
        assert_one_change(|s| s.rotation = 2, "向き");
        assert_one_change(|s| s.at.x = -1920, "位置と大きさ");
        assert_one_change(|s| s.at.height = 1200, "位置と大きさ");
        assert_one_change(|s| s.scaling = 3, "拡大縮小");
        assert_one_change(|s| s.signal.scan_line = 2, "画面への信号");
        assert_one_change(|s| s.signal.v_sync = Rate(60_000, 1001), "画面への信号");
    }

    #[test]
    fn a_screen_that_came_or_went_is_a_change() {
        let mut other = main_screen();
        other.0 = "B".into();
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
}
