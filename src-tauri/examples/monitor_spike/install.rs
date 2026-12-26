//! `install` and `uninstall`, both as administrator. Everything that is
//! installed is in here, and nothing else is touched: no certificate, no
//! signing setting, and no prompt is answered for anyone.

use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{w, BOOL, GUID, HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    DiUninstallDevice, SetupUninstallOEMInfW, UpdateDriverForPlugAndPlayDevicesW, INSTALLFLAG_FORCE,
};
use windows::Win32::Foundation::{
    ERROR_ELEVATION_REQUIRED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, WIN32_ERROR,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_ProgramFiles, FOLDERID_Windows, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
};

use crate::devices::{self, HARDWARE_ID};
use crate::logic::Marker;
use crate::report::{is_admin, step, Failure, Outcome};
use crate::screens;

const INF: &[u8] = include_bytes!("driver/MttVDD.inf");

/// The driver as released, but for the settings, and its license.
const FILES: [(&str, &[u8]); 5] = [
    ("MttVDD.inf", INF),
    ("MttVDD.dll", include_bytes!("driver/MttVDD.dll")),
    ("MttVDD.cat", include_bytes!("driver/MttVDD.cat")),
    (
        "vdd_settings.xml",
        include_bytes!("driver/vdd_settings.xml"),
    ),
    ("LICENSE", include_bytes!("driver/LICENSE")),
];

const MARKER: &str = "installed-by-monitor-spike.txt";

/// Where the driver looks for the folder of its settings.
const PARENT_KEY: PCWSTR = w!("SOFTWARE\\MikeTheTech");
const KEY: PCWSTR = w!("SOFTWARE\\MikeTheTech\\VirtualDisplayDriver");
const VALUE: PCWSTR = w!("VDDPATH");

pub fn install() -> Outcome {
    require_admin()?;
    let (_, found) = devices::ours()?;
    if !found.is_empty() {
        for (_, id) in &found {
            println!("{HARDWARE_ID} のデバイスはすでにあります: {id}");
        }
        println!("何も変えていません。");
        // An install that was cut short, at the prompt for example.
        if folder()?.join(MARKER).exists() {
            println!(
                "このプログラムで入れたものです。やり直すには monitor_spike uninstall のあとで install してください。"
            );
        }
        return Ok(());
    }
    let folder = folder()?;
    println!("入れる場所: {}", folder.display());
    let marker_path = folder.join(MARKER);
    if marker_path.exists() {
        return Err(Failure::refused(
            "前に入れた記録が残っています。先に monitor_spike uninstall を実行してください。",
        ));
    }
    if fs::read_dir(&folder).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(Failure::refused(
            "入れる場所に、このプログラムのものではないファイルがあります。何も変えていません。",
        ));
    }
    if let Some(path) = registry_path()? {
        if Path::new(&path) != folder {
            return Err(Failure::refused(format!(
                "レジストリの VDDPATH がすでにあります（{path}）。ほかの方法で入れたドライバの設定のようなので、何も変えていません。"
            )));
        }
    }
    println!("--- 入れる前の画面 ---");
    let screens = screens::before_install()
        .inspect_err(|failure| println!("{failure}"))
        .ok();
    let marker = Marker {
        device: None,
        before: copies_of_the_inf()?,
    };
    file("フォルダーを作る", fs::create_dir_all(&folder))?;
    write_marker(&marker_path, &marker)?;
    // From here on there is something to take back.
    put_in(&folder, marker).inspect_err(|failure| {
        println!("{failure}");
        println!("--- 入れた分を元に戻します ---");
        if let Err(failure) = uninstall() {
            println!("{failure}");
        }
        println!("--- 元に戻す処理はここまで ---");
    })?;
    // The driver is in, whatever the screens say.
    if let Some(before) = screens {
        println!("--- 入れたあとの画面 ---");
        if let Err(failure) = screens::after_install(&before) {
            println!("{failure}");
            println!("Windowsの設定のディスプレイで確認してください。");
        }
    }
    Ok(())
}

