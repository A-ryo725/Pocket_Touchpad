//! Windows' list of apps, their icons, its box for choosing a file, and the
//! opening. All of it waits, so none of it belongs on a thread that carries
//! input.

use std::ffi::c_void;
use std::mem::size_of;

use windows::core::{w, Interface, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, E_INVALIDARG, HWND, SIZE};
use windows::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HGDIOBJ,
};
use windows::Win32::Storage::EnhancedStorage::PKEY_Link_TargetParsingPath;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    BHID_EnumItems, FOLDERID_AppsFolder, FileOpenDialog, IEnumShellItems, IFileOpenDialog,
    IShellItem, IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
    SHCreateItemInKnownFolder, SHGetIDListFromObject, SHGetKnownFolderItem, ShellExecuteExW,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_NODEREFERENCELINKS,
    KF_FLAG_DEFAULT, SEE_MASK_FLAG_NO_UI, SEE_MASK_IDLIST, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SICHINT_CANONICAL, SIGDN, SIGDN_FILESYSPATH, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::{from_bgra, is_web, App, Failure, Icon, Launcher};

/// COM on this thread for as long as this lives. Made before any interface, so
/// that it goes after them all.
struct Com(bool);

impl Com {
    fn new() -> Com {
        // SAFETY: what is initialised here is undone by `drop`, on this thread.
        let done =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        // A thread set up another way already is left as it is.
        Com(done.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: this undoes the one call that succeeded.
            unsafe { CoUninitialize() };
        }
    }
}

/// The apps Windows lists that may be opened, in its own order.
pub fn list() -> Result<Vec<App>, Failure> {
    let _com = Com::new();
    unless_empty(listed().unwrap_or_default())
}

/// Windows always has apps, so none at all is a list that could not be read,
/// which the window says instead of showing it empty.
fn unless_empty(apps: Vec<App>) -> Result<Vec<App>, Failure> {
    if apps.is_empty() {
        Err(Failure::Failed(None))
    } else {
        Ok(apps)
    }
}

/// The icon of `app`, which has been tidied, at about `side` pixels square.
pub fn icon(app: &App, side: u32) -> Result<Icon, Failure> {
    let _com = Com::new();
    icon_of(app, side).ok_or(Failure::Failed(None))
}

/// Has the user choose a file in Windows' own box, over the window `owner`.
/// None if it was cancelled.
pub fn choose(owner: isize) -> Result<Option<App>, Failure> {
    let _com = Com::new();
    // A local, so that an error and what it holds go before COM does.
    let chosen = chosen(HWND(owner as *mut c_void));
    match chosen {
        // A name typed into the box may be of another kind of file.
        Ok(path) => App::of_file(&path).map(Some).ok_or(Failure::Failed(None)),
        Err(error) => match failure(&error) {
            Failure::Refused => Ok(None),
            failed => Err(failed),
        },
    }
}

pub fn platform_launcher() -> Box<dyn Launcher> {
    Box::new(Shell)
}

/// Opens as the Start menu does.
struct Shell;

impl Launcher for Shell {
    fn open(&mut self, app: &App) -> Result<(), Failure> {
        let mut app = app.clone();
        if !app.tidy() {
            return Err(Failure::Failed(None));
        }
        let _com = Com::new();
        match (&app.id, &app.path) {
            (Some(id), _) => open_listed(id),
            (None, Some(path)) => open_file(path),
            (None, None) => Err(Failure::Failed(None)),
        }
    }
}

fn listed() -> windows::core::Result<Vec<App>> {
    // SAFETY: the array and the count outlive each call that fills them.
    unsafe {
        let folder = apps_folder()?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut apps = Vec::new();
        loop {
            let mut next = [None];
            // A list that breaks off is still worth what it has given.
            if items.Next(&mut next, None).is_err() {
                break;
            }
            // The end is told by a success that gives nothing.
            let [Some(item)] = next else { break };
            apps.extend(listed_app(&item));
        }
        Ok(apps)
    }
}

