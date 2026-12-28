use crate::{color, effects::ClockFont, field, pixel_fonts::font_field};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, TimeZone, Timelike};
use pixel_core::{Control, Descriptor, Registry, Source};
use serde_json::{Value, json};
use std::sync::Mutex;

#[cfg(test)]
mod tests;

const PATTERN: &str = "%Y-%m-%d %H:%M:%S";
const DEFAULT_HOLD: i64 = 300;
const GOLD: [u8; 3] = [255, 215, 83];

fn new_year(year: i32) -> NaiveDateTime {
    chrono::NaiveDate::from_ymd_opt(year, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
}

fn parse(target: &str) -> Option<NaiveDateTime> {
    let target = target.trim();
    let date = NaiveDateTime::parse_from_str(target, PATTERN).ok()?;
    (target.len() == 19 && date.nanosecond() == 0 && date.format(PATTERN).to_string() == target)
        .then_some(date)
}

#[derive(Clone, Copy)]
struct Schedule {
    target: NaiveDateTime,
    yearly: bool,
    hold: i64,
}

#[derive(Debug, PartialEq, Eq)]
struct Remaining {
    year: i32,
    total: i64,
}

impl Schedule {
    fn remaining(self, now: DateTime<Local>) -> Option<Remaining> {
        let local = |target| Local.from_local_datetime(&target).earliest();
        let target = if self.yearly {
            // Include yesterday's celebration across midnight and the longest leap-day gap.
            (now.year() - 1..=now.year() + 8)
                .filter_map(|year| local(self.target.with_year(year)?))
                .find(|at| at.timestamp() + self.hold > now.timestamp())?
        } else {
            local(self.target)?
        };
        Some(Remaining {
            year: target.year(),
            total: (target.timestamp() - now.timestamp()).max(0),
        })
    }
}

impl Remaining {
    fn parts(&self) -> [i64; 4] {
        [
            self.total / 86400,
            self.total / 3600 % 24,
            self.total / 60 % 60,
            self.total % 60,
        ]
    }

    fn compact(&self) -> String {
        let [days, hours, minutes, seconds] = self.parts();
        let tail = format!("{minutes:02}:{seconds:02}");
        if days > 0 {
            format!("{days}D {hours:02}:{tail}")
        } else if hours > 0 {
            format!("{hours:02}:{tail}")
        } else {
            tail
        }
    }

    fn lines(&self, (w, h): (u32, u32), final_ten: bool, message: &str) -> Vec<String> {
        if self.total == 0 {
            let text = message.replace("{year}", &self.year.to_string());
            return message_lines(&text, w, h);
        }
        if self.total <= 10 && final_ten {
            return vec![self.total.to_string()];
        }
        if w >= 48 && w >= h * 2 && self.total < 3600 {
            return vec![format!("00:{}", self.compact())];
        }
        if w >= h * 2 || h < 12 {
            return vec![self.compact()];
        }
        let [days, hours, minutes, seconds] = self.parts();
        let mut lines = Vec::new();
        if days > 0 {
            lines.push(format!("{days}D"));
        }
        if hours > 0 || days > 0 {
            lines.push(format!("{hours:02}H"));
        }
        if w < 20 && h >= 24 {
            lines.extend([format!("{minutes:02}M"), format!("{seconds:02}S")]);
        } else {
            lines.push(format!("{minutes:02}:{seconds:02}"));
        }
        lines
    }
}

fn message_lines(text: &str, w: u32, h: u32) -> Vec<String> {
    let width = (w / 4).max(1) as usize;
    let limit = (h / 6).clamp(1, 8) as usize;
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let line = lines.last().unwrap();
        if !line.is_empty()
            && line.chars().count() + 1 + word.chars().count() > width
            && lines.len() < limit
        {
            lines.push(word.to_owned());
        } else {
            let line = lines.last_mut().unwrap();
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
    }
    lines
}

fn register_variables(
    registry: &mut Registry,
    clock: impl Fn() -> DateTime<Local> + Send + Sync + 'static,
) -> Result<()> {
    registry.variables.register_formatted(
        "countdown",
        [
            ("until", "var-countdown-until"),
            ("days", "var-countdown-days"),
            ("hours", "var-countdown-hours"),
            ("minutes", "var-countdown-minutes"),
            ("seconds", "var-countdown-seconds"),
            ("total_seconds", "var-countdown-total"),
            ("year", "var-countdown-year"),
        ],
        "until",
        move || {
            let now = clock();
            let remaining = Schedule {
                target: new_year(now.year()),
                yearly: true,
                hold: DEFAULT_HOLD,
            }
            .remaining(now)?;
            let [days, hours, minutes, seconds] = remaining.parts();
            Some((
                [
                    remaining.compact(),
                    days.to_string(),
                    format!("{hours:02}"),
                    format!("{minutes:02}"),
                    format!("{seconds:02}"),
                    remaining.total.to_string(),
                    remaining.year.to_string(),
                ],
                move |pattern: &str| {
                    parse(pattern)
                        .and_then(|target| {
                            Schedule {
                                target,
                                yearly: false,
                                hold: 0,
                            }
                            .remaining(now)
                        })
                        .map_or_else(|| "-".into(), |value| value.compact())
                },
            ))
        },
    )
}

pub(super) fn register(registry: &mut Registry) -> Result<()> {
    register_variables(registry, Local::now)?;
    registry.add_live(Descriptor {
        id: "countdown",
        title: "sources-countdown",
        defaults: json!({
            "target": new_year(Local::now().year() + 1).format(PATTERN).to_string(),
            "yearly": true,
            "hold": DEFAULT_HOLD,
            "final_ten": true,
            "message": "{year}",
            "font": "tiny",
            "color": GOLD,
            "size": 0,
            "transparent": true,
        }),
        fields: vec![
            field("target", "countdown-target", Control::Text),
            field("yearly", "countdown-yearly", Control::Toggle),
            field("hold", "countdown-hold", Control::Number(1, 86400)),
            field("final_ten", "countdown-final-ten", Control::Toggle),
            field("message", "countdown-message", Control::Text),
            font_field(),
            field("size", "sources-clock-size", Control::Number(0, 256)),
            field("color", "sources-foreground", Control::Color),
            field("transparent", "sources-transparent", Control::Toggle),
        ],
        prepare,
    })
}

struct Countdown {
    schedule: Schedule,
    preview_start: Option<i64>,
    final_ten: bool,
    message: String,
    font: ClockFont,
    size: (u32, u32),
    color: [u8; 3],
    transparent: bool,
    cache: Mutex<Frame>,
}

struct Frame {
    tick: Option<i64>,
    pixels: Vec<[u8; 4]>,
}

fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    pixel_core::validate_size(size)?;
    let target = settings["target"]
        .as_str()
        .and_then(parse)
        .context("Expected local countdown target YYYY-MM-DD HH:MM:SS")?;
    let schedule = Schedule {
        target,
        yearly: settings["yearly"] == true,
        hold: settings["hold"]
            .as_i64()
            .unwrap_or(DEFAULT_HOLD)
            .clamp(1, 86400),
    };
    let preview_start = settings
        .get("_preview_now_ms")
        .map(|value| value.as_i64().context("Invalid countdown preview time"))
        .transpose()?;
    let now = match preview_start {
        Some(ms) => Local
            .timestamp_millis_opt(ms)
            .single()
            .context("Invalid countdown preview time")?,
        None => Local::now(),
    };
    ensure!(
        schedule.remaining(now).is_some(),
        "Countdown target does not exist in local time"
    );
    Ok(Box::new(Countdown {
        schedule,
        preview_start,
        final_ten: settings["final_ten"] != false,
        message: settings["message"]
            .as_str()
            .unwrap_or("{year}")
            .chars()
            .take(128)
            .collect(),
        font: ClockFont::new(settings),
        size,
        color: color(&settings["color"], GOLD),
        transparent: settings["transparent"] != false,
        cache: Mutex::new(Frame {
            tick: None,
            pixels: vec![[0; 4]; (size.0 * size.1) as usize],
        }),
    }))
}

