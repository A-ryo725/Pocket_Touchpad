//! No driver and no extra monitor except on Windows.

use std::ffi::OsString;

use super::driver::{self, Driver, Installed, Problem};
use super::{Area, Layout, Look, Monitors, Shown, Size};

/// ERROR_NOT_SUPPORTED.
const NOT_HERE: Problem = Problem::Failed(50);

pub fn driver() -> Driver {
    Driver::Unsupported
}

pub fn install() -> Result<Installed, Problem> {
    Err(NOT_HERE)
}

pub fn remove() -> Result<Installed, Problem> {
    Err(NOT_HERE)
}

pub fn helper(args: impl Iterator<Item = OsString>) -> Option<i32> {
    driver::task(args).map(|_| driver::exit_code(Err(NOT_HERE)))
}

pub fn platform_monitors() -> Box<dyn Monitors> {
    Box::new(NoMonitors)
}

struct NoMonitors;

impl Monitors for NoMonitors {
    fn attach(&mut self, _: Size, _: Option<(i32, i32)>) -> Result<Shown, String> {
        Err("このOSではサブモニターを使えません。".into())
    }

    fn detach(&mut self) -> Result<(), String> {
        Ok(())
    }

    fn tidy(&mut self) -> Result<(), String> {
        Ok(())
    }

    /// A screen of the usual shape, as there is nothing to read one with.
    fn look(&self) -> Option<Look> {
        Some(Look {
            layout: Layout {
                main: Area {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                origin: (0, 0),
                extra: None,
            },
            ours: false,
        })
    }

    fn watch(&mut self, _: Box<dyn Fn() + Send>) {}
}
