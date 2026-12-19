use std::time::Duration;

#[derive(Clone, Copy, Default)]
pub struct Meter {
    pub rms: f32,
    pub gain: f32,
}

#[derive(Default)]
pub struct Response {
    envelope: f32,
    quiet: Duration,
}

impl Response {
    pub fn silence(&mut self, elapsed: Duration) {
        self.quiet += elapsed;
        if self.quiet >= Duration::from_millis(750) {
            self.envelope = 0.;
        }
    }

    pub fn measure(&mut self, data: &[f32], elapsed: Duration, gain: f32, auto: bool) -> Meter {
        let rms = (data.iter().map(|x| x * x).sum::<f32>() / data.len() as f32).sqrt();
        let gain = gain.clamp(0.1, 100.);
        if rms < 0.0003 {
            self.silence(elapsed);
            return Meter { rms, gain };
        }
        self.quiet = Duration::ZERO;
        let release = (-elapsed.as_secs_f32() / 1.5).exp();
        self.envelope = rms.max(self.envelope * release + rms * (1. - release));
        let applied = if auto {
            (0.075 * gain / self.envelope).clamp(0.1, 100.)
        } else {
            gain
        };
        Meter { rms, gain: applied }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::spectrum::Spectrum;

    #[test]
    fn quiet_track_after_a_pause_starts_at_its_own_level() {
        let mut response = Response::default();
        let dt = Duration::from_millis(40);
        for callbacks in [true, false] {
            response.measure(&[0.5], dt, 1.8, true);
            for _ in 0..20 {
                if callbacks {
                    response.measure(&[0.], dt, 1.8, true);
                } else {
                    response.silence(dt);
                }
            }
            assert_eq!(response.measure(&[0.0006], dt, 1.8, true).gain, 100.);
        }
    }

    #[test]
    fn quiet_music_gets_headroom_without_opening_the_noise_gate() {
        let mut response = Response::default();
        let mut fft = Spectrum::new(48000);
        let dt = Duration::from_millis(43);
        let tone = (0..fft.len())
            .map(|n| 0.0008 * (n as f32 * std::f32::consts::TAU * 440. / 48000.).sin())
            .collect::<Vec<_>>();
        let boosted = response.measure(&tone, dt, 1.8, true);
        let height =
            |fft: &mut Spectrum, gain| *fft.analyze(&tone, gain).levels().iter().max().unwrap();
        assert!(height(&mut fft, boosted.gain) > height(&mut fft, 10.));
        assert_eq!(response.measure(&tone, dt, 76., false).gain, 76.);
        let loud = response.measure(&[0.5; 32], dt, 1.8, true);
        let gap = response.measure(&tone, dt, 1.8, true);
        assert!(loud.gain < 1. && gap.gain < 1.1 * loud.gain);
        let noise = vec![0.0001; fft.len()];
        let muted = response.measure(&noise, dt, 100., true);
        assert_eq!(fft.analyze(&noise, muted.gain).levels(), [0; 11]);
    }
}