impl Source for Countdown {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        let now = if let Some(start) = self.preview_start {
            let Some(time) = Local
                .timestamp_millis_opt(start.saturating_add_unsigned(ms))
                .single()
            else {
                if !self.transparent {
                    pixels.fill([0, 0, 0, 255]);
                }
                return;
            };
            time
        } else {
            Local::now()
        };
        let mut frame = self.cache.lock().unwrap();
        if frame.tick != Some(now.timestamp()) {
            frame.pixels.fill(if self.transparent {
                [0; 4]
            } else {
                [0, 0, 0, 255]
            });
            if let Some(remaining) = self.schedule.remaining(now) {
                let (w, h) = self.size;
                let lines = remaining.lines(self.size, self.final_ten, &self.message);
                let count = lines.len() as u32;
                for (i, line) in lines.iter().enumerate() {
                    let y = h * i as u32 / count;
                    let height = h * (i as u32 + 1) / count - y;
                    self.font.fit(line, (w, height), false).center(
                        &mut frame.pixels,
                        w,
                        (0, y, w, height),
                        self.color,
                    );
                }
            }
            frame.tick = Some(now.timestamp());
        }
        pixels.copy_from_slice(&frame.pixels);
    }

    fn requires_live_input(&self) -> bool {
        true
    }

    fn always_opaque(&self) -> bool {
        !self.transparent
    }

    fn retained_bytes(&self) -> usize {
        self.message.capacity()
            + self.font.retained_bytes()
            + self.cache.lock().unwrap().pixels.capacity() * size_of::<[u8; 4]>()
    }
}