fn put_in(folder: &Path, mut marker: Marker) -> Outcome {
    for (name, bytes) in FILES {
        file(
            &format!("{name} を置く"),
            fs::write(folder.join(name), bytes),
        )?;
    }
    set_registry_path(folder)?;
    devices::create(|id| {
        marker.device = Some(id.into());
        write_marker(&folder.join(MARKER), &marker)
    })?;
    println!("ドライバを入れます。確認の画面が出たら、内容を読んで選んでください。");
    println!("「常に信頼する」のチェックは入れないでください（入っていたら外してください）。");
    println!("終わるまで、このウィンドウは閉じないでください。閉じてしまった場合は、先に確認の画面で「インストールしない」を選んでから、monitor_spike uninstall を実行してください。");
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
    step(
        "ドライバを入れる (UpdateDriverForPlugAndPlayDevicesW)",
        updated,
    )?;
    say_whether_to_restart(reboot);
    println!(
        "入れ終わりました。仮想モニターがそのまま画面に加わることがあります（status で確認）。"
    );
    Ok(())
}

pub fn uninstall() -> Outcome {
    require_admin()?;
    let folder = folder()?;
    let marker_path = folder.join(MARKER);
    let Ok(text) = fs::read_to_string(&marker_path) else {
        return Err(Failure::refused(format!(
            "このプログラムが入れた記録（{}）がないので、何も消しません。",
            marker_path.display()
        )));
    };
    let marker = Marker::from_text(&text);
    let mut restart = false;
    // While the device is there, its settings and files are still in use.
    remove_device(&marker, &mut restart).inspect_err(|_| {
        println!("デバイスを削除できなかったので、VDDPATH とファイルは残します。PCを再起動してから、もう一度 uninstall を実行してください。");
    })?;
    // Everything else is tried, so that one failure does not leave the rest.
    let mut failed = None;
    let mut keep = |result: Outcome| {
        if let Err(failure) = result {
            println!("{failure}");
            failed.get_or_insert(failure);
        }
    };
    keep(remove_packages(&marker));
    keep(remove_registry_path(&folder));
    let result = match failed {
        // The marker stays, so that it can be run again.
        Some(failure) => Err(failure),
        None => remove_files(&folder),
    };
    result.inspect_err(|_| {
        if restart {
            println!("PCを再起動してから、もう一度 uninstall を実行してください。");
        }
    })
}

fn remove_device(marker: &Marker, restart: &mut bool) -> Outcome {
    let (list, found) = devices::ours()?;
    for (data, id) in &found {
        if !marker
            .device
            .as_ref()
            .is_some_and(|made| made.eq_ignore_ascii_case(id))
        {
            println!("このプログラムが作ったものではないので残します: {id}");
            continue;
        }
        let mut reboot = BOOL(0);
        // SAFETY: the list and the device in it are alive.
        let removed =
            unsafe { DiUninstallDevice(HWND::default(), list.0, data, 0, Some(&mut reboot)) };
        step(&format!("デバイスを削除する: {id}"), removed)?;
        say_whether_to_restart(reboot);
        *restart |= reboot.as_bool();
    }
    Ok(())
}

/// The copies Windows made of our INF, but for those it had before.
fn remove_packages(marker: &Marker) -> Outcome {
    for name in copies_of_the_inf()? {
        if marker.before.contains(&name) {
            println!("前からあったので残します: {name}");
            continue;
        }
        let what = format!("ドライバのパッケージを削除する: {name}");
        let inf = HSTRING::from(&name);
        // SAFETY: a string that ends in a zero. Without the force flag a
        // package that a device still uses stays. Its error is read at once.
        let removed = unsafe { SetupUninstallOEMInfW(&inf, 0, None).ok() };
        step(&what, removed)?;
    }
    Ok(())
}

