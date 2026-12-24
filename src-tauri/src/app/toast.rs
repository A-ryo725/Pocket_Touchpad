//! Windows shows a toast only for an application it knows by name. An installer
//! would register one; the bare .exe does it itself.

use windows::core::{w, Result, HSTRING};
use windows::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};

fn key(identifier: &str) -> HSTRING {
    HSTRING::from(format!(r"Software\Classes\AppUserModelId\{identifier}"))
}

/// Names the sender of this app's toasts, for the current user.
pub fn register(identifier: &str) -> Result<()> {
    let name: Vec<u16> = "PocketPad\0".encode_utf16().collect();
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key(identifier),
            w!("DisplayName"),
            REG_SZ.0,
            Some(name.as_ptr().cast()),
            size_of_val(name.as_slice()) as u32,
        )
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RRF_RT_REG_SZ};

    use super::*;

    #[test]
    fn toasts_are_signed_with_the_product_name() {
        let identifier = format!("app.pocketpad.test-{}", std::process::id());
        register(&identifier).unwrap();
        // Every launch writes it again.
        register(&identifier).unwrap();

        let mut name = [0u16; 32];
        let mut bytes = size_of_val(&name) as u32;
        let read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &key(&identifier),
                w!("DisplayName"),
                RRF_RT_REG_SZ,
                None,
                Some(name.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        // Removed before asserting, so a failure leaves nothing behind.
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &key(&identifier)) };
        read.ok().unwrap();
        // The size counts the terminating zero.
        assert_eq!(
            String::from_utf16_lossy(&name[..bytes as usize / 2 - 1]),
            "PocketPad"
        );
    }
}
