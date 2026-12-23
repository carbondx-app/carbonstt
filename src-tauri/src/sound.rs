//! Short optional tones for people who do not look at the overlay.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub enum Cue {
    Ready,
    Inserted,
    Discarded,
    Problem,
}

const VOLUME: f32 = 0.12;

/// Frequency in Hz and length in milliseconds.
fn notes(cue: Cue) -> &'static [(f32, u32)] {
    match cue {
        Cue::Ready => &[(880.0, 70)],
        Cue::Inserted => &[(660.0, 60), (990.0, 80)],
        Cue::Discarded => &[(440.0, 80)],
        Cue::Problem => &[(330.0, 120), (0.0, 50), (330.0, 160)],
    }
}

fn render(cue: Cue, rate: u32) -> Vec<f32> {
    let mut samples = Vec::new();
    for &(hz, ms) in notes(cue) {
        let length = rate * ms / 1000;
        let fade = (rate / 200).max(1); // 5 ms, against clicks
        samples.extend((0..length).map(|i| {
            let edge = i.min(length - 1 - i).min(fade) as f32 / fade as f32;
            (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin() * VOLUME * edge
        }));
    }
    samples
}

/// Returns at once. A missing speaker is not worth more than a log line.
pub fn play(cue: Cue) {
    thread::spawn(move || {
        if let Err(err) = run(cue) {
            tracing::warn!("Could not play a sound: {err}");
        }
    });
}

fn run(cue: Cue) -> Result<(), String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or("No speaker found")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let config = supported.config();
    let samples = render(cue, config.sample_rate.0);
    let length = Duration::from_secs_f32(samples.len() as f32 / config.sample_rate.0 as f32);
    let stream = match supported.sample_format() {
        SampleFormat::F32 => stream::<f32>(&device, &config, samples),
        SampleFormat::I16 => stream::<i16>(&device, &config, samples),
        SampleFormat::I32 => stream::<i32>(&device, &config, samples),
        SampleFormat::U16 => stream::<u16>(&device, &config, samples),
        other => return Err(format!("Unsupported sample format: {other}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    // The device buffers some audio beyond the last callback.
    thread::sleep(length + Duration::from_millis(200));
    Ok(())
}

fn stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Vec<f32>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels.max(1));
    let mut samples = samples.into_iter();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                for frame in data.chunks_mut(channels) {
                    frame.fill(T::from_sample(samples.next().unwrap_or(0.0)));
                }
            },
            |err| tracing::warn!("Sound output error: {err}"),
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_are_short_and_quiet() {
        for cue in [Cue::Ready, Cue::Inserted, Cue::Discarded, Cue::Problem] {
            let samples = render(cue, 48_000);
            assert!(samples.len() < 48_000 / 2);
            assert!(samples.iter().all(|s| s.abs() <= VOLUME));
            assert_eq!(samples[0], 0.0);
        }
    }
}
