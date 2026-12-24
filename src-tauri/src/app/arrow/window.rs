//! The badge's window: a layered window that lets clicks through, on a thread of
//! its own which sleeps until there is something to show.

use std::ffi::c_void;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, Result, BOOL};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetMonitorInfoW,
    MonitorFromPoint, MonitorFromWindow, SelectObject, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO,
    BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::motion::{place, Frame, Rect, Spot, Timeline};
use super::paint::{badge, Bitmap};
use super::{latest, Handoff, QUEUE};
use crate::input::Navigation;

/// There is a badge to show.
const SHOW: u32 = WM_APP;
/// The app is going.
const STOP: u32 = WM_APP + 1;
const TIMER: usize = 1;
/// Under one display frame; Windows rounds it up to its own tick.
const FRAME_MS: u32 = 15;
const START_WAIT: Duration = Duration::from_secs(2);
const STOP_WAIT: Duration = Duration::from_millis(500);

pub struct Arrow {
    handoff: Handoff,
    window: isize,
    /// Hears from the thread when it has ended; taken by the first `close`.
    ended: Mutex<Option<Receiver<()>>>,
}

impl Arrow {
    /// `None` if the window cannot be made.
    pub fn start() -> Option<Self> {
        let (queue, requests) = sync_channel(QUEUE);
        let (ready, made) = sync_channel(1);
        let (ending, ended) = sync_channel(1);
        thread::Builder::new()
            .name("arrow".into())
            .spawn(move || run(requests, ready, ending))
            .ok()?;
        let window = made.recv_timeout(START_WAIT).ok()?;
        Some(Self {
            handoff: Handoff {
                queue,
                wake: Box::new(move || post(window, SHOW)),
            },
            window,
            ended: Mutex::new(Some(ended)),
        })
    }

    /// Never waits, so it may be called from where input is handled.
    pub fn show(&self, direction: Navigation) {
        self.handoff.send(direction);
    }

    pub fn close(&self) {
        let ended = self
            .ended
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(ended) = ended {
            post(self.window, STOP);
            // Bounded: the thread may be asking this one about a window.
            let _ = ended.recv_timeout(STOP_WAIT);
        }
    }
}

impl Drop for Arrow {
    fn drop(&mut self) {
        self.close();
    }
}

fn post(window: isize, message: u32) {
    let window = HWND(window as *mut c_void);
    // A full message queue only loses this badge.
    let _ = unsafe { PostMessageW(Some(window), message, WPARAM(0), LPARAM(0)) };
}

fn run(requests: Receiver<Navigation>, ready: SyncSender<isize>, ending: SyncSender<()>) {
    // Places and sizes are then physical pixels on every monitor.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // Dropping `ready` unsent tells `start` there is no window.
    let Ok(mut window) = Window::new() else {
        return;
    };
    if ready.send(window.hwnd.0 as isize).is_err() {
        return;
    }
    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            SHOW => {
                if let Some(direction) = latest(&requests) {
                    window.show(direction, Instant::now());
                }
            }
            WM_TIMER => window.step(Instant::now()),
            STOP => break,
            _ => {
                unsafe { DispatchMessageW(&message) };
            }
        }
    }
    drop(window);
    let _ = ending.send(());
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Only `STOP` ends it; being asked to close would destroy it under us.
    if message == WM_CLOSE {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

struct Window {
    hwnd: HWND,
    timeline: Timeline,
    picture: Option<Picture>,
    spot: Spot,
    animated: bool,
    drawn: Option<Frame>,
}

impl Window {
    fn new() -> Result<Self> {
        let class = w!("PocketPadArrow");
        let instance = unsafe { GetModuleHandleW(None) }?.into();
        let details = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        // Fails if already registered; a missing class fails below.
        unsafe { RegisterClassW(&details) };
        // Above everything, with no place on the taskbar or in Alt+Tab, never
        // active, and invisible to the mouse.
        let style =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = unsafe {
            CreateWindowExW(
                style,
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
        }?;
        Ok(Self {
            hwnd,
            timeline: Timeline::default(),
            picture: None,
            spot: Spot {
                x: 0,
                y: 0,
                slide: 0,
            },
            animated: true,
            drawn: None,
        })
    }

    fn show(&mut self, direction: Navigation, now: Instant) {
        let (spot, dpi) = locate(direction, self.hwnd);
        let Ok(picture) = Picture::new(&badge(direction, dpi)) else {
            return;
        };
        self.spot = spot;
        self.picture = Some(picture);
        self.animated = animations();
        self.drawn = None;
        self.timeline.start(now);
        self.step(now);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            // Back above any topmost window that has appeared since.
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            SetTimer(Some(self.hwnd), TIMER, FRAME_MS, None);
        }
    }

    /// Draws the frame due at `now`, or hides the badge and stops the timer.
    fn step(&mut self, now: Instant) {
        match self.timeline.frame(now, self.animated) {
            Some(frame) if self.drawn == Some(frame) => {}
            Some(frame) => self.draw(frame),
            None => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd), TIMER);
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.picture = None;
            }
        }
    }

    fn draw(&mut self, frame: Frame) {
        let Some(picture) = &self.picture else {
            return;
        };
        let position = POINT {
            x: self.spot.x + (f64::from(self.spot.slide) * frame.slide).round() as i32,
            y: self.spot.y,
        };
        let size = SIZE {
            cx: picture.side,
            cy: picture.side,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: frame.alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        // A frame that cannot be drawn is simply missed.
        let _ = unsafe {
            UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&position),
                Some(&size),
                Some(picture.dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        self.drawn = Some(frame);
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

/// A bitmap selected into a memory DC, ready to be put on the window.
struct Picture {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    side: i32,
}

impl Picture {
    fn new(source: &Bitmap) -> Result<Self> {
        let side = source.side as i32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                // Negative: the top row comes first.
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bitmap) => bitmap,
                Err(error) => {
                    let _ = DeleteDC(dc);
                    return Err(error);
                }
            };
            // SAFETY: a 32 bit bitmap of `side` squared has exactly this many
            // bytes, and `bits` points to them until the bitmap is deleted.
            std::ptr::copy_nonoverlapping(source.pixels.as_ptr(), bits.cast(), source.pixels.len());
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                previous,
                side,
            })
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// Where the badge goes and the DPI there. Side buttons go to the window under
/// the cursor, so the badge is put on that one.
fn locate(direction: Navigation, own: HWND) -> (Spot, u32) {
    let mut cursor = POINT::default();
    let mut monitor_info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut dpi = (96, 96);
    unsafe {
        let _ = GetCursorPos(&mut cursor);
        let under = GetAncestor(WindowFromPoint(cursor), GA_ROOT);
        let window = (!under.is_invalid() && under != own && !is_desktop(under)).then_some(under);
        let monitor = match window {
            Some(window) => MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            None => MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST),
        };
        let _ = GetMonitorInfoW(monitor, &mut monitor_info);
        // Left at 96 if Windows will not say.
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi.0, &mut dpi.1);
        let bounds = window.and_then(frame_bounds);
        let spot = place(direction, bounds, rect(monitor_info.rcWork), dpi.0);
        (spot, dpi.0)
    }
}

