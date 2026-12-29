//! The microphone, as mono sound at the rate the models hear.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample};

use crate::RATE;

#[derive(Clone, Debug, PartialEq)]
pub struct Microphone {
    pub id: String,
    pub name: String,
}

/// Asks the system, which may take a while; not for the thread that draws.
pub fn microphones() -> Vec<Microphone> {
    let Ok(devices) = cpal::default_host().input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|device| {
            Some(Microphone {
                id: device.id().ok()?.to_string(),
                name: device.description().ok()?.name().to_string(),
            })
        })
        .collect()
}

#[derive(Debug)]
pub enum Problem {
    NoMicrophone,
    NotAllowed,
    Other(String),
}

impl From<cpal::Error> for Problem {
    fn from(error: cpal::Error) -> Self {
        match error.kind() {
            ErrorKind::PermissionDenied => Self::NotAllowed,
            ErrorKind::DeviceNotAvailable => Self::NoMicrophone,
            _ => Self::Other(error.to_string()),
        }
    }
}

/// Records until dropped.
pub(crate) struct Recording {
    _stream: cpal::Stream,
    sound: Receiver<Vec<f32>>,
    lost: Arc<AtomicBool>,
    resample: Resample,
}

impl Recording {
    /// The chosen microphone, or the system's own when it is not plugged in.
    pub fn start(chosen: Option<&str>) -> Result<Self, Problem> {
        let host = cpal::default_host();
        if let Some(device) = chosen
            .and_then(|id| id.parse().ok())
            .and_then(|id| host.device_by_id(&id))
        {
            match Self::open(&device) {
                Ok(recording) => return Ok(recording),
                Err(error) => log::warn!("[speech] chosen microphone failed: {error:?}"),
            }
        }
        Self::open(&host.default_input_device().ok_or(Problem::NoMicrophone)?)
    }

    fn open(device: &cpal::Device) -> Result<Self, Problem> {
        let config = device.default_input_config()?;
        let (send, sound) = std::sync::mpsc::channel();
        let lost = Arc::new(AtomicBool::new(false));
        let stream = match config.sample_format() {
            SampleFormat::F32 => listen::<f32>(device, &config, send, lost.clone()),
            SampleFormat::I16 => listen::<i16>(device, &config, send, lost.clone()),
            SampleFormat::U16 => listen::<u16>(device, &config, send, lost.clone()),
            SampleFormat::I32 => listen::<i32>(device, &config, send, lost.clone()),
            SampleFormat::I8 => listen::<i8>(device, &config, send, lost.clone()),
            other => return Err(Problem::Other(format!("unsupported sound format {other}"))),
        }?;
        stream.play()?;
        let resample = Resample::new(config.sample_rate() as usize, RATE);
        Ok(Self { _stream: stream, sound, lost, resample })
    }

    /// What was recorded since the last time.
    pub fn take(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        for sound in self.sound.try_iter() {
            self.resample.push(&sound, &mut out);
        }
        out
    }

    /// The microphone was unplugged or taken away.
    pub fn lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

fn listen<T>(
    device: &cpal::Device,
    config: &cpal::SupportedStreamConfig,
    send: Sender<Vec<f32>>,
    lost: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels()).max(1);
    device.build_input_stream(
        config.clone().into(),
        move |data: &[T], _: &_| {
            let mono = data
                .chunks(channels)
                .map(|frame| {
                    let sum: f32 = frame.iter().map(|&s| f32::from_sample(s)).sum();
                    sum / frame.len() as f32
                })
                .collect();
            let _ = send.send(mono);
        },
        move |error: cpal::Error| match error.kind() {
            ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied => {
                log::debug!("[speech] microphone: {error}");
            }
            _ => {
                log::warn!("[speech] microphone stopped: {error}");
                lost.store(true, Ordering::Relaxed);
            }
        },
        None,
    )
}

/// Loudness of a moment, 0 to 1, as an ear would judge it.
pub(crate) fn loudness(sound: &[f32]) -> f32 {
    if sound.is_empty() {
        return 0.0;
    }
    let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32;
    let decibels = 10.0 * power.max(1e-10).log10();
    ((decibels + 60.0) / 50.0).clamp(0.0, 1.0)
}

