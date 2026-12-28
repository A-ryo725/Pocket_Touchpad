//! The driver and Windows' display settings. Installing and removing run in a
//! process of their own, which the app starts as administrator and waits for:
//! the app itself never is one.

mod config;
mod devices;
mod install;
#[cfg(test)]
mod landing;
mod monitors;
mod watch;

use std::fmt::Display;
use std::io::Write;
use std::mem::size_of;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_AMD64};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, IsWow64Process2, WaitForSingleObject, INFINITE,
};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::driver::{self, Driver, Installed, Marker, Problem, Seen, Task};

pub use install::helper;
pub use monitors::platform_monitors;

/// The record of what PocketPad installed, and the devices with the driver's
/// id. Either may fail to be read.
fn found() -> (Result<Option<Marker>, ()>, Result<Vec<Seen>, ()>) {
    let marker = install::folder()
        .map_err(drop)
        .and_then(|folder| driver::read_record(&folder).map_err(drop));
    let devices = devices::ours().map_err(drop).map(|(_, found)| {
        let seen = found.into_iter().map(|device| device.seen);
        seen.collect()
    });
    (marker, devices)
}

/// What there is of the driver. Needs no administrator.
pub fn driver() -> Driver {
    let (marker, devices) = found();
    driver::told_apart(
        x64(),
        marker.as_ref().map(Option::as_ref).map_err(|_| ()),
        devices.as_deref().map_err(|_| ()),
    )
}

/// Whether every virtual screen there can be is of PocketPad's own device, and
/// so its own to take off. Needs no administrator.
fn every_one_ours() -> bool {
    let (Ok(marker), Ok(devices)) = found() else {
        return false;
    };
    driver::every_one_ours(marker.as_ref(), &devices)
}

/// Installs the driver. Waits for the user and for Windows, so call it from a
/// thread that may.
pub fn install() -> Result<Installed, Problem> {
    elevated(Task::Install)
}

/// Removes what `install` put there. Waits, as `install` does.
pub fn remove() -> Result<Installed, Problem> {
    elevated(Task::Remove)
}

/// Whether the processor is one the driver is built for. An x64 program also
/// runs on ARM, where Windows has to be asked what it really runs on.
fn x64() -> bool {
    let mut process = IMAGE_FILE_MACHINE::default();
    let mut native = IMAGE_FILE_MACHINE::default();
    // SAFETY: the handle needs no closing, and both values outlive the call.
    let asked =
        unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, Some(&mut native)) }.is_ok();
    asked && native == IMAGE_FILE_MACHINE_AMD64
}

/// Runs this exe as administrator to do `task`, and says what came of it.
/// Windows asks the user first. All that is passed on is the one flag.
fn elevated(task: Task) -> Result<Installed, Problem> {
    let exe = std::env::current_exe().map_err(|error| problem(&error))?;
    let exe = HSTRING::from(exe.as_os_str());
    let flag = HSTRING::from(task.flag());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(flag.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call, and what is initialised is undone.
    let started = unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let started = ShellExecuteExW(&mut info);
        if com.is_ok() {
            CoUninitialize();
        }
        started
    };
    started.map_err(|error| Problem::from_windows(number(&error)))?;
    let mut code = 0;
    // SAFETY: the handle is ours to close, and `code` outlives the call.
    let ended = unsafe {
        let waited = WaitForSingleObject(info.hProcess, INFINITE);
        let ended = match waited {
            WAIT_OBJECT_0 => GetExitCodeProcess(info.hProcess, &mut code),
            _ => Err(windows::core::Error::from_thread()),
        };
        let _ = CloseHandle(info.hProcess);
        ended
    };
    ended.map_err(|error| Problem::from_windows(number(&error)))?;
    driver::outcome(code)
}

/// Windows' own number for an error.
fn number(error: &windows::core::Error) -> u32 {
    let code = error.code().0 as u32;
    if code >> 16 == 0x8007 {
        code & 0xFFFF
    } else {
        code
    }
}

fn problem(error: &std::io::Error) -> Problem {
    Problem::from_windows(error.raw_os_error().map_or(1, |code| code as u32))
}

/// For whoever redirects the helper's errors, as CI does. Nobody else sees it,
/// and a write that fails is no reason to stop.
fn note(line: impl Display) {
    let _ = writeln!(std::io::stderr(), "{line}");
}
