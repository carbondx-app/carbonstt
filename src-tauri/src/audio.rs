//! Microphone enumeration, level test, and capture resampled to mono PCM16LE.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use rubato::{FftFixedIn, Resampler};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::mpsc as std_mpsc;
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{error::TrySendError, Sender};

const TEST_DURATION: Duration = Duration::from_secs(5);
const LEVEL_INTERVAL: Duration = Duration::from_millis(50);
/// Input frames handed to the resampler per step.
const RESAMPLE_BLOCK: usize = 1024;
/// Audio held while the consumer is busy (e.g. still connecting) before the oldest is dropped.
const MAX_BACKLOG_MS: u32 = 60_000;

#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub name: String,
    pub hostapi: String,
    pub label: String,
    pub is_default: bool,
}

fn host_rank(hostapi: &str) -> u8 {
    if hostapi.eq_ignore_ascii_case("WASAPI") {
        0
    } else {
        1
    }
}

fn sort_devices(devices: &mut [DeviceInfo]) {
    devices.sort_by_cached_key(|d| (host_rank(&d.hostapi), !d.is_default, d.name.to_lowercase()));
}

pub fn list_input_devices() -> Result<Vec<DeviceInfo>, String> {
    let default_host = cpal::default_host().id();
    let mut devices = Vec::new();
    for host_id in cpal::available_hosts() {
        let host = match cpal::host_from_id(host_id) {
            Ok(host) => host,
            Err(err) => {
                tracing::warn!("Audio host {} unavailable: {}", host_id.name(), err);
                continue;
            }
        };
        let default_name = (host_id == default_host)
            .then(|| host.default_input_device().and_then(|d| d.name().ok()))
            .flatten();
        let inputs = match host.input_devices() {
            Ok(inputs) => inputs,
            Err(err) => {
                tracing::warn!("Could not list {} inputs: {}", host_id.name(), err);
                continue;
            }
        };
        for device in inputs {
            let Ok(name) = device.name() else {
                continue;
            };
            devices.push(DeviceInfo {
                label: format!("{name} ({})", host_id.name()),
                is_default: default_name.as_deref() == Some(name.as_str()),
                hostapi: host_id.name().to_string(),
                name,
            });
        }
    }
    sort_devices(&mut devices);
    Ok(devices)
}

/// An empty name means the system default. A named device that is gone is an error,
/// so dictation never silently switches to another microphone.
fn resolve_device(name: &str, hostapi: &str) -> Result<cpal::Device, String> {
    if name.is_empty() {
        return cpal::default_host()
            .default_input_device()
            .ok_or_else(|| "No default microphone found".to_string());
    }
    let mut hosts = cpal::available_hosts();
    hosts.sort_by_key(|h| (h.name() != hostapi, host_rank(h.name())));
    for host_id in hosts {
        let Ok(host) = cpal::host_from_id(host_id) else {
            continue;
        };
        let Ok(mut inputs) = host.input_devices() else {
            continue;
        };
        if let Some(device) = inputs.find(|d| d.name().is_ok_and(|n| n == name)) {
            return Ok(device);
        }
    }
    Err(format!("Microphone not found: {name}"))
}

enum Msg {
    /// Interleaved samples at the device's native rate and channel count.
    Data(Vec<f32>),
    Failed(String),
    Stop,
}

struct NativeFormat {
    sample_rate: u32,
    channels: u16,
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    tx: std_mpsc::Sender<Msg>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let err_tx = tx.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            let samples = data.iter().map(|&s| f32::from_sample(s)).collect();
            let _ = tx.send(Msg::Data(samples));
        },
        move |err| {
            let _ = err_tx.send(Msg::Failed(err.to_string()));
        },
        None,
    )
}

