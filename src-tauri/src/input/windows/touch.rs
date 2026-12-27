//! Fingers that Windows takes for real ones, with no driver. Needs Windows 10
//! 1809 or later.

use ::windows::Win32::Foundation::RECT;
use ::windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
};
use ::windows::Win32::UI::Input::Pointer::{
    InjectSyntheticPointerInput, POINTER_FLAGS, POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN,
    POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
    POINTER_INFO, POINTER_TOUCH_INFO,
};
use ::windows::Win32::UI::WindowsAndMessaging::PT_TOUCH;

use super::{desktop_origin, main_screen, pixel_at};
use crate::input::fingers::{Fingers, Injector};
use crate::input::{Contact, InputError, TouchPhase, MAX_TOUCHES};

/// What `input::fingers` says which frames to give to.
pub type Touch = Fingers<Device>;

pub struct Device(HSYNTHETICPOINTERDEVICE);

// SAFETY: the handle has one owner and is not bound to the thread that made it.
unsafe impl Send for Device {}

impl Device {
    pub fn new() -> std::result::Result<Self, InputError> {
        // With Windows' own circles, so that the touches can be seen.
        // SAFETY: takes plain values.
        unsafe {
            CreateSyntheticPointerDevice(PT_TOUCH, MAX_TOUCHES as u32, POINTER_FEEDBACK_DEFAULT)
        }
        .map(Self)
        .map_err(|_| InputError::Rejected)
    }
}

impl Injector for Device {
    fn inject(&self, contacts: &[Contact]) -> std::result::Result<(), InputError> {
        let (screen, origin) = (main_screen(), desktop_origin());
        let mut frame = [POINTER_TYPE_INFO::default(); MAX_TOUCHES];
        let count = contacts.len().min(MAX_TOUCHES);
        for (slot, &contact) in frame.iter_mut().zip(contacts) {
            *slot = info(contact, screen, origin);
        }
        // SAFETY: the device is alive, and each union holds what `type` says.
        unsafe { InjectSyntheticPointerInput(self.0, &frame[..count]) }
            .map_err(|_| InputError::Rejected)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: made by `new` and destroyed only here.
        unsafe { DestroySyntheticPointerDevice(self.0) };
    }
}

fn info(contact: Contact, screen: RECT, origin: (i32, i32)) -> POINTER_TYPE_INFO {
    let touch = POINTER_TOUCH_INFO {
        pointerInfo: POINTER_INFO {
            pointerType: PT_TOUCH,
            pointerId: contact.id.into(),
            pointerFlags: flags(contact.phase),
            ptPixelLocation: pixel_at(contact.x, contact.y, screen, origin),
            ..Default::default()
        },
        ..Default::default()
    };
    POINTER_TYPE_INFO {
        r#type: PT_TOUCH,
        Anonymous: POINTER_TYPE_INFO_0 { touchInfo: touch },
    }
}

fn flags(phase: TouchPhase) -> POINTER_FLAGS {
    let there = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
    match phase {
        TouchPhase::Down => there | POINTER_FLAG_DOWN,
        TouchPhase::Move => there | POINTER_FLAG_UPDATE,
        TouchPhase::Up => POINTER_FLAG_UP,
        // Only given beside fingers that stay (see `input::fingers`), where
        // the window sees it as an ordinary lift.
        TouchPhase::Cancel => POINTER_FLAG_UP | POINTER_FLAG_CANCELED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    };

    #[test]
    fn each_phase_has_its_flags() {
        let there = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT;
        assert_eq!(flags(TouchPhase::Down), there | POINTER_FLAG_DOWN);
        assert_eq!(flags(TouchPhase::Move), there | POINTER_FLAG_UPDATE);
        assert_eq!(flags(TouchPhase::Up), POINTER_FLAG_UP);
        assert_eq!(
            flags(TouchPhase::Cancel),
            POINTER_FLAG_UP | POINTER_FLAG_CANCELED
        );
    }

    #[test]
    fn a_contact_is_told_by_its_number_and_place() {
        let contact = Contact {
            id: 7,
            x: u16::MAX,
            y: 0,
            phase: TouchPhase::Down,
        };
        let info = info(contact, MAIN, (-1280, -200));
        assert_eq!(info.r#type, PT_TOUCH);
        // SAFETY: a touch holds `touchInfo`.
        let pointer = unsafe { info.Anonymous.touchInfo }.pointerInfo;
        assert_eq!(pointer.pointerType, PT_TOUCH);
        assert_eq!(pointer.pointerId, 7);
        assert_eq!(pointer.pointerFlags, flags(TouchPhase::Down));
        let at = pointer.ptPixelLocation;
        assert_eq!((at.x, at.y), (3199, 200));
    }
}
