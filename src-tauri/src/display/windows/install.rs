//! What the helper does as administrator. Everything that is installed or
//! removed is in here: no certificate, no signing setting, and no prompt is
//! answered for anyone. It takes nothing from whoever started it.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use windows::core::{w, BOOL, GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupUninstallOEMInfW, UpdateDriverForPlugAndPlayDevicesW, INSTALLFLAG_FORCE,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ELEVATION_REQUIRED, ERROR_FILE_NOT_FOUND, ERROR_NOT_SUPPORTED,
    ERROR_SUCCESS, ERROR_UNSUPPORTED_TYPE, ERROR_WRITE_FAULT, HANDLE, WAIT_ABANDONED,
    WAIT_OBJECT_0, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::{
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, FOLDERID_Windows, IsUserAnAdmin, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

use super::config::{self, Snapshot};
use super::{devices, note, number, x64};
use crate::display::driver::{
    self, file, Installed, Marker, Problem, Removal, Seen, Task, FILES, HARDWARE_ID, MARKER,
    MARKER_TMP,
};
use crate::display::retried;

/// Where the driver looks for the folder of its settings.
const PARENT_KEY: PCWSTR = w!("SOFTWARE\\MikeTheTech");
const KEY: PCWSTR = w!("SOFTWARE\\MikeTheTech\\VirtualDisplayDriver");
const VALUE: PCWSTR = w!("VDDPATH");
/// Windows makes this for the driver and leaves it when the driver goes.
const UMDF: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\WUDF\\Services\\MttVDD");

/// ERROR_INTERNAL_ERROR, for a fault of our own.
const PANICKED: Problem = Problem::Failed(1359);

/// Held while a helper installs or removes. `Global`, as another user's session
/// is the same machine.
const ONE_AT_A_TIME: PCWSTR = w!("Global\\PocketPadDisplayHelper");

/// Does what a launch with `--install-display` or `--remove-display` asks and
/// gives the code to end with. Nothing for any other launch.
pub fn helper(args: impl Iterator<Item = OsString>) -> Option<i32> {
    let outcome = driver::task(args)?.and_then(|task| {
        harden();
        let _alone = Alone::take()?;
        let done = catch_unwind(|| match task {
            Task::Install => install(),
            Task::Remove => remove().and_then(Removal::outcome),
        });
        done.unwrap_or(Err(PANICKED))
    });
    note(format_args!("結果: {outcome:?}"));
    Some(driver::exit_code(outcome))
}

fn harden() {
    // SAFETY: plain values, set before anything else is done.
    unsafe {
        // As administrator, nothing is loaded from the folder of the exe, which
        // anyone may be able to write to.
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        // Without it Windows scales the positions it tells.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// This helper's turn, until dropped. Any program may make a mutex of this
/// name first; all it can do with that is keep the helper from working, as
/// nothing is done without the turn.
struct Alone(HANDLE);

impl Alone {
    fn take() -> Result<Self, Problem> {
        // SAFETY: a constant string. The handle is closed by `drop`.
        let made = unsafe { CreateMutexW(None, false, ONE_AT_A_TIME) };
        let handle = made.map_err(|error| {
            note(format_args!("順番を取れません: {}", error.message()));
            Problem::Busy
        })?;
        // SAFETY: the handle is open.
        match unsafe { WaitForSingleObject(handle, 0) } {
            // Abandoned: the one before was ended without letting go.
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => {
                // SAFETY: opened above and closed only here.
                let _ = unsafe { CloseHandle(handle) };
                Err(Problem::Busy)
            }
        }
    }
}

impl Drop for Alone {
    fn drop(&mut self) {
        // SAFETY: owned by this thread since `take`, and closed only here.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

fn install() -> Result<Installed, Problem> {
    require_admin()?;
    if !x64() {
        return Err(Problem::Failed(ERROR_NOT_SUPPORTED.0));
    }
    let folder = folder()?;
    plain_folders(&folder)?;
    // What is there already is left as it is.
    let record = step("入れた記録を読む", driver::read_record(&folder))?;
    let (_, found) = windows_step("デバイスを調べる", devices::ours())?;
    let found: Vec<Seen> = found.into_iter().map(|device| device.seen).collect();
    if driver::stands_in_the_way(record.as_ref(), &found) {
        return Err(Problem::Existing);
    }
    // A record that was never finished is all there is if the first write was
    // cut off, and nothing had been done by then.
    let taken = |entry: io::Result<fs::DirEntry>| {
        entry.map_or(true, |entry| entry.file_name() != MARKER_TMP)
    };
    match fs::read_dir(&folder).map(|mut entries| entries.any(taken)) {
        Ok(true) => return Err(Problem::Folder),
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return step("入れる場所を調べる", Err(error))
        }
        _ => {}
    }
    match registry_path() {
        Ok(Some(path)) if Path::new(&path) != folder => return Err(Problem::Folder),
        Ok(_) => {}
        Err(ERROR_UNSUPPORTED_TYPE) => return Err(Problem::Folder),
        Err(code) => {
            return step(
                "VDDPATH を読む",
                Err(io::Error::from_raw_os_error(code.0 as i32)),
            )
        }
    }
    let screens = step("画面の構成を読む", config::snapshot())?;
    // Every copy there is now has to be known, or one of them could be taken
    // for ours later.
    let (before, unread) = copies_of_the_inf()?;
    if let Some(error) = unread {
        return step("ドライバの一覧を読む", Err(error));
    }
    let mut marker = Marker {
        device: None,
        before: Some(before),
        umdf_was_there: key_exists(UMDF),
    };
    driver::in_new_folder(&folder, || {
        step("フォルダーを作る", fs::create_dir_all(&folder))?;
        plain_folders(&folder)?;
        write_marker(&folder, &marker)
    })?;

    // From here on there is something to take back.
    let done = catch_unwind(AssertUnwindSafe(|| {
        let restart = put_in(&folder, &mut marker)?;
        let settled = settle(&screens, &marker);
        // There is one code to end with. The screens are what the user has to
        // see to now; Windows asks for its restart by itself.
        if restart && settled.is_err() {
            note("PCの再起動も必要です");
        }
        settled.map(|()| restart)
    }));
    match done.unwrap_or(Err(PANICKED)) {
        Ok(true) => Ok(Installed::Restart),
        Ok(false) => Ok(Installed::Done),
        // The driver is in; only the screens are not as they were.
        Err(Problem::Screens) => Err(Problem::Screens),
        Err(problem) => {
            note(format_args!("入れた分を元に戻します: {problem:?}"));
            let rollback = catch_unwind(AssertUnwindSafe(|| {
                take_out(&folder, &marker, Some(screens))
            }));
            let rollback = rollback.unwrap_or(Err(PANICKED));
            note(format_args!("元に戻した結果: {rollback:?}"));
            Err(driver::after_rollback(problem, rollback))
        }
    }
}

/// Puts the files in place, makes the device and gives it the driver. True if
/// Windows has to restart to finish.
fn put_in(folder: &Path, marker: &mut Marker) -> Result<bool, Problem> {
    for name in FILES {
        // Every one of them is embedded, which a test sees to.
        let bytes = file(name).ok_or(PANICKED)?;
        step(name, fs::write(folder.join(name), bytes))?;
    }
    set_registry_path(folder)?;
    let mut written = Ok(());
    let created = devices::create(true, |id| {
        marker.device = Some(id.into());
        written = write_marker(folder, marker);
        written.map_err(|_| windows::core::Error::from(ERROR_WRITE_FAULT))
    });
    written?;
    windows_step("デバイスを作る", created)?;
    let inf = HSTRING::from(folder.join("MttVDD.inf").as_os_str());
    let mut reboot = BOOL(0);
    // SAFETY: the strings end in a zero and outlive the call.
    let updated = unsafe {
        UpdateDriverForPlugAndPlayDevicesW(
            None,
            &HSTRING::from(HARDWARE_ID),
            &inf,
            INSTALLFLAG_FORCE,
            Some(&mut reboot),
        )
    };
    windows_step("ドライバを入れる", updated)?;
    Ok(reboot.as_bool())
}

/// Takes the new monitor off the desktop and sees to the owner's screens.
fn settle(was: &Snapshot, marker: &Marker) -> Result<(), Problem> {
    // Windows adds a new monitor to the desktop by itself, after a moment.
    for _ in 0..20 {
        // A screen that is just arriving may not be readable yet.
        if config::current().is_ok_and(|(_, screens)| screens.iter().any(|s| s.ours)) {
            break;
        }
        sleep(Duration::from_millis(500));
    }
    // Another device of the driver may have come while Windows was asking, and
    // its screen is not ours to take off.
    let listed = retried(devices::ours, || sleep(Duration::from_millis(500)));
    let only_ours = listed
        .as_ref()
        .is_ok_and(|(_, found)| found.iter().all(|device| marker.owns(&device.seen)));
    if only_ours {
        if let Err(why) = config::detach() {
            note(why);
        }
    } else if listed.is_ok() {
        note("ほかの機器があるので、仮想モニターは外しません");
    } else {
        note("機器を調べられないので、仮想モニターは外しません");
    }
    if !config::as_before(&was.screens) {
        config::restore(was, only_ours).map_err(|why| {
            note(why);
            Problem::Screens
        })?;
    }
    // Not knowing whose devices are there, the virtual screen may have been left
    // on the desktop, which is no success.
    listed.map(drop).map_err(|error| {
        note(format_args!("機器を調べられません: {}", error.message()));
        Problem::Screens
    })
}

fn remove() -> Result<Removal, Problem> {
    require_admin()?;
    let folder = folder()?;
    plain_folders(&folder)?;
    let Some(marker) = step("入れた記録を読む", driver::read_record(&folder))? else {
        // Nothing here is ours to remove.
        let (_, found) = windows_step("デバイスを調べる", devices::ours())?;
        return if found.is_empty() {
            Ok(Removal {
                failed: None,
                restart: false,
                screens_left: false,
            })
        } else {
            Err(Problem::Existing)
        };
    };
    // Removing is the way out of trouble, so it does not depend on this.
    let screens = config::snapshot().ok();
    take_out(&folder, &marker, screens)
}

/// Removes what the record says was put there, and nothing else.
fn take_out(folder: &Path, marker: &Marker, before: Option<Snapshot>) -> Result<Removal, Problem> {
    let (list, found) = windows_step("デバイスを調べる", devices::ours())?;
    let (made, others): (Vec<_>, Vec<_>) = found
        .into_iter()
        .partition(|device| marker.owns(&device.seen));
    // Someone else's monitor stays as it is set.
    let may_take_off = others.is_empty();
    if !made.is_empty() && may_take_off {
        if let Err(why) = config::detach() {
            note(why);
        }
    }
    let expected = before.map(|mut was| {
        // With the virtual screen in it, the old configuration cannot be given
        // back once the device is gone.
        if was.screens.iter().any(|screen| screen.ours) {
            if let Ok((config, _)) = config::current() {
                was.config = config;
            }
        }
        was
    });
    let mut restart = false;
    for device in &made {
        match windows_step("デバイスを削除する", devices::remove(&list, device)) {
            Ok(reboot) => restart |= reboot,
            // Its driver and settings are still in use, so they stay.
            Err(problem) => {
                return Ok(Removal {
                    failed: Some(problem),
                    restart: true,
                    screens_left: false,
                })
            }
        }
    }
    // Everything else is tried, so that one failure does not leave the rest.
    let mut done = Ok(());
    // Another device of the same driver goes on using these.
    if may_take_off {
        done = done.and(remove_packages(marker));
        if !marker.umdf_was_there {
            done = done.and(remove_umdf_key());
        }
    }
    done = done.and(remove_registry_path(folder));
    // The record stays while something is left, so that this can be run again.
    if done.is_ok() {
        done = remove_files(folder);
    }
    let mut screens_left = false;
    if let Some(was) = expected {
        // Windows may take a moment to settle after a monitor went.
        sleep(Duration::from_secs(1));
        match config::read() {
            // Not read is not gone, so nothing is made of it but that the
            // screens are for the user to see to.
            Err(error) => {
                note(format_args!(
                    "画面の構成を読めないので、ほかの画面は確かめていません: {error}"
                ));
                screens_left = true;
            }
            Ok((_, now)) => {
                let was = was.without_gone(&now);
                if !config::stayed(&was.screens, &now) {
                    screens_left = config::restore(&was, may_take_off).map_err(note).is_err();
                }
            }
        }
    }
    // There is one code to end with, which may be that of the screens.
    if restart && screens_left {
        note("PCの再起動も必要です");
    }
    Ok(Removal {
        failed: done.err(),
        restart,
        screens_left,
    })
}

/// The copies Windows made of our INF, but for those it had before. One that
/// cannot be read is left, as it may be anyone's.
fn remove_packages(marker: &Marker) -> Result<(), Problem> {
    let Some(before) = &marker.before else {
        note("記録が途中で切れているので、ドライバの写しは削除しません");
        return Ok(());
    };
    let (copies, unread) = copies_of_the_inf()?;
    if let Some(error) = unread {
        note(format_args!("読めないドライバの一覧があります: {error}"));
    }
    let mut done = Ok(());
    for name in copies {
        if before.contains(&name) {
            continue;
        }
        // SAFETY: a string that ends in a zero. Without the force flag a
        // package that a device still uses stays. Its error is read at once.
        let removed = unsafe { SetupUninstallOEMInfW(&HSTRING::from(&name), 0, None).ok() };
        done = done.and(windows_step(&name, removed));
    }
    done
}

fn remove_files(folder: &Path) -> Result<(), Problem> {
    // The record last.
    for name in FILES.into_iter().chain([MARKER_TMP, MARKER]) {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return step(name, Err(error));
            }
            _ => {}
        }
    }
    // Both stay if something of someone else is in them.
    let _ = fs::remove_dir(folder);
    if let Some(parent) = folder.parent() {
        let _ = fs::remove_dir(parent);
    }
    Ok(())
}

fn require_admin() -> Result<(), Problem> {
    // SAFETY: takes nothing.
    if unsafe { IsUserAnAdmin() }.as_bool() {
        return Ok(());
    }
    Err(Problem::Failed(ERROR_ELEVATION_REQUIRED.0))
}

/// From Windows itself, not from a variable the caller could set.
fn known_folder(id: &GUID) -> Result<PathBuf, Problem> {
    // SAFETY: the string is read once and then freed, as it has to be.
    unsafe {
        let path = windows_step(
            "Windowsのフォルダーを調べる",
            SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None),
        )?;
        let found = PathBuf::from(String::from_utf16_lossy(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(found)
    }
}

/// Where the driver's files go, which only an administrator may write to.
pub fn folder() -> Result<PathBuf, Problem> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?
        .join("PocketPad")
        .join("display"))
}

/// Refuses a folder that leads elsewhere, as what is written and deleted here
/// is done as administrator. Both our folders, where they are there.
fn plain_folders(folder: &Path) -> Result<(), Problem> {
    for path in folder.ancestors().take(2) {
        match fs::symlink_metadata(path) {
            Ok(found)
                if !found.is_dir()
                    || found.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 =>
            {
                return Err(Problem::Folder);
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return step("入れる場所を調べる", Err(error));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The `oem*.inf` files of Windows that are byte for byte our INF, and why one
/// of them could not be read, if one could not.
fn copies_of_the_inf() -> Result<(Vec<String>, Option<io::Error>), Problem> {
    let ours = file("MttVDD.inf").ok_or(PANICKED)?;
    let folder = known_folder(&FOLDERID_Windows)?.join("INF");
    step("ドライバの一覧を読む", driver::copies_of(&ours, &folder))
}

fn write_marker(folder: &Path, marker: &Marker) -> Result<(), Problem> {
    step(MARKER, driver::write_record(folder, marker))
}

fn step<T>(what: &str, result: io::Result<T>) -> Result<T, Problem> {
    match result {
        Ok(value) => {
            note(format_args!("OK: {what}"));
            Ok(value)
        }
        Err(error) => {
            note(format_args!("失敗: {what}: {error}"));
            Err(super::problem(&error))
        }
    }
}

fn windows_step<T>(what: &str, result: windows::core::Result<T>) -> Result<T, Problem> {
    match result {
        Ok(value) => {
            note(format_args!("OK: {what}"));
            Ok(value)
        }
        Err(error) => {
            let code = number(&error);
            note(format_args!(
                "失敗: {what}: 0x{code:08X} {}",
                error.message()
            ));
            Err(Problem::from_windows(code))
        }
    }
}

fn registry(what: &str, code: WIN32_ERROR) -> Result<(), Problem> {
    let result = match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(io::Error::from_raw_os_error(code.0 as i32)),
    };
    step(what, result)
}

/// What VDDPATH holds, if it is there.
fn registry_path() -> Result<Option<String>, WIN32_ERROR> {
    let mut units = [0u16; 1024];
    let mut size = size_of_val(&units) as u32;
    // SAFETY: the buffer is as long as `size` says.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            VALUE,
            RRF_RT_REG_SZ,
            None,
            Some(units.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    match code {
        ERROR_FILE_NOT_FOUND => Ok(None),
        ERROR_SUCCESS => {
            let length = units.iter().position(|&unit| unit == 0).unwrap_or(0);
            Ok(Some(String::from_utf16_lossy(&units[..length])))
        }
        code => Err(code),
    }
}

fn set_registry_path(folder: &Path) -> Result<(), Problem> {
    let bytes: Vec<u8> = folder
        .to_string_lossy()
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut key = HKEY::default();
    // SAFETY: the key is closed below, and the bytes are a slice.
    unsafe {
        let made = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            KEY,
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        registry("レジストリのキーを作る", made)?;
        let set = RegSetValueExW(key, VALUE, None, REG_SZ, Some(&bytes));
        let _ = RegCloseKey(key);
        registry("VDDPATH を書く", set)
    }
}

/// Removes our value, and the keys if nothing else is in them.
fn remove_registry_path(folder: &Path) -> Result<(), Problem> {
    match registry_path() {
        Ok(Some(path)) if Path::new(&path) == folder => {
            // SAFETY: constant strings.
            let removed = unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, KEY, VALUE) };
            registry("VDDPATH を削除する", removed)?;
        }
        // Someone else's, which stays.
        Ok(Some(_)) | Err(ERROR_UNSUPPORTED_TYPE) => return Ok(()),
        Ok(None) => {}
        Err(code) => return registry("VDDPATH を読む", code),
    }
    for key in [KEY, PARENT_KEY] {
        if is_empty_key(key) {
            // SAFETY: a constant string. A key with subkeys is not deleted.
            let removed = unsafe { RegDeleteKeyW(HKEY_LOCAL_MACHINE, key) };
            registry("空になったレジストリのキーを削除する", removed)?;
        }
    }
    Ok(())
}

fn open(name: PCWSTR, key: &mut HKEY) -> WIN32_ERROR {
    // SAFETY: a constant string, and `key` outlives the call.
    unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, name, None, KEY_READ, key) }
}

/// Whether the key is there. One that cannot be looked at is taken to be.
fn key_exists(name: PCWSTR) -> bool {
    let mut key = HKEY::default();
    let opened = open(name, &mut key);
    if opened == ERROR_SUCCESS {
        // SAFETY: opened above and closed only here.
        let _ = unsafe { RegCloseKey(key) };
    }
    opened != ERROR_FILE_NOT_FOUND
}

fn remove_umdf_key() -> Result<(), Problem> {
    if !key_exists(UMDF) {
        return Ok(());
    }
    // SAFETY: a constant string that names one key.
    let removed = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, UMDF) };
    registry("WUDF のキーを削除する", removed)
}