fn remove_files(folder: &Path) -> Outcome {
    for name in FILES.iter().map(|&(name, _)| name).chain([MARKER]) {
        match fs::remove_file(folder.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return file(&format!("{name} を削除する"), Err(error));
            }
            _ => println!("OK: {name} を削除する"),
        }
    }
    if fs::remove_dir(folder).is_ok() {
        println!("OK: フォルダーを削除する: {}", folder.display());
    } else {
        println!(
            "フォルダーにほかのファイルがあるので残します: {}",
            folder.display()
        );
    }
    Ok(())
}

fn require_admin() -> Outcome {
    if is_admin() {
        return Ok(());
    }
    Err(Failure::windows(
        "管理者として実行してください。ターミナルを右クリックして「管理者として実行」で開きます。",
        ERROR_ELEVATION_REQUIRED.0,
    ))
}

fn say_whether_to_restart(reboot: BOOL) {
    if reboot.as_bool() {
        println!("Windowsは再起動が必要だと言っています。");
    }
}

/// From Windows itself, not from a variable the caller could set.
fn known_folder(id: &GUID) -> Outcome<PathBuf> {
    // SAFETY: the string is read once and then freed, as it has to be.
    unsafe {
        let path = match SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) {
            Ok(path) => path,
            Err(error) => return step("Windowsのフォルダーを調べる", Err(error)),
        };
        let found = PathBuf::from(String::from_utf16_lossy(path.as_wide()));
        CoTaskMemFree(Some(path.0 as *const _));
        Ok(found)
    }
}

fn folder() -> Outcome<PathBuf> {
    Ok(known_folder(&FOLDERID_ProgramFiles)?
        .join("PocketPad")
        .join("display"))
}

/// The `oem*.inf` files of Windows that are byte for byte our INF.
fn copies_of_the_inf() -> Outcome<Vec<String>> {
    let folder = known_folder(&FOLDERID_Windows)?.join("INF");
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) => return file("ドライバの一覧を読む", Err(error)).map(|()| Vec::new()),
    };
    Ok(entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("oem")
                && name.ends_with(".inf")
                && fs::read(entry.path()).is_ok_and(|bytes| bytes == INF)
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect())
}

fn file(what: &str, result: std::io::Result<()>) -> Outcome {
    match result {
        Ok(()) => {
            println!("OK: {what}");
            Ok(())
        }
        Err(error) => Err(match error.raw_os_error() {
            Some(code) => Failure::windows(what, code as u32),
            None => Failure::refused(format!("{what}: {error}")),
        }),
    }
}

fn write_marker(path: &Path, marker: &Marker) -> Outcome {
    file("入れた記録を書く", fs::write(path, marker.to_text()))
}

fn registry(what: &str, code: WIN32_ERROR) -> Outcome {
    if code == ERROR_SUCCESS {
        println!("OK: {what}");
        Ok(())
    } else {
        Err(Failure::windows(what, code.0))
    }
}

/// What VDDPATH holds, if it is there.
fn registry_path() -> Outcome<Option<String>> {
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
        _ => Err(Failure::windows("レジストリの VDDPATH を読む", code.0)),
    }
}

fn set_registry_path(folder: &Path) -> Outcome {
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
        registry("レジストリの VDDPATH を書く", set)
    }
}

/// Removes our value, and the keys if nothing else is in them.
fn remove_registry_path(folder: &Path) -> Outcome {
    match registry_path()? {
        Some(path) if Path::new(&path) == folder => {
            // SAFETY: constant strings.
            let removed = unsafe { RegDeleteKeyValueW(HKEY_LOCAL_MACHINE, KEY, VALUE) };
            registry("レジストリの VDDPATH を削除する", removed)?;
        }
        Some(path) => {
            println!("VDDPATH がほかの場所を指しているので残します: {path}");
            return Ok(());
        }
        None => println!("VDDPATH はありません。"),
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

fn is_empty_key(name: PCWSTR) -> bool {
    let mut key = HKEY::default();
    let (mut subkeys, mut values) = (0, 0);
    // SAFETY: the key is closed below, and the counts outlive the call.
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, name, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return false;
        }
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
