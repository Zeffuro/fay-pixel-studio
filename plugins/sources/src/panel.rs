use crate::{draw_label, field, panel_text};
use PanelProgram::*;
use anyhow::{Context, Result, ensure};
mod clock;
mod rhythm;
use pixel_core::{Control, Descriptor, NativeText, PanelProgram, Registry, Source};
use rhythm::bars;
use serde_json::{Value, json};

pub(super) fn register(registry: &mut Registry) -> Result<()> {
    let toggle = || field("native", "sources-use-panel", Control::Toggle);
    registry.add(Descriptor {
        id: "panel-score",
        title: "sources-panel-score",
        defaults: json!({"native": true, "home": 2, "away": 1}),
        fields: vec![
            toggle(),
            field("home", "sources-panel-home", Control::Number(0, 99)),
            field("away", "sources-panel-away", Control::Number(0, 99)),
        ],
        prepare: |v, s| {
            prepare(
                v,
                s,
                Score {
                    home: number(&v["home"], 0, 99)?,
                    away: number(&v["away"], 0, 99)?,
                },
            )
        },
    })?;
    registry.add(Descriptor {
        id: "panel-clock",
        title: "sources-panel-clock",
        defaults: json!({"native": true, "style": 1, "hour24": true, "date": true}),
        fields: vec![
            toggle(),
            field(
                "style",
                "sources-panel-style",
                Control::Numbered(
                    1,
                    &[
                        "face-mascot",
                        "face-hourglass",
                        "face-cyan",
                        "face-red",
                        "face-wave",
                        "face-blocks",
                        "face-inset",
                        "face-analog",
                    ],
                ),
            ),
            field("hour24", "sources-panel-24h", Control::Toggle),
            field("date", "sources-panel-date", Control::Toggle),
        ],
        prepare: |v, s| {
            prepare(
                v,
                s,
                Clock {
                    style: number(&v["style"], 1, 8)?,
                    hour24: v["hour24"].as_bool().context("Invalid clock format")?,
                    date: v["date"].as_bool().context("Invalid date switch")?,
                },
            )
        },
    })?;
    registry.add(Descriptor {
        id: "panel-stopwatch",
        title: "sources-panel-watch",
        defaults: json!({}),
        fields: vec![],
        prepare: |v, s| prepare(v, s, Stopwatch),
    })?;
    registry.add(Descriptor {
        id: "panel-rhythm",
        title: "sources-panel-rhythm",
        defaults: json!({"native": true, "style": 0, "levels": "2 5 9 12 15 7 3 6 14 10 4"}),
        fields: vec![
            toggle(),
            field(
                "style",
                "sources-panel-style",
                Control::Indexed(crate::RHYTHM_STYLES),
            ),
            field("levels", "sources-panel-levels", Control::Text),
        ],
        prepare: |v, s| {
            let mut values = v["levels"]
                .as_str()
                .context("Missing levels")?
                .split_whitespace();
            let mut levels = [0; 11];
            for level in &mut levels {
                *level = values
                    .next()
                    .and_then(|n| n.parse::<u8>().ok())
                    .filter(|n| *n <= 15)
                    .context("Expected 11 levels from 0 to 15")?;
            }
            ensure!(values.next().is_none(), "Expected 11 levels");
            prepare(
                v,
                s,
                Rhythm {
                    style: number(&v["style"], 0, 4)?,
                    levels,
                },
            )
        },
    })?;
    registry.add(Descriptor {
        id: "panel-rhythm-frame",
        title: "sources-panel-frame",
        defaults: json!({"native": true, "style": 0, "frame": 0}),
        fields: vec![
            toggle(),
            field(
                "style",
                "sources-panel-style",
                Control::Indexed(&["rhythm-wave", "rhythm-markers"]),
            ),
            field("frame", "sources-panel-step", Control::Number(0, 7)),
        ],
        prepare: |v, s| {
            prepare(
                v,
                s,
                RhythmFrame {
                    style: number(&v["style"], 0, 1)?,
                    frame: number(&v["frame"], 0, 7)?,
                },
            )
        },
    })
}

fn number(value: &Value, min: u8, max: u8) -> Result<u8> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .filter(|n| (min..=max).contains(n))
        .with_context(|| format!("Expected a number from {min} to {max}"))
}

