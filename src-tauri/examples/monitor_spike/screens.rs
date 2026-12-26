//! `status`, `attach` and `detach`: which screens make up the desktop, as
//! Windows' display settings keep it. None of them needs an administrator.

use std::mem::size_of;
use std::thread::sleep;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    DISPLAYCONFIG_PATH_ACTIVE, DISPLAYCONFIG_PATH_MODE_IDX_INVALID,
};

use crate::devices::{self, HARDWARE_ID};
use crate::logic::{changes, detach_refusal, right_of, Kept, Rate, Screen, Setting, Signal};
use crate::report::{number, Failure, Outcome};

/// The size the trial gives the virtual screen.
const SIZE: (u32, u32) = (1440, 1080);

struct Config {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

/// A screen that is part of the desktop.
#[derive(Clone, PartialEq)]
pub struct Active {
    /// As GDI and DXGI call it: `\\.\DISPLAYn`.
    pub name: String,
    pub setting: Setting,
    pub ours: bool,
}

fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> Outcome<Config> {
    let failed = |code| Failure::windows("画面の構成を読む (QueryDisplayConfig)", code);
    loop {
        let (mut paths, mut modes) = (0, 0);
        // SAFETY: the counts outlive the call.
        let code = unsafe { GetDisplayConfigBufferSizes(flags, &mut paths, &mut modes) };
        if code != ERROR_SUCCESS {
            return Err(failed(code.0));
        }
        let mut config = Config {
            paths: vec![Default::default(); paths as usize],
            modes: vec![Default::default(); modes as usize],
        };
        // SAFETY: the arrays are as long as the counts say.
        let code = unsafe {
            QueryDisplayConfig(
                flags,
                &mut paths,
                config.paths.as_mut_ptr(),
                &mut modes,
                config.modes.as_mut_ptr(),
                None,
            )
        };
        // A screen may have come in between.
        if code == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if code != ERROR_SUCCESS {
            return Err(failed(code.0));
        }
        config.paths.truncate(paths as usize);
        config.modes.truncate(modes as usize);
        return Ok(config);
    }
}

fn header<T>(
    kind: DISPLAYCONFIG_DEVICE_INFO_TYPE,
    adapter: LUID,
    id: u32,
) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER {
        r#type: kind,
        size: size_of::<T>() as u32,
        adapterId: adapter,
        id,
    }
}

/// Whether an adapter is the driver's. Not knowing is an error, as "no" would
/// let the virtual screen pass for one of the owner's.
fn is_ours(adapter: LUID) -> Outcome<bool> {
    let mut name = DISPLAYCONFIG_ADAPTER_NAME {
        header: header::<DISPLAYCONFIG_ADAPTER_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            adapter,
            0,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    if code != 0 {
        return Err(Failure::windows("アダプターの名前を読む", code as u32));
    }
    devices::is_our_interface(PCWSTR(name.adapterDevicePath.as_ptr())).map_err(|error| {
        let path = String::from_utf16_lossy(&name.adapterDevicePath);
        let what = format!("アダプターを調べる: {}", path.trim_end_matches('\0'));
        Failure::windows(what, number(&error))
    })
}

/// Whether a path leads to a plugged in monitor of the driver's.
fn leads_to_ours(path: &DISPLAYCONFIG_PATH_INFO) -> Outcome<bool> {
    Ok(path.targetInfo.targetAvailable.as_bool() && is_ours(path.targetInfo.adapterId)?)
}

fn gdi_name(path: &DISPLAYCONFIG_PATH_INFO) -> String {
    let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            path.sourceInfo.adapterId,
            path.sourceInfo.id,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    if unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } != 0 {
        return "(不明)".into();
    }
    String::from_utf16_lossy(&name.viewGdiDeviceName)
        .trim_end_matches('\0')
        .into()
}

/// The screens of the desktop, one for each path of the configuration.
fn current() -> Outcome<(Config, Vec<Active>)> {
    let config = query(QDC_ONLY_ACTIVE_PATHS)?;
    let screens = config
        .paths
        .iter()
        .map(|path| active(&config, path))
        .collect::<Outcome<_>>()?;
    Ok((config, screens))
}

