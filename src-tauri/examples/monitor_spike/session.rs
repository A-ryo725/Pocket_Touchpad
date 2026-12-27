//! `session`: a finger sent to PocketPad's own server, as a phone does, with
//! its own backend. When each injection is made, and when the window hears of
//! the finger.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use pocketpad_lib::config::{Mode, Settings};
use pocketpad_lib::input::{
    platform_backend, Contact, InputBackend, InputEngine, InputError, Key, MouseButton, PenSample,
};
use pocketpad_lib::server::{self, Hub};
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

use crate::report::{Failure, Outcome};
use crate::timing;

/// When each call of `touch` began, and what it held.
static CALLS: Mutex<Vec<(Instant, String)>> = Mutex::new(Vec::new());

/// The real backend, noting when `touch` is called.
struct Noted(Box<dyn InputBackend>);

impl InputBackend for Noted {
    fn move_rel(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        self.0.move_rel(dx, dy)
    }
    fn button(&mut self, b: MouseButton, down: bool) -> Result<(), InputError> {
        self.0.button(b, down)
    }
    fn scroll(&mut self, dx: i32, dy: i32) -> Result<(), InputError> {
        self.0.scroll(dx, dy)
    }
    fn key(&mut self, k: Key, down: bool) -> Result<(), InputError> {
        self.0.key(k, down)
    }
    fn zoom(&mut self, delta: i32) -> Result<(), InputError> {
        self.0.zoom(delta)
    }
    fn pen(&mut self, sample: PenSample) -> Result<(), InputError> {
        self.0.pen(sample)
    }
    fn pen_leave(&mut self) {
        self.0.pen_leave()
    }
    fn touch(&mut self, contacts: &[Contact]) -> Result<(), InputError> {
        let at = Instant::now();
        let result = self.0.touch(contacts);
        let held: Vec<_> = contacts.iter().map(|c| format!("{:?}", c.phase)).collect();
        if let Ok(mut calls) = CALLS.lock() {
            calls.push((at, held.join("+")));
        }
        if let Err(error) = &result {
            println!("  REFUSED touch: {error:?}");
        }
        result
    }
    fn touch_cancel(&mut self) {
        self.0.touch_cancel()
    }
}

/// Finger 0 at about (300, 400) of 1024x768: phase 1 down, 2 move, 0 up.
fn frame(phase: u8) -> Message {
    let [a, b] = 19218u16.to_le_bytes();
    let [c, d] = 34177u16.to_le_bytes();
    Message::binary(vec![10, 0, phase, a, b, c, d])
}

fn spin(from: Instant, milliseconds: u64) {
    while from.elapsed() < Duration::from_millis(milliseconds) {
        std::hint::spin_loop();
    }
}

fn since(from: Instant, to: Instant) -> f64 {
    to.saturating_duration_since(from).as_secs_f64() * 1000.0
}

fn summary(label: &str, what: &str, mut values: Vec<f64>) {
    values.sort_by(f64::total_cmp);
    match (values.first(), values.get(values.len() / 2), values.last()) {
        (Some(min), Some(median), Some(max)) => println!(
            "  {label} | {what}: min {min:.1} median {median:.1} max {max:.1} ms (n={})",
            values.len()
        ),
        _ => println!("  {label} | {what}: never"),
    }
}

const REPEATS: u64 = 60;

pub fn session() -> Outcome {
    let failed = |error: &dyn std::fmt::Display| Failure::refused(error.to_string());
    timing::open()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| failed(&e))?;
    runtime.block_on(async {
        let settings = Settings {
            mode: Mode::Monitor,
            ..Settings::default()
        };
        let engine = InputEngine::new(Box::new(Noted(platform_backend())), &settings);
        let hub = Hub::new(engine, settings);
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| failed(&e))?;
        let address = listener.local_addr().map_err(|e| failed(&e))?;
        tokio::spawn(server::serve(listener, hub.clone()));
        let url = format!("ws://{address}/ws?t={}&c=trial", hub.token());
        let (socket, _) = connect_async(url).await.map_err(|e| failed(&e))?;
        let (mut phone, mut heard) = socket.split();
        tokio::spawn(async move { while heard.next().await.is_some() {} });

        // (name, what the phone sends after the Down: (ms after it, phase))
        let cases: [(&str, &[(u64, u8)]); 5] = [
            ("resting finger", &[(200, 0)]),
            ("a Move 3 ms after the Down", &[(3, 2), (200, 0)]),
            ("a Move 5 ms after the Down", &[(5, 2), (200, 0)]),
            ("a Move 9 ms after the Down", &[(9, 2), (200, 0)]),
            ("lifted 4 ms after the Down", &[(4, 0)]),
        ];
        for (name, then) in cases {
            let mut down_after_injection = Vec::new();
            let mut down_after_send = Vec::new();
            let mut up_after_send = Vec::new();
            let mut calls_at: Vec<Vec<f64>> = vec![Vec::new(); 5];
            let mut shapes = std::collections::BTreeMap::new();
            for repeat in 0..REPEATS {
                tokio::time::sleep(Duration::from_millis(60 + repeat % 17)).await;
                CALLS.lock().expect("no panic").clear();
                timing::take();
                let sent = Instant::now();
                phone.send(frame(1)).await.map_err(|e| failed(&e))?;
                let mut lifted = sent;
                for &(after, phase) in then {
                    spin(sent, after);
                    if phase == 0 {
                        lifted = Instant::now();
                    }
                    phone.send(frame(phase)).await.map_err(|e| failed(&e))?;
                }
                tokio::time::sleep(Duration::from_millis(120)).await;
                let events = timing::take();
                let calls = std::mem::take(&mut *CALLS.lock().expect("no panic"));
                let Some(&(injected, _)) = calls.first() else {
                    continue;
                };
                for (slot, (at, _)) in calls_at.iter_mut().zip(calls.iter().skip(1)) {
                    slot.push(since(injected, *at));
                }
                // How many calls, and the last: nothing may follow the Up.
                let last = calls.last().map(|(_, held)| held.clone());
                let early = calls.iter().filter(|(at, _)| since(injected, *at) < 30.0);
                *shapes
                    .entry((early.count(), last.unwrap_or_default()))
                    .or_insert(0) += 1;
                if let Some(at) = timing::after(&events, "DOWN", sent) {
                    down_after_send.push(at);
                    down_after_injection.push(at - since(sent, injected));
                }
                if let Some(at) = timing::after(&events, "UP", lifted) {
                    up_after_send.push(at);
                }
            }
            summary(
                name,
                "WM_POINTERDOWN after the Down was injected",
                down_after_injection,
            );
            summary(name, "WM_POINTERDOWN after the phone sent", down_after_send);
            summary(
                name,
                "WM_POINTERUP after the phone sent the Up",
                up_after_send,
            );
            for (number, values) in calls_at.into_iter().enumerate().take(3) {
                if !values.is_empty() {
                    let what = format!("injection {} after the Down's", number + 2);
                    summary(name, &what, values);
                }
            }
            for ((early, last), times) in shapes {
                println!(
                    "  {name} | {times}x: {early} injections within 30 ms, the last one [{last}]"
                );
            }
        }
        Ok(())
    })
}
