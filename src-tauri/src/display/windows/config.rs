//! The screens that make up the desktop, as Windows' display settings keep
//! them. Reading and changing them needs no administrator.

use std::io;
use std::mem::size_of;
use std::sync::{Mutex, PoisonError};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    EnumDisplaySettingsW, DEVMODEW, DISPLAYCONFIG_PATH_ACTIVE, DISPLAYCONFIG_PATH_MODE_IDX_INVALID,
    ENUM_DISPLAY_SETTINGS_MODE,
};

use super::{devices, note, number};
use crate::display::{
    changes, mending, new_origin, other_monitors, place, retried, to_main, ways, with_virtual,
    Area, Kept, Mending, Rate, Setting, Signal, Size, Way, Widening,
};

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
        // Windows wants somewhere to name the topology of what is saved, and
        // takes nowhere for the rest.
        let mut topology = DISPLAYCONFIG_TOPOLOGY_ID::default();
        let topology = (flags == QDC_DATABASE_CURRENT).then_some(&mut topology as *mut _);
        // SAFETY: the arrays are as long as the counts say, and `topology`
        // outlives the call.
        let code = unsafe {
            QueryDisplayConfig(
                flags,
                &mut paths,
                config.paths.as_mut_ptr(),
                &mut modes,
                config.modes.as_mut_ptr(),
                topology,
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

/// As `current`, but a screen that is unreadable for a moment, while Windows
/// rearranges, is read again. An error is still an error: it never says that a
/// screen is gone.
pub fn read() -> io::Result<(Config, Vec<Active>)> {
    retried(current, || sleep(Duration::from_millis(500)))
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

/// The desktop as it was read, to put it back by.
pub struct Snapshot {
    pub config: Config,
    pub screens: Vec<Active>,
    /// The owner's monitors that were plugged in, on the desktop or not.
    plugged: Vec<String>,
}

pub fn snapshot() -> io::Result<Snapshot> {
    let (config, screens) = current()?;
    Ok(Snapshot {
        config,
        screens,
        plugged: plugged()?,
    })
}

impl Snapshot {
    /// Without the virtual screens that are no longer in `now`, a reading that
    /// worked, as nothing can bring them back. If one of them was the main
    /// screen, another is now.
    pub fn without_gone(mut self, now: &[Active]) -> Self {
        self.screens = remaining(&self.screens, |was| {
            !was.ours || now.iter().any(|screen| screen.monitor == was.monitor)
        });
        self
    }
}

/// The paths that lead to a monitor which is there, in use or not.
fn reachable() -> io::Result<Vec<DISPLAYCONFIG_PATH_INFO>> {
    let mut every = query(QDC_ALL_PATHS)?.paths;
    every.retain(|path| path.targetInfo.targetAvailable.as_bool());
    Ok(every)
}

fn plugged() -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    for path in reachable()? {
        if !is_ours(path.targetInfo.adapterId)? {
            found.push(monitor_path(&path));
        }
    }
    // There is a path for each source that could feed a monitor.
    found.sort();
    found.dedup();
    Ok(found)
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

/// The screens of `screens` that stay, where they are to be once the others are
/// gone. If one of those was the main screen, another is now, and all have moved
/// together.
fn remaining(screens: &[Active], stays: impl Fn(&Active) -> bool) -> Vec<Active> {
    let mut staying: Vec<Active> = screens.iter().filter(|s| stays(s)).cloned().collect();
    let mut at = areas(&staying);
    to_main(&mut at);
    for (screen, at) in staying.iter_mut().zip(at) {
        screen.setting.at = at;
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

/// Whether the screens in `before` are set as they were in `after`.
pub fn stayed(before: &[Active], after: &[Active]) -> bool {
    differing(before, after).is_empty()
}

/// Whether the screens are as in `before` and the virtual one is not among
/// them, unless it was.
fn same(before: &[Active], after: &[Active]) -> bool {
    let had_ours = before.iter().any(|screen| screen.ours);
    stayed(before, after) && (had_ours || after.iter().all(|screen| !screen.ours))
}

/// `same` where virtual screens are not ours to take off: the owner's screens as
/// they were, and every virtual one of `before` still there, wherever Windows
/// has it.
fn same_but_virtual(before: &[Active], after: &[Active]) -> bool {
    let there = |was: &Active| after.iter().any(|now| now.monitor == was.monitor);
    stayed(&owners(before), after) && before.iter().filter(|s| s.ours).all(there)
}

pub fn as_before(before: &[Active]) -> bool {
    read().is_ok_and(|(_, after)| same(before, &after))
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

const NOT_PUT_BACK: &str =
    "元に戻しきれませんでした。Windowsの設定の「ディスプレイ」で確かめてください。";

/// What is said where there is no virtual monitor to attach.
pub const NOT_FOUND: &str =
    "仮想モニターが見つかりません。PCを再起動してから、もう一度つないでください。";

/// The first path to a virtual monitor that is plugged in and not on the
/// desktop, over a source that no screen uses.
fn spare(active: &Config) -> io::Result<Option<DISPLAYCONFIG_PATH_INFO>> {
    let shown = |path: &DISPLAYCONFIG_PATH_INFO| {
        active.paths.iter().any(|other| {
            let target = (other.targetInfo.adapterId, other.targetInfo.id);
            source(other) == source(path)
                || target == (path.targetInfo.adapterId, path.targetInfo.id)
        })
    };
    for path in reachable()? {
        if !shown(&path) && is_ours(path.targetInfo.adapterId)? {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// The size the monitor that `attach` would take says it wants.
pub fn preferred_size() -> Result<Size, String> {
    let (active, _) = read().map_err(|_| UNREADABLE)?;
    let path = spare(&active).map_err(|_| UNREADABLE)?.ok_or(NOT_FOUND)?;
    let target = path.targetInfo;
    let mut mode = DISPLAYCONFIG_TARGET_PREFERRED_MODE {
        header: header::<DISPLAYCONFIG_TARGET_PREFERRED_MODE>(
            DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE,
            target.adapterId,
            target.id,
        ),
        ..Default::default()
    };
    // SAFETY: the header says what and how long the structure is.
    match unsafe { DisplayConfigGetDeviceInfo(&mut mode.header) } {
        0 => Ok(Size {
            width: mode.width,
            height: mode.height,
        }),
        _ => Err(NOT_FOUND.into()),
    }
}

/// Every size the screen with the GDI name `name` can be set to.
pub fn sizes(name: &str) -> Vec<Size> {
    let name = HSTRING::from(name);
    let mut found = Vec::new();
    for index in 0.. {
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        // SAFETY: the name ends in a zero, and `mode` says its size.
        let listed =
            unsafe { EnumDisplaySettingsW(&name, ENUM_DISPLAY_SETTINGS_MODE(index), &mut mode) };
        if !listed.as_bool() {
            break;
        }
        let size = Size {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
        };
        // One for each refresh rate and colour depth.
        if !found.contains(&size) {
            found.push(size);
        }
    }
    found
}

/// Puts a virtual monitor on the desktop in `size`, at `at` if it fits there
/// and right of the others if not. Not saved, so that without PocketPad Windows
/// goes back to what it was. Gives its screen. `adding` is told the monitor's
/// device path before Windows is asked, as even a refusal or a failure may
/// leave it there. What this says when it fails says what state the screens
/// were left in.
pub fn attach(
    size: Size,
    at: Option<(i32, i32)>,
    adding: impl FnOnce(&str),
) -> Result<Active, String> {
    let (original, screens) = read().map_err(|_| UNREADABLE)?;
    let path = spare(&original).map_err(|_| UNREADABLE)?;
    let mut path = path.ok_or(NOT_FOUND)?;
    let monitor = monitor_path(&path);
    let (x, y) = place(size, &areas(&screens), at);
    let mut wanted = original.clone();
    path.flags = DISPLAYCONFIG_PATH_ACTIVE;
    path.sourceInfo.Anonymous.modeInfoIdx = wanted.modes.len() as u32;
    // Windows chooses the signal to the monitor.
    path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    path.targetInfo.rotation = DISPLAYCONFIG_ROTATION_IDENTITY;
    path.targetInfo.scaling = DISPLAYCONFIG_SCALING_PREFERRED;
    path.targetInfo.refreshRate = Default::default();
    path.targetInfo.scanLineOrdering = Default::default();
    let at = Area {
        x,
        y,
        width: size.width,
        height: size.height,
    };
    wanted.modes.push(source_mode(&path, at));
    wanted.paths.push(path);
    adding(&monitor);
    // Exactly as given first: allowed to make changes, Windows may also change
    // the owner's screens.
    let applied = apply(&wanted, Default::default()).or_else(|error| {
        note(format_args!(
            "そのままでは加えられないので、Windowsに調整を許して加えます: {error}"
        ));
        apply(&wanted, SDC_ALLOW_CHANGES)
    });
    if let Err(error) = applied {
        note(format_args!("仮想モニターを加えられません: {error}"));
        let refused = "Windowsが仮想モニターを加えるのを受け付けませんでした。";
        // A refusal is no promise that nothing changed.
        let state = if as_before(&screens) || put_back(Some(&original), &screens).is_ok() {
            "PCを再起動してから、もう一度つないでください。"
        } else {
            NOT_PUT_BACK
        };
        return Err(format!("{refused}{state}"));
    }
    let checked = match read() {
        Err(_) => Err(UNREADABLE),
        Ok((_, after)) => {
            let changed = differing(&screens, &after);
            let added = after.iter().find(|s| s.ours && s.monitor == monitor);
            match added {
                _ if !changed.is_empty() => {
                    note(changed.join("\n"));
                    Err("仮想モニターを加えると、ほかの画面の設定が変わります。")
                }
                Some(added)
                    if added.setting.at == at
                        && added.setting.rotation == DISPLAYCONFIG_ROTATION_IDENTITY.0 =>
                {
                    Ok(added.clone())
                }
                _ => {
                    note(format_args!("頼んだ {at:?}、できた {added:?}"));
                    Err("仮想モニターが、頼んだとおりになりませんでした。")
                }
            }
        }
    };
    checked.map_err(|why| {
        let state = match put_back(Some(&original), &screens) {
            Ok(()) => "元に戻しました。もう一度つないでください。",
            Err(_) => NOT_PUT_BACK,
        };
        format!("{why}{state}")
    })
}

/// Whether what Windows has saved for the monitors that are plugged in has a
/// virtual screen on the desktop. Also true where that cannot be read, as it
/// may then.
pub fn saved_with_virtual() -> bool {
    let Ok(saved) = query(QDC_DATABASE_CURRENT) else {
        return true;
    };
    let virtual_one =
        |path: &DISPLAYCONFIG_PATH_INFO| is_ours(path.targetInfo.adapterId).unwrap_or(true);
    saved.paths.is_empty() || saved.paths.iter().any(virtual_one)
}

/// For CI's log, so that a run that fails says why: what the query for the
/// saved configuration answers.
#[cfg(test)]
pub fn print_saved() {
    let saved = match query(QDC_DATABASE_CURRENT) {
        Ok(saved) => saved,
        Err(error) => {
            println!("saved: not read, error {:?}", error.raw_os_error());
            return;
        }
    };
    let whose = saved.paths.iter().map(|path| {
        let adapter = path.targetInfo.adapterId;
        match is_ours(adapter) {
            Ok(true) => "virtual".to_string(),
            Ok(false) => "owner's".to_string(),
            Err(error) => format!("unknown ({error})"),
        }
    });
    let whose: Vec<String> = whose.collect();
    println!("saved: {} paths: {whose:?}", whose.len());
}

/// Takes every virtual screen away. See `detach_where`.
pub fn detach() -> Result<(), String> {
    detach_where(|_| true)
}

static WIDENING: Mutex<Widening> = Mutex::new(Widening::new());

fn widening() -> std::sync::MutexGuard<'static, Widening> {
    WIDENING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// For where virtual screens are all there is on the desktop, as after Win+P
/// "Second screen only" with a virtual one as the second, which Windows saves:
/// has Windows widen the desktop to the owner's monitor, which may also switch
/// on one that the owner had off. Gives the screens as they then are, with one
/// of the owner's among them, or `None`.
fn widened() -> Option<(Config, Vec<Active>)> {
    let plugged = plugged().ok()?;
    let mut widening = widening();
    if !widening.may_try(&plugged, Instant::now()) {
        return None;
    }
    // SAFETY: no arrays go with these flags.
    let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    // A monitor may take a moment to come.
    let brought = |_| match current() {
        Ok((config, screens)) if screens.iter().any(|screen| !screen.ours) => {
            Some((config, screens))
        }
        _ => {
            sleep(Duration::from_millis(500));
            None
        }
    };
    let now = if code == 0 {
        (0..10).find_map(brought)
    } else {
        None
    };
    if now.is_none() {
        note(format_args!("画面を広げても、元の画面が戻りません: {code}"));
    }
    widening.tried(plugged, code == 0, now.is_some(), Instant::now());
    now
}

/// Takes the virtual screens that `which` picks away, and saves that, so that
/// they stay away. Saved only once it is seen that nothing else changed, and only
/// where what is saved has a virtual screen in it. Where nothing would be left,
/// the owner's monitor is brought back first, and with none to bring back they
/// stay. What it says when it fails says what state the screens were left in.
pub fn detach_where(which: impl Fn(&Active) -> bool) -> Result<(), String> {
    let goes = |screen: &Active| screen.ours && which(screen);
    let (mut original, mut screens) = read().map_err(|_| UNREADABLE)?;
    let mut was_widened = false;
    if screens.iter().any(|screen| !screen.ours) {
        widening().forget();
    } else if !screens.is_empty() && screens.iter().all(goes) {
        if let Some(now) = widened() {
            (original, screens) = now;
            was_widened = true;
        }
    }
    // Widening may have left the virtual screen off by itself, while what is
    // saved still has it on: what is on is then saved as after taking it off.
    let going = screens.iter().any(goes);
    if !going && !(was_widened && saved_with_virtual()) {
        return Ok(());
    }
    let expected = remaining(&screens, |screen| !goes(screen));
    if expected.is_empty() {
        return Err("画面が仮想モニターしかないので、外しません。".into());
    }
    let staying: Vec<Area> = screens
        .iter()
        .filter(|screen| !goes(screen))
        .map(|screen| screen.setting.at)
        .collect();
    let (x, y) = new_origin(&staying);
    let mut kept = Kept::new();
    let mut paths = Vec::new();
    for (path, screen) in original.paths.iter().zip(&screens) {
        if goes(screen) {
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
    if going {
        apply(&without, Default::default()).map_err(|_| {
            "Windowsが仮想モニターを外すのを受け付けませんでした。\
             Windowsの設定のディスプレイで一番端に動かしてから、もう一度試してください。"
        })?;
    }
    // The configuration that was checked, to be saved.
    let checked = || match read() {
        Err(_) => Err(UNREADABLE),
        Ok((_, after)) if !differing(&expected, &after).is_empty() => {
            Err("ほかの画面の設定が変わりました。")
        }
        Ok((_, after)) if after.iter().any(goes) => Err("仮想モニターが外れませんでした。"),
        Ok((config, _)) => Ok(config),
    };
    // Not saved, as the virtual screen is part of it.
    let undo = |why: &str, saved: bool| {
        let state = match (put_back(Some(&original), &screens).is_ok(), saved) {
            (true, false) => "元に戻したので、仮想モニターは外していません。",
            (true, true) => "今の画面は元に戻しましたが、仮想モニターを外した構成は保存済みです。",
            (false, false) => "元に戻せませんでした。何も保存していません。",
            (false, true) => "元に戻せませんでした。仮想モニターを外した構成は保存済みです。",
        };
        Err(format!("{why}{state}"))
    };
    let config = match checked() {
        Ok(config) => config,
        Err(why) => return undo(why, false),
    };
    // Otherwise what is saved is right already. Saving would keep for good what
    // is on for now, such as the resolution of a game that fills the screen.
    if !saved_with_virtual() {
        return Ok(());
    }
    apply(&config, SDC_SAVE_TO_DATABASE)
        .map_err(|_| "仮想モニターは外れていますが、保存できませんでした。")?;
    if let Err(why) = checked() {
        return undo(why, true);
    }
    Ok(())
}

/// Puts the screens back to what they were. Saved if the virtual screen is no
/// part of that, as that is how it was before. With other monitors plugged in
/// than then, only the virtual screen is kept off: the old arrangement is not
/// for these, and what Windows has for them is the owner's own.
///
/// Without `may_take_off`, some virtual screen is someone else's: every one on
/// the desktop stays on it, and nothing is saved.
pub fn restore(was: &Snapshot, may_take_off: bool) -> Result<(), String> {
    let other = other_monitors(&was.plugged, plugged, || sleep(Duration::from_secs(1)))
        .map_err(|_| UNREADABLE)?;
    let (_, now) = read().map_err(|_| UNREADABLE)?;
    let (target, held) = if may_take_off {
        let target = was.screens.clone();
        let held = same(&target, &now);
        (target, held)
    } else {
        let target = with_virtual(
            &was.screens,
            &now,
            |screen| screen.ours,
            |screen| &mut screen.setting.at,
        );
        let held = same_but_virtual(&target, &now);
        (target, held)
    };
    match mending(other, held, may_take_off) {
        Mending::KeepOff => return keep_off(),
        // The old configuration may lack a screen that has to stay.
        Mending::PutBack => put_back(may_take_off.then_some(&was.config), &target)?,
        Mending::Nothing => {}
    }
    if may_take_off && target.iter().all(|screen| !screen.ours) {
        let saved = current().and_then(|(config, _)| apply(&config, SDC_SAVE_TO_DATABASE));
        // The screens are as they were all the same, so this is no failure.
        if saved.is_err() {
            note("画面の設定は元に戻しましたが、保存できませんでした。");
        }
    }
    Ok(())
}

/// Takes the virtual screen off and no more. A failure that leaves it on the
/// desktop is one; off but not saved is only noted.
fn keep_off() -> Result<(), String> {
    detach().or_else(|why| match read() {
        Ok((_, now)) if now.iter().all(|screen| !screen.ours) => {
            note(why);
            Ok(())
        }
        _ => Err(why),
    })
}

/// Sets the screens as `before`, without saving. `original` is the
/// configuration that `before` was read as; there is none where virtual screens
/// of `before` have to stay, which it may not have.
fn put_back(original: Option<&Config>, before: &[Active]) -> Result<(), String> {
    let held = || match original {
        Some(_) => as_before(before),
        None => read().is_ok_and(|(_, after)| same_but_virtual(before, &after)),
    };
    // Windows may refuse what it gave, for instance once it has numbered the
    // adapters anew after a driver came or went.
    if let Some(original) = original {
        let _ = apply(original, Default::default());
    }
    if !held() {
        let _ = by_monitor(before, original.is_none());
        if !held() {
            return Err("ほかの画面の設定を元に戻せませんでした。".into());
        }
    }
    Ok(())
}

/// The mode that puts the source of `path` at `at`.
fn source_mode(path: &DISPLAYCONFIG_PATH_INFO, at: Area) -> DISPLAYCONFIG_MODE_INFO {
    DISPLAYCONFIG_MODE_INFO {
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
    }
}

/// What tells one source from another.
fn source(path: &DISPLAYCONFIG_PATH_INFO) -> (u32, i32, u32) {
    let source = path.sourceInfo;
    (
        source.adapterId.LowPart,
        source.adapterId.HighPart,
        source.id,
    )
}

/// Sets each monitor of `before` as it was, finding it again by its device path.
/// With `keep_virtual`, nothing is done unless every virtual screen is found, as
/// one that was left out would be taken off the desktop.
fn by_monitor(before: &[Active], keep_virtual: bool) -> io::Result<()> {
    let (now, screens) = current()?;
    let every = reachable()?;
    let wanted_at: Vec<(String, Area)> = before
        .iter()
        .map(|was| (was.monitor.clone(), was.setting.at))
        .collect();
    let shown: Vec<_> = screens
        .iter()
        .zip(&now.paths)
        .map(|(screen, path)| (screen.monitor.clone(), source(path)))
        .collect();
    let all: Vec<_> = every
        .iter()
        .map(|path| (monitor_path(path), source(path)))
        .collect();
    let mut wanted = Config {
        paths: Vec::new(),
        modes: Vec::new(),
    };
    let mut placed: Vec<Area> = Vec::new();
    for (was, way) in before.iter().zip(ways(&wanted_at, &shown, &all)) {
        let mut path = match way {
            Some(Way::Shown(index)) => now.paths[index],
            Some(Way::Any(index)) => every[index],
            None if keep_virtual && was.ours => {
                return Err(io::Error::other("a virtual screen that has to stay"));
            }
            // Unplugged meanwhile.
            None => continue,
        };
        let at = was.setting.at;
        path.flags = DISPLAYCONFIG_PATH_ACTIVE;
        match placed.iter().position(|&other| other == at) {
            // Two screens that showed the same share a source again.
            Some(index) => path.sourceInfo = wanted.paths[index].sourceInfo,
            None => {
                path.sourceInfo.Anonymous.modeInfoIdx = wanted.modes.len() as u32;
                wanted.modes.push(source_mode(&path, at));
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

/// For CI's tests: puts every screen where `to` says, as Windows' settings page
/// does, without saving.
#[cfg(test)]
pub fn rearrange(to: impl Fn(&Active) -> (i32, i32)) {
    let (mut config, screens) = current().unwrap();
    for (path, screen) in config.paths.iter().zip(&screens) {
        // SAFETY: without virtual modes the union holds the number.
        let source = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
        let (x, y) = to(screen);
        config.modes[source as usize].Anonymous.sourceMode.position = POINTL { x, y };
    }
    apply(&config, Default::default()).unwrap();
}

/// For CI's tests: the owner's screens in 800x600 and nothing saved, as a game
/// that fills the screen leaves them.
#[cfg(test)]
pub fn shrink_owners() {
    let (mut smaller, screens) = current().unwrap();
    for (path, screen) in smaller.paths.iter_mut().zip(&screens) {
        if !screen.ours {
            // SAFETY: without virtual modes the union holds the number.
            let source = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
            let mode = &mut smaller.modes[source as usize];
            mode.Anonymous.sourceMode.width = 800;
            mode.Anonymous.sourceMode.height = 600;
            path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        }
    }
    apply(&smaller, SDC_ALLOW_CHANGES).unwrap();
    sleep(Duration::from_secs(1));
}

/// For CI's tests: saves the screens as they are, as Windows' settings page does.
#[cfg(test)]
pub fn save_current() {
    let (config, _) = current().unwrap();
    apply(&config, SDC_SAVE_TO_DATABASE).unwrap();
    sleep(Duration::from_secs(1));
}

/// For CI's tests: the virtual screen as the only one, and saved so, which is
/// what Win+P "Second screen only" comes to where the second one is virtual.
#[cfg(test)]
pub fn only_ours_saved() {
    let (original, screens) = current().unwrap();
    let mut kept = Kept::new();
    let mut paths = Vec::new();
    for (path, _) in original.paths.iter().zip(&screens).filter(|(_, s)| s.ours) {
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
    assert_eq!(paths.len(), 1, "{screens:?}");
    for mode in &mut kept.modes {
        if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            mode.Anonymous.sourceMode.position = POINTL { x: 0, y: 0 };
        }
    }
    let alone = Config {
        paths,
        modes: kept.modes,
    };
    apply(&alone, SDC_SAVE_TO_DATABASE).unwrap();
    sleep(Duration::from_secs(2));
}

/// Run by CI only, on its disposable machine: they change its screens.
#[cfg(test)]
mod tests {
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
        let was = snapshot().unwrap();
        let before = was.screens.clone();
        assert!(before.iter().all(|screen| !screen.ours), "{before:?}");
        // As it was read first, then as after the adapters were numbered anew.
        for numbered_anew in [false, true] {
            let mut smaller = was.config.clone();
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

            // With a monitor that has been plugged in since, or out, the old
            // arrangement is left alone.
            let docked = Snapshot {
                config: was.config.clone(),
                screens: before.clone(),
                plugged: [was.plugged.clone(), vec!["another".into()]].concat(),
            };
            restore(&docked, true).unwrap();
            sleep(Duration::from_secs(1));
            assert_eq!(differing(&before, &current().unwrap().1), changed);

            let mut old = was.config.clone();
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
            let old = Snapshot {
                config: old,
                screens: before.clone(),
                plugged: was.plugged.clone(),
            };
            restore(&old, true).unwrap();
            sleep(Duration::from_secs(1));
            let left = differing(&before, &current().unwrap().1);
            assert!(left.is_empty(), "numbered anew {numbered_anew}: {left:?}");
        }
    }

    #[test]
    #[ignore = "needs the installed driver and changes the screens: CI only"]
    fn the_virtual_screen_is_taken_away_even_when_it_is_the_main_one() {
        on_the_disposable_machine();
        let was = snapshot().unwrap();
        let before = was.screens.clone();
        assert!(before.iter().all(|screen| !screen.ours), "{before:?}");
        // As Win+P "extend" does.
        // SAFETY: no arrays go with these flags.
        let code = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        assert_eq!(code, 0, "extend");
        (0..20)
            .find_map(|_| {
                sleep(Duration::from_millis(500));
                let screens = current().ok()?.1;
                screens.iter().any(|s| s.ours).then_some(())
            })
            .expect("the virtual screen is part of the desktop");

        // As with another device of the driver there, whose screen is not ours
        // to take off: not when other monitors are plugged in, nor when the
        // owner's screen has to be put back.
        let virtual_is_on = || current().unwrap().1.iter().any(|screen| screen.ours);
        let docked = Snapshot {
            config: was.config.clone(),
            screens: before.clone(),
            plugged: [was.plugged.clone(), vec!["another".into()]].concat(),
        };
        restore(&docked, false).unwrap();
        assert!(virtual_is_on(), "taken off with other monitors plugged in");
        let (mut smaller, screens) = current().unwrap();
        for (path, screen) in smaller.paths.iter_mut().zip(&screens) {
            if !screen.ours {
                // SAFETY: without virtual modes the union holds the number.
                let source = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
                let mode = &mut smaller.modes[source as usize];
                mode.Anonymous.sourceMode.width = 800;
                mode.Anonymous.sourceMode.height = 600;
                path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
            }
        }
        apply(&smaller, SDC_ALLOW_CHANGES).unwrap();
        sleep(Duration::from_secs(1));
        assert!(
            !stayed(&before, &current().unwrap().1),
            "nothing to put back"
        );
        restore(&was, false).unwrap();
        sleep(Duration::from_secs(1));
        let (_, after) = current().unwrap();
        println!("put back beside the virtual screen: {after:#?}");
        assert_eq!(differing(&before, &after), Vec::<String>::new());
        assert!(virtual_is_on(), "taken off while putting back");

        let (mut config, screens) = current().unwrap();
        let at = screens.iter().find(|s| s.ours).unwrap().setting.at;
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