fn active(config: &Config, path: &DISPLAYCONFIG_PATH_INFO) -> Outcome<Active> {
    // SAFETY: without virtual modes both unions hold the number.
    let (source, target) = unsafe {
        (
            path.sourceInfo.Anonymous.modeInfoIdx,
            path.targetInfo.Anonymous.modeInfoIdx,
        )
    };
    let name = gdi_name(path);
    let mode = |index: u32, kind| {
        let mode = config.modes.get(index as usize);
        mode.filter(|mode| mode.infoType == kind)
    };
    // Guessed at, it would be taken for the main screen.
    let Some(source) = mode(source, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) else {
        return Err(Failure::refused(format!(
            "画面 {name} の位置と大きさを読めませんでした。何もしません。"
        )));
    };
    // SAFETY: the type says it is a source mode.
    let source = unsafe { source.Anonymous.sourceMode };
    let signal = mode(target, DISPLAYCONFIG_MODE_INFO_TYPE_TARGET).map(|mode| {
        // SAFETY: the type says it is a target mode.
        let info = unsafe { mode.Anonymous.targetMode.targetVideoSignalInfo };
        Signal {
            pixel_rate: info.pixelRate,
            h_sync: rate(info.hSyncFreq),
            v_sync: rate(info.vSyncFreq),
            active: (info.activeSize.cx, info.activeSize.cy),
            total: (info.totalSize.cx, info.totalSize.cy),
            scan_line: info.scanLineOrdering.0,
        }
    });
    let adapter = path.targetInfo.adapterId;
    let adapter = (u64::from(adapter.HighPart as u32) << 32) | u64::from(adapter.LowPart);
    Ok(Active {
        name,
        setting: Setting {
            monitor: (adapter, path.targetInfo.id),
            at: Screen {
                x: source.position.x,
                y: source.position.y,
                width: source.width,
                height: source.height,
            },
            pixel_format: source.pixelFormat.0,
            rotation: path.targetInfo.rotation.0,
            scaling: path.targetInfo.scaling.0,
            refresh: rate(path.targetInfo.refreshRate),
            scan_line: path.targetInfo.scanLineOrdering.0,
            signal,
        },
        ours: is_ours(path.targetInfo.adapterId)?,
    })
}

fn rate(of: DISPLAYCONFIG_RATIONAL) -> Rate {
    Rate(of.Numerator, of.Denominator)
}

/// The virtual screen, if it is part of the desktop.
pub fn attached() -> Outcome<Option<Active>> {
    Ok(current()?.1.into_iter().find(|screen| screen.ours))
}

fn print(screens: &[Active]) {
    for Active {
        name,
        setting,
        ours,
    } in screens
    {
        let at = setting.at;
        let mark = if *ours {
            "（仮想モニター）"
        } else {
            ""
        };
        println!(
            "画面 {name}: 位置 ({}, {}) 大きさ {}x{} {}{mark}",
            at.x, at.y, at.width, at.height, setting.refresh
        );
    }
}

pub fn status() -> Outcome {
    let (_, devices) = devices::ours()?;
    if devices.is_empty() {
        println!("デバイス ({HARDWARE_ID}): ありません");
    }
    for (_, id) in &devices {
        println!("デバイス ({HARDWARE_ID}): {id}");
    }
    let all = query(QDC_ALL_PATHS)?;
    let mut found = false;
    for path in &all.paths {
        found = found || leads_to_ours(path)?;
    }
    let (_, screens) = current()?;
    print(&screens);
    let ours = screens.iter().find(|screen| screen.ours);
    println!(
        "仮想モニター: {}",
        if found {
            "見つかりました"
        } else {
            "見つかりません"
        }
    );
    println!(
        "つながっている: {}",
        if ours.is_some() {
            "はい"
        } else {
            "いいえ"
        }
    );
    if let Some(Active { name, setting, .. }) = ours {
        let at = setting.at;
        println!("画面の名前: {name}");
        println!("位置: ({}, {})", at.x, at.y);
        println!("大きさ: {}x{}", at.width, at.height);
    }
    Ok(())
}

