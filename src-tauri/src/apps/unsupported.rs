use super::{App, Failure, Launcher};

/// Stands in where apps cannot be opened; every one fails.
pub struct Unsupported;

impl Launcher for Unsupported {
    fn open(&mut self, _: &App) -> Result<(), Failure> {
        Err(Failure::Failed)
    }
}
