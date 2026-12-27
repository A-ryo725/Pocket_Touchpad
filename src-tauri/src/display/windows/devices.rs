//! Finding, making and removing the driver's device through SetupAPI.

use std::mem::size_of;

use windows::core::{w, Result, BOOL, GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPROPTYPE, DEVPROP_TYPE_BOOLEAN};
use windows::Win32::Foundation::{
    DEVPROPKEY, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_DATA, ERROR_NOT_FOUND,
    ERROR_NO_MORE_ITEMS, HWND,
};

use crate::display::driver::{has_id, Seen, HARDWARE_ID};

/// PocketPad's mark on the device it made, a property of our own. Windows gives
/// the id of a device that is gone to the next one, so the id alone does not say
/// whose a device is. The mark goes when the device does.
const MARK: DEVPROPKEY = DEVPROPKEY {
    fmtid: GUID::from_u128(0x54986db0_a97e_47dd_b94e_a45188121761),
    // The first number a property may have.
    pid: 2,
};

/// A list of devices as SetupAPI keeps it.
pub struct List(HDEVINFO);

impl Drop for List {
    fn drop(&mut self) {
        // SAFETY: made by Windows for this value and destroyed only here.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

pub struct Device {
    data: SP_DEVINFO_DATA,
    pub seen: Seen,
}

fn empty_data() -> SP_DEVINFO_DATA {
    SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    }
}

/// Every device with the driver's hardware id, plugged in or not, of any class.
pub fn ours() -> Result<(List, Vec<Device>)> {
    // SAFETY: plain values. The list is destroyed by `List`.
    let list = List(unsafe { SetupDiGetClassDevsW(None, PCWSTR::null(), None, DIGCF_ALLCLASSES) }?);
    let mut found = Vec::new();
    for index in 0.. {
        let mut data = empty_data();
        // SAFETY: the list is alive and `data` says its size.
        if let Err(error) = unsafe { SetupDiEnumDeviceInfo(list.0, index, &mut data) } {
            if error.code() != ERROR_NO_MORE_ITEMS.to_hresult() {
                return Err(error);
            }
            break;
        }
        if has_our_id(&list, &data) {
            let seen = Seen {
                id: instance_id(&list, &data)?,
                marked: has_mark(&list, &data)?,
                bound: has_driver(&list, &data)?,
            };
            found.push(Device { data, seen });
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
    // A device without hardware ids is not the driver's.
    read.is_ok() && has_id(&units, HARDWARE_ID)
}

/// Needs no administrator, as reading a device's properties does not.
fn has_mark(list: &List, data: &SP_DEVINFO_DATA) -> Result<bool> {
    let mut value = [0u8; 1];
    let mut kind = DEVPROPTYPE::default();
    // SAFETY: the list and the device are alive, and the buffer is a slice.
    let read = unsafe {
        SetupDiGetDevicePropertyW(list.0, data, &MARK, &mut kind, Some(&mut value), None, 0)
    };
    match read {
        Ok(()) => Ok(kind == DEVPROP_TYPE_BOOLEAN && value[0] != 0),
        // Not there, or something longer than ours.
        Err(error)
            if error.code() == ERROR_NOT_FOUND.to_hresult()
                || error.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

/// Whether the device got a driver: Windows notes the service that runs it.
/// Without one, as when an install was stopped at the publisher's prompt, the
/// device does nothing.
fn has_driver(list: &List, data: &SP_DEVINFO_DATA) -> Result<bool> {
    let mut bytes = [0u8; 512];
    // SAFETY: the list and the device are alive, and the buffer is a slice.
    let read = unsafe {
        SetupDiGetDeviceRegistryPropertyW(list.0, data, SPDRP_SERVICE, None, Some(&mut bytes), None)
    };
    match read {
        // At least one character, which takes two bytes.
        Ok(()) => Ok(bytes[..2] != [0, 0]),
        Err(error) if error.code() == ERROR_INVALID_DATA.to_hresult() => Ok(false),
        Err(error) => Err(error),
    }
}

fn instance_id(list: &List, data: &SP_DEVINFO_DATA) -> Result<String> {
    let mut id = [0u16; 256];
    // SAFETY: the list and the device are alive, and the buffer is a slice.
    unsafe { SetupDiGetDeviceInstanceIdW(list.0, data, Some(&mut id), None) }?;
    let length = id.iter().position(|&unit| unit == 0).unwrap_or(id.len());
    Ok(String::from_utf16_lossy(&id[..length]))
}

/// Whether the device behind an interface path, as Windows names an adapter,
/// is one of the driver's. The path itself need not say so.
pub fn is_our_interface(path: PCWSTR) -> Result<bool> {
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

/// Makes the device that the driver is for, as `devcon install` does, with our
/// mark if `ours`. `note` is told its number before Windows keeps the device, so
/// that what is kept is always on record, and marked.
pub fn create(ours: bool, note: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    // SAFETY: a class Windows knows. The list is destroyed by `List`.
    let list = List(unsafe { SetupDiCreateDeviceInfoList(Some(&GUID_DEVCLASS_DISPLAY), None) }?);
    let mut data = empty_data();
    // SAFETY: the list is alive and `data` says its size.
    unsafe {
        SetupDiCreateDeviceInfoW(
            list.0,
            w!("Display"),
            &GUID_DEVCLASS_DISPLAY,
            PCWSTR::null(),
            None,
            DICD_GENERATE_ID,
            Some(&mut data),
        )
    }?;
    note(&instance_id(&list, &data)?)?;
    // A list of ids: each ends in a zero, and so does the list.
    let ids: Vec<u8> = format!("{HARDWARE_ID}\0\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // SAFETY: the device is alive and the bytes are a slice.
    unsafe {
        SetupDiSetDeviceRegistryPropertyW(list.0, &mut data, SPDRP_HARDWAREID, Some(&ids))?;
        if ours {
            // DEVPROP_TRUE.
            SetupDiSetDevicePropertyW(
                list.0,
                &data,
                &MARK,
                DEVPROP_TYPE_BOOLEAN,
                Some(&[0xFF]),
                0,
            )?;
        }
        SetupDiCallClassInstaller(DIF_REGISTERDEVICE, list.0, Some(&data))
    }
}

/// Removes a device of `list`. True if Windows has to restart to finish.
pub fn remove(list: &List, device: &Device) -> Result<bool> {
    let mut reboot = BOOL(0);
    // SAFETY: the list and the device in it are alive.
    unsafe { DiUninstallDevice(HWND::default(), list.0, &device.data, 0, Some(&mut reboot)) }?;
    Ok(reboot.as_bool())
}
