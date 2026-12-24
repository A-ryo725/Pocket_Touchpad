//! The registry entry and the shortcut, as Windows holds them.

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::{fs, io, thread};

use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_ROUTINE_FLAGS,
    REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    FOLDERID_Programs, IShellLinkW, SHGetKnownFolderPath, SHStrDupW, ShellLink, KF_FLAG_DEFAULT,
    SLGP_RAWPATH,
};

use super::{SignIn, StartMenu};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
/// Where Task Manager and Settings keep what they have turned off.
const APPROVED: PCWSTR =
    w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run");

/// The value of this name under the `Run` key of the current user.
pub struct SignInEntry(HSTRING);

impl SignInEntry {
    pub fn new(name: &str) -> Self {
        Self(name.into())
    }

    /// The bytes of a value, or `None` if there is none.
    fn read(&self, key: PCWSTR, kind: REG_ROUTINE_FLAGS) -> io::Result<Option<Vec<u8>>> {
        let mut bytes = 0u32;
        let get = |data, bytes: &mut u32| unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                &self.0,
                kind,
                None,
                data,
                Some(bytes),
            )
        };
        match get(None, &mut bytes) {
            ERROR_FILE_NOT_FOUND => return Ok(None),
            status => check(status)?,
        }
        let mut data = vec![0u8; bytes as usize];
        check(get(Some(data.as_mut_ptr().cast()), &mut bytes))?;
        data.truncate(bytes as usize);
        Ok(Some(data))
    }
}

impl SignIn for SignInEntry {
    fn command(&self) -> io::Result<Option<String>> {
        Ok(self.read(RUN, RRF_RT_REG_SZ)?.map(|bytes| {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .take_while(|&unit| unit != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }))
    }

    fn set_command(&self, command: &str) -> io::Result<()> {
        let command = wide(OsStr::new(command));
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                &self.0,
                REG_SZ.0,
                Some(command.as_ptr().cast()),
                size_of_val(command.as_slice()) as u32,
            )
        })
    }

    fn remove_command(&self) -> io::Result<()> {
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, &self.0) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }

    fn approval(&self) -> io::Result<Option<Vec<u8>>> {
        self.read(APPROVED, RRF_RT_REG_BINARY)
    }
}

/// A shortcut file, signed with the sender of the app's toasts.
pub struct Shortcut {
    file: PathBuf,
    app_id: String,
}

impl Shortcut {
    pub fn new(file: PathBuf, app_id: &str) -> Self {
        Self {
            file,
            app_id: app_id.into(),
        }
    }

    /// `name`.lnk among the programs of the user's Start menu.
    pub fn in_start_menu(name: &str, app_id: &str) -> io::Result<Self> {
        let folder = unsafe {
            let found = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None)?;
            let folder = PathBuf::from(OsString::from_wide(found.as_wide()));
            CoTaskMemFree(Some(found.0.cast()));
            folder
        };
        Ok(Self::new(folder.join(format!("{name}.lnk")), app_id))
    }
}

impl StartMenu for Shortcut {
    fn target(&self) -> io::Result<Option<PathBuf>> {
        if !self.file.try_exists()? {
            return Ok(None);
        }
        let file = wide(self.file.as_os_str());
        with_com(move || unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            // One that cannot be read points nowhere, and is written again.
            if link
                .cast::<IPersistFile>()?
                .Load(PCWSTR(file.as_ptr()), STGM_READ)
                .is_err()
            {
                return Ok(Some(PathBuf::new()));
            }
            let mut path = [0u16; 1024];
            link.GetPath(&mut path, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            let length = path
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(path.len());
            Ok(Some(PathBuf::from(OsString::from_wide(&path[..length]))))
        })
    }

    fn create(&self, exe: &Path) -> io::Result<()> {
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = wide(self.file.as_os_str());
        let target = wide(exe.as_os_str());
        let folder = wide(exe.parent().unwrap_or(exe).as_os_str());
        let app_id = wide(OsStr::new(&self.app_id));
        with_com(move || unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(PCWSTR(target.as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(folder.as_ptr()))?;
            link.SetDescription(w!("スマホをタッチパッドにします"))?;
            let properties: IPropertyStore = link.cast()?;
            properties.SetValue(&PKEY_AppUserModel_ID, &text(&app_id)?)?;
            properties.Commit()?;
            link.cast::<IPersistFile>()?
                .Save(PCWSTR(file.as_ptr()), true)
        })
    }

