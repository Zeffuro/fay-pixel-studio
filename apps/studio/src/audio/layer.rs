use super::{capture::Feed, spectrum::Frame};
use anyhow::{Result, ensure};
use pixel_core::{Control, Descriptor, Field, PanelProgram, Prepare, Registry, Source};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const ID: &str = "audio-eq";
const MODES: &[(&str, &str)] = &[
    ("spectrum", "audio-spectrum"),
    ("mirror", "audio-mirror"),
    ("wave", "audio-wave"),
    ("peak", "audio-peak"),
];
const PALETTES: &[(&str, &str)] = &[
    ("solid", "audio-solid"),
    ("gradient", "audio-gradient"),
    ("rainbow", "audio-rainbow"),
];

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Spectrum,
    Mirror,
    Wave,
    Peak,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Palette {
    Solid,
    Gradient,
    Rainbow,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visual {
    pub native: bool,
    pub smooth: bool,
    pub style: u8,
    pub mode: Mode,
    pub palette: Palette,
    pub color: [u8; 3],
    pub accent: [u8; 3],
}

impl Default for Visual {
    fn default() -> Self {
        Self {
            native: false,
            smooth: false,
            style: 0,
            mode: Mode::Spectrum,
            palette: Palette::Gradient,
            color: [60, 236, 201],
            accent: [247, 85, 175],
        }
    }
}

pub fn register(registry: &mut Registry, feed: Feed) -> Result<()> {
    let panel = registry.get("panel-rhythm").map(|d| d.prepare);
    let desc = Descriptor {
        id: ID,
        title: "audio-title",
        defaults: serde_json::to_value(Visual::default())?,
        fields: vec![
            Field {
                key: "native",
                title: "audio-native",
                kind: Control::Toggle,
            },
            Field {
                key: "smooth",
                title: "audio-transition",
                kind: Control::Toggle,
            },
            Field {
                key: "style",
                title: "sources-panel-style",
                kind: Control::Indexed(pixel_sources::RHYTHM_STYLES),
            },
            Field {
                key: "mode",
                title: "audio-mode",
                kind: Control::Choice(MODES),
            },
            Field {
                key: "palette",
                title: "audio-palette",
                kind: Control::Choice(PALETTES),
            },
            Field {
                key: "color",
                title: "audio-color",
                kind: Control::Color,
            },
            Field {
                key: "accent",
                title: "audio-accent",
                kind: Control::Color,
            },
        ],
        prepare: |v, size| Eq::prepare(v, size, Feed::default(), None),
    };
    registry.bind_live(desc, move |v, size| {
        Eq::prepare(v, size, feed.clone(), panel)
    })
}

struct Eq {
    visual: Visual,
    size: (u32, u32),
    feed: Feed,
    panel: Option<Prepare>,
}

impl Eq {
    fn prepare(
        v: &Value,
        size: (u32, u32),
        feed: Feed,
        panel: Option<Prepare>,
    ) -> Result<Box<dyn Source>> {
        pixel_core::validate_size(size)?;
        let visual: Visual = serde_json::from_value(v.clone())?;
        ensure!(visual.style <= 4, "Invalid rhythm style");
        Ok(Box::new(Self {
            visual,
            size,
            feed,
            panel,
        }))
    }
}

impl Source for Eq {
    fn smooth_frames(&self) -> bool {
        self.visual.smooth && !self.visual.native
    }

    fn requires_live_input(&self) -> bool {
        true
    }

    fn panel_program(&self) -> Option<PanelProgram> {
        self.visual.native.then(|| PanelProgram::Rhythm {
            style: self.visual.style,
            levels: self.feed.frame().levels(),
        })
    }

    fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
        self.visual
            .draw(self.feed.frame(), self.panel, self.size, pixels);
    }
}

