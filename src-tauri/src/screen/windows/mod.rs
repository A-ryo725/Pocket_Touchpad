//! The main screen as H.264: captured by DXGI, converted by the GPU and encoded
//! by Media Foundation.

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

use super::pace::{Pace, Tuning};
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
/// How long failures go on before the user is told.
const GIVE_UP: Duration = Duration::from_secs(3);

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
    let mut last_sent = None;
    loop {
        let failure = match film(wanted, pictures, software, &mut last_sent) {
            Ok(()) => return Ok(()),
            Err(failure) => failure,
        };
        if matches!(failure, Failure::Encode(_)) && !software {
            software = true;
            continue;
        }
        // Without a single picture there is little hope, and the user waits.
        if last_sent.is_none_or(|at: Instant| at.elapsed() >= GIVE_UP) {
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
    last_sent: &mut Option<Instant>,
) -> Result<(), Failure> {
    let (gpu, screen) = Gpu::of_main_screen().map_err(Failure::Capture)?;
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
            *last_sent = Some(Instant::now());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::thread;

    use tokio::sync::mpsc;

    use super::*;

    /// A machine without a screen has to say so instead.
    #[test]
    fn the_screen_of_this_machine_is_filmed_or_a_reason_given() {
        assert!(available());
        let (sender, mut receiver) = mpsc::channel(1);
        let wanted = Arc::new(Wanted::default());
        let asked = wanted.clone();
        let filming = thread::spawn(move || source()(&asked, &Pictures(sender)));
        let picture = receiver.blocking_recv();
        wanted
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        drop(receiver);
        let result = filming.join().unwrap();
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