/// None for an entry that cannot be read, or may not be opened.
fn listed_app(item: &IShellItem) -> Option<App> {
    if is_web_page(item) {
        return None;
    }
    let mut app = App {
        name: name_of(item, SIGDN_NORMALDISPLAY).ok()?,
        id: Some(name_of(item, SIGDN_PARENTRELATIVEPARSING).ok()?),
        path: None,
        icon: false,
    };
    app.tidy().then_some(app)
}

fn apps_folder() -> windows::core::Result<IShellItem> {
    // SAFETY: the id of the folder is a constant.
    unsafe { SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) }
}

/// The app of `id` in Windows' list, and nothing outside it: an `id` is free
/// text, which the shell could take for another place.
fn listed_item(id: &str) -> windows::core::Result<IShellItem> {
    let folder = apps_folder()?;
    let text = HSTRING::from(id);
    // SAFETY: the string and both items outlive the calls.
    unsafe {
        let item: IShellItem =
            SHCreateItemInKnownFolder(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, &text)?;
        // Zero for the same item.
        let inside = item
            .GetParent()?
            .Compare(&folder, SICHINT_CANONICAL.0 as u32)?
            == 0;
        let named =
            name_of(&item, SIGDN_PARENTRELATIVEPARSING)?.to_lowercase() == id.to_lowercase();
        if inside && named && !is_web_page(&item) {
            Ok(item)
        } else {
            Err(E_INVALIDARG.into())
        }
    }
}

/// Some entries of the list are shortcuts to web pages, told by where they
/// lead.
fn is_web_page(item: &IShellItem) -> bool {
    let Ok(item) = item.cast::<IShellItem2>() else {
        return false;
    };
    // SAFETY: the key is a constant. What is no shortcut has no such property.
    let target = unsafe { item.GetString(&PKEY_Link_TargetParsingPath) };
    target.and_then(taken).is_ok_and(|target| is_web(&target))
}

fn name_of(item: &IShellItem, form: SIGDN) -> windows::core::Result<String> {
    // SAFETY: the item is alive, and the string it gives is handed to `taken`.
    unsafe { item.GetDisplayName(form) }.and_then(taken)
}

/// The text of a string that Windows made for the caller, which is freed here.
fn taken(text: PWSTR) -> windows::core::Result<String> {
    // SAFETY: it ends with a zero, came from the COM allocator, and is not used
    // once freed.
    unsafe {
        let read = text.to_string();
        CoTaskMemFree(Some(text.as_ptr().cast_const().cast()));
        read.map_err(|_| E_INVALIDARG.into())
    }
}

fn open_listed(id: &str) -> Result<(), Failure> {
    let item = listed_item(id).map_err(|error| failure(&error))?;
    // SAFETY: the ID list is ours until freed, which is after the shell has
    // done with it.
    unsafe {
        let list = SHGetIDListFromObject(&item).map_err(|error| failure(&error))?;
        let opened = execute(SHELLEXECUTEINFOW {
            fMask: SEE_MASK_IDLIST,
            lpIDList: list.cast(),
            ..Default::default()
        });
        CoTaskMemFree(Some(list.cast_const().cast()));
        opened
    }
}

fn open_file(path: &str) -> Result<(), Failure> {
    // Up to and with the last `\`: `C:` alone would be another folder.
    let end = path.rfind('\\').ok_or(Failure::Failed(None))?;
    let folder = HSTRING::from(&path[..=end]);
    let file = HSTRING::from(path);
    // SAFETY: both strings outlive the call.
    unsafe {
        execute(SHELLEXECUTEINFOW {
            lpFile: PCWSTR(file.as_ptr()),
            lpDirectory: PCWSTR(folder.as_ptr()),
            ..Default::default()
        })
    }
}

/// Opens what `info` names, with no arguments.
///
/// # Safety
///
/// What `info` points to must be alive.
unsafe fn execute(mut info: SHELLEXECUTEINFOW) -> Result<(), Failure> {
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    // Done with when it returns, as this thread pumps no messages, and with no
    // box of Windows' own should it fail: the app says so itself.
    info.fMask |= SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    info.nShow = SW_SHOWNORMAL.0;
    // SAFETY: as the caller promises.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|error| failure(&error))
}