impl Visual {
    pub fn draw(
        &self,
        frame: Frame,
        panel: Option<Prepare>,
        size: (u32, u32),
        pixels: &mut [[u8; 4]],
    ) {
        if self.native
            && let Some(panel) = panel
        {
            let levels = frame.levels().map(|n| n.to_string()).join(" ");
            let settings = json!({"style": self.style, "levels": levels});
            if let Ok(source) = panel(&settings, size) {
                source.paint(0, pixels);
                return;
            }
        }
        let (w, h) = (size.0 as usize, size.1 as usize);
        match self.mode {
            Mode::Wave => self.wave(&frame.wave, w, h, pixels),
            Mode::Peak => {
                let count = (frame.peak * w as f32).round_ties_even() as usize;
                for x in 0..count {
                    let color = self.pixel(x, w);
                    for y in h / 4..(h * 3 / 4).max(h / 4 + 1) {
                        pixels[y * w + x] = color;
                    }
                }
            }
            Mode::Spectrum | Mode::Mirror => {
                let mirror = self.mode == Mode::Mirror;
                let baseline = if mirror { h / 2 } else { h };
                let bands = frame.bars.len();
                for (i, level) in frame.bars.iter().enumerate() {
                    let height = (level * baseline as f32).round_ties_even() as usize;
                    let left = i * w / bands;
                    let end = (i + 1) * w / bands;
                    if height == 0 || left == end {
                        continue;
                    }
                    let color = self.pixel((left + end - 1) / 2, w);
                    let bottom = if mirror { baseline + height } else { h };
                    for y in baseline - height..bottom {
                        let row = &mut pixels[y * w..(y + 1) * w];
                        row[left..(end - 1).max(left + 1)].fill(color);
                    }
                }
            }
        }
    }

    fn wave(&self, wave: &[f32; 64], w: usize, h: usize, pixels: &mut [[u8; 4]]) {
        if wave.iter().all(|&sample| sample == 0.) {
            return;
        }
        let row = |x: usize| {
            let value = wave[x * wave.len() / w];
            (((1. + value) * 0.5 * h as f32).round_ties_even() as usize).min(h - 1)
        };
        let mut from = row(0);
        pixels[from * w] = self.pixel(0, w);
        for x in 1..w {
            let to = row(x);
            let color = self.pixel(x, w);
            let height = from.abs_diff(to);
            pixels[from * w + x - 1] = color;
            for y in from.min(to)..=from.max(to) {
                let column = if y.abs_diff(from) * 2 < height {
                    x - 1
                } else {
                    x
                };
                pixels[y * w + column] = color;
            }
            from = to;
        }
    }

