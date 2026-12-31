use super::InputError;

/// Apart from the other input, as whoever has the clipboard may keep it
/// waiting.
pub trait Clipboard: Send {
    /// Replaces what was copied. After an error nothing is to be pasted.
    fn set_text(&mut self, text: &str) -> Result<(), InputError>;
}

/// Stands in where there is no clipboard to write to.
pub(super) struct NoClipboard;

impl Clipboard for NoClipboard {
    fn set_text(&mut self, _: &str) -> Result<(), InputError> {
        Err(InputError::Unsupported)
    }
}

/// `text` as Windows' programs expect it of the clipboard.
#[cfg(any(target_os = "windows", test))]
fn wide_text(text: &str) -> Vec<u16> {
    text.replace('\n', "\r\n")
        .encode_utf16()
        .chain([0])
        .collect()
}

#[cfg(target_os = "windows")]
pub(super) use windows::WindowsClipboard;

#[cfg(target_os = "windows")]
mod windows {
    use std::mem::size_of_val;

    use ::windows::core::{Error, Result};
    use ::windows::Win32::Foundation::{GlobalFree, HANDLE};
    use ::windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use ::windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use ::windows::Win32::System::Ole::CF_UNICODETEXT;

    use super::{wide_text, Clipboard, InputError};

    pub struct WindowsClipboard;

    impl Clipboard for WindowsClipboard {
        /// Fails at once while another program has the clipboard open.
        fn set_text(&mut self, text: &str) -> std::result::Result<(), InputError> {
            let wide = wide_text(text);
            // With no window: one that does not answer its messages would keep
            // other programs waiting.
            // SAFETY: closed below on this thread, whatever happens between.
            unsafe { OpenClipboard(None) }.map_err(|_| InputError::Rejected)?;
            // SAFETY: the clipboard is open.
            let replaced = unsafe { replace(&wide) };
            // SAFETY: opened above. There is nothing to do if it fails.
            let _ = unsafe { CloseClipboard() };
            replaced.map_err(|_| InputError::Rejected)
        }
    }

    /// Puts `wide`, which ends in NUL, in place of what the clipboard holds.
    ///
    /// # Safety
    /// The clipboard must be open.
    unsafe fn replace(wide: &[u16]) -> Result<()> {
        // SAFETY: the caller has it open. The block is as large as `wide`, is
        // written while locked, and stays ours to free until it is taken.
        unsafe {
            EmptyClipboard()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of_val(wide))?;
            let to = GlobalLock(memory).cast::<u16>();
            let taken = if to.is_null() {
                Err(Error::from_thread())
            } else {
                to.copy_from_nonoverlapping(wide.as_ptr(), wide.len());
                // Reports an error, although there is none, as it unlocks.
                let _ = GlobalUnlock(memory);
                SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(memory.0))).map(drop)
            };
            if taken.is_err() {
                let _ = GlobalFree(Some(memory));
            }
            taken
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_for_windows_has_its_line_ends_and_ends_in_nul() {
        assert_eq!(
            wide_text("a\nあ😀\n"),
            [0x61, 0x0d, 0x0a, 0x3042, 0xd83d, 0xde00, 0x0d, 0x0a, 0]
        );
        assert_eq!(wide_text(""), [0]);
    }

    /// What is in the clipboard up to its NUL, or None while another program
    /// has it open.
    #[cfg(target_os = "windows")]
    fn copied() -> Option<Vec<u16>> {
        use ::windows::Win32::Foundation::HGLOBAL;
        use ::windows::Win32::System::DataExchange::{
            CloseClipboard, GetClipboardData, OpenClipboard,
        };
        use ::windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
        use ::windows::Win32::System::Ole::CF_UNICODETEXT;

        // SAFETY: closed below on this thread.
        unsafe { OpenClipboard(None) }.ok()?;
        // SAFETY: the clipboard is open, so what it holds stays, and no more of
        // it is read than its block is large.
        let text = unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT.0.into()).expect("a text");
            let memory = HGLOBAL(handle.0);
            let from = GlobalLock(memory).cast::<u16>();
            assert!(!from.is_null());
            let block = std::slice::from_raw_parts(from, GlobalSize(memory) / 2);
            let end = block.iter().position(|&unit| unit == 0).expect("a NUL");
            let text = block[..=end].to_vec();
            let _ = GlobalUnlock(memory);
            text
        };
        // SAFETY: opened above.
        let _ = unsafe { CloseClipboard() };
        Some(text)
    }

    /// The clipboard is the whole machine's, and may be in use for a moment.
    #[cfg(target_os = "windows")]
    fn patiently<T>(mut attempt: impl FnMut() -> Option<T>) -> T {
        for _ in 0..100 {
            if let Some(done) = attempt() {
                return done;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the clipboard stayed in use");
    }

    /// Run by CI only, on its disposable machine.
    #[cfg(target_os = "windows")]
    #[test]
    #[ignore = "replaces what is in the clipboard: CI only"]
    fn a_text_is_in_the_clipboard_as_programs_expect_it() {
        assert!(
            std::env::var_os("POCKETPAD_CI_DISPLAY").is_some(),
            "this replaces what was copied on the PC it runs on, so it is for CI only"
        );
        patiently(|| WindowsClipboard.set_text("一行目\n二行目😀").ok());
        let expected: Vec<u16> = "一行目\r\n二行目😀\0".encode_utf16().collect();
        assert_eq!(patiently(copied), expected);
    }
}
