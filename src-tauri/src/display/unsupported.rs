//! No driver and no extra monitor except on Windows.

use std::ffi::OsString;

use super::driver::{self, Driver, Installed, Problem};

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
