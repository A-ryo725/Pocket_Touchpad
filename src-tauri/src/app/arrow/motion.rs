//! Where the badge goes and how it moves, apart from the window.

use std::time::{Duration, Instant};

use super::paint::{scaled, DIAMETER, PAD};
use crate::input::Navigation;

/// Gap between the circle and the edge, at 96 DPI.
const MARGIN: f64 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Where the bitmap rests, and how far towards the edge it starts from there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub slide: i32,
}

/// Inside the left edge for back and the right one for forward, halfway down the
/// part of `window` within `work`, or `work` itself if that cannot hold it. All
/// in physical pixels, with `dpi` of the monitor the area is on.
pub fn place(direction: Navigation, window: Option<Rect>, work: Rect, dpi: u32) -> Spot {
    let size = scaled(DIAMETER, dpi);
    let margin = scaled(MARGIN, dpi);
    let pad = scaled(PAD, dpi);
    let area = window
        .map(|w| Rect {
            left: w.left.max(work.left),
            top: w.top.max(work.top),
            right: w.right.min(work.right),
            bottom: w.bottom.min(work.bottom),
        })
        .filter(|a| a.right - a.left >= size + 2 * margin && a.bottom - a.top >= size)
        .unwrap_or(work);
    let (left, slide) = match direction {
        Navigation::Back => (area.left + margin, -margin),
        Navigation::Forward => (area.right - margin - size, margin),
    };
    Spot {
        x: left - pad,
        y: area.top + (area.bottom - area.top - size) / 2 - pad,
        slide,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    pub enter: Duration,
    pub hold: Duration,
    pub exit: Duration,
}

pub const TIMING: Timing = Timing {
    enter: Duration::from_millis(120),
    hold: Duration::from_millis(250),
    exit: Duration::from_millis(200),
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub alpha: u8,
    /// Share of the slide still to go, 1 to 0.
    pub slide: f64,
}

/// The badge being shown, if one is.
#[derive(Default)]
pub struct Timeline {
    shown: Option<Instant>,
}

impl Timeline {
    /// Also restarts one that is under way.
    pub fn start(&mut self, now: Instant) {
        self.shown = Some(now);
    }

    /// What to show at `now`; `None` once it is over. Without animation it only
    /// appears and goes.
    pub fn frame(&mut self, now: Instant, animated: bool) -> Option<Frame> {
        let age = now.saturating_duration_since(self.shown?);
        if age >= TIMING.enter + TIMING.hold + TIMING.exit {
            self.shown = None;
            return None;
        }
        let share = |part: Duration, of: Duration| part.as_secs_f64() / of.as_secs_f64();
        let fading = TIMING.enter + TIMING.hold;
        let (opacity, slide) = if !animated {
            (1.0, 0.0)
        } else if age < TIMING.enter {
            // Fast at first, then settling.
            let left = (1.0 - share(age, TIMING.enter)).powi(3);
            (1.0 - left, left)
        } else if age < fading {
            (1.0, 0.0)
        } else {
            (1.0 - share(age - fading, TIMING.exit), 0.0)
        };
        Some(Frame {
            alpha: (opacity * 255.0).round() as u8,
            slide,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Navigation::{Back, Forward};

    const SCREEN: Rect = rect(0, 0, 1920, 1040);

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// Left, top and right edge of the circle.
    fn circle(spot: Spot, dpi: u32) -> (i32, i32, i32) {
        let left = spot.x + scaled(PAD, dpi);
        (
            left,
            spot.y + scaled(PAD, dpi),
            left + scaled(DIAMETER, dpi),
        )
    }

    #[test]
    fn sits_inside_the_window_edge_and_halfway_down() {
        let window = rect(100, 200, 900, 800);
        for (dpi, size, gap) in [(96, 48, 16), (144, 72, 24), (192, 96, 32)] {
            let back = place(Back, Some(window), SCREEN, dpi);
            let (left, top, _) = circle(back, dpi);
            assert_eq!((left, top), (100 + gap, 500 - size / 2), "{dpi}");
            let forward = place(Forward, Some(window), SCREEN, dpi);
            assert_eq!(circle(forward, dpi).2, 900 - gap, "{dpi}");
            // It comes in from the edge it belongs to.
            assert_eq!((back.slide, forward.slide), (-gap, gap));
        }
    }

    #[test]
    fn works_left_of_and_above_the_primary_monitor() {
        let work = rect(-2560, -400, 0, 1000);
        let window = rect(-2000, -300, -200, 500);
        let back = circle(place(Back, Some(window), work, 144), 144);
        assert_eq!((back.0, back.1), (-1976, 64));
        let forward = circle(place(Forward, None, work, 144), 144);
        assert_eq!((forward.2, forward.1), (-24, 264));
    }

    #[test]
    fn keeps_to_the_part_of_the_window_on_screen() {
        let window = rect(-600, 700, 700, 1500);
        let (left, top, _) = circle(place(Back, Some(window), SCREEN, 96), 96);
        assert_eq!((left, top), (16, 846));
        let window = rect(1500, -100, 2600, 500);
        let (_, top, right) = circle(place(Forward, Some(window), SCREEN, 96), 96);
        assert_eq!((right, top), (1904, 226));
    }

    #[test]
    fn uses_the_screen_when_the_window_cannot_hold_it() {
        let whole = place(Back, None, SCREEN, 96);
        for window in [
            // Too narrow, too low, off screen, only a sliver on screen.
            rect(100, 100, 179, 600),
            rect(100, 100, 600, 147),
            rect(2000, 0, 2600, 500),
            rect(-500, 0, 40, 500),
        ] {
            assert_eq!(place(Back, Some(window), SCREEN, 96), whole, "{window:?}");
        }
        // Just big enough.
        let spot = place(Back, Some(rect(100, 100, 180, 148)), SCREEN, 96);
        assert_eq!(circle(spot, 96), (116, 100, 164));
    }

    fn at(timeline: &mut Timeline, start: Instant, ms: u64, animated: bool) -> Option<Frame> {
        timeline.frame(start + Duration::from_millis(ms), animated)
    }

    #[test]
    fn slides_in_holds_and_fades_out() {
        let start = Instant::now();
        let mut timeline = Timeline::default();
        assert_eq!(at(&mut timeline, start, 0, true), None);
        timeline.start(start);
        let frame = |alpha, slide| Some(Frame { alpha, slide });
        assert_eq!(at(&mut timeline, start, 0, true), frame(0, 1.0));
        let mid = at(&mut timeline, start, 60, true).unwrap();
        // Fast at first, then settling.
        assert!(mid.alpha > 180 && mid.alpha < 255, "{mid:?}");
        assert!(mid.slide > 0.0 && mid.slide < 0.3, "{mid:?}");
        for ms in [120, 250, 370] {
            assert_eq!(at(&mut timeline, start, ms, true), frame(255, 0.0));
        }
        assert_eq!(at(&mut timeline, start, 470, true), frame(128, 0.0));
        assert_eq!(at(&mut timeline, start, 570, true), None);
        assert_eq!(at(&mut timeline, start, 571, true), None);
    }

    #[test]
    fn a_new_swipe_starts_it_over() {
        let start = Instant::now();
        let mut timeline = Timeline::default();
        timeline.start(start);
        timeline.start(start + Duration::from_millis(500));
        let frame = at(&mut timeline, start, 500, true).unwrap();
        assert_eq!((frame.alpha, frame.slide), (0, 1.0));
        assert!(at(&mut timeline, start, 1000, true).is_some());
        assert_eq!(at(&mut timeline, start, 1070, true), None);
    }

    #[test]
    fn without_animations_it_only_appears_and_goes() {
        let start = Instant::now();
        let mut timeline = Timeline::default();
        timeline.start(start);
        for ms in [0, 60, 300, 500, 569] {
            let frame = Some(Frame {
                alpha: 255,
                slide: 0.0,
            });
            assert_eq!(at(&mut timeline, start, ms, false), frame, "{ms}");
        }
        assert_eq!(at(&mut timeline, start, 570, false), None);
    }
}
