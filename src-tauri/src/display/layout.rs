//! Sizes and places of screens, and whether they are still set as they were.

use std::fmt;
use std::time::{Duration, Instant};

use super::{Area, Layout, Shown, Size};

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

/// The largest the video that is sent can be.
const SENT: Size = size(1920, 1080);

/// The one of a driver's own `sizes` for `view`: the closest shape, and of those
/// the largest that is not scaled down on the way, or if all are, the smallest.
/// Only ones that are wide, if there are any, as ours are.
pub fn fitting(view: Size, sizes: &[Size]) -> Option<Size> {
    let area = |s: &Size| u64::from(s.width) * u64::from(s.height);
    let sent = |s: &Size| s.width <= SENT.width && s.height <= SENT.height;
    let wide: Vec<Size> = sizes
        .iter()
        .copied()
        .filter(|s| s.width >= s.height)
        .collect();
    let mut choice = if wide.is_empty() {
        sizes.to_vec()
    } else {
        wide
    };
    // `nearest` keeps the first of those that are as close.
    if choice.iter().any(sent) {
        choice.retain(sent);
        choice.sort_by_key(|s| std::cmp::Reverse(area(s)));
    } else {
        choice.sort_by_key(area);
    }
    nearest(view, &choice)
}

/// A screen of the desktop, as far as `laid_out` needs to know it.
pub struct Listed<'a> {
    pub at: Area,
    pub name: &'a str,
    /// The monitor's device path, which stays with it.
    pub monitor: &'a str,
    pub is_virtual: bool,
}