/// The desktop covers every monitor, so it is no window to put a badge on.
fn is_desktop(window: HWND) -> bool {
    let mut name = [0; 16];
    let (shell, desktop, length) = unsafe {
        (
            GetShellWindow(),
            GetDesktopWindow(),
            GetClassNameW(window, &mut name),
        )
    };
    let class = String::from_utf16_lossy(&name[..length.max(0) as usize]);
    window == shell || window == desktop || class == "Progman" || class == "WorkerW"
}

/// The part of the window that can be seen, without the invisible resize borders.
fn frame_bounds(window: HWND) -> Option<Rect> {
    let mut bounds = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut bounds).cast(),
            size_of::<RECT>() as u32,
        )
        .or_else(|_| GetWindowRect(window, &mut bounds))
    }
    .ok()?;
    Some(rect(bounds))
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// Whether the user lets Windows animate.
fn animations() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    on.as_bool()
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;

    use super::*;

    #[test]
    fn the_window_can_never_take_focus_or_clicks() {
        let mut window = Window::new().unwrap();
        let hwnd = window.hwnd;
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        for flag in [
            WS_EX_LAYERED,
            WS_EX_TRANSPARENT,
            WS_EX_TOPMOST,
            WS_EX_TOOLWINDOW,
            WS_EX_NOACTIVATE,
        ] {
            assert_eq!(style & flag.0, flag.0, "{flag:?}");
        }
        let visible = || unsafe { IsWindowVisible(hwnd) }.as_bool();
        assert!(!visible(), "shown before any swipe");

        let start = Instant::now();
        window.show(Navigation::Back, start);
        assert!(visible());
        assert_ne!(unsafe { GetForegroundWindow() }, hwnd);
        assert_ne!(unsafe { GetFocus() }, hwnd);
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut bounds) }.unwrap();
        let middle = POINT {
            x: (bounds.left + bounds.right) / 2,
            y: (bounds.top + bounds.bottom) / 2,
        };
        assert_ne!(unsafe { WindowFromPoint(middle) }, hwnd);

        window.step(start + Duration::from_secs(1));
        assert!(!visible(), "still shown after its time");
    }

    #[test]
    fn the_thread_starts_shows_and_ends() {
        let arrow = Arrow::start().unwrap();
        let window = HWND(arrow.window as *mut c_void);
        arrow.show(Navigation::Forward);
        arrow.close();
        assert!(!unsafe { IsWindow(Some(window)) }.as_bool());
        // Neither does anything once it has ended.
        arrow.close();
        arrow.show(Navigation::Back);
    }
}