/// Open and start the input stream. The stream is not `Send`: keep it on the calling thread.
fn open_stream(
    name: &str,
    hostapi: &str,
    tx: std_mpsc::Sender<Msg>,
) -> Result<(cpal::Stream, NativeFormat), String> {
    let device = resolve_device(name, hostapi)?;
    let supported = device
        .default_input_config()
        .map_err(|e| format!("Cannot read microphone format: {e}"))?;
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build_stream::<f32>(&device, &config, tx),
        SampleFormat::F64 => build_stream::<f64>(&device, &config, tx),
        SampleFormat::I8 => build_stream::<i8>(&device, &config, tx),
        SampleFormat::I16 => build_stream::<i16>(&device, &config, tx),
        SampleFormat::I32 => build_stream::<i32>(&device, &config, tx),
        SampleFormat::U8 => build_stream::<u8>(&device, &config, tx),
        SampleFormat::U16 => build_stream::<u16>(&device, &config, tx),
        SampleFormat::U32 => build_stream::<u32>(&device, &config, tx),
        other => return Err(format!("Unsupported sample format: {other}")),
    }
    .map_err(|e| format!("Cannot open microphone: {e}"))?;
    stream
        .play()
        .map_err(|e| format!("Cannot start microphone: {e}"))?;
    let format = NativeFormat {
        sample_rate: config.sample_rate.0,
        channels: config.channels,
    };
    Ok((stream, format))
}

/// Peak amplitude as `0..=100` of full scale.
fn peak_level(samples: &[f32]) -> u8 {
    let peak = samples.iter().fold(0.0f32, |max, s| max.max(s.abs()));
    (peak.min(1.0) * 100.0).round() as u8
}