fn apply(what: &str, config: &Config, flags: SET_DISPLAY_CONFIG_FLAGS) -> Outcome {
    // SAFETY: the paths refer to the modes by numbers within them.
    let code = unsafe {
        SetDisplayConfig(
            Some(&config.paths),
            Some(&config.modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | flags,
        )
    };
    if code != 0 {
        return Err(Failure::windows(what, code as u32));
    }
    println!("OK: {what}");
    Ok(())
}

/// The owner's screens, or all of them, by name.
fn named(screens: &[Active], all: bool) -> Vec<(String, Setting)> {
    screens
        .iter()
        .filter(|screen| all || !screen.ours)
        .map(|screen| (screen.name.clone(), screen.setting))
        .collect()
}

/// Says whether the owner's screens are set as they were, which is an error if
/// not.
fn others_stayed(before: &[Active], after: &[Active]) -> Outcome {
    let changed = changes(&named(before, false), &named(after, false));
    if changed.is_empty() {
        println!("ほかの画面の設定（位置、大きさ、リフレッシュレート、向き、拡大縮小）: 変わっていません");
        return Ok(());
    }
    println!("ほかの画面の設定: 変わりました");
    for line in changed {
        println!("  {line}");
    }
    Err(Failure::refused("ほかの画面の設定が変わりました。"))
}

/// Only for the trial on CI, where Windows changes nothing by itself: lets the
/// way back be run.
fn pretend_changed() -> Outcome {
    if std::env::var_os("MONITOR_SPIKE_TEST_RESTORE").is_none() {
        return Ok(());
    }
    Err(Failure::refused(
        "試験用の指定 MONITOR_SPIKE_TEST_RESTORE があるので、変わったものとして扱います。",
    ))
}

/// Puts the desktop back as it was, without saving, and says how that went.
/// `saved` is whether the state being left has been saved.
fn restore(original: &Config, before: &[Active], saved: bool) {
    println!("--- 元の画面の構成に戻します（保存はしません） ---");
    match restore_and_compare(original, before) {
        Ok(left) if left.is_empty() => return println!("元に戻りました。"),
        Ok(left) => {
            println!("元に戻りきっていません。");
            for line in left {
                println!("  {line}");
            }
        }
        Err(failure) => println!("{failure}\n元に戻ったことを確かめられませんでした。"),
    }
    println!("Windowsの設定のディスプレイで確認してください。");
    if !saved {
        println!("変わった状態は保存していないので、PCを再起動すれば前の構成に戻ります。");
    }
}

fn restore_and_compare(original: &Config, before: &[Active]) -> Outcome<Vec<String>> {
    apply(
        "元の構成を当て直す (SetDisplayConfig)",
        original,
        Default::default(),
    )?;
    let (_, after) = current()?;
    print(&after);
    Ok(changes(&named(before, true), &named(&after, true)))
}

/// What has to hold once the virtual screen was added at `asked`.
fn check_attached(before: &[Active], asked: Screen) -> Outcome {
    let (_, after) = current()?;
    print(&after);
    others_stayed(before, &after)?;
    let Some(ours) = after.iter().find(|screen| screen.ours) else {
        return Err(Failure::refused(
            "Windowsは成功と返しましたが、仮想モニターがつながっていません。",
        ));
    };
    if ours.setting.at != asked || ours.setting.rotation != DISPLAYCONFIG_ROTATION_IDENTITY.0 {
        return Err(Failure::refused(
            "仮想モニターが、頼んだ場所、大きさ、向きになっていません。",
        ));
    }
    pretend_changed()
}

/// What has to hold once the virtual screen was taken away. Gives the
/// configuration that was checked.
fn check_detached(before: &[Active]) -> Outcome<Config> {
    let (config, after) = current()?;
    print(&after);
    others_stayed(before, &after)?;
    if after.iter().any(|screen| screen.ours) {
        return Err(Failure::refused(
            "Windowsは成功と返しましたが、仮想モニターがつながったままです。",
        ));
    }
    pretend_changed()?;
    Ok(config)
}

/// The screens as they are, to compare with after an install.
pub fn before_install() -> Outcome<Vec<Active>> {
    let (_, screens) = current()?;
    print(&screens);
    Ok(screens)
}

/// Windows adds a new monitor to the desktop by itself, after a moment.
pub fn after_install(before: &[Active]) -> Outcome {
    for _ in 0..20 {
        // A screen that is just arriving may not be readable yet.
        if matches!(attached(), Ok(Some(_))) {
            break;
        }
        sleep(Duration::from_millis(500));
    }
    let (_, after) = current()?;
    print(&after);
    others_stayed(before, &after)
}

/// Adds the virtual screen on the right. Not saved, so that without this
/// program Windows goes back to what it was.
pub fn attach() -> Outcome {
    let (original, screens) = current()?;
    if screens.iter().any(|screen| screen.ours) {
        println!("仮想モニターはすでにつながっています。何も変えていません。");
        print(&screens);
        return Ok(());
    }
    let all = query(QDC_ALL_PATHS)?;
    let used = |path: &DISPLAYCONFIG_PATH_INFO| {
        original.paths.iter().any(|active| {
            active.sourceInfo.adapterId == path.sourceInfo.adapterId
                && active.sourceInfo.id == path.sourceInfo.id
        })
    };
    let mut found = None;
    for path in all.paths {
        if !used(&path) && leads_to_ours(&path)? {
            found = Some(path);
            break;
        }
    }
    let Some(mut path) = found else {
        return Err(Failure::refused(
            "仮想モニターが見つかりません。先に install してください。",
        ));
    };
    let places: Vec<Screen> = screens.iter().map(|screen| screen.setting.at).collect();
    let (x, y) = right_of(&places);
    println!("加える場所: ({x}, {y}) 大きさ {}x{}", SIZE.0, SIZE.1);

    let mut wanted = Config {
        paths: original.paths.clone(),
        modes: original.modes.clone(),
    };
    path.flags = DISPLAYCONFIG_PATH_ACTIVE;
    path.sourceInfo.Anonymous.modeInfoIdx = wanted.modes.len() as u32;
    // Windows chooses how the monitor shows it.
    path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    path.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
    path.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
    path.targetInfo.refreshRate = Default::default();
    path.targetInfo.scanLineOrdering = Default::default();
    wanted.modes.push(DISPLAYCONFIG_MODE_INFO {
        infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
        id: path.sourceInfo.id,
        adapterId: path.sourceInfo.adapterId,
        Anonymous: DISPLAYCONFIG_MODE_INFO_0 {
            sourceMode: DISPLAYCONFIG_SOURCE_MODE {
                width: SIZE.0,
                height: SIZE.1,
                pixelFormat: DISPLAYCONFIG_PIXELFORMAT_32BPP,
                position: POINTL { x, y },
            },
        },
    });
    wanted.paths.push(path);
    // Exactly as given first: allowed to make changes, Windows may also change
    // the owner's screens.
    let what = "仮想モニターを加える (SetDisplayConfig)";
    if let Err(rejected) = apply(what, &wanted, Default::default()) {
        println!("{rejected}");
        println!("そのままでは受け付けられないので、調整を許して (SDC_ALLOW_CHANGES) もう一度試します。ほかの画面が変わった場合は元に戻します。");
        apply(what, &wanted, SDC_ALLOW_CHANGES)?;
    }
    let asked = Screen {
        x,
        y,
        width: SIZE.0,
        height: SIZE.1,
    };
    check_attached(&screens, asked).inspect_err(|failure| {
        println!("{failure}");
        restore(&original, &screens, false);
    })
}

/// Takes the virtual screen away, and saves that, so that it stays away. Saved
/// only once it is seen that nothing else changed.
pub fn detach() -> Outcome {
    let (original, screens) = current()?;
    if !screens.iter().any(|screen| screen.ours) {
        println!("仮想モニターはすでに外れています。何も変えていません。");
        print(&screens);
        return Ok(());
    }
    let staying: Vec<(i32, i32)> = screens
        .iter()
        .filter(|screen| !screen.ours)
        .map(|screen| (screen.setting.at.x, screen.setting.at.y))
        .collect();
    if let Some(why) = detach_refusal(&staying) {
        return Err(Failure::refused(why));
    }
    let mut kept = Kept::new();
    let mut paths = Vec::new();
    for (path, screen) in original.paths.iter().zip(&screens) {
        if screen.ours {
            continue;
        }
        let mut path = *path;
        // SAFETY: without virtual modes both unions hold the number.
        let (source, target) = unsafe {
            (
                path.sourceInfo.Anonymous.modeInfoIdx,
                path.targetInfo.Anonymous.modeInfoIdx,
            )
        };
        path.sourceInfo.Anonymous.modeInfoIdx = kept.take(&original.modes, source);
        path.targetInfo.Anonymous.modeInfoIdx = kept.take(&original.modes, target);
        paths.push(path);
    }
    let without = Config {
        paths,
        modes: kept.modes,
    };
    let what = "仮想モニターを外す (SetDisplayConfig、まだ保存しない)";
    apply(what, &without, Default::default()).inspect_err(|_| {
        println!("Windowsが受け付けませんでした。仮想モニターがほかの画面の間にある場合は、Windowsの設定のディスプレイで一番端に動かしてから、もう一度 detach してください。");
    })?;
    let checked = check_detached(&screens).inspect_err(|failure| {
        println!("{failure}");
        restore(&original, &screens, false);
    })?;
    apply(
        "外した状態を保存する (SetDisplayConfig)",
        &checked,
        SDC_SAVE_TO_DATABASE,
    )
    .inspect_err(|_| {
        println!("仮想モニターは外れていますが、保存はできていません。");
    })?;
    check_detached(&screens).map(drop).inspect_err(|failure| {
        println!("{failure}");
        restore(&original, &screens, true);
        println!("保存した構成が変わっている可能性があります。Windowsの設定のディスプレイで確認してください。");
    })
}
