use super::{
    device::Input,
    response::{Meter, Response},
    spectrum::{Frame, Spectrum},
};
use anyhow::{Result, bail, ensure};
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, SupportedStreamConfig,
    traits::{DeviceTrait, StreamTrait},
};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Capture {
    pub feed: Feed,
    worker: Option<JoinHandle<Result<()>>>,
    scan: Option<JoinHandle<Result<Vec<Input>>>>,
    pub inputs: Vec<Input>,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Feed(Arc<Mutex<State>>);

struct State {
    stop: bool,
    name: Option<String>,
    frame: Frame,
    meter: Meter,
    auto: bool,
    gain: f32,
    smoothing: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            stop: false,
            name: None,
            frame: Frame::SILENT,
            gain: 1.8,
            meter: Meter::default(),
            auto: true,
            smoothing: 160,
        }
    }
}

impl Feed {
    #[cfg(test)]
    pub(super) fn set_test_level(&self, level: f32) {
        self.0.lock().unwrap().frame.bars.fill(level);
    }

    pub fn frame(&self) -> Frame {
        self.0.lock().unwrap().frame
    }

    pub fn set_response(&self, gain: f32, smoothing: u32, auto: bool) {
        let mut state = self.0.lock().unwrap();
        state.gain = gain;
        state.auto = auto;
        state.smoothing = smoothing;
    }

    pub fn meter(&self) -> Meter {
        self.0.lock().unwrap().meter
    }

    fn publish(&self, mut frame: Frame, elapsed: Duration) {
        let mut state = self.0.lock().unwrap();
        if !state.stop {
            frame.smooth(state.frame, elapsed, state.smoothing);
            state.frame = frame;
        }
    }
}

impl Capture {
    pub fn scanning(&self) -> bool {
        self.scan.is_some()
    }

