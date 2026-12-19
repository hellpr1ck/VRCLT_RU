//! Independent WASAPI shared-mode microphone level meter.
use super::{ComApartment, INPUT_RATE, device, init};
use anyhow::{Result, bail};
use eframe::egui;
use parking_lot::Mutex;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};
use wasapi::Direction;

#[derive(Default, Clone, Copy)]
pub struct Progress {
    pub frames: usize,
    pub level: u32,
    pub peak: u32,
}

pub struct Capture {
    progress: Arc<Mutex<Progress>>,
    stop: Arc<AtomicBool>,
    pub result: mpsc::Receiver<Result<()>>,
}

impl Capture {
    pub fn start(mic: String, ctx: egui::Context) -> Self {
        let (tx, result) = mpsc::channel();
        let progress = Arc::new(Mutex::new(Progress::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (state, done) = (progress.clone(), stop.clone());
        std::thread::spawn(move || {
            let _ = tx.send(read(&mic, &state, &done));
            ctx.request_repaint();
        });
        Self {
            progress,
            stop,
            result,
        }
    }

    pub fn progress(&self) -> Progress {
        *self.progress.lock()
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn read(mic: &str, progress: &Mutex<Progress>, stop: &AtomicBool) -> Result<()> {
    let _com = ComApartment::open()?;
    let client = device(Direction::Capture, mic)?.get_iaudioclient()?;
    capture_client(client, progress, stop)
}

fn capture_client(
    mut client: wasapi::AudioClient,
    progress: &Mutex<Progress>,
    stop: &AtomicBool,
) -> Result<()> {
    init(&mut client, Direction::Capture, INPUT_RATE)?;
    let event = client.set_get_eventhandle()?;
    let reader = client.get_audiocaptureclient()?;
    let mut packet = Vec::new();
    client.start_stream()?;
    let mut last = Instant::now();

    while !stop.load(Ordering::Acquire) {
        if last.elapsed() > Duration::from_secs(4) {
            bail!("Microphone stopped responding");
        }
        if event.wait_for_event(100).is_err() {
            continue;
        }
        while !stop.load(Ordering::Acquire) {
            let available = reader.get_next_packet_size()?.unwrap_or(0) as usize;
            if available == 0 {
                break;
            }
            packet.resize(available * 2, 0);
            let (frames, info) = reader.read_from_device(&mut packet)?;
            let bytes = &mut packet[..frames as usize * 2];
            if bytes.is_empty() {
                break;
            }
            last = Instant::now();
            if info.flags.silent {
                bytes.fill(0);
            }

            let sum: f64 = bytes
                .chunks_exact(2)
                .map(|sample| {
                    let value = f64::from(i16::from_le_bytes([sample[0], sample[1]]));
                    value * value
                })
                .sum();
            let level = (sum / frames.max(1) as f64).sqrt() as u32;

            let mut state = progress.lock();
            state.frames += frames as usize;
            state.level = level;
            state.peak = state.peak.max(level);
        }
    }

    client.stop_stream()?;
    Ok(())
}
