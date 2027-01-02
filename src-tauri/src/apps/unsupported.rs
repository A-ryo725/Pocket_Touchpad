//! Stands in where apps cannot be listed or opened; everything fails.

use super::{App, Failure, Icon, Launcher};

struct Unsupported;

impl Launcher for Unsupported {
    fn open(&mut self, _: &App) -> Result<(), Failure> {
        Err(Failure::Failed(None))
    }
}

pub fn platform_launcher() -> Box<dyn Launcher> {
    Box::new(Unsupported)
}

pub fn list() -> Result<Vec<App>, Failure> {
    Err(Failure::Failed(None))
}

pub fn icon(_: &App, _: u32) -> Result<Icon, Failure> {
    Err(Failure::Failed(None))
}

pub fn choose(_owner: isize) -> Result<Option<App>, Failure> {
    Err(Failure::Failed(None))
}
