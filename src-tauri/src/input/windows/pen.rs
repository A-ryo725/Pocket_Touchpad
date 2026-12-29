//! A pen that Windows takes for a real one, with pressure and no driver.
//! Needs Windows 10 1809 or later.

use ::windows::core::Result;
use ::windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, HSYNTHETICPOINTERDEVICE, POINTER_FEEDBACK_NONE,
    POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use ::windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_DOWN, POINTER_FLAG_INCONTACT,
    POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE, POINTER_INFO, POINTER_PEN_INFO,
};
use ::windows::Win32::UI::WindowsAndMessaging::{PEN_MASK_PRESSURE, PT_PEN};

use super::{destroy, pixel_at};
use crate::input::apart::Kind;
use crate::input::{Aim, InputError, PenPhase, PenSample};

/// Made with the first sample, as few people have a pen.
#[derive(Default)]
pub struct Pen {
    device: Option<Device>,
    /// What Windows was last told, unless the pen has left.
    last: Option<PenSample>,
}

impl Pen {
    /// On the screen of `aim`, where a device made before stays until `cancel`.
    /// After an error the pen has left.
    pub fn send(&mut self, sample: PenSample, aim: Aim) -> std::result::Result<(), InputError> {
        self.go_to(sample, aim).map_err(|_| {
            self.cancel();
            InputError::Rejected
        })
    }

    pub fn leave(&mut self) {
        let (Some(last), Some(device)) = (self.last, &self.device) else {
            return;
        };
        let gone = PenSample {
            phase: PenPhase::Leave,
            pressure: 0,
            ..last
        };
        let aim = device.aim;
        if self.go_to(gone, aim).is_err() {
            self.cancel();
        }
    }

    /// Takes the pen away, touching or not, by destroying its device: Windows
    /// ends a contact of it as cancelled, where a lift would be a click.
    pub fn cancel(&mut self) {
        if let Some(mut device) = self.device.take() {
            device.may_hold = self.last.is_some();
        }
        self.last = None;
    }

    fn go_to(&mut self, sample: PenSample, aim: Aim) -> Result<()> {
        let before = self.last.map_or(PenPhase::Leave, |last| last.phase);
        let device = match &self.device {
            Some(device) => device,
            None => self.device.insert(Device::new(aim)?),
        };
        for &flags in steps(before, sample.phase) {
            device.inject(sample, flags)?;
        }
        self.last = (sample.phase != PenPhase::Leave).then_some(sample);
        Ok(())
    }
}

/// A device for the pen on one screen.
struct Device {
    handle: HSYNTHETICPOINTERDEVICE,
    aim: Aim,
    /// Said as it goes: whether a pen of it may still be there.
    may_hold: bool,
}

// SAFETY: the handle has one owner and is not bound to the thread that made it.
unsafe impl Send for Device {}

impl Device {
    fn new(aim: Aim) -> Result<Self> {
        // SAFETY: takes plain values.
        unsafe { CreateSyntheticPointerDevice(PT_PEN, 1, POINTER_FEEDBACK_NONE) }.map(|handle| {
            Self {
                handle,
                aim,
                may_hold: false,
            }
        })
    }

    fn inject(&self, sample: PenSample, flags: POINTER_FLAGS) -> Result<()> {
        let pen = POINTER_PEN_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_PEN,
                pointerFlags: flags,
                ptPixelLocation: pixel_at(sample.x, sample.y, self.aim),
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
        unsafe { InjectSyntheticPointerInput(self.handle, &[info]) }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        destroy(Kind::Pen, self.may_hold, self.handle);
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

#[cfg(test)]
mod tests {
    use super::*;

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
