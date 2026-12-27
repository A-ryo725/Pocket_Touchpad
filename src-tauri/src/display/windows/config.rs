//! The screens that make up the desktop, as Windows' display settings keep
//! them. Reading and changing them needs no administrator.

use std::io;
use std::mem::size_of;

use windows::core::PCWSTR;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    DISPLAYCONFIG_PATH_ACTIVE, DISPLAYCONFIG_PATH_MODE_IDX_INVALID,
};

use super::{devices, number};
use crate::display::{changes, new_origin, Area, Kept, Rate, Setting, Signal};

/// A configuration as Windows takes it back.
#[derive(Clone)]
pub struct Config {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

/// A screen that is part of the desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Active {
    /// As GDI and DXGI call it: `\\.\DISPLAYn`. Another monitor may have it
    /// next time.
    pub name: String,
    /// The monitor's device path, which stays with it.
    pub monitor: String,
    pub setting: Setting,
    /// Whether it is a monitor of the driver's.
    pub ours: bool,
}

fn failed(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

fn query(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> io::Result<Config> {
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

fn text(units: &[u16]) -> String {
    let length = units.iter().position(|&unit| unit == 0);
    String::from_utf16_lossy(&units[..length.unwrap_or(units.len())])
}

fn adapter_path(adapter: LUID) -> io::Result<DISPLAYCONFIG_ADAPTER_NAME> {
    let mut name = DISPLAYCONFIG_ADAPTER_NAME {
        header: header::<DISPLAYCONFIG_ADAPTER_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME,
            adapter,
            0,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    match unsafe { DisplayConfigGetDeviceInfo(&mut name.header) } {
        0 => Ok(name),
        code => Err(failed(code as u32)),
    }
}

/// Whether an adapter is the driver's. Not knowing is an error, as "no" would
/// let the virtual screen pass for one of the owner's.
fn is_ours(adapter: LUID) -> io::Result<bool> {
    let name = adapter_path(adapter)?;
    devices::is_our_interface(PCWSTR(name.adapterDevicePath.as_ptr()))
        .map_err(|error| failed(number(&error)))
}

/// What the monitor at the end of a path is called for as long as it is that
/// monitor.
fn monitor_path(path: &DISPLAYCONFIG_PATH_INFO) -> String {
    let target = path.targetInfo;
    let mut name = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: header::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            target.adapterId,
            target.id,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    let code = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
    let found = text(&name.monitorDevicePath);
    if code == 0 && !found.is_empty() {
        return found;
    }
    // A screen without a monitor to speak of, as in some virtual machines: the
    // adapter and the plug on it say which.
    let adapter = adapter_path(target.adapterId)
        .map(|name| text(&name.adapterDevicePath))
        .unwrap_or_default();
    format!("{adapter}#{}", target.id)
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
        return String::new();
    }
    text(&name.viewGdiDeviceName)
}

/// The screens of the desktop, one for each path of the configuration.
pub fn current() -> io::Result<(Config, Vec<Active>)> {
    let config = query(QDC_ONLY_ACTIVE_PATHS)?;
    let screens = config
        .paths
        .iter()
        .map(|path| active(&config, path))
        .collect::<io::Result<_>>()?;
    Ok((config, screens))
}

fn active(config: &Config, path: &DISPLAYCONFIG_PATH_INFO) -> io::Result<Active> {
    // SAFETY: without virtual modes both unions hold the number.
    let (source, target) = unsafe {
        (
            path.sourceInfo.Anonymous.modeInfoIdx,
            path.targetInfo.Anonymous.modeInfoIdx,
        )
    };
    let mode = |index: u32, kind| {
        let mode = config.modes.get(index as usize);
        mode.filter(|mode| mode.infoType == kind)
    };
    // Guessed at, it would be taken for the main screen.
    let Some(source) = mode(source, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE) else {
        return Err(io::Error::other("a screen without a place and size"));
    };
    // SAFETY: the type says it is a source mode.
    let source = unsafe { source.Anonymous.sourceMode };
    let signal = match mode(target, DISPLAYCONFIG_MODE_INFO_TYPE_TARGET) {
        Some(mode) => {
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
        }
        // Without a target mode, what the path says is all there is.
        None => Signal {
            pixel_rate: 0,
            h_sync: Rate(0, 0),
            v_sync: rate(path.targetInfo.refreshRate),
            active: (0, 0),
            total: (0, 0),
            scan_line: path.targetInfo.scanLineOrdering.0,
        },
    };
    Ok(Active {
        name: gdi_name(path),
        monitor: monitor_path(path),
        setting: Setting {
            at: Area {
                x: source.position.x,
                y: source.position.y,
                width: source.width,
                height: source.height,
            },
            rate: rate(path.targetInfo.refreshRate),
            rotation: path.targetInfo.rotation.0,
            scaling: path.targetInfo.scaling.0,
            signal,
        },
        ours: is_ours(path.targetInfo.adapterId)?,
    })
}

fn rate(of: DISPLAYCONFIG_RATIONAL) -> Rate {
    Rate(of.Numerator, of.Denominator)
}

fn owners(screens: &[Active]) -> Vec<Active> {
    screens
        .iter()
        .filter(|screen| !screen.ours)
        .cloned()
        .collect()
}

fn areas(screens: &[Active]) -> Vec<Area> {
    screens.iter().map(|screen| screen.setting.at).collect()
}

/// The owner's screens as they are to be once the virtual one is gone. If that
/// was the main screen, another is now, and all have moved together.
pub fn without_ours(screens: &[Active]) -> Vec<Active> {
    let mut staying = owners(screens);
    let (x, y) = new_origin(&areas(&staying));
    for screen in &mut staying {
        screen.setting.at.x -= x;
        screen.setting.at.y -= y;
    }
    staying
}

/// What became different of the screens in `before`. A monitor that was plugged
/// in meanwhile is no change of theirs.
fn differing(before: &[Active], after: &[Active]) -> Vec<String> {
    let listed = |screens: &[Active]| {
        screens
            .iter()
            .map(|screen| (screen.monitor.clone(), screen.setting))
            .collect::<Vec<_>>()
    };
    let known = |now: &&Active| before.iter().any(|was| was.monitor == now.monitor);
    let after: Vec<Active> = after.iter().filter(known).cloned().collect();
    changes(&listed(before), &listed(&after))
}

/// Whether the screens in `before` are set as they were.
pub fn stayed(before: &[Active]) -> bool {
    current().is_ok_and(|(_, after)| differing(before, &after).is_empty())
}

/// Whether the screens are as in `before` and the virtual one is not among
/// them, unless it was.
pub fn as_before(before: &[Active]) -> bool {
    let had_ours = before.iter().any(|screen| screen.ours);
    current().is_ok_and(|(_, after)| {
        differing(before, &after).is_empty()
            && (had_ours || after.iter().all(|screen| !screen.ours))
    })
}

fn apply(config: &Config, flags: SET_DISPLAY_CONFIG_FLAGS) -> io::Result<()> {
    // SAFETY: the paths refer to the modes by numbers within them.
    let code = unsafe {
        SetDisplayConfig(
            Some(&config.paths),
            Some(&config.modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | flags,
        )
    };
    match code {
        0 => Ok(()),
        code => Err(failed(code as u32)),
    }
}

const UNREADABLE: &str = "画面の構成を読めませんでした。";

/// Takes the virtual screen away, and saves that, so that it stays away. Saved
/// only once it is seen that nothing else changed.
pub fn detach() -> Result<(), String> {
    let (original, screens) = current().map_err(|_| UNREADABLE)?;
    if screens.iter().all(|screen| !screen.ours) {
        return Ok(());
    }
    let expected = without_ours(&screens);
    if expected.is_empty() {
        return Err("画面が仮想モニターしかないので、外しません。".into());
    }
    let (x, y) = new_origin(&areas(&owners(&screens)));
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
    // The main screen is the one at (0, 0). If that was the virtual one, all
    // move together so that another is.
    for mode in &mut kept.modes {
        if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            // SAFETY: the type says it is a source mode.
            let position = unsafe { &mut mode.Anonymous.sourceMode.position };
            position.x -= x;
            position.y -= y;
        }
    }
    let without = Config {
        paths,
        modes: kept.modes,
    };
    apply(&without, Default::default()).map_err(|_| {
        "Windowsが仮想モニターを外すのを受け付けませんでした。\
         Windowsの設定のディスプレイで一番端に動かしてから、もう一度試してください。"
    })?;
    // The configuration that was checked, to be saved.
    let checked = || match current() {
        Ok((config, after))
            if differing(&expected, &after).is_empty() && after.iter().all(|s| !s.ours) =>
        {
            Some(config)
        }
        _ => None,
    };
    let put_back = || {
        // Not saved, as the virtual screen is part of it.
        let _ = restore(&original, &screens);
        Err("ほかの画面の設定が変わるので、仮想モニターを外しませんでした。".into())
    };
    let Some(config) = checked() else {
        return put_back();
    };
    apply(&config, SDC_SAVE_TO_DATABASE)
        .map_err(|_| "仮想モニターは外れていますが、保存できませんでした。")?;
    if checked().is_none() {
        return put_back();
    }
    Ok(())
}

/// Puts the screens back to what `before` says, which `original` was read as.
/// Saved if the virtual screen is no part of it, as that is how it was before.
pub fn restore(original: &Config, before: &[Active]) -> Result<(), String> {
    // Windows may refuse what it gave, for instance once it has numbered the
    // adapters anew after a driver came or went.
    let _ = apply(original, Default::default());
    if !as_before(before) {
        let _ = by_monitor(before);
        if !as_before(before) {
            return Err("ほかの画面の設定を元に戻せませんでした。".into());
        }
    }
    if before.iter().all(|screen| !screen.ours) {
        current()
            .and_then(|(config, _)| apply(&config, SDC_SAVE_TO_DATABASE))
            .map_err(|_| "元に戻した画面の設定を保存できませんでした。")?;
    }
    Ok(())
}

/// Sets each monitor of `before` as it was, finding it again by its device path.
fn by_monitor(before: &[Active]) -> io::Result<()> {
    let (now, screens) = current()?;
    let every = query(QDC_ALL_PATHS)?;
    let mut wanted = Config {
        paths: Vec::new(),
        modes: Vec::new(),
    };
    let mut placed: Vec<Area> = Vec::new();
    for was in before {
        let shown = screens.iter().position(|now| now.monitor == was.monitor);
        let found = shown.map(|index| now.paths[index]).or_else(|| {
            let free = |path: &DISPLAYCONFIG_PATH_INFO| {
                wanted.paths.iter().all(|other| {
                    other.sourceInfo.adapterId != path.sourceInfo.adapterId
                        || other.sourceInfo.id != path.sourceInfo.id
                })
            };
            every.paths.iter().copied().find(|path| {
                path.targetInfo.targetAvailable.as_bool()
                    && free(path)
                    && monitor_path(path) == was.monitor
            })
        });
        // Unplugged meanwhile.
        let Some(mut path) = found else {
            continue;
        };
        let at = was.setting.at;
        path.flags = DISPLAYCONFIG_PATH_ACTIVE;
        match placed.iter().position(|&other| other == at) {
            // Two screens that showed the same share a source again.
            Some(index) => path.sourceInfo = wanted.paths[index].sourceInfo,
            None => {
                path.sourceInfo.Anonymous.modeInfoIdx = wanted.modes.len() as u32;
                wanted.modes.push(DISPLAYCONFIG_MODE_INFO {
                    infoType: DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
                    id: path.sourceInfo.id,
                    adapterId: path.sourceInfo.adapterId,
                    Anonymous: DISPLAYCONFIG_MODE_INFO_0 {
                        sourceMode: DISPLAYCONFIG_SOURCE_MODE {
                            width: at.width,
                            height: at.height,
                            pixelFormat: DISPLAYCONFIG_PIXELFORMAT_32BPP,
                            position: POINTL { x: at.x, y: at.y },
                        },
                    },
                });
            }
        }
        // Windows chooses the signal that gives this refresh rate.
        path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        path.targetInfo.rotation = DISPLAYCONFIG_ROTATION(was.setting.rotation);
        path.targetInfo.scaling = DISPLAYCONFIG_SCALING(was.setting.scaling);
        path.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL {
            Numerator: was.setting.rate.0,
            Denominator: was.setting.rate.1,
        };
        path.targetInfo.scanLineOrdering =
            DISPLAYCONFIG_SCANLINE_ORDERING(was.setting.signal.scan_line);
        wanted.paths.push(path);
        placed.push(at);
    }
    if wanted.paths.is_empty() {
        return Err(io::Error::other("none of the monitors is there"));
    }
    apply(&wanted, Default::default()).or_else(|_| apply(&wanted, SDC_ALLOW_CHANGES))
}

/// Run by CI only, on its disposable machine: they change its screens.
#[cfg(test)]
mod tests {
    use std::thread::sleep;
    use std::time::Duration;

    use super::*;

    fn on_the_disposable_machine() {
        assert!(
            std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
            "this changes the screens of the PC it runs on, so it is for CI only"
        );
    }

    #[test]
    #[ignore = "for CI to read the screens with"]
    fn what_is_there() {
        // The test harness has begun a line of its own.
        println!();
        println!("driver: {:?}", super::super::driver());
        for screen in current().unwrap().1 {
            let whose = if screen.ours { "virtual" } else { "owner" };
            println!("{whose} {} {:?}", screen.monitor, screen.setting);
        }
    }

    #[test]
    #[ignore = "changes the screens: CI only"]
    fn a_changed_screen_is_put_back() {
        on_the_disposable_machine();
        let (original, before) = current().unwrap();
        assert!(before.iter().all(|screen| !screen.ours), "{before:?}");
        // As it was read first, then as after the adapters were numbered anew.
        for numbered_anew in [false, true] {
            let mut smaller = original.clone();
            for mode in &mut smaller.modes {
                if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                    mode.Anonymous.sourceMode.width = 800;
                    mode.Anonymous.sourceMode.height = 600;
                }
            }
            for path in &mut smaller.paths {
                path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            }
            apply(&smaller, SDC_ALLOW_CHANGES).unwrap();
            sleep(Duration::from_secs(1));
            let changed = differing(&before, &current().unwrap().1);
            println!("changed: {changed:?}");
            assert!(!changed.is_empty(), "nothing to put back");

            let mut old = original.clone();
            if numbered_anew {
                for path in &mut old.paths {
                    path.sourceInfo.adapterId.LowPart ^= 0x00FF_0000;
                    path.targetInfo.adapterId.LowPart ^= 0x00FF_0000;
                }
                for mode in &mut old.modes {
                    mode.adapterId.LowPart ^= 0x00FF_0000;
                }
                assert!(apply(&old, Default::default()).is_err(), "not refused");
            }
            restore(&old, &before).unwrap();
            sleep(Duration::from_secs(1));
            let left = differing(&before, &current().unwrap().1);
            assert!(left.is_empty(), "numbered anew {numbered_anew}: {left:?}");
        }
    }

    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn the_virtual_screen_is_taken_away_even_when_it_is_the_main_one() {
        on_the_disposable_machine();
        let (_, before) = current().unwrap();
        assert!(before.iter().all(|screen| !screen.ours), "{before:?}");
        // As Win+P "extend" does.
        // SAFETY: no arrays go with these flags.
        let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        assert_eq!(code, 0, "extend");
        let at = (0..20)
            .find_map(|_| {
                sleep(Duration::from_millis(500));
                let screens = current().ok()?.1;
                screens.iter().find(|s| s.ours).map(|s| s.setting.at)
            })
            .expect("the virtual screen is part of the desktop");
        let (mut config, _) = current().unwrap();
        for mode in &mut config.modes {
            if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                // SAFETY: the type says it is a source mode.
                let position = unsafe { &mut mode.Anonymous.sourceMode.position };
                position.x -= at.x;
                position.y -= at.y;
            }
        }
        apply(&config, Default::default()).unwrap();
        sleep(Duration::from_secs(1));
        let (_, screens) = current().unwrap();
        println!("with the virtual screen as the main one: {screens:#?}");
        assert!(screens
            .iter()
            .any(|s| s.ours && (s.setting.at.x, s.setting.at.y) == (0, 0)));

        detach().unwrap();
        let (_, after) = current().unwrap();
        assert!(after.iter().all(|screen| !screen.ours), "{after:?}");
        assert_eq!(differing(&before, &after), Vec::<String>::new());
        // What is saved for these monitors, as after a restart.
        // SAFETY: no arrays go with these flags.
        let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_USE_DATABASE_CURRENT) };
        assert_eq!(code, 0, "the saved configuration");
        sleep(Duration::from_secs(2));
        let (_, after) = current().unwrap();
        assert!(after.iter().all(|screen| !screen.ours), "{after:?}");
        assert_eq!(differing(&before, &after), Vec::<String>::new());
    }
}