fn is_empty_key(name: PCWSTR) -> bool {
    let mut key = HKEY::default();
    let (mut subkeys, mut values) = (0, 0);
    if open(name, &mut key) != ERROR_SUCCESS {
        return false;
    }
    // SAFETY: the key is closed below, and the counts outlive the call.
    unsafe {
        let asked = RegQueryInfoKeyW(
            key,
            None,
            None,
            None,
            Some(&mut subkeys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        let _ = RegCloseKey(key);
        asked == ERROR_SUCCESS && subkeys == 0 && values == 0
    }
}

/// Run by CI only, on its disposable machine.
#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;
    use crate::display::driver::{read_record, Driver};

    /// A device of the driver's id that PocketPad did not make, taken away
    /// again however the test ends.
    struct Foreign(String);

    impl Drop for Foreign {
        fn drop(&mut self) {
            let (list, found) = devices::ours().unwrap();
            for device in found.iter().filter(|device| device.seen.id == self.0) {
                devices::remove(&list, device).unwrap();
            }
        }
    }

    fn run(task: Task) -> Result<Installed, Problem> {
        let exe = std::env::var_os("POCKETPAD_EXE").expect("the exe to try");
        // As administrator already, so this is the helper without the prompt.
        let ended = Command::new(exe).arg(task.flag()).status().unwrap();
        driver::outcome(ended.code().unwrap() as u32)
    }

    fn there() -> Vec<String> {
        let (_, found) = devices::ours().unwrap();
        found.into_iter().map(|device| device.seen.id).collect()
    }

    /// Makes a device as someone else's installer would, without our mark.
    fn foreign() -> Foreign {
        let mut id = String::new();
        devices::create(false, |made| {
            id = made.into();
            Ok(())
        })
        .unwrap();
        Foreign(id)
    }

    #[test]
    #[ignore = "makes a device, so CI only"]
    fn a_driver_that_was_there_already_is_left_alone() {
        assert!(
            std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
            "CI only"
        );
        assert!(there().is_empty(), "not a clean machine");
        let foreign = foreign();
        let id = foreign.0.clone();
        assert_eq!(super::super::driver(), Driver::Other);
        let folder = folder().unwrap();
        for task in [Task::Install, Task::Remove] {
            assert_eq!(run(task), Err(Problem::Existing), "{task:?}");
            assert_eq!(there(), [id.as_str()], "{task:?}");
            assert!(!folder.exists(), "{task:?}");
            assert_eq!(registry_path(), Ok(None), "{task:?}");
        }
        drop(foreign);
        assert!(there().is_empty());
    }

    /// Someone deletes our device in Device Manager and installs the driver by
    /// its own installer: Windows gives their device the id that ours had.
    #[test]
    #[ignore = "needs the installed driver and makes a device: CI only"]
    fn a_device_that_took_our_id_is_not_taken_for_ours() {
        assert!(
            std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
            "CI only"
        );
        assert_eq!(super::super::driver(), Driver::Ours);
        let folder = folder().unwrap();
        let marker = read_record(&folder).unwrap().expect("our record");
        let ours = marker.device.clone().expect("the id of our device");
        {
            let (list, found) = devices::ours().unwrap();
            devices::remove(&list, &found[0]).unwrap();
        }
        let foreign = foreign();
        println!("ours was {ours}, the new one is {}", foreign.0);
        assert!(foreign.0.eq_ignore_ascii_case(&ours), "another id");
        let inf = HSTRING::from(folder.join("MttVDD.inf").as_os_str());
        // SAFETY: the strings end in a zero and outlive the call.
        unsafe {
            UpdateDriverForPlugAndPlayDevicesW(
                None,
                &HSTRING::from(HARDWARE_ID),
                &inf,
                INSTALLFLAG_FORCE,
                None,
            )
        }
        .unwrap();
        assert_eq!(super::super::driver(), Driver::Other);
        let packages = || copies_of_the_inf().unwrap().0;
        let theirs = packages();
        assert!(!theirs.is_empty());

        assert_eq!(run(Task::Remove), Ok(Installed::Done));
        assert_eq!(there(), [foreign.0.as_str()]);
        assert_eq!(packages(), theirs);
        // Only our own things went.
        assert!(!folder.exists());
        assert_eq!(registry_path(), Ok(None));
        assert_eq!(super::super::driver(), Driver::Other);

        // Cleared away for the steps that come after.
        drop(foreign);
        remove_packages(&Marker {
            device: None,
            before: Some(Vec::new()),
            umdf_was_there: false,
        })
        .unwrap();
        remove_umdf_key().unwrap();
        assert!(there().is_empty() && packages().is_empty());
    }
}
