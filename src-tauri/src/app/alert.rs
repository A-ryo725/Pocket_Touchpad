//! A native message box, for failures with no window to show them in.

/// Waits until the user has closed it, so never call this on a tokio worker.
#[cfg(windows)]
pub fn show(text: &str) {
    use windows::core::{w, HSTRING};
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };

    let style = MB_OK | MB_ICONERROR | MB_SETFOREGROUND;
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("PocketPad"), style) };
}

/// Only Windows is shipped so far.
#[cfg(not(windows))]
pub fn show(text: &str) {
    eprintln!("{text}");
}
