//! Printing each step, and why one failed.

use std::fmt;

use windows::Win32::UI::Shell::IsUserAnAdmin;

pub type Outcome<T = ()> = Result<T, Failure>;

/// What stopped a command, with Windows' error number unless it was our own
/// decision.
pub struct Failure {
    what: String,
    code: Option<u32>,
}

impl Failure {
    pub fn refused(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            code: None,
        }
    }

    pub fn windows(what: impl Into<String>, code: u32) -> Self {
        Self {
            what: what.into(),
            code: Some(code),
        }
    }

    pub fn exit_code(&self) -> i32 {
        match self.code {
            Some(code) if code != 0 => code as i32,
            _ => 1,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "失敗: {}", self.what)?;
        let Some(code) = self.code else {
            return Ok(());
        };
        let message = windows::core::HRESULT::from_win32(code).message();
        write!(f, "\nWindowsエラー {code} (0x{code:08X}) {message}")?;
        // What a driver's publisher not being trusted comes out as.
        let name = match code {
            0xE000_0240 => "ERROR_AUTHENTICODE_DISALLOWED",
            0xE000_0241 => "ERROR_AUTHENTICODE_TRUSTED_PUBLISHER",
            0xE000_0242 => "ERROR_AUTHENTICODE_TRUST_NOT_ESTABLISHED",
            0xE000_0243 => "ERROR_AUTHENTICODE_PUBLISHER_NOT_TRUSTED",
            _ => return Ok(()),
        };
        write!(f, "（{name}: 発行元の確認が通りませんでした）")
    }
}

/// Windows' own number for an error.
pub fn number(error: &windows::core::Error) -> u32 {
    let code = error.code().0 as u32;
    if code >> 16 == 0x8007 {
        code & 0xFFFF
    } else {
        code
    }
}

/// Prints that a step went well, or says which did not.
pub fn step<T>(what: &str, result: windows::core::Result<T>) -> Outcome<T> {
    match result {
        Ok(value) => {
            println!("OK: {what}");
            Ok(value)
        }
        Err(error) => Err(Failure::windows(what, number(&error))),
    }
}

pub fn is_admin() -> bool {
    // SAFETY: takes nothing.
    unsafe { IsUserAnAdmin() }.as_bool()
}
