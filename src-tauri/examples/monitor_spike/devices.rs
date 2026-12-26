//! Finding, making and naming the driver's device through SetupAPI.

use std::mem::size_of;

use windows::core::{w, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::ERROR_NO_MORE_ITEMS;

use crate::logic::has_id;
use crate::report::{number, step, Outcome};

pub const HARDWARE_ID: &str = "Root\\MttVDD";

/// A list of devices as SetupAPI keeps it.
pub struct List(pub HDEVINFO);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: made by Windows for this value and destroyed only here.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

fn empty_data() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    }
}

/// Every device with our hardware id, plugged in or not, of any class.
pub fn ours() -> Outcome<(List, Vec<(SP_DEVINFO_DATA, String)>)> {
    // SAFETY: plain values. The list is destroyed by `List`.
    let list = unsafe { SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES) };
    let list = match list {
        Ok(list) => List(list),
        Err(error) => return step("デバイスの一覧を読む", Err(error)),
    };
    let mut found = Vec::new();
    for index in 0.. {
        let mut data = empty_data();
        // SAFETY: the list is alive and `data` says its size.
        if let Err(error) = unsafe { SetupDiEnumDeviceInfo(list.0, index, &mut data) } {
            if number(&error) != ERROR_NO_MORE_ITEMS.0 {
                return step("デバイスの一覧を読む", Err(error));
            }
            break;
        }
        if has_our_id(&list, &data) {
            let id = instance_id(&list, &data)?;
            found.push((data, id));
        }
    }
    Ok((list, found))
}

fn has_our_id(list: &List, data: &SP_DEVINFO_DATA) -> bool {
    let mut bytes = [0u8; 2048];
    // SAFETY: the list and the device are alive, and the buffer is a slice.
    let read = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            list.0,
            data,
            SPDRP_HARDWAREID,
            None,
            Some(&mut bytes),
            None,
        )
    };
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    // A device without hardware ids is not ours.
    read.is_ok() && has_id(&units, HARDWARE_ID)
}

fn instance_id(list: &List, data: &SP_DEVINFO_DATA) -> Outcome<String> {
    let mut id = [0u16; 256];
    // SAFETY: the list and the device are alive, and the buffer is a slice.
    let read = unsafe { SetupDiGetDeviceInstanceIdW(list.0, data, Some(&mut id), None) };
    if let Err(error) = read {
        return step("デバイスの番号を読む", Err(error));
    }
    let length = id.iter().position(|&unit| unit == 0).unwrap_or(id.len());
    Ok(String::from_utf16_lossy(&id[..length]))
}

/// Whether the device behind an interface path, as Windows names an adapter,
/// is one of the driver's. The path itself need not say so.
pub fn is_our_interface(path: PCWSTR) -> windows::core::Result<bool> {
    // SAFETY: the structures say their sizes, the buffer is as long as Windows
    // asked for, and `path` ends in a zero.
    unsafe {
        let list = List(SetupDiCreateDeviceInfoList(None, None)?);
        let mut interface = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        SetupDiOpenDeviceInterfaceW(list.0, path, 0, Some(&mut interface))?;
        let mut size = 0;
        // Fails, but tells the size.
        let _ =
            SetupDiGetDeviceInterfaceDetailW(list.0, &interface, None, 0, Some(&mut size), None);
        let fixed = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        // Of `u32`, so that the structure is aligned.
        let mut buffer = vec![0u32; (size as usize).max(fixed).div_ceil(4)];
        let detail = buffer
            .as_mut_ptr()
            .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        (*detail).cbSize = fixed as u32;
        let mut data = empty_data();
        SetupDiGetDeviceInterfaceDetailW(
            list.0,
            &interface,
            Some(detail),
            size,
            None,
            Some(&mut data),
        )?;
        Ok(has_our_id(&list, &data))
    }
}

/// Makes the device that the driver is for, as `devcon install` does. `note` is
/// told its number before Windows keeps the device.
pub fn create(note: impl FnOnce(&str) -> Outcome) -> Outcome {
    // SAFETY: a class Windows knows. The list is destroyed by `List`.
    let list = unsafe { SetupDiCreateDeviceInfoList(Some(&GUID_DEVCLASS_DISPLAY), None) };
    let list = List(step("デバイスの一覧を作る", list)?);
    let mut data = empty_data();
    // SAFETY: the list is alive and `data` says its size.
    let made = unsafe {
        SetupDiCreateDeviceInfoW(
            list.0,
            w!("Display"),
            &GUID_DEVCLASS_DISPLAY,
            PCWSTR::null(),
            None,
            DICD_GENERATE_ID,
            Some(&mut data),
        )
    };
    step("デバイスを作る (SetupDiCreateDeviceInfoW)", made)?;
    let id = instance_id(&list, &data)?;
    println!("デバイスの番号: {id}");
    note(&id)?;
    // A list of ids: each ends in a zero, and so does the list.
    let ids: Vec<u8> = format!("{HARDWARE_ID}\0\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: the device is alive and the bytes are a slice.
    let set = unsafe {
        SetupDiSetDeviceRegistryPropertyW(list.0, &mut data, SPDRP_HARDWAREID, Some(&ids))
    };
    step("ハードウェアIDを書く (Root\\MttVDD)", set)?;
    // SAFETY: the device is alive.
    let registered = unsafe { SetupDiCallClassInstaller(DIF_REGISTERDEVICE, list.0, Some(&data)) };
    step("デバイスを登録する (DIF_REGISTERDEVICE)", registered)
}
