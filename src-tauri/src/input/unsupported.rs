use super::{InputBackend, InputError, Key, MouseButton};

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

    fn text(&mut self, _text: &str) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }

    fn tap(&mut self, _k: Key) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }
}