/// Average the channels and encode as a 16-bit mono WAV file.
fn mono_wav(interleaved: &[f32], format: &NativeFormat) -> Vec<u8> {
    let channels = usize::from(format.channels.max(1));
    let data_len = (interleaved.len() / channels * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes()); // PCM
    wav.extend(1u16.to_le_bytes()); // mono
    wav.extend(format.sample_rate.to_le_bytes());
    wav.extend((format.sample_rate * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for frame in interleaved.chunks_exact(channels) {
        let mean = frame.iter().sum::<f32>() / channels as f32;
        wav.extend(((mean.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    wav
}

pub struct MicTest {
    pub peak: u8,
    pub wav: Vec<u8>,
}

/// Record for 5s and return the peak and the sound. `on_level` receives the running level
/// every ~50ms.
/// Blocks the calling thread.
pub fn test_microphone(
    device_name: &str,
    hostapi: &str,
    mut on_level: impl FnMut(u8),
) -> Result<MicTest, String> {
    let (tx, rx) = std_mpsc::channel();
    let (_stream, format) = open_stream(device_name, hostapi, tx)?;
    let deadline = Instant::now() + TEST_DURATION;
    let mut next_level = Instant::now() + LEVEL_INTERVAL;
    let (mut peak, mut window) = (0u8, 0u8);
    let mut recorded = Vec::new();

    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left.min(LEVEL_INTERVAL)) {
            Ok(Msg::Data(samples)) => {
                window = window.max(peak_level(&samples));
                recorded.extend(samples);
            }
            Ok(Msg::Failed(err)) => return Err(format!("Microphone error: {err}")),
            Ok(Msg::Stop) | Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
        }
        if Instant::now() >= next_level {
            peak = peak.max(window);
            on_level(window);
            window = 0;
            next_level += LEVEL_INTERVAL;
        }
    }
    if recorded.is_empty() {
        return Err("No audio received from the microphone".into());
    }
    Ok(MicTest {
        peak: peak.max(window),
        wav: mono_wav(&recorded, &format),
    })
}

/// Interleaved native-rate `f32` in, fixed-size mono PCM16LE chunks out.
struct Pipeline {
    channels: usize,
    in_rate: u64,
    out_rate: u64,
    resampler: Option<FftFixedIn<f32>>,
    /// Samples of an incomplete interleaved frame.
    partial_frame: Vec<f32>,
    /// Mono input waiting for a full resampler block.
    pending: Vec<f32>,
    /// Output frames still to discard: the resampler's start-up delay.
    skip: usize,
    frames_in: u64,
    frames_out: u64,
    chunk_bytes: usize,
    bytes: Vec<u8>,
}

impl Pipeline {
    fn new(in_rate: u32, channels: u16, out_rate: u32, chunk_ms: u32) -> Result<Self, String> {
        let chunk_bytes = (u64::from(out_rate) * u64::from(chunk_ms) / 1000) as usize * 2;
        if in_rate == 0 || channels == 0 || chunk_bytes == 0 {
            return Err("Invalid audio format".into());
        }
        let resampler = (in_rate != out_rate)
            .then(|| {
                FftFixedIn::<f32>::new(in_rate as usize, out_rate as usize, RESAMPLE_BLOCK, 2, 1)
            })
            .transpose()
            .map_err(|e| format!("Cannot create resampler: {e}"))?;
        Ok(Self {
            channels: usize::from(channels),
            in_rate: u64::from(in_rate),
            out_rate: u64::from(out_rate),
            skip: resampler.as_ref().map_or(0, |r| r.output_delay()),
            resampler,
            partial_frame: Vec::new(),
            pending: Vec::new(),
            frames_in: 0,
            frames_out: 0,
            chunk_bytes,
            bytes: Vec::new(),
        })
    }

    fn push(&mut self, interleaved: &[f32]) -> Result<Vec<Vec<u8>>, String> {
        self.partial_frame.extend_from_slice(interleaved);
        let whole = self.partial_frame.len() / self.channels * self.channels;
        for frame in self.partial_frame[..whole].chunks_exact(self.channels) {
            self.pending
                .push(frame.iter().sum::<f32>() / self.channels as f32);
            self.frames_in += 1;
        }
        self.partial_frame.drain(..whole);
        self.resample()?;
        Ok(self.take_chunks())
    }

    /// Flush the resampler tail. The last chunk may be shorter than `chunk_ms`.
    fn finish(mut self) -> Result<Vec<Vec<u8>>, String> {
        let expected = (self.frames_in * self.out_rate).div_ceil(self.in_rate);
        while self.frames_out < expected {
            // Silence pushes the delayed samples out; `emit` cuts anything past `expected`.
            self.pending.resize(RESAMPLE_BLOCK, 0.0);
            self.resample()?;
        }
        let excess = (self.frames_out - expected) as usize * 2;
        self.bytes.truncate(self.bytes.len().saturating_sub(excess));
        let mut chunks = self.take_chunks();
        if !self.bytes.is_empty() {
            chunks.push(std::mem::take(&mut self.bytes));
        }
        Ok(chunks)
    }

    fn resample(&mut self) -> Result<(), String> {
        let Some(resampler) = self.resampler.as_mut() else {
            let samples = std::mem::take(&mut self.pending);
            self.emit(&samples);
            return Ok(());
        };
        let mut output = Vec::new();
        let mut used = 0;
        while self.pending.len() - used >= resampler.input_frames_next() {
            let end = used + resampler.input_frames_next();
            let mut block = resampler
                .process(&[&self.pending[used..end]], None)
                .map_err(|e| format!("Resampling failed: {e}"))?;
            output.append(&mut block[0]);
            used = end;
        }
        self.pending.drain(..used);
        let skipped = self.skip.min(output.len());
        self.skip -= skipped;
        self.emit(&output[skipped..]);
        Ok(())
    }

    fn emit(&mut self, samples: &[f32]) {
        for &s in samples {
            let value = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            self.bytes.extend_from_slice(&value.to_le_bytes());
        }
        self.frames_out += samples.len() as u64;
    }

    /// Full chunks only; the remainder stays buffered.
    fn take_chunks(&mut self) -> Vec<Vec<u8>> {
        let whole = self.bytes.len() / self.chunk_bytes * self.chunk_bytes;
        let chunks = self.bytes[..whole]
            .chunks_exact(self.chunk_bytes)
            .map(<[u8]>::to_vec)
            .collect();
        self.bytes.drain(..whole);
        chunks
    }
}

/// A running capture. The receiver channel closes once all audio has been delivered.
pub struct AudioCapture {
    control: std_mpsc::Sender<Msg>,
}

impl AudioCapture {
    /// Returns once the microphone is open, or with the reason it could not be opened.
    /// Blocks briefly, so call it off the async runtime's core threads.
    pub fn start(
        device_name: &str,
        hostapi: &str,
        target_sample_rate: u32,
        chunk_ms: u32,
        tx: Sender<Vec<u8>>,
    ) -> Result<Self, String> {
        let (control, rx) = std_mpsc::channel();
        let (ready_tx, ready_rx) = std_mpsc::channel();
        let (name, hostapi) = (device_name.to_string(), hostapi.to_string());
        let stream_tx = control.clone();

        thread::Builder::new()
            .name("carbonstt-audio".into())
            .spawn(move || {
                let opened = open_stream(&name, &hostapi, stream_tx).and_then(|(stream, format)| {
                    let pipeline = Pipeline::new(
                        format.sample_rate,
                        format.channels,
                        target_sample_rate,
                        chunk_ms,
                    )?;
                    Ok((stream, pipeline))
                });
                match opened {
                    Ok((stream, pipeline)) => {
                        let _ = ready_tx.send(Ok(()));
                        let max_backlog = (MAX_BACKLOG_MS / chunk_ms.max(1)) as usize;
                        run_capture(stream, pipeline, rx, tx, max_backlog);
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                    }
                }
            })
            .map_err(|e| format!("Cannot start audio thread: {e}"))?;

        ready_rx
            .recv()
            .map_err(|_| "Audio thread stopped unexpectedly".to_string())??;
        Ok(Self { control })
    }

    /// Close the microphone without blocking. Drain the receiver until it returns `None`
    /// to get the remaining audio.
    pub fn stop(&self) {
        let _ = self.control.send(Msg::Stop);
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `stream` is dropped as soon as capture ends, before the remaining audio is delivered.
fn run_capture<S>(
    stream: S,
    mut pipeline: Pipeline,
    rx: std_mpsc::Receiver<Msg>,
    tx: Sender<Vec<u8>>,
    max_backlog: usize,
) {
    let mut backlog = VecDeque::new();
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Msg::Data(samples)) => match pipeline.push(&samples) {
                Ok(chunks) => backlog.extend(chunks),
                Err(err) => {
                    tracing::error!("{err}");
                    break;
                }
            },
            Ok(Msg::Failed(err)) => {
                tracing::error!("Microphone stream failed: {err}");
                break;
            }
            Ok(Msg::Stop) | Err(std_mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
        }
        // Never block here, or a slow consumer would keep the microphone open after `stop`.
        while let Some(chunk) = backlog.pop_front() {
            match tx.try_send(chunk) {
                Ok(()) => {}
                Err(TrySendError::Full(chunk)) => {
                    backlog.push_front(chunk);
                    break;
                }
                Err(TrySendError::Closed(_)) => return,
            }
        }
        while backlog.len() > max_backlog {
            backlog.pop_front();
        }
    }
    drop(stream);
    match pipeline.finish() {
        Ok(chunks) => backlog.extend(chunks),
        Err(err) => tracing::error!("{err}"),
    }
    for chunk in backlog {
        if tx.blocking_send(chunk).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(chunks: &[Vec<u8>]) -> Vec<i16> {
        chunks
            .concat()
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect()
    }

    /// Feed in odd-sized pieces, as a sound card might.
    fn run(mut p: Pipeline, input: &[f32]) -> Vec<Vec<u8>> {
        let mut chunks = Vec::new();
        for piece in input.chunks(441) {
            chunks.extend(p.push(piece).unwrap());
        }
        chunks.extend(p.finish().unwrap());
        chunks
    }

    #[test]
    fn resampling_keeps_duration_chunk_size_and_level() {
        for (in_rate, out_rate) in [(48_000, 16_000), (44_100, 24_000), (16_000, 24_000)] {
            let tone: Vec<f32> = (0..in_rate)
                .map(|i| 0.5 * (i as f32 * 440.0 * std::f32::consts::TAU / in_rate as f32).sin())
                .collect();
            let chunks = run(Pipeline::new(in_rate, 1, out_rate, 50).unwrap(), &tone);
            let chunk_bytes = out_rate as usize / 20 * 2;
            assert!(chunks.iter().all(|c| c.len() == chunk_bytes), "{in_rate}");
            let out = samples(&chunks);
            assert_eq!(out.len(), out_rate as usize, "{in_rate}");
            // Start-up delay is trimmed and the tail flushed: both ends carry signal.
            for part in [&out[..200], &out[out.len() - 200..]] {
                let peak = part.iter().map(|s| s.unsigned_abs()).max().unwrap();
                assert!(peak > 14_000 && peak < 18_000, "{in_rate}: {peak}");
            }
        }
    }

    #[test]
    fn stereo_is_averaged_even_when_split_mid_frame() {
        let mut p = Pipeline::new(16_000, 2, 16_000, 1).unwrap();
        let mut chunks = p.push(&[1.0, 0.0, 1.0]).unwrap();
        chunks.extend(p.push(&[0.0].repeat(1)).unwrap());
        chunks.extend(p.finish().unwrap());
        assert_eq!(samples(&chunks), vec![16_384, 16_384]);
    }

    #[test]
    fn short_tail_is_emitted_and_loud_input_clamped() {
        let chunks = run(Pipeline::new(16_000, 1, 16_000, 50).unwrap(), &[2.0; 900]);
        let lens: Vec<usize> = chunks.iter().map(Vec::len).collect();
        assert_eq!(lens, vec![1600, 200]);
        assert!(samples(&chunks).iter().all(|&s| s == i16::MAX));
    }

    #[test]
    fn capture_releases_mic_on_stop_even_if_nobody_reads() {
        struct Mic(std_mpsc::Sender<()>);
        impl Drop for Mic {
            fn drop(&mut self) {
                let _ = self.0.send(());
            }
        }
        let (closed_tx, closed_rx) = std_mpsc::channel();
        let (control, rx) = std_mpsc::channel();
        let (tx, mut out) = tokio::sync::mpsc::channel(1);
        let pipeline = Pipeline::new(16_000, 1, 16_000, 50).unwrap();
        let worker = thread::spawn(move || run_capture(Mic(closed_tx), pipeline, rx, tx, 100));
        control.send(Msg::Data(vec![0.0; 4000])).unwrap();
        control.send(Msg::Stop).unwrap();
        closed_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let mut bytes = 0;
        while let Some(chunk) = out.blocking_recv() {
            bytes += chunk.len();
        }
        assert_eq!(bytes, 8000);
        worker.join().unwrap();
    }

    #[test]
    fn test_recording_is_a_mono_wav() {
        let format = NativeFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        // The last frame is incomplete and is dropped.
        let wav = mono_wav(&[1.0, 0.0, -1.0, -1.0, 0.5], &format);
        assert_eq!(wav.len(), 48);
        assert_eq!((&wav[..4], &wav[8..12]), (&b"RIFF"[..], &b"WAVE"[..]));
        assert_eq!(wav[4..8], 40u32.to_le_bytes());
        assert_eq!(wav[24..28], 48_000u32.to_le_bytes());
        assert_eq!(wav[40..44], 4u32.to_le_bytes());
        assert_eq!(wav[44..46], 16383i16.to_le_bytes());
        assert_eq!(wav[46..48], (-32767i16).to_le_bytes());
    }

    #[test]
    fn peak_is_percent_of_full_scale() {
        assert_eq!(peak_level(&[]), 0);
        assert_eq!(peak_level(&[0.1, -0.5]), 50);
        assert_eq!(peak_level(&[-3.0]), 100);
    }

    #[test]
    fn wasapi_sorts_first_then_default() {
        let d = |name: &str, hostapi: &str, is_default| DeviceInfo {
            name: name.into(),
            hostapi: hostapi.into(),
            label: String::new(),
            is_default,
        };
        let mut list = vec![
            d("a", "ASIO", false),
            d("b", "WASAPI", false),
            d("c", "WASAPI", true),
        ];
        sort_devices(&mut list);
        let names: Vec<&str> = list.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["c", "b", "a"]);
    }

    /// Opens the real default microphone; audio is discarded.
    /// Run with `cargo test --lib hardware -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs a microphone"]
    fn hardware_capture_smoke() {
        for d in list_input_devices().unwrap() {
            println!("{} default={}", d.label, d.is_default);
        }
        println!("peak {}", test_microphone("", "", |_| {}).unwrap().peak);
        let (tx, mut rx) = tokio::sync::mpsc::channel(256);
        let capture = AudioCapture::start("", "", 16_000, 50, tx).unwrap();
        thread::sleep(Duration::from_secs(1));
        capture.stop();
        let mut chunks = 0;
        while rx.blocking_recv().is_some() {
            chunks += 1;
        }
        assert!((15..=25).contains(&chunks), "{chunks} chunks");
    }
}