/// The user saying no, to a box of Windows', is told from everything else.
fn failure(error: &windows::core::Error) -> Failure {
    let code = error.code();
    if code == HRESULT::from_win32(ERROR_CANCELLED.0) {
        Failure::Refused
    } else {
        // A call can fail and leave no error behind.
        Failure::Failed(code.is_err().then_some(code.0 as u32))
    }
}

fn icon_of(app: &App, side: u32) -> Option<Icon> {
    let item: IShellItem = match (&app.id, &app.path) {
        (Some(id), _) => listed_item(id).ok()?,
        (None, Some(path)) => {
            // SAFETY: the string outlives the call.
            unsafe { SHCreateItemFromParsingName(&HSTRING::from(path), None) }.ok()?
        }
        (None, None) => return None,
    };
    let factory: IShellItemImageFactory = item.cast().ok()?;
    let side = i32::try_from(side).ok()?;
    let size = SIZE { cx: side, cy: side };
    // SAFETY: the factory is alive.
    let bitmap = unsafe { factory.GetImage(size, SIIGBF_ICONONLY) }.ok()?;
    let icon = pixels(bitmap);
    // SAFETY: the bitmap is ours, and not used again.
    let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
    icon
}

fn pixels(bitmap: HBITMAP) -> Option<Icon> {
    let mut found = BITMAP::default();
    // SAFETY: `found` is as long as is said, and outlives the call.
    let read = unsafe {
        GetObjectW(
            HGDIOBJ(bitmap.0),
            size_of::<BITMAP>() as i32,
            Some((&mut found as *mut BITMAP).cast()),
        )
    };
    if read == 0 {
        return None;
    }
    let width = u32::try_from(found.bmWidth).ok()?;
    let height = found.bmHeight.unsigned_abs();
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: found.bmWidth,
            // A negative height asks for the top row first.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0; width as usize * height as usize * 4];
    // SAFETY: `bgra` holds all the rows asked for, and the DC is released.
    let rows = unsafe {
        let dc = GetDC(None);
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        rows
    };
    if u32::try_from(rows) != Ok(height) {
        return None;
    }
    from_bgra(width, height, &bgra)
}

/// The path of the file chosen; an error when the box was cancelled.
fn chosen(owner: HWND) -> windows::core::Result<String> {
    // SAFETY: the strings are constants, and `Show` waits for the box to close.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()?;
        dialog.SetOptions(
            options
                | FOS_NODEREFERENCELINKS
                | FOS_FILEMUSTEXIST
                | FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR,
        )?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("アプリ"),
            pszSpec: w!("*.exe;*.lnk"),
        }])?;
        dialog.SetTitle(w!("アプリを選ぶ"))?;
        dialog.Show(Some(owner))?;
        name_of(&dialog.GetResult()?, SIGDN_FILESYSPATH)
    }
}