    fn pixel(&self, x: usize, w: usize) -> [u8; 4] {
        let [r, g, b] = match self.palette {
            Palette::Solid => self.color,
            Palette::Gradient => std::array::from_fn(|i| {
                let first = f64::from(self.color[i]);
                let delta = f64::from(self.accent[i]) - first;
                (first + delta * x as f64 / (w - 1).max(1) as f64).round_ties_even() as u8
            }),
            Palette::Rainbow => {
                let hue = x as f64 / w as f64 * 0.88 * 6.;
                let channel = |t: f64| ((1. - 0.84 * t) * 255.).round_ties_even() as u8;
                let (low, up, down) =
                    (channel(1.), channel(1. - hue.fract()), channel(hue.fract()));
                match hue as u8 {
                    0 => [255, up, low],
                    1 => [down, 255, low],
                    2 => [low, 255, up],
                    3 => [low, down, 255],
                    4 => [up, low, 255],
                    _ => [255, low, down],
                }
            }
        };
        [r, g, b, 255]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::spectrum::Spectrum;
    use std::{collections::HashSet, f32::consts::TAU, time::Duration};

    fn draw(visual: Visual, frame: Frame, size: (u32, u32)) -> Vec<[u8; 4]> {
        let mut pixels = vec![[0; 4]; (size.0 * size.1) as usize];
        visual.draw(frame, None, size, &mut pixels);
        pixels
    }

    #[test]
    fn palette_options_round_trip_and_missing_keys_keep_the_old_gradient() -> Result<()> {
        let old: Visual = serde_json::from_value(json!({"mode": "wave", "color": [1, 2, 3]}))?;
        assert!(old.palette == Palette::Gradient && old.mode == Mode::Wave);
        assert_eq!(old.color, [1, 2, 3]);
        let mut registry = Registry::default();
        register(&mut registry, Feed::default())?;
        let desc = registry.get(ID).unwrap();
        assert_eq!(desc.defaults["palette"], "gradient");
        let field = desc.fields.iter().find(|f| f.key == "palette").unwrap();
        let Control::Choice(options) = field.kind else {
            panic!("Expected palette choices")
        };
        assert_eq!(options, PALETTES);
        for &(name, _) in options {
            let visual: Visual = serde_json::from_value(json!({"palette": name}))?;
            assert_eq!(serde_json::to_value(visual)?["palette"], name);
            let value = ron::to_string(&visual)?;
            assert!(value.contains(&format!("palette:{name},")));
            assert!(visual == ron::from_str::<Visual>(&value)?);
        }
        assert!(
            registry
                .prepare(ID, &json!({"palette": "invalid"}), (64, 16))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn every_mode_draws_a_tone_and_releases_to_a_transparent_layer() {
        let mut fft = Spectrum::new(48000);
        let tone = (0..fft.len())
            .map(|i| 0.25 * (TAU * 440. * i as f32 / 48000.).sin())
            .collect::<Vec<_>>();
        let loud = fft.analyze(&tone, 2.);
        let mut silent = fft.analyze(&vec![0.; fft.len()], 2.);
        silent.smooth(loud, Duration::from_secs(2), 160);
        for size in [(64, 16), (32, 32)] {
            for mode in [Mode::Spectrum, Mode::Mirror, Mode::Wave, Mode::Peak] {
                for palette in [Palette::Solid, Palette::Gradient, Palette::Rainbow] {
                    let visual = Visual {
                        mode,
                        palette,
                        ..Visual::default()
                    };
                    assert!(draw(visual, loud, size).iter().any(|pixel| pixel[3] == 255));
                    assert!(
                        draw(visual, silent, size)
                            .iter()
                            .all(|pixel| *pixel == [0; 4])
                    );
                }
            }
        }
    }

    #[test]
    fn palettes_change_lit_pixels_only_across_all_modes() {
        let frame = Frame {
            bars: [0.5; 16],
            wave: [0.25; 64],
            peak: 0.75,
            ..Frame::SILENT
        };
        for mode in [Mode::Spectrum, Mode::Mirror, Mode::Wave, Mode::Peak] {
            let visual = Visual {
                mode,
                color: [255, 0, 0],
                accent: [0, 0, 255],
                ..Visual::default()
            };
            let render = |palette| draw(Visual { palette, ..visual }, frame, (64, 16));
            let solid = render(Palette::Solid);
            let gradient = render(Palette::Gradient);
            let rainbow = render(Palette::Rainbow);
            assert_ne!(gradient, rainbow);
            assert!(
                solid
                    .iter()
                    .all(|&pixel| pixel == [0; 4] || pixel == [255, 0, 0, 255])
            );
            for pixels in [gradient, rainbow] {
                assert!(pixels.iter().collect::<HashSet<_>>().len() > 3);
                assert!(pixels.iter().zip(&solid).all(|(a, b)| a[3] == b[3]));
            }
        }
    }

    #[test]
    fn sixteen_bars_sample_their_center_color_and_leave_one_column_between_neighbors() {
        let visual = Visual {
            color: [255, 0, 0],
            accent: [0, 0, 255],
            ..Visual::default()
        };
        let frame = Frame {
            bars: [0.5; 16],
            ..Frame::SILENT
        };
        for (w, h) in [(64, 16), (32, 32), (16, 8)] {
            let stride = w / 16;
            let width = (stride - 1).max(1);
            for mode in [Mode::Spectrum, Mode::Mirror] {
                let pixels = draw(Visual { mode, ..visual }, frame, (w as u32, h as u32));
                let start = if mode == Mode::Spectrum { h / 2 } else { h / 4 };
                for (y, row) in pixels.chunks_exact(w).enumerate() {
                    for (i, bar) in row.chunks_exact(stride).enumerate() {
                        let color = visual.pixel(i * stride + (stride - 1) / 2, w);
                        if (start..start + h / 2).contains(&y) {
                            assert_eq!(&bar[..width], vec![color; width]);
                            assert!(bar[width..].iter().all(|p| *p == [0; 4]));
                        } else {
                            assert!(bar.iter().all(|p| *p == [0; 4]));
                        }
                    }
                }
            }
        }
        assert_eq!(visual.pixel(1, 64), [251, 0, 4, 255]);
        assert_eq!(visual.pixel(63, 64), [0, 0, 255, 255]);
        let rainbow = Visual {
            palette: Palette::Rainbow,
            ..visual
        };
        assert_eq!(rainbow.pixel(0, 64), [255, 41, 41, 255]);
        assert_eq!(rainbow.pixel(32, 64), [41, 255, 178, 255]);
    }
}
