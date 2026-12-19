use super::{Effect, Matrix, Pattern, clock, rainbow};
use crate::{color, field, pixel_fonts::CLOCK_FONTS, text::Strip};
use anyhow::Result;
use pixel_core::{Control, Descriptor, Registry, Source};
use serde_json::{Value, json};

fn number(value: &Value, default: u64, min: u64, max: u64) -> u64 {
    value.as_u64().unwrap_or(default).clamp(min, max)
}

fn prepare(settings: &Value, size: (u32, u32), pattern: Pattern) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let freeze_ms =
        (settings["freeze"] == true).then(|| number(&settings["freeze_ms"], 0, 0, 4_096_000));
    Ok(Box::new(Effect {
        size,
        pattern,
        freeze_ms,
        transparent: settings["transparent"] == true,
    }))
}

fn animated(mut descriptor: Descriptor) -> Descriptor {
    descriptor.defaults["freeze"] = false.into();
    descriptor.defaults["freeze_ms"] = 0.into();
    descriptor.fields.extend([
        field("freeze", "sources-freeze", Control::Toggle),
        field(
            "freeze_ms",
            "sources-freeze-ms",
            Control::Number(0, 4_096_000),
        ),
    ]);
    descriptor
}

pub(crate) fn register(registry: &mut Registry) -> Result<()> {
    let tint = || field("color", "sources-color", Control::Color);
    let transparent = || field("transparent", "sources-transparent", Control::Toggle);
    registry.add(animated(Descriptor {
        id: "rainbow",
        title: "sources-rainbow",
        defaults: json!({"direction": "left", "bands": 1}),
        fields: vec![
            field(
                "direction",
                "sources-direction",
                Control::Choice(&[
                    ("left", "sources-left"),
                    ("right", "sources-right"),
                    ("up", "sources-up"),
                    ("down", "sources-down"),
                ]),
            ),
            field("bands", "sources-bands", Control::Number(1, 16)),
        ],
        prepare: |settings, size| {
            pixel_core::validate_size(size)?;
            let direction = settings["direction"].as_str().unwrap_or("left");
            let vertical = matches!(direction, "up" | "down");
            let reverse = matches!(direction, "right" | "down");
            let steps = if vertical { size.1 } else { size.0 };
            let bands = number(&settings["bands"], 1, 1, 16) as u32;
            let palette = (0..steps)
                .map(|x| rainbow(x * bands % steps, steps))
                .collect();
            prepare(
                settings,
                size,
                Pattern::Rainbow {
                    palette,
                    vertical,
                    reverse,
                },
            )
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "fire",
        title: "sources-fire",
        defaults: json!({
            "color": [255, 180, 65],
            "heat": 100,
            "flame_height": 100,
            "transparent": false,
            "density": 100
        }),
        fields: vec![
            tint(),
            field("heat", "sources-heat", Control::Number(0, 200)),
            field(
                "flame_height",
                "sources-flame-height",
                Control::Number(1, 300),
            ),
            transparent(),
            field("density", "sources-flame-density", Control::Number(0, 300)),
        ],
        prepare: |settings, size| {
            let rgb = color(&settings["color"], [255, 180, 65]);
            let heat = number(&settings["heat"], 100, 0, 200) as f64 / 100.0;
            let height = number(&settings["flame_height"], 100, 1, 300) as f64 / 100.0;
            let density = number(&settings["density"], 100, 0, 300) as f64 / 100.0;
            prepare(
                settings,
                size,
                Pattern::Fire {
                    rgb,
                    heat,
                    height,
                    density,
                },
            )
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "matrix",
        title: "sources-matrix",
        defaults: json!({
            "color": [0, 255, 0],
            "glow": [0, 0, 25],
            "speed": 9,
            "trail": 6,
            "spacing": 1,
            "offset": 17,
            "direction": "down",
            "transparent": false
        }),
        fields: vec![
            tint(),
            field("glow", "sources-glow", Control::Color),
            field(
                "direction",
                "sources-direction",
                Control::Choice(&[("down", "sources-down"), ("up", "sources-up")]),
            ),
            field("speed", "sources-speed", Control::Number(1, 120)),
            field("trail", "sources-trail", Control::Number(1, 128)),
            field("spacing", "sources-spacing", Control::Number(1, 64)),
            field("offset", "sources-offset", Control::Number(-128, 128)),
            transparent(),
        ],
        prepare: |settings, size| {
            let matrix = Matrix {
                rgb: color(&settings["color"], [0, 255, 0]),
                glow: color(&settings["glow"], [0, 0, 25]),
                speed: number(&settings["speed"], 9, 1, 120),
                trail: number(&settings["trail"], 6, 1, 128) as u32,
                spacing: number(&settings["spacing"], 1, 1, 64) as usize,
                offset: settings["offset"].as_i64().unwrap_or(17).clamp(-128, 128) as i32,
                up: settings["direction"] == "up",
            };
            prepare(settings, size, Pattern::Matrix(matrix))
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "goal",
        title: "sources-goal",
        defaults: json!({"text": "GOAL!", "color": [255, 243, 200]}),
        fields: vec![field("text", "sources-field-text", Control::Text), tint()],
        prepare: |settings, size| {
            pixel_core::validate_size(size)?;
            let text = settings["text"].as_str().unwrap_or("GOAL!");
            // Text over the moving band must fit one shared 256-color GIF palette.
            let text = Strip::fit(text, size.0, size.1).four_levels();
            let rgb = color(&settings["color"], [255, 243, 200]);
            prepare(settings, size, Pattern::Goal(text, rgb))
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "pulse",
        title: "sources-pulse",
        defaults: json!({"color": [255, 27, 98], "thickness": 0, "transparent": false}),
        fields: vec![
            tint(),
            field("thickness", "sources-thickness", Control::Number(0, 128)),
            transparent(),
        ],
        prepare: |settings, size| {
            let rgb = color(&settings["color"], [255, 27, 98]);
            let thickness = number(&settings["thickness"], 0, 0, 128);
            prepare(settings, size, Pattern::Pulse { rgb, thickness })
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "heart",
        title: "sources-heart",
        defaults: json!({"color": [255, 32, 77], "beat": 100, "transparent": false}),
        fields: vec![
            tint(),
            field("beat", "sources-beat", Control::Number(1, 100)),
            transparent(),
        ],
        prepare: |settings, size| {
            let rgb = color(&settings["color"], [255, 32, 77]);
            let beat = number(&settings["beat"], 100, 1, 100) as f64 / 100.0;
            prepare(settings, size, Pattern::Heart { rgb, beat })
        },
    }))?;
    registry.add(animated(Descriptor {
        id: "alarm",
        title: "sources-alarm",
        defaults: json!({
            "color": [166, 0, 9],
            "secondary": [12, 38, 172],
            "interval": 500,
            "transparent": false
        }),
        fields: vec![
            field("color", "sources-first-color", Control::Color),
            field("transparent", "sources-alarm-clear", Control::Toggle),
            field("secondary", "sources-second-color", Control::Color),
            field("interval", "sources-interval", Control::Number(50, 10000)),
        ],
        prepare: |settings, size| {
            let colors = [
                color(&settings["color"], [166, 0, 9]),
                color(&settings["secondary"], [12, 38, 172]),
            ];
            let interval = number(&settings["interval"], 500, 50, 10000);
            prepare(settings, size, Pattern::Alarm { colors, interval })
        },
    }))?;
    let language = || {
        field(
            "language",
            "sources-clock-language",
            Control::Choice(crate::text::calendar::LANGUAGES),
        )
    };
    let size = || field("size", "sources-clock-size", Control::Number(0, 256));
    registry.add_live(Descriptor {
        id: "date",
        title: "sources-date",
        defaults: json!({
            "font": "tiny",
            "size": 0,
            "language": "en",
            "color": [211, 255, 242],
            "accent": [255, 99, 125],
            "transparent": true
        }),
        fields: vec![
            language(),
            transparent(),
            crate::pixel_fonts::font_field(),
            size(),
            tint(),
            field("accent", "sources-calendar-accent", Control::Color),
        ],
        prepare: clock::date::prepare,
    })?;
    registry.add_live(crate::text::styled(Descriptor {
        id: "clock",
        title: "sources-clock",
        defaults: json!({
            "font": "classic",
            "size": 0,
            "color": [211, 255, 242],
            "format": "time",
            "pattern": crate::text::DEFAULT_PATTERN,
            "language": "en",
            "hour24": true,
            "seconds": false,
            "blink": true,
            "transparent": true
        }),
        fields: vec![
            field(
                "format",
                "sources-clock-format",
                Control::Choice(&[
                    ("time", "sources-clock-time"),
                    ("weekday_time", "sources-clock-weekday-time"),
                    ("weekday", "var-weekday"),
                    ("date", "var-date"),
                    ("date_time", "sources-clock-date-time"),
                    ("custom", "sources-clock-custom"),
                ]),
            ),
            field("pattern", "sources-clock-pattern", Control::Text),
            language(),
            field("font", "sources-font", Control::Choice(CLOCK_FONTS)),
            size(),
            tint(),
            field("hour24", "sources-panel-24h", Control::Toggle),
            field("seconds", "sources-clock-seconds", Control::Toggle),
            field("blink", "sources-clock-blink", Control::Toggle),
            transparent(),
        ],
        prepare: clock::prepare,
    }))
}
