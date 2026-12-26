//! Elsewhere than on Windows a recorded H.264 file stands in for the screen:
//! MIRROR_H264 names it, one picture per access unit delimiter.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::ws::Message;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::stream::{Picture, Wanted};

pub fn start(wanted: Arc<Wanted>, _: UnboundedSender<Message>) -> UnboundedReceiver<Picture> {
    let (out, pictures) = unbounded_channel();
    std::thread::spawn(move || {
        let file = std::fs::read(std::env::var("MIRROR_H264").expect("MIRROR_H264")).unwrap();
        let mut starts: Vec<_> = (0..file.len() - 5)
            .filter(|&i| file[i..i + 5] == [0, 0, 0, 1, 9])
            .collect();
        starts.push(file.len());
        for unit in starts.windows(2).cycle() {
            let data = file[unit[0]..unit[1]].to_vec();
            let at = Instant::now();
            if wanted.stop.load(Ordering::Relaxed) || out.send(Picture { data, at }).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(16));
        }
    });
    pictures
}