struct Preview {
    program: PanelProgram,
    size: (u32, u32),
    enabled: bool,
    digits: Option<Box<dyn Source>>,
}

fn prepare(settings: &Value, size: (u32, u32), program: PanelProgram) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let enabled = settings["native"].as_bool().unwrap_or(true);
    let digits = if let Score { home, away } = program {
        Some(panel_text::prepare(
            &json!({
                "effect": "fixed",
                "foreground": [255, 245, 189],
                "speed": 80,
                "text": format!("{home} - {away}")
            }),
            size,
        )?)
    } else {
        None
    };
    Ok(Box::new(Preview {
        program,
        size,
        enabled,
        digits,
    }))
}

impl Source for Preview {
    fn panel_program(&self) -> Option<PanelProgram> {
        self.enabled.then_some(self.program)
    }
    fn native_text(&self) -> Option<&NativeText> {
        self.enabled.then_some(())?;
        self.digits.as_ref()?.native_text()
    }
    fn retained_bytes(&self) -> usize {
        self.digits
            .as_ref()
            .map_or(0, |digits| digits.retained_bytes())
    }
    fn animated(&self) -> bool {
        matches!(self.program, Clock { .. } | Stopwatch)
    }
    fn requires_live_input(&self) -> bool {
        matches!(self.program, Clock { .. })
    }
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let (w, h) = self.size;
        let area = (0, 0, w, h);
        match self.program {
            Score { .. } => {
                if let Some(source) = &self.digits {
                    source.paint(ms, pixels)
                }
            }
            Clock {
                style,
                hour24,
                date,
            } => {
                clock::paint(
                    pixels,
                    self.size,
                    style,
                    hour24,
                    date,
                    ms,
                    chrono::Local::now().naive_local(),
                );
            }
            Stopwatch => {
                let time = format!("{:02}:{:02}.{}", ms / 60000, ms / 1000 % 60, ms / 100 % 10);
                draw_label(pixels, w, area, &time, [255, 213, 94]);
            }
            Rhythm { style, levels } => bars(pixels, self.size, style, &levels, None),
            RhythmFrame { style, frame } => bars(pixels, self.size, style, &[], Some(frame)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn score_has_a_fixed_text_fallback_and_studio_disables_both() -> Result<()> {
        let mut registry = Registry::default();
        register(&mut registry)?;
        let d = registry.get("panel-score").unwrap();
        let source = (d.prepare)(&json!({"home": 12, "away": 34}), (64, 16))?;
        assert_eq!(source.panel_program(), Some(Score { home: 12, away: 34 }));
        assert_eq!(source.native_text().unwrap().tiles.len(), 7);
        let mut v = d.defaults.clone();
        v["native"] = json!(false);
        let source = (d.prepare)(&v, (64, 16))?;
        assert!(source.panel_program().is_none() && source.native_text().is_none());
        v["away"] = json!(100);
        assert!((d.prepare)(&v, (64, 16)).is_err());
        Ok(())
    }
    #[test]
    fn preview_uses_all_eleven_levels_at_both_widths() {
        for size in [(64, 16), (32, 32)] {
            for i in 0..11 {
                let mut pixels = vec![[0; 4]; 1024];
                let mut levels = [0; 11];
                levels[i] = 15;
                bars(&mut pixels, size, 0, &levels, None);
                assert!(pixels.iter().any(|p| p[3] != 0), "{size:?} level {i}");
            }
        }
    }

    #[test]
    fn reject_invalid_programs_before_output() -> Result<()> {
        let mut registry = Registry::default();
        register(&mut registry)?;
        for (id, key, value) in [
            ("panel-clock", "style", json!(0)),
            ("panel-rhythm", "levels", json!("1 2")),
            ("panel-rhythm", "levels", json!("1 2 3 4 5 6 7 8 9 10 16")),
            ("panel-rhythm-frame", "frame", json!(8)),
        ] {
            let d = registry.get(id).unwrap();
            let mut settings = d.defaults.clone();
            settings[key] = value;
            assert!((d.prepare)(&settings, (64, 16)).is_err());
        }
        Ok(())
    }
}
