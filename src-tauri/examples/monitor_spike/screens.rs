//! `status`, `attach` and `detach`: which screens make up the desktop, as
//! Windows' display settings keep it. None of them needs an administrator.

use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    DISPLAYCONFIG_PATH_ACTIVE, DISPLAYCONFIG_PATH_MODE_IDX_INVALID,
};

use crate::devices::{self, HARDWARE_ID};
use crate::logic::{detach_refusal, right_of, Kept, Screen};
use crate::report::{Failure, Outcome};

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
    pub at: Screen,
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

/// Whether an adapter is the driver's.
fn is_ours(adapter: LUID) -> bool {
    let mut name = DISPLAYCONFIG_ADAPTER_NAME {
        header: header::<DISPLAYCONFIG_ADAPTER_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            adapter,
            0,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    if unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } != 0 {
        return false;
    }
    match devices::is_our_interface(PCWSTR(name.adapterDevicePath.as_ptr())) {
        Ok(ours) => ours,
        Err(error) => {
            let path = String::from_utf16_lossy(&name.adapterDevicePath);
            println!(
                "アダプターを調べられませんでした: {} {error}",
                path.trim_end_matches('\0')
            );
            false
        }
    }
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
        .map(|path| {
            // SAFETY: without virtual modes the union holds the number.
            let index = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
            let mode = config.modes.get(index as usize);
            let mode = mode.filter(|mode| mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE);
            let at = mode.map_or(
                Screen {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                },
                |mode| {
                    // SAFETY: the type says it is a source mode.
                    let source = unsafe { mode.Anonymous.sourceMode };
                    Screen {
                        x: source.position.x,
                        y: source.position.y,
                        width: source.width,
                        height: source.height,
                    }
                },
            );
            Active {
                name: gdi_name(path),
                at,
                ours: is_ours(path.targetInfo.adapterId),
            }
        })
        .collect();
    Ok((config, screens))
}

/// The virtual screen, if it is part of the desktop.
pub fn attached() -> Outcome<Option<Active>> {
    Ok(current()?.1.into_iter().find(|screen| screen.ours))
}

fn print(screens: &[Active]) {
    for Active { name, at, ours } in screens {
        let mark = if *ours {
            "（仮想モニター）"
        } else {
            ""
        };
        println!(
            "画面 {name}: 位置 ({}, {}) 大きさ {}x{}{mark}",
            at.x, at.y, at.width, at.height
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
    let found = all.paths.iter().any(|path| {
        path.targetInfo.targetAvailable.as_bool() && is_ours(path.targetInfo.adapterId)
    });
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
    if let Some(Active { name, at, .. }) = ours {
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

/// Prints what is there now, and says whether the other screens stayed.
fn compare(before: &[Active]) -> Outcome<Vec<Active>> {
    let (_, after) = current()?;
    print(&after);
    let others = |screens: &[Active]| {
        let mut others: Vec<(String, i32, i32, u32, u32)> = screens
            .iter()
            .filter(|screen| !screen.ours)
            .map(|s| (s.name.clone(), s.at.x, s.at.y, s.at.width, s.at.height))
            .collect();
        others.sort();
        others
    };
    println!(
        "ほかの画面の位置と大きさ: {}",
        if others(before) == others(&after) {
            "変わっていません"
        } else {
            "変わりました"
        }
    );
    Ok(after)
}

/// Adds the virtual screen on the right. Not saved, so that without this
/// program Windows goes back to what it was.
pub fn attach() -> Outcome {
    let (mut config, screens) = current()?;
    if screens.iter().any(|screen| screen.ours) {
        println!("仮想モニターはすでにつながっています。何も変えていません。");
        print(&screens);
        return Ok(());
    }
    let all = query(QDC_ALL_PATHS)?;
    let used = |path: &DISPLAYCONFIG_PATH_INFO| {
        config.paths.iter().any(|active| {
            active.sourceInfo.adapterId == path.sourceInfo.adapterId
                && active.sourceInfo.id == path.sourceInfo.id
        })
    };
    let Some(mut path) = all.paths.into_iter().find(|path| {
        path.targetInfo.targetAvailable.as_bool()
            && !used(path)
            && is_ours(path.targetInfo.adapterId)
    }) else {
        return Err(Failure::refused(
            "仮想モニターが見つかりません。先に install してください。",
        ));
    };
    let places: Vec<Screen> = screens.iter().map(|screen| screen.at).collect();
    let (x, y) = right_of(&places);
    println!("加える場所: ({x}, {y}) 大きさ {}x{}", SIZE.0, SIZE.1);

    path.flags = DISPLAYCONFIG_PATH_ACTIVE;
    path.sourceInfo.Anonymous.modeInfoIdx = config.modes.len() as u32;
    // Windows chooses how the monitor shows it.
    path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    path.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
    path.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
    path.targetInfo.refreshRate = Default::default();
    path.targetInfo.scanLineOrdering = Default::default();
    config.modes.push(DISPLAYCONFIG_MODE_INFO {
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
    config.paths.push(path);
    apply(
        "仮想モニターを加える (SetDisplayConfig)",
        &config,
        SDC_ALLOW_CHANGES,
    )?;
    if !compare(&screens)?.iter().any(|screen| screen.ours) {
        return Err(Failure::refused(
            "Windowsは成功と返しましたが、仮想モニターがつながっていません。",
        ));
    }
    Ok(())
}

/// Takes the virtual screen away, and saves that, so that it stays away.
pub fn detach() -> Outcome {
    let (config, screens) = current()?;
    if !screens.iter().any(|screen| screen.ours) {
        println!("仮想モニターはすでに外れています。何も変えていません。");
        print(&screens);
        return Ok(());
    }
    let staying: Vec<(i32, i32)> = screens
        .iter()
        .filter(|screen| !screen.ours)
        .map(|screen| (screen.at.x, screen.at.y))
        .collect();
    if let Some(why) = detach_refusal(&staying) {
        return Err(Failure::refused(why));
    }
    let mut kept = Kept::new();
    let mut paths = Vec::new();
    for (mut path, screen) in config.paths.into_iter().zip(&screens) {
        if screen.ours {
            continue;
        }
        // SAFETY: without virtual modes both unions hold the number.
        let (source, target) = unsafe {
            (
                path.sourceInfo.Anonymous.modeInfoIdx,
                path.targetInfo.Anonymous.modeInfoIdx,
            )
        };
        path.sourceInfo.Anonymous.modeInfoIdx = kept.take(&config.modes, source);
        path.targetInfo.Anonymous.modeInfoIdx = kept.take(&config.modes, target);
        paths.push(path);
    }
    let without = Config {
        paths,
        modes: kept.modes,
    };
    apply(
        "仮想モニターを外して保存する (SetDisplayConfig)",
        &without,
        SDC_SAVE_TO_DATABASE,
    )?;
    if compare(&screens)?.iter().any(|screen| screen.ours) {
        return Err(Failure::refused(
            "Windowsは成功と返しましたが、仮想モニターがつながったままです。",
        ));
    }
    Ok(())
}