/// What the desktop of `screens` looks like. The extra monitor is the virtual
/// one with the device path `showing`, which no other stands in for. With none
/// being shown it is the first virtual one.
pub fn laid_out(screens: &[Listed], showing: Option<&str>) -> Layout {
    // Should Windows list no screen at all, this keeps a shape to work with.
    let none = Area {
        x: 0,
        y: 0,
        width: SENT.width,
        height: SENT.height,
    };
    let main = screens.iter().find(|s| (s.at.x, s.at.y) == (0, 0));
    let main = main.or(screens.first()).map_or(none, |s| s.at);
    let left = screens.iter().map(|s| s.at.x).min();
    let top = screens.iter().map(|s| s.at.y).min();
    let virtual_ones = || screens.iter().filter(|s| s.is_virtual);
    let extra = match showing {
        Some(showing) => virtual_ones().find(|s| s.monitor == showing),
        None => virtual_ones().next(),
    };
    Layout {
        main,
        origin: (left.unwrap_or(0), top.unwrap_or(0)),
        extra: extra.map(|s| Shown {
            name: Some(s.name.into()),
            area: s.at,
        }),
    }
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

/// `may_take_off` says whether every virtual screen there is may be taken off
/// the desktop. It may not while there is another device of the driver, whose
/// screens are someone else's.
pub fn mending(other_monitors: bool, as_before: bool, may_take_off: bool) -> Mending {
    match (other_monitors, may_take_off) {
        (true, true) => Mending::KeepOff,
        // The old arrangement is not for these monitors, and there is nothing
        // to take off that is ours to.
        (true, false) => Mending::Nothing,
        (false, _) if as_before => Mending::Nothing,
        (false, _) => Mending::PutBack,
    }
}

/// Reads again after a moment if reading failed, as Windows may be busy
/// rearranging screens.
pub fn retried<T, E>(mut read: impl FnMut() -> Result<T, E>, wait: impl FnOnce()) -> Result<T, E> {
    read().or_else(|_| {
        wait();
        read()
    })
}

/// After this a widening that did not help is tried again all the same: a
/// monitor switched off and on between two tries looks as it did.
const WIDEN_AGAIN_AFTER: Duration = Duration::from_secs(5 * 60);

/// Whether to have Windows widen the desktop where virtual screens are all that
/// is on it, going by what came of the tries before. The monitors are named by
/// their device paths, in the same order each time.
#[derive(Default)]
pub struct Widening {
    /// What was plugged in when a try that Windows took did not help, and when
    /// that was.
    unhelped: Option<(Vec<String>, Instant)>,
}

impl Widening {
    pub const fn new() -> Self {
        Self { unhelped: None }
    }

    /// Whether to try, with these monitors of the owner's `plugged` in: only
    /// with one to widen to, and for `WIDEN_AGAIN_AFTER` not with the same ones
    /// as when that did not help, as every try moves the screens about. With
    /// none plugged in that is forgotten, as one that comes back may well be
    /// helped.
    pub fn may_try(&mut self, plugged: &[String], now: Instant) -> bool {
        if plugged.is_empty() {
            self.forget();
            return false;
        }
        !self
            .unhelped
            .as_ref()
            .is_some_and(|(then, at)| then == plugged && now < *at + WIDEN_AGAIN_AFTER)
    }

    /// What came of a try: whether Windows took the call, and whether a screen
    /// of the owner's came onto the desktop.
    ///
    /// A refused call has moved nothing and may be taken later, so only a call
    /// that was taken and did not help is remembered.
    pub fn tried(&mut self, plugged: Vec<String>, taken: bool, helped: bool, now: Instant) {
        if helped {
            self.forget();
        } else if taken {
            self.unhelped = Some((plugged, now));
        }
    }

    /// A screen of the owner's is on the desktop.
    pub fn forget(&mut self) {
        self.unhelped = None;
    }
}

/// Whether other monitors are plugged in now than `before`. Only if a second
/// reading says so too: one may fall while Windows is still looking for them.
pub fn other_monitors<E>(
    before: &[String],
    mut now: impl FnMut() -> Result<Vec<String>, E>,
    wait: impl FnOnce(),
) -> Result<bool, E> {
    let sorted = |mut names: Vec<String>| {
        names.sort();
        names
    };
    let before = sorted(before.to_vec());
    if sorted(now()?) == before {
        return Ok(false);
    }
    wait();
    Ok(sorted(now()?) != before)
}

/// The screens to rebuild the desktop from where virtual ones are not ours to
/// take off: the owner's as they were, and every virtual one there is now, as it
/// is now. One that would then cover another goes to the right of all.
pub fn with_virtual<T: Clone>(
    before: &[T],
    now: &[T],
    is_virtual: fn(&T) -> bool,
    at: fn(&mut T) -> &mut Area,
) -> Vec<T> {
    let owners = before.iter().filter(|screen| !is_virtual(screen));
    let mut screens: Vec<T> = owners.cloned().collect();
    let mut taken: Vec<Area> = screens.iter_mut().map(|s| *at(s)).collect();
    for theirs in now.iter().filter(|screen| is_virtual(screen)) {
        let mut theirs = theirs.clone();
        let area = at(&mut theirs);
        let size = size(area.width, area.height);
        // Where it is, if it still fits there.
        (area.x, area.y) = place(size, &taken, Some((area.x, area.y)));
        taken.push(*area);
        screens.push(theirs);
    }
    screens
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
    use std::time::Duration;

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
    fn of_a_drivers_own_list_the_largest_unscaled_one_of_the_shape_is_taken() {
        // Smallest first, as Windows lists them.
        let list = [
            size(800, 600),
            size(1024, 768),
            size(1280, 720),
            size(1440, 1080),
            size(1920, 1080),
            size(2560, 1440),
            size(1080, 1920),
        ];
        assert_eq!(fitting(size(1024, 768), &list), Some(size(1440, 1080)));
        assert_eq!(fitting(size(360, 640), &list), Some(size(1920, 1080)));
        assert_eq!(fitting(size(1, 16384), &list), Some(size(1920, 1080)));
        // Only larger ones than what is sent: one of them all the same.
        let large = [size(2560, 1440), size(3840, 2160)];
        assert_eq!(fitting(size(16, 9), &large), Some(size(2560, 1440)));
        // Only upright ones.
        let upright = [size(600, 800), size(1080, 1920)];
        assert_eq!(fitting(size(4, 3), &upright), Some(size(600, 800)));
        assert_eq!(fitting(size(4, 3), &[]), None);
    }

    #[test]
    fn the_desktop_is_read_from_the_screen_at_the_origin() {
        fn listed(at: Area, name: &'static str, is_virtual: bool) -> Listed<'static> {
            Listed {
                at,
                name,
                monitor: name,
                is_virtual,
            }
        }
        let left = listed(area(-1440, 100, 1440, 1080), "v", true);
        let main = listed(area(0, 0, 1920, 1080), "a", false);
        let above = listed(area(0, -900, 1600, 900), "b", false);
        let found = laid_out(&[left, main, above], None);
        assert_eq!(found.main, area(0, 0, 1920, 1080));
        assert_eq!(found.origin, (-1440, -900));
        let extra = Shown {
            name: Some("v".into()),
            area: area(-1440, 100, 1440, 1080),
        };
        assert_eq!(found.extra, Some(extra));
    }

    #[test]
    fn the_extra_monitor_is_the_one_being_shown_or_else_the_first_virtual_one() {
        let screen = |monitor, x, is_virtual| Listed {
            at: area(x, 0, 100, 100),
            name: monitor,
            monitor,
            is_virtual,
        };
        let screens = [
            screen("a", 0, false),
            screen("v", 100, true),
            screen("w", 200, true),
        ];
        let name = |showing| laid_out(&screens, showing).extra.and_then(|s| s.name);
        assert_eq!(name(None).as_deref(), Some("v"));
        assert_eq!(name(Some("w")).as_deref(), Some("w"));
        // Gone, or not virtual: another one does not stand in for it.
        assert_eq!(name(Some("x")), None);
        assert_eq!(name(Some("a")), None);
        assert_eq!(laid_out(&screens[..1], Some("v")).extra, None);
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
        use Mending::*;
        for (other_monitors, as_before, may_take_off, then) in [
            (false, true, true, Nothing),
            (false, false, true, PutBack),
            (false, true, false, Nothing),
            (false, false, false, PutBack),
            // Docked or undocked, whatever the screens look like.
            (true, true, true, KeepOff),
            (true, false, true, KeepOff),
            // Someone else's virtual screen is not ours to take off.
            (true, true, false, Nothing),
            (true, false, false, Nothing),
        ] {
            assert_eq!(
                mending(other_monitors, as_before, may_take_off),
                then,
                "{other_monitors} {as_before} {may_take_off}"
            );
        }
    }

    /// What `read` gives, one of `readings` after the other, and how often it
    /// was asked and waited for.
    fn in_turn<T: Clone>(
        readings: &[Result<T, ()>],
        with: impl FnOnce(&mut dyn FnMut() -> Result<T, ()>, &mut dyn FnMut()) -> Result<bool, ()>,
    ) -> (Result<bool, ()>, usize, usize) {
        let (mut read, mut waited) = (0, 0);
        let found = with(
            &mut || {
                read += 1;
                readings[read - 1].clone()
            },
            &mut || waited += 1,
        );
        (found, read, waited)
    }

    #[test]
    fn a_failed_reading_is_tried_once_more() {
        for (readings, result, reads, waits) in [
            (vec![Ok(true)], Ok(true), 1, 0),
            (vec![Err(()), Ok(true)], Ok(true), 2, 1),
            (vec![Err(()), Err(())], Err(()), 2, 1),
        ] {
            let found = in_turn(&readings, |read, wait| retried(read, wait));
            assert_eq!(found, (result, reads, waits), "{readings:?}");
        }
    }

    #[test]
    fn other_monitors_are_believed_only_when_read_twice() {
        let of = |names: &[&str]| Ok(names.iter().map(|&n| n.to_string()).collect::<Vec<_>>());
        let before = ["A".to_string(), "B".to_string()];
        for (readings, result, reads, waits) in [
            (vec![of(&["B", "A"])], Ok(false), 1, 0),
            // Not yet all found again.
            (vec![of(&["A"]), of(&["A", "B"])], Ok(false), 2, 1),
            (vec![of(&["A"]), of(&["A"])], Ok(true), 2, 1),
            (
                vec![of(&["A", "B", "C"]), of(&["A", "B", "C"])],
                Ok(true),
                2,
                1,
            ),
            (vec![Err(())], Err(()), 1, 0),
            (vec![of(&["A"]), Err(())], Err(()), 2, 1),
        ] {
            let found = in_turn(&readings, |read, wait| other_monitors(&before, read, wait));
            assert_eq!(found, (result, reads, waits), "{readings:?}");
        }
    }

    #[test]
    fn virtual_screens_that_have_to_stay_are_part_of_what_is_put_back() {
        type Screen = (char, Area);
        fn kept(before: &[Screen], now: &[Screen]) -> Vec<Screen> {
            with_virtual(before, now, |s| s.0.is_lowercase(), |s| &mut s.1)
        }
        let owner = ('A', area(0, 0, 100, 100));
        let shrunk = ('A', area(0, 0, 80, 60));
        // The owner's screen as it was, theirs as it is now, though it was not
        // there before.
        let beside = ('v', area(100, 0, 50, 50));
        assert_eq!(kept(&[owner], &[shrunk, beside]), [owner, beside]);
        // One that is not on the desktop now is not brought back.
        assert_eq!(kept(&[owner, beside], &[shrunk]), [owner]);
        // It moved in while the owner's screen was smaller.
        let moved_in = ('v', area(80, 0, 50, 50));
        assert_eq!(kept(&[owner], &[shrunk, moved_in]), [owner, beside]);
        let two = [('v', area(80, 0, 50, 50)), ('w', area(130, 0, 50, 50))];
        // The second would cover where the first went.
        let apart = [owner, beside, ('w', area(150, 0, 50, 50))];
        assert_eq!(kept(&[owner], &two), apart);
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

    fn monitors(of: &[&str]) -> Vec<String> {
        of.iter().map(|&name| name.to_string()).collect()
    }

    /// Tried with `a` plugged in, and Windows took the call or not.
    fn tried_in_vain(taken: bool, now: Instant) -> (Widening, Vec<String>) {
        let (mut widening, one) = (Widening::new(), monitors(&["a"]));
        assert!(!widening.may_try(&[], now), "nothing to widen it to");
        assert!(widening.may_try(&one, now));
        widening.tried(one.clone(), taken, false, now);
        (widening, one)
    }

    #[test]
    fn a_widening_that_was_refused_is_tried_again() {
        let now = Instant::now();
        let (mut widening, one) = tried_in_vain(false, now);
        assert!(widening.may_try(&one, now));
    }

    #[test]
    fn a_widening_that_did_not_help_is_not_repeated() {
        let now = Instant::now();
        let (mut widening, one) = tried_in_vain(true, now);
        assert!(!widening.may_try(&one, now));
        assert!(!widening.may_try(&one, now));
        // Other monitors are another matter.
        assert!(widening.may_try(&monitors(&["a", "b"]), now));
        assert!(widening.may_try(&monitors(&["b"]), now));
        assert!(
            !widening.may_try(&one, now),
            "asking about others forgot it"
        );
        // As is the same one after a screen of the owner's has been there.
        widening.forget();
        assert!(widening.may_try(&one, now));
    }

    #[test]
    fn a_monitor_that_went_and_came_back_is_tried_again() {
        let now = Instant::now();
        let (mut widening, one) = tried_in_vain(true, now);
        assert!(!widening.may_try(&[], now));
        assert!(widening.may_try(&one, now));
    }

    #[test]
    fn a_widening_that_did_not_help_is_tried_again_after_five_minutes() {
        let now = Instant::now();
        let (mut widening, one) = tried_in_vain(true, now);
        // A monitor switched off and on between two tries looks the same.
        let five_minutes = Duration::from_secs(5 * 60);
        assert!(!widening.may_try(&one, now + five_minutes - Duration::from_millis(1)));
        assert!(widening.may_try(&one, now + five_minutes));
    }
}