    fn remove(&self) -> io::Result<()> {
        match fs::remove_file(&self.file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// A property value of the kind the shell expects for a name: `VT_LPWSTR`, which
/// frees its copy when dropped. `value` ends with a zero.
fn text(value: &[u16]) -> Result<PROPVARIANT> {
    let mut variant = PROPVARIANT::default();
    unsafe {
        let inner = &mut *variant.Anonymous.Anonymous;
        inner.Anonymous.pwszVal = SHStrDupW(PCWSTR(value.as_ptr()))?;
        inner.vt = VT_LPWSTR;
    }
    Ok(variant)
}

/// Runs on a thread of its own, so that how COM is set up there is nobody
/// else's concern. Every interface is released before it is torn down.
fn with_com<T: Send + 'static>(run: impl FnOnce() -> Result<T> + Send + 'static) -> io::Result<T> {
    let work = move || -> Result<T> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
        let result = run();
        unsafe { CoUninitialize() };
        result
    };
    match thread::spawn(work).join() {
        Ok(result) => Ok(result?),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    Ok(status.ok()?)
}

/// With the zero that ends it.
fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::REG_BINARY;

    use super::*;
    use crate::testing::TempDir;

    /// A value name of this test's own, so the real entry is never touched.
    fn entry(purpose: &str) -> SignInEntry {
        SignInEntry::new(&format!("PocketPad-test-{purpose}-{}", std::process::id()))
    }

    /// Removes what a test wrote, even if it failed.
    struct Cleanup(SignInEntry);

    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = self.0.remove_command();
            let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, APPROVED, &self.0 .0) };
        }
    }

    #[test]
    fn the_sign_in_entry_is_written_read_and_removed() {
        let held = Cleanup(entry("run"));
        let entry = &held.0;
        assert_eq!(entry.command().unwrap(), None);
        entry.remove_command().unwrap();
        let command = r#""C:\Users\テスト ユーザー\PocketPad.exe" --autostart"#;
        entry.set_command(command).unwrap();
        assert_eq!(entry.command().unwrap().as_deref(), Some(command));
        entry.remove_command().unwrap();
        assert_eq!(entry.command().unwrap(), None);
    }

    #[test]
    fn what_windows_turned_off_is_read_from_its_own_key() {
        let held = Cleanup(entry("approved"));
        let entry = &held.0;
        assert_eq!(entry.approval().unwrap(), None);
        let disabled = [3u8, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                APPROVED,
                &entry.0,
                REG_BINARY.0,
                Some(disabled.as_ptr().cast()),
                disabled.len() as u32,
            )
        })
        .unwrap();
        assert_eq!(entry.approval().unwrap(), Some(disabled.to_vec()));
    }

    fn app_id_of(file: &Path) -> String {
        let file = wide(file.as_os_str());
        with_com(move || unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.cast::<IPersistFile>()?
                .Load(PCWSTR(file.as_ptr()), STGM_READ)?;
            let value = link
                .cast::<IPropertyStore>()?
                .GetValue(&PKEY_AppUserModel_ID)?;
            assert_eq!(value.Anonymous.Anonymous.vt, VT_LPWSTR);
            Ok(value
                .Anonymous
                .Anonymous
                .Anonymous
                .pwszVal
                .to_string()
                .unwrap())
        })
        .unwrap()
    }

    /// The same file, however its folders are written.
    fn assert_points_at(shortcut: &Shortcut, file: &Path) {
        let target = shortcut.target().unwrap().unwrap();
        assert_eq!(
            target.canonicalize().unwrap(),
            file.canonicalize().unwrap(),
            "{target:?}"
        );
    }

    #[test]
    fn the_shortcut_points_at_the_exe_and_follows_it() {
        let dir = TempDir::new();
        // As the programs folder of a user who has none yet.
        let file = dir.0.join("Programs").join("PocketPad.lnk");
        let shortcut = Shortcut::new(file.clone(), "app.pocketpad.test");
        assert_eq!(shortcut.target().unwrap(), None);
        shortcut.remove().unwrap();

        let exe = dir.0.join("置き場所 1").join("PocketPad.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"").unwrap();
        shortcut.create(&exe).unwrap();
        assert_points_at(&shortcut, &exe);

        // Written over, as after a move.
        let moved = dir.0.join("moved.exe");
        fs::rename(&exe, &moved).unwrap();
        shortcut.create(&moved).unwrap();
        assert_points_at(&shortcut, &moved);

        shortcut.remove().unwrap();
        assert_eq!(shortcut.target().unwrap(), None);
        assert!(!file.exists());
    }

    /// Wine does not keep the properties of a shortcut, so this one passes on
    /// Windows only.
    #[test]
    fn the_shortcut_names_the_toasts_sender() {
        let dir = TempDir::new();
        let file = dir.0.join("PocketPad.lnk");
        let exe = dir.0.join("PocketPad.exe");
        fs::write(&exe, b"").unwrap();
        let shortcut = Shortcut::new(file.clone(), "app.pocketpad.test");
        shortcut.create(&exe).unwrap();
        assert_eq!(app_id_of(&file), "app.pocketpad.test");
    }

    #[test]
    fn a_name_is_handed_to_the_shell_as_a_wide_string() {
        let value = text(&wide(OsStr::new("app.pocketpad.test"))).unwrap();
        let (kind, held) = unsafe {
            let inner = &value.Anonymous.Anonymous;
            (inner.vt, inner.Anonymous.pwszVal.to_string().unwrap())
        };
        assert_eq!((kind, held.as_str()), (VT_LPWSTR, "app.pocketpad.test"));
    }

    #[test]
    fn a_shortcut_that_cannot_be_read_points_nowhere() {
        let dir = TempDir::new();
        let file = dir.0.join("PocketPad.lnk");
        fs::write(&file, b"not a shortcut").unwrap();
        let shortcut = Shortcut::new(file, "app.pocketpad.test");
        assert_eq!(shortcut.target().unwrap(), Some(PathBuf::new()));
    }

    #[test]
    fn the_start_menu_shortcut_goes_among_the_programs() {
        // Only looks: nothing is written to the real Start menu.
        let shortcut = Shortcut::in_start_menu("PocketPad-test", "app.pocketpad.test").unwrap();
        assert!(shortcut.file.ends_with("Programs/PocketPad-test.lnk"));
        assert!(shortcut.file.is_absolute(), "{:?}", shortcut.file);
    }
}
