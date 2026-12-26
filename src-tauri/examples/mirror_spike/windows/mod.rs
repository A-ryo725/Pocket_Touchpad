//! The screen as H.264: captured by DXGI, converted by the GPU, encoded by
//! Media Foundation. Trial only: no cursor, no turned screens.

mod capture;
mod encode;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::Message;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use windows::core::Result;
use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_LITE, MF_VERSION};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

use crate::stream::{Picture, Wanted};
use capture::{Gpu, Screen};
use encode::Encoder;

/// 60 pictures a second at most.
const PACE: Duration = Duration::from_millis(15);
/// How long a still screen is encoded on, which sharpens it.
const REFINE: Duration = Duration::from_millis(300);
const RETRY: Duration = Duration::from_millis(500);

pub fn start(wanted: Arc<Wanted>, tell: UnboundedSender<Message>) -> UnboundedReceiver<Picture> {
    let (out, pictures) = unbounded_channel();
    std::thread::spawn(move || {
        begin();
        while !wanted.stop.load(Ordering::Relaxed) && !out.is_closed() {
            // The lock screen and a change of resolution end up here as well.
            if let Err(error) = mirror(&wanted, &out, &tell) {
                println!("取り込みをやり直します: {error}");
                std::thread::sleep(RETRY);
            }
        }
        // SAFETY: pairs with `begin`.
        unsafe { timeEndPeriod(1) };
    });
    pictures
}

fn begin() {
    // SAFETY: plain values. Without the finer timer a wait of 1ms takes up to 16.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_LITE);
        timeBeginPeriod(1);
    }
}

fn mirror(
    wanted: &Wanted,
    out: &UnboundedSender<Picture>,
    tell: &UnboundedSender<Message>,
) -> Result<()> {
    let gpu = Gpu::of_main_screen()?;
    let mut screen = Screen::new(&gpu)?;
    let mut encoder = Encoder::new(&gpu, screen.size)?;
    println!(
        "取り込み {:?} → {:?} {}",
        screen.source, screen.size, encoder.name
    );
    wanted.key.store(true, Ordering::Relaxed);

    let mut changed = Instant::now();
    let mut dirty = false;
    let mut sent = changed - PACE;
    let (mut count, mut spent, mut slowest) = (0u32, Duration::ZERO, Duration::ZERO);
    let mut told = Instant::now();
    while !wanted.stop.load(Ordering::Relaxed) {
        let due = sent + PACE;
        let refining = changed.elapsed() < REFINE;
        let key = wanted.key.load(Ordering::Relaxed);
        let wait = if dirty || refining || key {
            due.saturating_duration_since(Instant::now())
        } else {
            Duration::from_millis(100)
        };
        if screen.next(wait)? {
            changed = Instant::now();
            dirty = true;
        }
        if Instant::now() < due || !screen.ready || !(dirty || refining || key) {
            continue;
        }
        let from = Instant::now();
        let texture = screen.convert()?;
        // Of a picture shown before, the time is now: it is a new one to the tablet.
        let at = if dirty { changed } else { from };
        if key {
            wanted.key.store(false, Ordering::Relaxed);
        }
        dirty = false;
        sent = from;
        for data in encoder.encode(&texture, key)? {
            if out.send(Picture { data, at }).is_err() {
                return Ok(());
            }
        }
        count += 1;
        spent += from.elapsed();
        slowest = slowest.max(from.elapsed());
        if told.elapsed() > Duration::from_secs(1) {
            let average = spent.as_secs_f64() * 1000.0 / f64::from(count);
            let slow = slowest.as_secs_f64() * 1000.0;
            let text = format!("{} 平均{average:.1}ms 最大{slow:.0}ms", encoder.name);
            let _ = tell.send(Message::Text(
                serde_json::json!({ "encoder": text }).to_string().into(),
            ));
            (count, spent, slowest, told) = (0, Duration::ZERO, Duration::ZERO, Instant::now());
        }
    }
    Ok(())
}

/// Encodes a moving pattern, and the screen if there is one, into files.
pub fn self_test() -> Result<()> {
    begin();
    let gpu = Gpu::any()?;
    let size = (1920, 1080);
    let mut pattern = capture::Pattern::new(&gpu, size)?;
    let mut encoder = Encoder::new(&gpu, size)?;
    println!("{}", encoder.name);
    let mut file = Vec::new();
    let mut empty = 0;
    for i in 0..120 {
        let texture = pattern.draw(i)?;
        let from = Instant::now();
        let units = encoder.encode(&texture, i % 60 == 0)?;
        if i % 20 == 0 {
            println!(
                "{i}: {:?} {:?}",
                from.elapsed(),
                units.iter().map(Vec::len).collect::<Vec<_>>()
            );
        }
        empty += usize::from(units.is_empty());
        units.iter().for_each(|unit| file.extend_from_slice(unit));
    }
    std::fs::write("self_test.h264", &file).expect("write");
    println!("{} bytes, {empty} without output", file.len());

    match Gpu::of_main_screen().and_then(|gpu| {
        let mut screen = Screen::new(&gpu)?;
        let mut encoder = Encoder::new(&gpu, screen.size)?;
        let mut file = Vec::new();
        for _ in 0..30 {
            screen.next(Duration::from_millis(16))?;
            if screen.ready {
                let texture = screen.convert()?;
                encoder
                    .encode(&texture, false)?
                    .iter()
                    .for_each(|u| file.extend_from_slice(u));
            }
        }
        Ok((screen.size, file))
    }) {
        Ok((size, file)) => {
            println!("screen {size:?} {} bytes", file.len());
            std::fs::write("self_test_screen.h264", file).expect("write");
        }
        Err(error) => println!("no screen here: {error}"),
    }
    Ok(())
}
