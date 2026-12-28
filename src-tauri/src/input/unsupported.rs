use super::{Aim, Contact, InputBackend, InputError, Key, MouseButton, PenSample};

/// Stands in where no OS backend exists yet; every event is refused.
pub struct Unsupported;

impl InputBackend for Unsupported {
    fn move_rel(&mut self, _dx: i32, _dy: i32) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn button(&mut self, _b: MouseButton, _down: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn scroll(&mut self, _dx: i32, _dy: i32) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn key(&mut self, _k: Key, _down: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn zoom(&mut self, _delta: i32) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn aim(&mut self, _aim: Option<Aim>) {}

    fn pen(&mut self, _sample: PenSample) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn pen_leave(&mut self) {}

    fn touch(&mut self, _contacts: &[Contact]) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn touch_cancel(&mut self) {}
}
