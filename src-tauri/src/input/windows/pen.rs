//! A pen that Windows takes for a real one, with pressure and no driver.
//! Needs Windows 10 1809 or later.

use ::windows::core::Result;
use ::windows::Win32::Foundation::POINT;
use ::windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_NONE, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use ::windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_PEN_INFO,
};
use ::windows::Win32::UI::WindowsAndMessaging::{PEN_MASK_PRESSURE, PT_PEN};

use super::screen_size;
use crate::input::{InputError, PenPhase, PenSample};

/// Made with the first sample, as few people have a pen.
#[derive(Default)]
pub struct Pen {
    device: Option<Device>,
    /// What Windows was last told, unless the pen has left.
    last: Option<PenSample>,
}

impl Pen {
    /// After an error the pen has left.
    pub fn send(&mut self, sample: PenSample) -> std::result::Result<(), InputError> {
        self.go_to(sample).map_err(|_| {
            self.discard();
            InputError::Rejected
        })
    }

    pub fn leave(&mut self) {
        let Some(last) = self.last else { return };
        let gone = PenSample {
            phase: PenPhase::Leave,
            pressure: 0,
            ..last
        };
        if self.go_to(gone).is_err() {
            self.discard();
        }
    }

    fn go_to(&mut self, sample: PenSample) -> Result<()> {
        let before = self.last.map_or(PenPhase::Leave, |last| last.phase);
        let device = match &self.device {
            Some(device) => device,
            None => self.device.insert(Device::new()?),
        };
        for &flags in steps(before, sample.phase) {
            device.inject(sample, flags)?;
        }
        self.last = (sample.phase != PenPhase::Leave).then_some(sample);
        Ok(())
    }

    /// Without its device the pen is gone, touching or not.
    fn discard(&mut self) {
        self.device = None;
        self.last = None;
    }
}

struct Device(HSYNTHETICPOINTERDEVICE);

// SAFETY: the handle has one owner and is not bound to the thread that made it.
unsafe impl Send for Device {}

impl Device {
    fn new() -> Result<Self> {
        // SAFETY: takes plain values.
        unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE) }.map(Self)
    }

    fn inject(&self, sample: PenSample, flags: POINTER_FLAGS) -> Result<()> {
        let (width, height) = screen_size();
        let pen = POINTER_PEN_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_PEN,
                pointerFlags: flags,
                ptPixelLocation: POINT {
                    x: pixel(sample.x, width),
                    y: pixel(sample.y, height),
                },
                ..Default::default()
            },
            penMask: PEN_MASK_PRESSURE,
            pressure: sample.pressure.into(),
            ..Default::default()
        };
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        // SAFETY: the device is alive, and the union holds what `type` says.
        unsafe { InjectSyntheticPointerInput(self.0, &[info]) }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `new` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

/// What to tell Windows, in order, for the pen to get from one phase to another.
fn steps(before: PenPhase, now: PenPhase) -> &'static [POINTER_FLAGS] {
    const HOVER: POINTER_FLAGS = POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UPDATE.0);
    const DOWN: POINTER_FLAGS =
        POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_DOWN.0);
    const DRAW: POINTER_FLAGS =
        POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_INCONTACT.0 | POINTER_FLAG_UPDATE.0);
    const UP: POINTER_FLAGS = POINTER_FLAGS(POINTER_FLAG_INRANGE.0 | POINTER_FLAG_UP.0);
    const AWAY: POINTER_FLAGS = POINTER_FLAG_UPDATE;
    use PenPhase::{Contact, Hover, Leave};
    match (before, now) {
        (Leave, Leave) => &[],
        (Leave | Hover, Hover) => &[HOVER],
        (Leave | Hover, Contact) => &[DOWN],
        (Contact, Contact) => &[DRAW],
        (Contact, Hover) => &[UP],
        (Hover, Leave) => &[AWAY],
        (Contact, Leave) => &[UP, AWAY],
    }
}

/// From 0 to 65535 across the screen to one of its `size` pixels.
fn pixel(at: u16, size: i32) -> i32 {
    let last = f64::from(size - 1);
    (f64::from(at) / f64::from(u16::MAX) * last).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edges_are_the_first_and_last_pixel() {
        assert_eq!(pixel(0, 1920), 0);
        assert_eq!(pixel(65535, 1920), 1919);
        assert_eq!(pixel(32768, 1921), 960);
    }

    #[test]
    fn every_change_of_phase_is_told_in_full() {
        use PenPhase::{Contact, Hover, Leave};
        let there = POINTER_FLAG_INRANGE;
        let touching = there | POINTER_FLAG_INCONTACT;
        let cases: [(PenPhase, PenPhase, &[POINTER_FLAGS]); 9] = [
            (Leave, Leave, &[]),
            (Leave, Hover, &[there | POINTER_FLAG_UPDATE]),
            (Hover, Hover, &[there | POINTER_FLAG_UPDATE]),
            (Leave, Contact, &[touching | POINTER_FLAG_DOWN]),
            (Hover, Contact, &[touching | POINTER_FLAG_DOWN]),
            (Contact, Contact, &[touching | POINTER_FLAG_UPDATE]),
            (Contact, Hover, &[there | POINTER_FLAG_UP]),
            (Hover, Leave, &[POINTER_FLAG_UPDATE]),
            (
                Contact,
                Leave,
                &[there | POINTER_FLAG_UP, POINTER_FLAG_UPDATE],
            ),
        ];
        for (before, now, flags) in cases {
            assert_eq!(steps(before, now), flags, "{before:?} to {now:?}");
        }
    }

    #[test]
    fn leaving_without_a_pen_makes_no_device() {
        let mut pen = Pen::default();
        pen.leave();
        assert!(pen.device.is_none());
    }
}
