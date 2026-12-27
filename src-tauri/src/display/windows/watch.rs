//! Word from Windows that the screens changed. Only a top level window is told
//! of it, not one that merely takes messages, so there is one, never shown, on
//! a thread of its own.

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::thread;
use std::time::Duration;

use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The watcher is no longer needed.
const STOP: u32 = WM_APP;
const WAIT: Duration = Duration::from_secs(2);

thread_local! {
    /// What the window of this thread calls.
    static CHANGED: RefCell<Option<Box<dyn Fn() + Send>>> = const { RefCell::new(None) };
}

pub struct Watcher {
    window: isize,
    /// Hears from the thread when it has ended.
    ended: Receiver<()>,
}

impl Watcher {
    /// Calls `changed` at every word of a change, until dropped. None if there
    /// can be no window.
    pub fn start(changed: Box<dyn Fn() + Send>) -> Option<Self> {
        let (ready, made) = sync_channel(1);
        let (ending, ended) = sync_channel(1);
        thread::Builder::new()
            .name("display-watch".into())
            .spawn(move || run(changed, ready, ending))
            .ok()?;
        let window = made.recv_timeout(WAIT).ok()?;
        Some(Self { window, ended })
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let window = HWND(self.window as *mut c_void);
        // SAFETY: plain values; a window that is gone takes no message.
        let _ = unsafe { PostMessageW(Some(window), STOP, WPARAM(0), LPARAM(0)) };
        let _ = self.ended.recv_timeout(WAIT);
    }
}

fn run(changed: Box<dyn Fn() + Send>, ready: SyncSender<isize>, ending: SyncSender<()>) {
    CHANGED.set(Some(changed));
    // Dropping `ready` unsent tells `start` there is no window.
    let Ok(window) = make_window() else {
        return;
    };
    if ready.send(window.0 as isize).is_ok() {
        let mut message = MSG::default();
        // SAFETY: `message` outlives the calls.
        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
            if message.message == STOP {
                break;
            }
            // SAFETY: a message that was just taken.
            unsafe { DispatchMessageW(&message) };
        }
    }
    // SAFETY: made by this thread and destroyed only here.
    let _ = unsafe { DestroyWindow(window) };
    CHANGED.set(None);
    let _ = ending.send(());
}

/// A window of no size that is never shown.
fn make_window() -> Result<HWND> {
    let class = w!("PocketPadDisplayWatch");
    // SAFETY: the constant strings and the procedure live as long as the
    // program.
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        let details = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        // Fails if already registered; a missing class fails below.
        RegisterClassW(&details);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class,
            None,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let changed = match message {
        WM_DISPLAYCHANGE => true,
        // Also for a change of the scaling or the taskbar.
        WM_SETTINGCHANGE => wparam.0 == SPI_SETWORKAREA.0 as usize,
        // Only `STOP` ends it.
        WM_CLOSE => return LRESULT(0),
        _ => false,
    };
    if changed {
        CHANGED.with_borrow(|changed| {
            if let Some(changed) = changed {
                changed();
            }
        });
    }
    // SAFETY: what this procedure was given.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;

    #[test]
    fn word_of_the_screens_is_passed_on_until_the_watcher_goes() {
        let told = Arc::new(AtomicUsize::new(0));
        let count = told.clone();
        let watcher = Watcher::start(Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
        }))
        .expect("a window");
        let window = HWND(watcher.window as *mut c_void);
        let send = |message, wparam| {
            // SAFETY: plain values; returns once the window has seen to it.
            unsafe { SendMessageW(window, message, Some(WPARAM(wparam)), None) };
            told.load(Ordering::SeqCst)
        };
        // Windows may have sent word of its own, so only what is added counts.
        let before = told.load(Ordering::SeqCst);
        assert!(send(WM_DISPLAYCHANGE, 32) > before, "the screens");
        let before = told.load(Ordering::SeqCst);
        let work_area = SPI_SETWORKAREA.0 as usize;
        assert!(send(WM_SETTINGCHANGE, work_area) > before, "the work area");
        let before = told.load(Ordering::SeqCst);
        assert_eq!(send(WM_SETTINGCHANGE, 0), before, "another setting");
        // SAFETY: a window handle is only looked up.
        assert!(!unsafe { IsWindowVisible(window) }.as_bool());
        drop(watcher);
        // SAFETY: as above.
        assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
    }
}