/// Changes the rate without folding high sounds onto speech.
struct Resample {
    up: usize,
    down: usize,
    /// One filter for each place an output sample can fall between inputs.
    filters: Vec<Vec<f32>>,
    waiting: Vec<f32>,
    /// The next output's place, in input samples times `up`, from `waiting`.
    at: usize,
}

impl Resample {
    /// Zero crossings of the filter to each side.
    const REACH: usize = 12;

    fn new(from: usize, to: usize) -> Self {
        let shared = gcd(from.max(1), to);
        let (up, down) = (to / shared, from.max(1) / shared);
        // Above 1 when the rate goes down: the filter then cuts lower.
        let stretch = (down as f64 / up as f64).max(1.0);
        let side = (Self::REACH as f64 * stretch).ceil() as usize;
        let filters = (0..up)
            .map(|phase| {
                let offset = phase as f64 / up as f64;
                let mut taps: Vec<f64> = (0..2 * side)
                    .map(|tap| {
                        let x = (tap as f64 - side as f64 + 1.0 - offset) / stretch;
                        let window = (x / Self::REACH as f64 * std::f64::consts::FRAC_PI_2).cos();
                        sinc(x) * window * window
                    })
                    .collect();
                let sum: f64 = taps.iter().sum();
                taps.iter_mut().for_each(|tap| *tap /= sum);
                taps.into_iter().map(|tap| tap as f32).collect()
            })
            .collect();
        // Silence before the first sample, for the filter to reach into.
        Self { up, down, filters, waiting: vec![0.0; side - 1], at: 0 }
    }

    fn push(&mut self, sound: &[f32], out: &mut Vec<f32>) {
        if self.up == self.down {
            out.extend_from_slice(sound);
            return;
        }
        self.waiting.extend_from_slice(sound);
        loop {
            let (start, phase) = (self.at / self.up, self.at % self.up);
            let filter = &self.filters[phase];
            let Some(window) = self.waiting.get(start..start + filter.len()) else {
                break;
            };
            out.push(window.iter().zip(filter).map(|(a, b)| a * b).sum());
            self.at += self.down;
        }
        let used = (self.at / self.up).min(self.waiting.len());
        self.waiting.drain(..used);
        self.at -= used * self.up;
    }
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        return 1.0;
    }
    let x = x * std::f64::consts::PI;
    x.sin() / x
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: usize, hertz: f32) -> Vec<f32> {
        (0..rate)
            .map(|n| (n as f32 * hertz * std::f32::consts::TAU / rate as f32).sin() * 0.5)
            .collect()
    }

    fn resampled(from: usize, hertz: f32) -> Vec<f32> {
        let mut resample = Resample::new(from, RATE);
        let mut out = Vec::new();
        // In uneven parts, as a microphone gives them.
        for part in tone(from, hertz).chunks(331) {
            resample.push(part, &mut out);
        }
        out
    }

    fn peak(sound: &[f32]) -> f32 {
        sound[200..sound.len() - 200].iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    #[test]
    fn speech_keeps_its_length_and_strength() {
        for from in [48_000, 44_100, 24_000, 8_000] {
            let sound = resampled(from, 440.0);
            assert!((RATE - 60..=RATE + 60).contains(&sound.len()), "{from}: {}", sound.len());
            assert!((peak(&sound) - 0.5).abs() < 0.02, "{from}: {}", peak(&sound));
        }
        assert_eq!(resampled(RATE, 440.0), tone(RATE, 440.0));
    }

    #[test]
    fn sounds_too_high_for_the_model_do_not_fold_onto_speech() {
        assert!(peak(&resampled(48_000, 11_000.0)) < 0.01);
    }

    #[test]
    fn loudness_runs_from_silence_to_shouting() {
        assert_eq!(loudness(&[0.0; 100]), 0.0);
        assert!(loudness(&tone(RATE, 440.0)) > 0.9);
    }
}
