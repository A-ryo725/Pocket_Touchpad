//! Fingers that Windows takes for real ones, with no driver. Needs Windows 10
//! 1809 or later.

use ::windows::core::Result;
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
use crate::input::{Contact, InputError, TouchPhase, MAX_TOUCHES};

/// Made with the first finger, as few people have a use for it.
#[derive(Default)]
pub struct Touch {
    device: Option<Device>,
    /// Where Windows was last told each finger is, while it is touching.
    last: [Option<(u16, u16)>; MAX_TOUCHES],
}

impl Touch {
    /// Every finger that is touching. After an error none is.
    pub fn send(&mut self, contacts: &[Contact]) -> std::result::Result<(), InputError> {
        self.tell(contacts).map_err(|_| {
            self.discard();
            InputError::Rejected
        })
    }

    pub fn cancel(&mut self) {
        let mut contacts = [Contact {
            id: 0,
            x: 0,
            y: 0,
            phase: TouchPhase::Cancel,
        }; MAX_TOUCHES];
        let mut count = 0;
        for (id, at) in (0..).zip(self.last) {
            if let Some((x, y)) = at {
                contacts[count] = Contact {
                    id,
                    x,
                    y,
                    ..contacts[count]
                };
                count += 1;
            }
        }
        if count > 0 && self.tell(&contacts[..count]).is_err() {
            self.discard();
        }
    }

    fn tell(&mut self, contacts: &[Contact]) -> Result<()> {
        let device = match &self.device {
            Some(device) => device,
            None => self.device.insert(Device::new()?),
        };
        device.inject(contacts)?;
        for contact in contacts {
            if let Some(last) = self.last.get_mut(usize::from(contact.id)) {
                let gone = matches!(contact.phase, TouchPhase::Up | TouchPhase::Cancel);
                *last = (!gone).then_some((contact.x, contact.y));
            }
        }
        Ok(())
    }

    /// Without its device no finger is there, so nothing stays pressed.
    fn discard(&mut self) {
        self.device = None;
        self.last = [None; MAX_TOUCHES];
    }
}

struct Device(HSYNTHETICPOINTERDEVICE);

// SAFETY: the handle has one owner and is not bound to the thread that made it.
unsafe impl Send for Device {}

impl Device {
    fn new() -> Result<Self> {
        // With Windows' own circles, so that the touches can be seen.
        // SAFETY: takes plain values.
        unsafe {
            CreateSyntheticPointerDevice(PT_TOUCH, MAX_TOUCHES as u32, POINTER_FEEDBACK_DEFAULT)
        }
        .map(Self)
    }

    /// One frame holding all of `contacts`.
    fn inject(&self, contacts: &[Contact]) -> Result<()> {
        let (screen, origin) = (main_screen(), desktop_origin());
        let mut frame = [POINTER_TYPE_INFO::default(); MAX_TOUCHES];
        let count = contacts.len().min(MAX_TOUCHES);
        for (slot, &contact) in frame.iter_mut().zip(contacts) {
            *slot = info(contact, screen, origin);
        }
        // SAFETY: the device is alive, and each union holds what `type` says.
        unsafe { InjectSyntheticPointerInput(self.0, &frame[..count]) }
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

    #[test]
    fn cancelling_without_a_finger_makes_no_device() {
        let mut touch = Touch::default();
        touch.cancel();
        assert!(touch.device.is_none());
    }
}
