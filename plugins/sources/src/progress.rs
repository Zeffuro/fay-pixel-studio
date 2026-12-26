use crate::{color, field};
use anyhow::Result;
use pixel_core::{Control, Descriptor, Registry, Source, Template, Variables};
use serde_json::{Value, json};

pub(super) fn register(registry: &mut Registry) -> Result<()> {
    let descriptor = Descriptor {
        id: "progress",
        title: "sources-progress",
        defaults: json!({
            "text": "50",
            "goal": 100,
            "timer": false,
            "direction": "right",
            "color": [47, 218, 162],
            "transparent": false,
            "track": [22, 30, 44]
        }),
        fields: vec![
            field("timer", "sources-progress-timer", Control::Toggle),
            field("text", "sources-progress-value", Control::Text),
            field(
                "goal",
                "sources-progress-goal",
                Control::Number(1, 1_000_000_000),
            ),
            field(
                "direction",
                "sources-direction",
                Control::Choice(&[
                    ("right", "sources-right"),
                    ("left", "sources-left"),
                    ("up", "sources-up"),
                    ("down", "sources-down"),
                ]),
            ),
            field("color", "sources-color", Control::Color),
            field("transparent", "sources-transparent", Control::Toggle),
            field("track", "sources-progress-track", Control::Color),
        ],
        prepare: |v, size| prepare(&Variables::default(), v, size),
    };
    registry.bind_dynamic(
        descriptor,
        |v| v["timer"] != true && v["text"].as_str().is_some_and(|s| s.contains('{')),
        prepare,
    )
}

enum Reading {
    Fixed(f64),
    Data(Template),
    Timer,
}

struct Bar {
    reading: Reading,
    goal: f64,
    width: usize,
    height: usize,
    vertical: bool,
    reverse: bool,
    fill: [u8; 4],
    track: [u8; 4],
}

fn numeric(text: &str) -> f64 {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .unwrap_or_default()
}

fn prepare(vars: &Variables, v: &Value, (w, h): (u32, u32)) -> Result<Box<dyn Source>> {
    let text = v["text"].as_str().unwrap_or("50");
    let reading = if v["timer"] == true {
        Reading::Timer
    } else if text.contains('{') {
        Reading::Data(vars.compile(text))
    } else {
        Reading::Fixed(numeric(text))
    };
    let direction = v["direction"].as_str().unwrap_or("right");
    let [r, g, b] = color(&v["color"], [47, 218, 162]);
    let [x, y, z] = color(&v["track"], [22, 30, 44]);
    Ok(Box::new(Bar {
        reading,
        goal: v["goal"].as_f64().unwrap_or(100.).max(1.),
        width: w as usize,
        height: h as usize,
        vertical: matches!(direction, "up" | "down"),
        reverse: matches!(direction, "up" | "left"),
        fill: [r, g, b, 255],
        track: if v["transparent"] == true {
            [0; 4]
        } else {
            [x, y, z, 255]
        },
    }))
}

impl Source for Bar {
    fn animated(&self) -> bool {
        !matches!(self.reading, Reading::Fixed(_))
    }

    fn requires_live_input(&self) -> bool {
        matches!(self.reading, Reading::Data(_))
    }

    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let n = match &self.reading {
            Reading::Fixed(n) => *n,
            Reading::Data(t) => numeric(&t.render(80)),
            Reading::Timer => ms as f64 / 1000.,
        };
        let extent = if self.vertical {
            self.height
        } else {
            self.width
        };
        let end = ((n / self.goal).clamp(0., 1.) * extent as f64).round() as usize;
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let at = if self.vertical {
                i / self.width
            } else {
                i % self.width
            };
            let on = if self.reverse {
                at >= extent - end
            } else {
                at < end
            };
            *pixel = if on { self.fill } else { self.track };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_uses_cue_time_and_clamps_to_goal() -> Result<()> {
        let bar = prepare(
            &Variables::default(),
            &json!({"timer":true,"goal":2,"direction":"up","transparent":true}),
            (1, 4),
        )?;
        let mut pixels = [[0; 4]; 4];
        bar.paint(1000, &mut pixels);
        assert_eq!(pixels.map(|p| p[3]), [0, 0, 255, 255]);
        bar.paint(4000, &mut pixels);
        assert_eq!(pixels.map(|p| p[3]), [255; 4]);
        assert!(!bar.requires_live_input());
        Ok(())
    }

    #[test]
    fn variable_updates_without_repreparing_and_missing_data_is_empty() -> Result<()> {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        let mut reg = Registry::default();
        register(&mut reg)?;
        let value = Arc::new(AtomicUsize::new(0));
        let copy = value.clone();
        reg.variables
            .register("test", [("amount", "test-value")], move || {
                Some([["NaN", "2.5", "50"][copy.load(Ordering::Relaxed)].into()])
            })?;
        let bar = reg.prepare(
            "progress",
            &json!({"text":"{test.amount}","goal":10,"direction":"left","transparent":true}),
            (4, 1),
        )?;
        assert!(bar.requires_live_input());
        for (i, expected) in [[0; 4], [0, 0, 0, 255], [255; 4]].into_iter().enumerate() {
            value.store(i, Ordering::Relaxed);
            let mut pixels = [[0; 4]; 4];
            bar.paint(0, &mut pixels);
            assert_eq!(pixels.map(|p| p[3]), expected);
        }
        Ok(())
    }
}