    pub fn scan(&mut self) {
        if self.busy() || self.scanning() {
            return;
        }
        self.error = None;
        match thread::Builder::new()
            .name("audio-inputs".into())
            .spawn(Input::scan)
        {
            Ok(scan) => self.scan = Some(scan),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn busy(&self) -> bool {
        self.worker.is_some()
    }

    pub fn stopping(&self) -> bool {
        self.feed.0.lock().unwrap().stop
    }

    pub fn name(&self) -> Option<String> {
        self.feed.0.lock().unwrap().name.clone()
    }

    pub fn start(&mut self, input: Input) {
        if self.busy() || self.scanning() {
            return;
        }
        self.error = None;
        let feed = self.feed.clone();
        match thread::Builder::new()
            .name("audio-eq".into())
            .spawn(move || {
                let result = run(input, &feed);
                feed.0.lock().unwrap().frame = Frame::SILENT;
                result
            }) {
            Ok(worker) => self.worker = Some(worker),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    pub fn stop(&self) {
        if self.busy() {
            let mut state = self.feed.0.lock().unwrap();
            state.stop = true;
            state.frame = Frame::SILENT;
        }
    }

    pub fn poll(&mut self) {
        if self.scan.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.scan.take().unwrap().join() {
                Ok(Ok(inputs)) => self.inputs = inputs,
                Ok(Err(error)) => self.error = Some(format!("{error:#}")),
                Err(_) => self.error = Some("Audio scan failed".into()),
            }
        }
        if self.worker.as_ref().is_some_and(JoinHandle::is_finished) {
            let result = self.worker.take().unwrap().join();
            let mut state = self.feed.0.lock().unwrap();
            if !state.stop {
                self.error = match result {
                    Ok(Err(error)) => Some(format!("{error:#}")),
                    Err(_) => Some("Audio worker failed".into()),
                    Ok(Ok(())) => None,
                };
            }
            state.stop = false;
            state.frame = Frame::SILENT;
            state.name = None;
            state.meter = Meter::default();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Samples {
    pending: Vec<f32>,
    ready: Vec<f32>,
    position: usize,
    updated: bool,
    last_input: Instant,
}

#[derive(Debug, PartialEq, Eq)]
enum Window {
    Ready,
    Pending,
    Silent,
}

impl Samples {
    fn new(len: usize) -> Self {
        Self {
            pending: vec![0.; len],
            ready: vec![0.; len],
            position: 0,
            updated: false,
            last_input: Instant::now(),
        }
    }

    fn push<T: SizedSample>(&mut self, data: &[T], channels: usize)
    where
        f32: FromSample<T>,
    {
        self.last_input = Instant::now();
        // Virtual surround outputs often carry stereo in just the front pair.
        let active = if channels > 2 {
            (0..channels)
                .filter(|&channel| {
                    data.iter()
                        .skip(channel)
                        .step_by(channels)
                        .any(|v| v.to_sample::<f32>().abs() > 0.00001)
                })
                .count()
                .max(1)
        } else {
            channels
        };
        for sample in data.chunks_exact(channels) {
            let mono = sample.iter().map(|&v| v.to_sample::<f32>()).sum::<f32>() / active as f32;
            self.pending[self.position] = if mono.is_finite() {
                mono.clamp(-1., 1.)
            } else {
                0.
            };
            self.position += 1;
            if self.position == self.pending.len() {
                std::mem::swap(&mut self.pending, &mut self.ready);
                self.position = 0;
                self.updated = true;
            }
        }
    }

    fn take(&mut self, buffer: &mut Vec<f32>, now: Instant) -> Window {
        // WASAPI can stop delivering callbacks entirely when playback goes silent.
        if now.saturating_duration_since(self.last_input) >= Duration::from_millis(150) {
            self.position = 0;
            self.updated = false;
            Window::Silent
        } else if self.updated {
            std::mem::swap(&mut self.ready, buffer);
            self.updated = false;
            Window::Ready
        } else {
            Window::Pending
        }
    }
}

fn build<T: SizedSample>(
    device: &Device,
    config: SupportedStreamConfig,
    samples: Arc<Mutex<Samples>>,
    errors: mpsc::SyncSender<cpal::Error>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = config.channels() as usize;
    Ok(device.build_input_stream(
        config.into(),
        move |data: &[T], _| {
            if let Ok(mut buffer) = samples.try_lock() {
                buffer.push(data, channels);
            }
        },
        move |error| {
            use cpal::ErrorKind::*;
            if !matches!(error.kind(), Xrun | RealtimeDenied | DeviceChanged) {
                let _ = errors.try_send(error);
            }
        },
        Some(Duration::from_secs(5)),
    )?)
}

fn run(input: Input, feed: &Feed) -> Result<()> {
    let (device, config) = input.device()?;
    let name = device.to_string();
    ensure!(
        config.channels() > 0 && config.sample_rate() >= 8000,
        "Invalid audio format"
    );
    let mut spectrum = Spectrum::new(config.sample_rate());
    let mut buffer = vec![0.; spectrum.len()];
    let samples = Arc::new(Mutex::new(Samples::new(spectrum.len())));
    let (tx, rx) = mpsc::sync_channel(1);
    if feed.0.lock().unwrap().stop {
        return Ok(());
    }
    let make = match config.sample_format() {
        SampleFormat::I8 => build::<i8>,
        SampleFormat::I16 => build::<i16>,
        SampleFormat::I24 => build::<cpal::I24>,
        SampleFormat::I32 => build::<i32>,
        SampleFormat::I64 => build::<i64>,
        SampleFormat::U8 => build::<u8>,
        SampleFormat::U16 => build::<u16>,
        SampleFormat::U24 => build::<cpal::U24>,
        SampleFormat::U32 => build::<u32>,
        SampleFormat::U64 => build::<u64>,
        SampleFormat::F32 => build::<f32>,
        SampleFormat::F64 => build::<f64>,
        other => bail!("Unsupported audio format {other}"),
    };
    let stream = make(&device, config, samples.clone(), tx)?;
    if feed.0.lock().unwrap().stop {
        return Ok(());
    }
    stream.play()?;
    feed.0.lock().unwrap().name = Some(name);
    let mut last = Instant::now();
    let mut response = Response::default();
    loop {
        match rx.recv_timeout(Duration::from_millis(16)) {
            Ok(error) => return Err(error.into()),
            Err(mpsc::RecvTimeoutError::Disconnected) => bail!("Audio stream ended"),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let (gain, auto) = {
            let state = feed.0.lock().unwrap();
            if state.stop {
                return Ok(());
            }
            (state.gain, state.auto)
        };
        let now = Instant::now();
        let window = samples.lock().unwrap().take(&mut buffer, now);
        let (frame, meter) = match window {
            Window::Ready => {
                let meter = response.measure(&buffer, now - last, gain, auto);
                (spectrum.analyze(&buffer, meter.gain), meter)
            }
            Window::Silent => {
                response.silence(now - last);
                (Frame::SILENT, Meter::default())
            }
            Window::Pending => continue,
        };
        feed.0.lock().unwrap().meter = meter;
        feed.publish(frame, now - last);
        last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_downmixes_partial_blocks_and_keeps_only_the_latest_complete_window() {
        let mut samples = Samples::new(2);
        let mut out = vec![0.; 2];
        samples.push(&[-0.5_f32, 1.0], 2);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Pending);
        samples.push(&[f32::NAN, 1.0], 2);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Ready);
        assert_eq!(out, [0.25, 0.]);
        samples.push(&[0_i16, 0, 16384, -16384, 0], 1);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Ready);
        assert_eq!(out, [0.5, -0.5]);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Pending);
    }

    #[test]
    fn stereo_on_a_surround_bus_retains_stereo_level() {
        let mut samples = Samples::new(2);
        let mut out = vec![0.; 2];
        samples.push(
            &[
                0.2_f32, 0.4, 0., 0., 0., 0., 0., 0., -0.5, -0.5, 0., 0., 0., 0., 0., 0.,
            ],
            8,
        );
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Ready);
        assert_eq!(out, [0.3, -0.5]);
    }

    #[test]
    fn callback_gap_discards_stale_windows_and_does_not_splice_the_next_sound() {
        let mut samples = Samples::new(2);
        let mut out = vec![0.; 2];
        samples.push(&[0.4_f32, 0.6, 0.8], 1);
        let gap = samples.last_input + Duration::from_millis(200);
        assert_eq!(samples.take(&mut out, gap), Window::Silent);
        samples.push(&[-0.25_f32], 1);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Pending);
        samples.push(&[0.25_f32], 1);
        assert_eq!(samples.take(&mut out, samples.last_input), Window::Ready);
        assert_eq!(out, [-0.25, 0.25]);
    }

    #[test]
    fn prepared_layers_share_live_tone_and_stop_clears_late_frames() -> Result<()> {
        use crate::audio::{Audio, layer::ID};
        use pixel_core::{PanelProgram::Rhythm, Registry};
        use serde_json::json;
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let mut audio = Audio::new(&mut registry)?;
        assert!(registry.is_live(ID) && !audio.capture.busy());
        let native = registry.prepare(ID, &json!({"native": true, "style": 4}), (64, 16))?;
        assert!(native.requires_live_input());
        let off = Some(Rhythm {
            style: 4,
            levels: [0; 11],
        });
        assert_eq!(native.panel_program(), off);
        assert!(
            registry
                .prepare(ID, &json!({"style": 5}), (64, 16))
                .is_err()
        );
        let mut fft = Spectrum::new(48000);
        let wave = (0..fft.len())
            .map(|i| (std::f32::consts::TAU * 440. * i as f32 / 48000.).sin() * 0.2)
            .collect::<Vec<_>>();
        let tone = fft.analyze(&wave, 1.);
        let feed = &audio.capture.feed;
        feed.set_response(1., 0, false);
        feed.publish(tone, Duration::ZERO);
        assert_eq!(
            native.panel_program(),
            Some(Rhythm {
                style: 4,
                levels: tone.levels()
            })
        );
        let lit = |source: &dyn pixel_core::Source| {
            let mut pixels = vec![[0; 4]; 1024];
            source.paint(0, &mut pixels);
            pixels.iter().any(|pixel| pixel[3] != 0)
        };
        assert!(lit(native.as_ref()));
        for size in [(64, 16), (32, 32)] {
            for mode in ["spectrum", "mirror", "wave", "peak"] {
                let source = registry.prepare(ID, &json!({"mode": mode}), size)?;
                assert!(source.requires_live_input() && source.panel_program().is_none());
                assert!(lit(source.as_ref()), "{mode} {size:?}");
                feed.publish(Frame::SILENT, Duration::ZERO);
                assert!(!lit(source.as_ref()), "{mode} {size:?}");
                feed.publish(tone, Duration::ZERO);
            }
        }
        audio.capture.worker = Some(thread::spawn(|| Ok(())));
        audio.capture.stop();
        feed.publish(tone, Duration::ZERO);
        assert_eq!(native.panel_program(), off);
        assert!(!lit(native.as_ref()));
        Ok(())
    }
}
