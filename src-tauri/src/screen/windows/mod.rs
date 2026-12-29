//! A screen as H.264: captured by DXGI, converted by the GPU and encoded by
//! Media Foundation.

mod capture;
mod convert;
mod encode;
mod gpu;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::core::{w, Error};
use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_LITE, MF_VERSION};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

use super::pace::{Pace, Trouble, Tuning};
use super::{Picture, Pictures, Source, Wanted};
use capture::Capture;
use convert::Converter;
use encode::Encoder;
use gpu::Gpu;

/// A screen can be captured once at a time, and the last capture may still be
/// ending when the next begins.
static TURN: Mutex<()> = Mutex::new(());

/// Pause before trying again after a failure.
const RETRY: Duration = Duration::from_millis(500);

pub fn source() -> Source {
    Arc::new(|wanted, pictures| {
        if !available() {
            return Err("このWindowsには映像の機能（メディア機能パック）が入っていません".into());
        }
        let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        begin();
        let result = keep_going(wanted, pictures);
        // SAFETY: pairs with `begin`.
        unsafe { timeEndPeriod(1) };
        result
    })
}

/// Some editions of Windows come without Media Foundation. The linker is told
/// to load these late (see build.rs), so the app itself starts there too.
fn available() -> bool {
    [w!("mfplat.dll"), w!("d3dcompiler_47.dll")]
        .into_iter()
        // SAFETY: a system library. It stays loaded.
        .all(|name| unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok())
}

fn begin() {
    // SAFETY: plain values. Without the finer timer a wait of 1ms takes up to 16.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        timeBeginPeriod(1);
    }
}

enum Failure {
    /// The lock screen, a question for the administrator's password and a
    /// change of resolution all end a capture.
    Capture(Error),
    Encode(Error),
}

fn keep_going(wanted: &Wanted, pictures: &Pictures) -> Result<(), String> {
    let mut software = false;
    let mut trouble = Trouble::default();
    loop {
        let failure = match film(wanted, pictures, software, &mut trouble) {
            Ok(()) => return Ok(()),
            Err(failure) => failure,
        };
        if matches!(failure, Failure::Encode(_)) && !software {
            software = true;
            continue;
        }
        if trouble.failed(Instant::now()) {
            let (what, error) = match failure {
                Failure::Capture(error) => ("画面を取り込めませんでした", error),
                Failure::Encode(error) => ("映像を圧縮できませんでした", error),
            };
            return Err(format!("{what}（0x{:08X}）", error.code().0));
        }
        let until = Instant::now() + RETRY;
        while !wanted.stopped() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Until stopped, or something fails.
fn film(
    wanted: &Wanted,
    pictures: &Pictures,
    software: bool,
    trouble: &mut Trouble,
) -> Result<(), Failure> {
    let (gpu, screen) = Gpu::of_screen(wanted.screen()).map_err(Failure::Capture)?;
    let mut capture = Capture::new(&gpu, &screen).map_err(Failure::Capture)?;
    let mut ready: Option<(Converter, Encoder)> = None;
    let mut pace = Pace::new(Tuning::default());
    let mut key = true;
    while !wanted.stopped() {
        key |= wanted.take_key();
        let wait = pace.wait(Instant::now(), key);
        if capture.next(wait).map_err(Failure::Capture)? {
            pace.changed(Instant::now());
        }
        let now = Instant::now();
        let Some(surface) = &capture.surface else {
            continue;
        };
        if !pace.due(now, key, pictures.ready()) {
            continue;
        }
        if ready.is_none() {
            let converter =
                Converter::new(&gpu, surface, capture.turn).map_err(Failure::Capture)?;
            let bits = wanted.bits_per_second();
            let encoder =
                Encoder::new(&gpu, converter.size, bits, software).map_err(Failure::Encode)?;
            ready = Some((converter, encoder));
        }
        let (converter, encoder) = ready.as_mut().unwrap();
        if let Some(cursor) = capture.cursor.take() {
            converter.set_cursor(&cursor).map_err(Failure::Capture)?;
        }
        let texture = converter.convert(capture.cursor_at);
        encoder.set_bits(wanted.bits_per_second());
        let at = pace.sent(now);
        for data in encoder
            .encode(&texture, std::mem::take(&mut key))
            .map_err(Failure::Encode)?
        {
            if !pictures.send(Picture { data, at }) {
                return Ok(());
            }
            trouble.picture();
        }
    }
    Ok(())
}

/// The first picture made of what is `wanted`, and how the filming ended.
#[cfg(test)]
fn first_picture(wanted: Wanted) -> (Option<Picture>, Result<(), String>) {
    let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
    let wanted = Arc::new(wanted);
    let asked = wanted.clone();
    let filming = std::thread::spawn(move || source()(&asked, &Pictures(sender)));
    let picture = receiver.blocking_recv();
    wanted
        .stop
        .store(true, std::sync::atomic::Ordering::Relaxed);
    drop(receiver);
    (picture, filming.join().unwrap())
}

/// For the test on CI that has a second screen: films the one called `name` as
/// for a tablet, and gives the size of what is captured of it.
#[cfg(test)]
pub(crate) fn filmed(name: &str) -> (u32, u32) {
    let (picture, result) = first_picture(Wanted {
        screen: Some(name.into()),
        ..Wanted::default()
    });
    let bytes = picture.map(|picture| picture.data.len());
    println!("filmed {name}: {bytes:?} bytes, {result:?}");
    assert!(bytes.is_some_and(|bytes| bytes > 0), "{result:?}");

    // The filming goes by the name: a screen that is not there is not filmed,
    // although the main one could be.
    assert!(first_picture(Wanted::default()).0.is_some());
    let (picture, result) = first_picture(Wanted {
        screen: Some(r"\\.\DISPLAY99".into()),
        ..Wanted::default()
    });
    println!("filmed a screen that is not there: {result:?}");
    assert!(picture.is_none(), "another screen was filmed");
    assert!(result
        .unwrap_err()
        .starts_with("画面を取り込めませんでした"));

    begin();
    let (gpu, screen) = Gpu::of_screen(Some(name)).unwrap();
    let mut capture = Capture::new(&gpu, &screen).unwrap();
    for _ in 0..50 {
        capture.next(Duration::from_millis(100)).unwrap();
        if let Some(surface) = &capture.surface {
            let mut desc = Default::default();
            // SAFETY: the pointer outlives the call.
            unsafe { surface.GetDesc(&mut desc) };
            // SAFETY: pairs with `begin`.
            unsafe { timeEndPeriod(1) };
            return (desc.Width, desc.Height);
        }
    }
    panic!("nothing was captured of {name}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine without a screen has to say so instead.
    #[test]
    fn the_screen_of_this_machine_is_filmed_or_a_reason_given() {
        assert!(available());
        let (picture, result) = first_picture(Wanted::default());
        println!(
            "{:?} bytes, {result:?}",
            picture.as_ref().map(|p| p.data.len())
        );
        match picture {
            Some(_) => assert_eq!(result, Ok(())),
            None => assert!(result
                .unwrap_err()
                .starts_with("画面を取り込めませんでした")),
        }
    }
}
