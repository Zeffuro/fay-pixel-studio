use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use std::{f32::consts::TAU, ops::Range, sync::Arc, time::Duration};

const BANDS: usize = 16;
const NATIVE_BANDS: usize = 11;

#[derive(Clone, Copy)]
pub struct Frame {
    pub bars: [f32; BANDS],
    pub native: [f32; NATIVE_BANDS],
    pub wave: [f32; 64],
    pub peak: f32,
}

impl Frame {
    pub const SILENT: Self = Self {
        bars: [0.; BANDS],
        native: [0.; NATIVE_BANDS],
        wave: [0.; 64],
        peak: 0.,
    };

    pub fn levels(&self) -> [u8; NATIVE_BANDS] {
        self.native.map(|v| (v.clamp(0., 1.) * 15.).round() as u8)
    }

    pub fn smooth(&mut self, previous: Self, elapsed: Duration, decay_ms: u32) {
        if decay_ms > 0 {
            let decay = (-elapsed.as_secs_f32() * 1000. / decay_ms as f32).exp();
            let bars = self.bars.iter_mut().chain(&mut self.native);
            for (bar, old) in bars.zip(previous.bars.into_iter().chain(previous.native)) {
                *bar = bar.max(old * decay);
            }
            self.peak = self.peak.max(previous.peak * decay);
        }
    }
}

pub struct Spectrum {
    plan: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    bins: Vec<Complex32>,
    scratch: Vec<Complex32>,
    bands: [Range<usize>; BANDS],
    native: [Range<usize>; NATIVE_BANDS],
}

fn ranges<const N: usize>(len: usize, rate: u32) -> [Range<usize>; N] {
    let end = len / 2 + 1;
    let bin = |i| {
        let hz = 40. * 300_f32.powf(i as f32 / N as f32);
        ((hz * len as f32 / rate as f32).round() as usize).clamp(1, end)
    };
    std::array::from_fn(|i| {
        let low = bin(i);
        // Adjacent bass edges can round to the same FFT bin.
        low..bin(i + 1).max(low + 1).min(end)
    })
}

impl Spectrum {
    pub fn new(rate: u32) -> Self {
        let len = (rate / 24).clamp(1024, 16384).next_power_of_two() as usize;
        let plan = FftPlanner::new().plan_fft_forward(len);
        let window = (0..len)
            .map(|i| 0.5 - 0.5 * (TAU * i as f32 / (len - 1) as f32).cos())
            .collect();
        Self {
            scratch: vec![Complex32::default(); plan.get_inplace_scratch_len()],
            plan,
            window,
            bins: vec![Complex32::default(); len],
            bands: ranges(len, rate),
            native: ranges(len, rate),
        }
    }

    pub fn len(&self) -> usize {
        self.window.len()
    }

    pub fn analyze(&mut self, samples: &[f32], gain: f32) -> Frame {
        let len = self.len();
        let rms = (samples.iter().map(|x| x * x).sum::<f32>() / len as f32).sqrt();
        if rms < 0.0003 {
            return Frame::SILENT;
        }
        for ((bin, weight), sample) in self.bins.iter_mut().zip(&self.window).zip(samples) {
            *bin = Complex32::new(sample * weight, 0.);
        }
        self.plan
            .process_with_scratch(&mut self.bins, &mut self.scratch);
        let level = |range: &Range<usize>| {
            let power = self.bins[range.clone()]
                .iter()
                .map(Complex32::norm_sqr)
                .fold(0., f32::max);
            (power.sqrt() * 2. / len as f32 * gain * 34.)
                .powf(0.58)
                .min(1.)
        };
        Frame {
            bars: self.bands.each_ref().map(level),
            native: self.native.each_ref().map(level),
            wave: std::array::from_fn(|i| (samples[i * len / 64] * gain).clamp(-1., 1.)),
            peak: (rms * gain * 8.).powf(0.55).min(1.),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tones_land_in_the_same_log_bands_across_sample_rates() {
        for rate in [44100, 48000, 96000, 192000] {
            let mut fft = Spectrum::new(rate);
            for (hz, expected, display) in
                [(95., 1, 2), (440., 4, 6), (1000., 6, 9), (8500., 10, 15)]
            {
                let tone = (0..fft.len())
                    .map(|i| 0.02 * (TAU * hz * i as f32 / rate as f32).sin())
                    .collect::<Vec<_>>();
                let frame = fft.analyze(&tone, 1.);
                let strongest =
                    (0..NATIVE_BANDS).max_by(|&a, &b| frame.native[a].total_cmp(&frame.native[b]));
                assert_eq!(strongest, Some(expected), "{rate} Hz, {hz} Hz");
                let strongest = (0..BANDS).max_by(|&a, &b| frame.bars[a].total_cmp(&frame.bars[b]));
                assert_eq!(strongest, Some(display), "{rate} Hz, {hz} Hz");
                assert!(frame.levels()[expected] > 4);
                assert!(fft.analyze(&tone, 2.).levels()[expected] > frame.levels()[expected]);
                let mut silent = fft.analyze(&vec![0.; fft.len()], 2.);
                assert_eq!(silent.levels(), [0; NATIVE_BANDS]);
                assert_eq!(silent.bars, [0.; BANDS]);
                silent.smooth(frame, Duration::from_millis(50), 180);
                assert!((1..frame.levels()[expected]).contains(&silent.levels()[expected]));
                assert!(silent.bars[display] > 0. && silent.bars[display] < frame.bars[display]);
                let mut released = Frame::SILENT;
                released.smooth(silent, Duration::from_secs(2), 180);
                assert_eq!(released.levels(), [0; NATIVE_BANDS]);
                assert!(released.bars.iter().all(|&b| b < 0.0001));
            }
        }
    }

    #[test]
    fn high_gain_lifts_quiet_tones_but_keeps_the_input_noise_gate() {
        let mut fft = Spectrum::new(48000);
        let tone = (0..fft.len())
            .map(|i| 0.00048 * (TAU * 440. * i as f32 / 48000.).sin())
            .collect::<Vec<_>>();
        let low = fft.analyze(&tone, 10.);
        assert!(low.bars[6] < 0.25 && low.levels()[4] < 4);
        let frame = fft.analyze(&tone, 100.);
        assert!(frame.bars[6] > 0.8 && frame.levels()[4] >= 12);
        assert!(frame.peak > 0.4 && frame.wave.iter().any(|&v| v.abs() > 0.04));
        for scale in [0., 0.5] {
            let noise = tone.iter().map(|x| x * scale).collect::<Vec<_>>();
            let silent = fft.analyze(&noise, 100.);
            assert_eq!(silent.bars, [0.; 16]);
            assert_eq!(silent.levels(), [0; 11]);
            assert_eq!(silent.wave, [0.; 64]);
            assert_eq!(silent.peak, 0.);
        }
    }

    #[test]
    fn bass_keeps_a_bin_and_bands_above_nyquist_stay_dark() {
        for rate in [8000, 48000] {
            let mut fft = Spectrum::new(rate);
            let tone = (0..fft.len())
                .map(|i| 0.02 * (TAU * 47. * i as f32 / rate as f32).sin())
                .collect::<Vec<_>>();
            let frame = fft.analyze(&tone, 1.);
            assert!(frame.bars[0] > 0.4 && frame.levels()[0] > 6);
            if rate == 8000 {
                assert_eq!(frame.bars[15], 0.);
                assert_eq!(frame.native[10], 0.);
            }
        }
    }
}