/// No test opens an app or shows a box.
#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Gdi::CreateDIBSection;

    use super::*;

    fn of_id(id: &str) -> App {
        App {
            name: "n".into(),
            id: Some(id.into()),
            path: None,
            icon: false,
        }
    }

    fn of_path(path: &str) -> App {
        App {
            name: "n".into(),
            id: None,
            path: Some(path.into()),
            icon: false,
        }
    }

    /// A failure that carries an error of Windows'.
    fn said_by_windows(opened: Result<(), Failure>) -> bool {
        matches!(opened, Err(Failure::Failed(Some(code))) if HRESULT(code as i32).is_err())
    }

    #[test]
    fn what_windows_said_is_kept_and_a_refusal_told_apart() {
        let said = |code| failure(&windows::core::Error::from_hresult(code));
        assert_eq!(
            said(HRESULT::from_win32(ERROR_CANCELLED.0)),
            Failure::Refused
        );
        assert_eq!(
            said(HRESULT::from_win32(2)),
            Failure::Failed(Some(0x8007_0002))
        );
        // The list's own refusal, which is not what the shell answers.
        assert_eq!(said(E_INVALIDARG), Failure::Failed(Some(0x8007_0057)));
        // A call that failed and left no error behind.
        assert_eq!(said(HRESULT(0)), Failure::Failed(None));
    }

    fn windows_folder() -> String {
        std::env::var("SystemRoot").unwrap()
    }

    #[test]
    fn the_apps_of_windows_are_listed() {
        let apps = list().unwrap();
        assert!(!apps.is_empty());
        for app in &apps {
            let mut tidied = app.clone();
            assert!(tidied.tidy(), "{app:?}");
            assert_eq!(&tidied, app);
            let id = app.id.as_deref().unwrap();
            assert!(!is_web(id), "{id}");
        }
    }

    /// So that whatever can be chosen can also be opened.
    #[test]
    fn every_listed_app_is_found_again_by_its_id() {
        let _com = Com::new();
        for app in list().unwrap() {
            let id = app.id.unwrap();
            assert!(listed_item(&id).is_ok(), "{id}");
        }
    }

    #[test]
    fn a_program_has_an_icon_of_the_size_asked_for() {
        let notepad = format!(r"{}\System32\notepad.exe", windows_folder());
        let icon = icon(&of_path(&notepad), 64).unwrap();
        assert_eq!((icon.width, icon.height), (64, 64));
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        let (pixels, _) = icon.rgba.as_chunks::<4>();
        assert!(pixels.iter().any(|&[.., alpha]| alpha != 0));
    }

    #[test]
    fn a_list_of_nothing_is_one_that_could_not_be_read() {
        assert_eq!(unless_empty(Vec::new()), Err(Failure::Failed(None)));
        assert_eq!(unless_empty(vec![of_id("x")]), Ok(vec![of_id("x")]));
    }

    #[test]
    fn a_bitmap_is_read_from_its_top_row_down() {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 1,
                // Positive, so the row at the bottom comes first in memory.
                biHeight: 2,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut memory = std::ptr::null_mut();
        // SAFETY: the two pixels written are all the bitmap holds.
        let bitmap = unsafe {
            let made = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut memory, None, 0);
            let bitmap = made.unwrap();
            let bottom_then_top: [u8; 8] = [1, 2, 3, 255, 10, 20, 30, 255];
            memory.cast::<[u8; 8]>().write(bottom_then_top);
            bitmap
        };
        let icon = pixels(bitmap);
        // SAFETY: the bitmap is ours, and not used again.
        let _ = unsafe { DeleteObject(HGDIOBJ(bitmap.0)) };
        let icon = icon.unwrap();
        assert_eq!((icon.width, icon.height), (1, 2));
        assert_eq!(icon.rgba, [30, 20, 10, 255, 3, 2, 1, 255]);
    }

    #[test]
    fn an_app_that_is_not_there_is_not_opened() {
        for app in [
            of_path(r"C:\PocketPad-no-such-folder\no-such.exe"),
            of_id("PocketPad.NoSuchApp_0000000000000!App"),
        ] {
            let opened = Shell.open(&app);
            assert!(said_by_windows(opened), "{app:?}: {opened:?}");
            assert_eq!(icon(&app, 64), Err(Failure::Failed(None)), "{app:?}");
        }
    }

    #[test]
    fn an_id_that_leads_out_of_the_list_is_not_opened() {
        let _com = Com::new();
        let windows = windows_folder();
        // The known folder System32, by which ids of programs there begin.
        let system = "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}";
        for id in [
            format!(r"{windows}\System32\notepad.exe"),
            format!(r"{system}\..\System32\notepad.exe"),
            // A program that is there, named as the list names one, but not in
            // it.
            format!(r"{system}\where.exe"),
            r"..\PocketPad-no-such-app".to_string(),
            // This PC.
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_string(),
        ] {
            assert!(listed_item(&id).is_err(), "{id}");
            // Only after that, so that a check that lets it through opens
            // nothing.
            let opened = Shell.open(&of_id(&id));
            assert!(said_by_windows(opened), "{id}: {opened:?}");
        }
    }
}
