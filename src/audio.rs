//! Audio capture ported from the final Tauri backend: a dedicated recording
//! thread owns the cpal stream, `start()` blocks until the device is actually
//! capturing, and the latest RMS is published for the HUD waveform.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct AudioRecorder {
    samples: Arc<Mutex<Vec<f32>>>,
    recording: Arc<AtomicBool>,
    sample_rate: Arc<Mutex<u32>>,
    /// Handle to the recording thread (joined on stop).
    thread_handle: Option<std::thread::JoinHandle<()>>,
}

// Safety: the cpal::Stream lives entirely on the spawned thread; only Arc
// wrapped state crosses threads.
unsafe impl Send for AudioRecorder {}
unsafe impl Sync for AudioRecorder {}

impl AudioRecorder {
    pub fn new() -> Self {
        Self {
            samples: Arc::new(Mutex::new(Vec::new())),
            recording: Arc::new(AtomicBool::new(false)),
            sample_rate: Arc::new(Mutex::new(0)),
            thread_handle: None,
        }
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::SeqCst)
    }

    /// Spawn the recording thread and BLOCK until the audio stream is
    /// capturing (or fails, or times out after 3s).
    pub fn start(&mut self, device_name: &str, level: Arc<AtomicU32>) -> Result<(), String> {
        if self.is_recording() {
            return Err("Already recording".to_string());
        }

        self.samples.lock().unwrap().clear();
        self.recording.store(true, Ordering::SeqCst);

        let samples = Arc::clone(&self.samples);
        let recording = Arc::clone(&self.recording);
        let sample_rate_out = Arc::clone(&self.sample_rate);
        let device_name = device_name.to_string();

        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

        let handle = std::thread::spawn(move || {
            if let Err(e) = run_recording(
                device_name,
                samples,
                recording.clone(),
                sample_rate_out,
                level,
                ready_tx,
            ) {
                log::error!("recording error: {e}");
                recording.store(false, Ordering::SeqCst);
            }
        });

        match ready_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => {
                self.thread_handle = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                self.recording.store(false, Ordering::SeqCst);
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                self.recording.store(false, Ordering::SeqCst);
                Err("Timed out waiting for audio device to start".to_string())
            }
        }
    }

    pub fn stop(&mut self) -> Result<(Vec<f32>, u32), String> {
        self.recording.store(false, Ordering::SeqCst);

        if let Some(handle) = self.thread_handle.take() {
            let _ = handle.join();
        }

        let sample_rate = *self.sample_rate.lock().unwrap();
        let samples = std::mem::take(&mut *self.samples.lock().unwrap());

        if samples.is_empty() {
            return Err("No audio recorded".to_string());
        }

        Ok((samples, sample_rate))
    }
}

#[derive(Clone)]
struct MonoPusher {
    samples: Arc<Mutex<Vec<f32>>>,
    recording: Arc<AtomicBool>,
    waveform_counter: Arc<Mutex<u32>>,
    waveform_buf: Arc<Mutex<Vec<f32>>>,
    level: Arc<AtomicU32>,
}

impl MonoPusher {
    fn push(&self, mono: Vec<f32>) {
        if !self.recording.load(Ordering::SeqCst) {
            return;
        }
        self.samples.lock().unwrap().extend_from_slice(&mono);

        let mut counter = self.waveform_counter.lock().unwrap();
        let mut buf = self.waveform_buf.lock().unwrap();
        buf.extend_from_slice(&mono);
        *counter += mono.len() as u32;

        if *counter >= 800 {
            let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32)
                .sqrt()
                .min(1.0);
            self.level.store(rms.to_bits(), Ordering::Relaxed);
            buf.clear();
            *counter = 0;
        }
    }
}

fn run_recording(
    device_name: String,
    samples: Arc<Mutex<Vec<f32>>>,
    recording: Arc<AtomicBool>,
    sample_rate_out: Arc<Mutex<u32>>,
    level: Arc<AtomicU32>,
    ready_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
) -> Result<(), String> {
    let signal_err =
        |tx: &std::sync::mpsc::SyncSender<Result<(), String>>, err: String| -> String {
            let _ = tx.send(Err(err.clone()));
            err
        };
    let host = cpal::default_host();

    let device = if device_name == "default" {
        match host.default_input_device() {
            Some(d) => d,
            None => return Err(signal_err(&ready_tx, "No default input device".to_string())),
        }
    } else {
        let iter = host
            .input_devices()
            .map_err(|e| signal_err(&ready_tx, format!("Cannot enumerate devices: {e}")))?;
        match iter
            .into_iter()
            .find(|d| d.name().map(|n| n == device_name).unwrap_or(false))
        {
            Some(d) => d,
            None => {
                return Err(signal_err(
                    &ready_tx,
                    format!("Device '{device_name}' not found"),
                ))
            }
        }
    };

    let config = device
        .default_input_config()
        .map_err(|e| signal_err(&ready_tx, format!("No default input config: {e}")))?;

    let sample_rate = config.sample_rate().0;
    *sample_rate_out.lock().unwrap() = sample_rate;
    let channels = config.channels() as usize;

    let pusher = MonoPusher {
        samples,
        recording: Arc::clone(&recording),
        waveform_counter: Arc::new(Mutex::new(0)),
        waveform_buf: Arc::new(Mutex::new(Vec::new())),
        level,
    };

    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => {
            let pusher = pusher.clone();
            device.build_input_stream(
                &config.into(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let mono: Vec<f32> = data
                        .chunks(channels)
                        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
                        .collect();
                    pusher.push(mono);
                },
                |err| log::error!("audio stream error: {err}"),
                None,
            )
        }
        cpal::SampleFormat::I16 => {
            let pusher = pusher.clone();
            device.build_input_stream(
                &config.into(),
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let mono: Vec<f32> = data
                        .chunks(channels)
                        .map(|frame| {
                            frame.iter().map(|&s| s as f32 / 32768.0).sum::<f32>() / channels as f32
                        })
                        .collect();
                    pusher.push(mono);
                },
                |err| log::error!("audio stream error: {err}"),
                None,
            )
        }
        other => {
            return Err(signal_err(
                &ready_tx,
                format!("Unsupported sample format: {other:?}"),
            ))
        }
    }
    .map_err(|e| signal_err(&ready_tx, format!("Failed to build stream: {e}")))?;

    stream
        .play()
        .map_err(|e| signal_err(&ready_tx, format!("Failed to start stream: {e}")))?;

    let _ = ready_tx.send(Ok(()));

    while recording.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    drop(stream);
    Ok(())
}

pub fn list_input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices()
        .map(|devices| devices.filter_map(|d| d.name().ok()).collect())
        .unwrap_or_default()
}

/// Resample audio from `source_rate` to `target_rate` (linear interpolation).
pub fn resample(samples: &[f32], source_rate: u32, target_rate: u32) -> Vec<f32> {
    if source_rate == target_rate {
        return samples.to_vec();
    }

    let ratio = source_rate as f64 / target_rate as f64;
    let output_len = (samples.len() as f64 / ratio) as usize;
    let mut output = Vec::with_capacity(output_len);

    for i in 0..output_len {
        let src_idx = i as f64 * ratio;
        let idx = src_idx as usize;
        let frac = src_idx - idx as f64;

        let sample = if idx + 1 < samples.len() {
            samples[idx] as f64 * (1.0 - frac) + samples[idx + 1] as f64 * frac
        } else if idx < samples.len() {
            samples[idx] as f64
        } else {
            0.0
        };

        output.push(sample as f32);
    }

    output
}
