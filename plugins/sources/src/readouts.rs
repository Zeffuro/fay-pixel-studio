use crate::{color, effects::ClockFont, field, pixel_fonts};
use anyhow::Result;
use pixel_core::{Control, Descriptor, Registry, Source};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

mod icons;

const PLATFORMS: [(&str, &str); 4] = [
    ("YouTube", "sources-youtube"),
    ("Twitch", "sources-twitch"),
    ("Instagram", "sources-instagram"),
    ("TikTok", "sources-tiktok"),
];
const BANDS: [(&str, &str, [u8; 3]); 5] = [
    ("frost", "sources-weather-frost", [96, 188, 255]),
    ("cool", "sources-weather-cool", [98, 243, 148]),
    ("mild", "sources-weather-mild", [255, 228, 109]),
    ("hot", "sources-weather-hot", [255, 155, 80]),
    ("extreme", "sources-weather-extreme", [255, 98, 94]),
];

const COUNTER_FIELDS: [(&str, &str); 15] = [
    ("youtube", "sources-youtube"),
    ("twitch", "sources-twitch"),
    ("instagram", "sources-instagram"),
    ("tiktok", "sources-tiktok"),
    ("youtube_subscribers", "sources-youtube-subscribers"),
    ("youtube_views", "sources-youtube-views"),
    ("youtube_videos", "sources-youtube-videos"),
    ("twitch_followers", "sources-twitch-followers"),
    ("instagram_followers", "sources-instagram-followers"),
    ("instagram_following", "sources-instagram-following"),
    ("instagram_posts", "sources-instagram-posts"),
    ("tiktok_followers", "sources-tiktok-followers"),
    ("tiktok_following", "sources-tiktok-following"),
    ("tiktok_likes", "sources-tiktok-likes"),
    ("tiktok_videos", "sources-tiktok-videos"),
];

fn counter_index(platform: &str, metric: &str) -> Option<usize> {
    COUNTER_FIELDS.iter().position(|&(id, _)| {
        let (name, field) = id.split_once('_').unwrap_or((id, ""));
        name.eq_ignore_ascii_case(platform) && field == metric
    })
}

#[derive(Default, Clone, Copy)]
struct Counter {
    count: Option<(u64, bool)>,
    hide_variable_marker: bool,
}

type Counts = [Counter; COUNTER_FIELDS.len()];
#[derive(Default, Clone)]
pub struct Counters(Arc<Mutex<Counts>>);

#[derive(Default, Clone)]
pub struct WeatherData(Arc<Mutex<Option<Conditions>>>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Conditions {
    pub place: String,
    pub tenths: i32,
    pub code: u8,
    pub day: bool,
}

impl Counters {
    pub fn metrics(platform: &str) -> &'static [(&'static str, &'static str)] {
        const CURRENT: (&str, &str) = ("", "sources-social-current");
        const FOLLOWERS: (&str, &str) = ("followers", "sources-social-followers");
        const FOLLOWING: (&str, &str) = ("following", "sources-social-following");
        const VIDEOS: (&str, &str) = ("videos", "sources-social-videos");
        match platform {
            "YouTube" => &[
                CURRENT,
                ("subscribers", "sources-social-subscribers"),
                ("views", "sources-social-views"),
                VIDEOS,
            ],
            "Twitch" => &[CURRENT, FOLLOWERS],
            "Instagram" => &[
                CURRENT,
                FOLLOWERS,
                FOLLOWING,
                ("posts", "sources-social-posts"),
            ],
            "TikTok" => &[
                CURRENT,
                FOLLOWERS,
                FOLLOWING,
                ("likes", "sources-social-likes"),
                VIDEOS,
            ],
            _ => &[CURRENT],
        }
    }

    pub fn set(&self, platform: &str, value: Option<(u64, bool)>) {
        self.set_metric(platform, "", value);
    }

    pub fn set_metric(&self, platform: &str, metric: &str, value: Option<(u64, bool)>) {
        if let Some(i) = counter_index(platform, metric) {
            self.0.lock().unwrap()[i].count = value;
        }
    }

    pub fn hide_variable_marker(&self, platform: &str, hide: bool) {
        let mut counters = self.0.lock().unwrap();
        for &(metric, _) in Self::metrics(platform) {
            if let Some(i) = counter_index(platform, metric) {
                counters[i].hide_variable_marker = hide;
            }
        }
    }

    pub fn register(&self, registry: &mut Registry) -> Result<()> {
        let data = self.clone();
        registry
            .variables
            .register("social", COUNTER_FIELDS, move || {
                Some(data.0.lock().unwrap().map(|counter| {
                    counter
                        .count
                        .map_or_else(String::new, |(count, approximate)| {
                            let marker = if approximate && !counter.hide_variable_marker {
                                "~"
                            } else {
                                ""
                            };
                            format!("{marker}{count}")
                        })
                }))
            })?;
        let source = self.clone();
        let desc = Descriptor {
            id: "social",
            title: "sources-social",
            defaults: json!({
                "platform": "YouTube",
                "metric": "",
                "hide_estimate": false,
                "font": "tiny",
                "size": 0,
                "color": [255, 255, 255],
                "custom": false,
                "accent": [255, 54, 54],
                "transparent": true
            }),
            fields: vec![
                field("platform", "sources-platform", Control::Choice(&PLATFORMS)),
                field(
                    "metric",
                    "sources-social-metric",
                    Control::Choice(Self::metrics("YouTube")),
                ),
                field("hide_estimate", "social-hide-estimate", Control::Toggle),
                field("transparent", "sources-transparent", Control::Toggle),
                pixel_fonts::font_field(),
                field("size", "sources-clock-size", Control::Number(0, 256)),
                field("color", "sources-color", Control::Color),
                field("custom", "sources-social-custom", Control::Toggle),
                field("accent", "sources-badge", Control::Color),
            ],
            prepare: |_, _| anyhow::bail!("Social counters need Studio"),
        };
        registry.bind_live(desc, move |settings, size| {
            let platform = match settings.get("platform") {
                None => "YouTube",
                Some(Value::String(id)) => id,
                _ => anyhow::bail!("Invalid social platform"),
            };
            let Some(index) = PLATFORMS.iter().position(|&(id, _)| id == platform) else {
                anyhow::bail!("Invalid social platform");
            };
            let metric = match settings.get("metric") {
                None => "",
                Some(Value::String(id)) => id,
                _ => anyhow::bail!("Invalid social metric"),
            };
            let Some(field) = counter_index(platform, metric) else {
                anyhow::bail!("Invalid metric for {platform}");
            };
            Readout::prepare(settings, size, Input::Counter(source.clone(), index, field))
        })
    }
}

impl WeatherData {
    pub fn set(&self, data: Option<Conditions>) {
        *self.0.lock().unwrap() = data;
    }
    pub fn register(&self, registry: &mut Registry) -> Result<()> {
        let data = self.clone();
        registry.variables.register(
            "weather",
            [
                ("place", "sources-location"),
                ("temperature", "sources-temperature"),
                ("code", "sources-weather-code"),
                ("day", "sources-weather-day"),
            ],
            move || {
                let lock = data.0.lock().unwrap();
                let value = lock.as_ref()?;
                Some([
                    value.place.clone(),
                    (value.tenths as f32 / 10.).to_string(),
                    value.code.to_string(),
                    u8::from(value.day).to_string(),
                ])
            },
        )?;
        let mut defaults = json!({
            "font": "tiny",
            "size": 0,
            "color": [211, 255, 242],
            "location": true,
            "transparent": true
        });
        let mut fields = vec![
            field("transparent", "sources-transparent", Control::Toggle),
            pixel_fonts::font_field(),
            field("size", "sources-clock-size", Control::Number(0, 256)),
            field("location", "sources-location", Control::Toggle),
            field("color", "sources-color", Control::Color),
        ];
        for (key, label, rgb) in BANDS {
            defaults[key] = json!(rgb);
            fields.push(field(key, label, Control::Color));
        }
        let source = self.clone();
        registry.bind_live(
            Descriptor {
                id: "weather",
                title: "sources-weather",
                defaults,
                fields,
                prepare: |_, _| anyhow::bail!("Weather needs Studio"),
            },
            move |settings, size| Readout::prepare(settings, size, Input::Weather(source.clone())),
        )
    }
}

type Pixel = [u8; 4];

enum Input {
    Counter(Counters, usize, usize),
    Weather(WeatherData),
}

#[derive(PartialEq)]
enum Reading {
    Weather(Option<Conditions>),
    Count(usize, Option<(u64, bool)>),
}

struct Readout {
    size: (u32, u32),
    input: Input,
    font: ClockFont,
    color: [u8; 3],
    badge: Option<[u8; 3]>,
    place: bool,
    hide_estimate: bool,
    transparent: bool,
    bands: [[u8; 3]; 5],
    frame: Mutex<(Option<Reading>, Vec<Pixel>)>,
}

fn grouped(n: u64, approximate: bool) -> String {
    let digits = n.to_string();
    let mut text = if approximate {
        "~".to_owned()
    } else {
        String::new()
    };
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            text.push('.');
        }
        text.push(c);
    }
    text
}

impl Readout {
    fn prepare(s: &Value, size: (u32, u32), input: Input) -> Result<Box<dyn Source>> {
        pixel_core::validate_size(size)?;
        Ok(Box::new(Self {
            input,
            size,
            font: ClockFont::new(s),
            color: color(&s["color"], [255; 3]),
            badge: (s["custom"] != false && s["accent"].is_array())
                .then(|| color(&s["accent"], [255; 3])),
            place: s["location"] != false,
            hide_estimate: s["hide_estimate"] == true,
            transparent: s["transparent"] == true,
            bands: BANDS.map(|(key, _, default)| color(&s[key], default)),
            frame: Mutex::new((None, vec![[0; 4]; (size.0 * size.1) as usize])),
        }))
    }

    fn draw(&self, pixels: &mut [Pixel], value: &Reading) {
        let (w, h) = self.size;
        let million = matches!(value, Reading::Count(_, Some((n, _))) if *n >= 1_000_000);
        let mut tint = self.color;
        let mut location = String::new();
        let (badge, text) = match value {
            Reading::Weather(Some(c)) => {
                tint = self.bands[[0, 100, 300, 500].partition_point(|&limit| c.tenths >= limit)];
                if self.place && h >= 12 {
                    let limit = (w / 4).max(3) as usize;
                    location = c.place.chars().take(limit).collect();
                    if c.place.chars().nth(limit).is_some() {
                        location.pop();
                        location.push('.');
                    }
                }
                let unit = if w >= 40 { "°C" } else { "°" };
                (
                    icons::weather(c.code, c.day),
                    format!("{}{unit}", (c.tenths as f32 / 10.).round() as i32),
                )
            }
            Reading::Weather(None) => (icons::weather(3, true), "--".to_owned()),
            Reading::Count(index, v) => {
                let badge = icons::platform(*index, self.badge, million);
                (
                    badge,
                    v.map_or_else(
                        || "--".to_owned(),
                        |(n, a)| grouped(n, a && !self.hide_estimate),
                    ),
                )
            }
        };
        let portrait = w < 40 && h >= 24;
        let edge = match (portrait, million) {
            (true, true) => (w * 3 / 4).min(20).min(h / 3),
            (false, true) => (w / 7).clamp(5, 9).min(w / 4).min(h),
            (true, false) => (h / 3).min(w),
            (false, false) => (w / 4).min(h),
        };
        let gap = if edge == 0 { 0 } else { 2 };
        let (x, y, width, height) = if portrait {
            (0, edge + gap, w, h - edge - gap)
        } else {
            (edge + gap, 0, w - edge - gap, h)
        };
        let mut lines = vec![text.clone()];
        if portrait && text.contains('.') && text.len() as u32 * 4 > width {
            lines = text.split_inclusive('.').map(str::to_owned).collect();
        }
        let label = if location.is_empty() {
            0
        } else {
            (height / 3).max(5).min(height / 2)
        };
        let line_height = (height - label - u32::from(label > 0)) / lines.len() as u32;
        let strips: Vec<_> = lines
            .iter()
            .map(|s| self.font.fit(s, (width, line_height), false))
            .collect();
        let city = (label > 0).then(|| self.font.fit(&location, (width, label), false));
        let content = strips
            .iter()
            .chain(&city)
            .map(|t| t.width as u32)
            .max()
            .unwrap_or(0)
            .min(width);
        let left = (width - content) / 2;
        if edge > 0 {
            let origin = if portrait {
                ((w - edge) / 2, 0)
            } else {
                (left, (h - edge) / 2)
            };
            badge.draw(pixels, w, origin, edge);
        }
        for (i, strip) in strips.iter().enumerate() {
            strip.center(
                pixels,
                w,
                (x + left, y + i as u32 * line_height, content, line_height),
                tint,
            );
        }
        if let Some(city) = city {
            city.center(pixels, w, (x + left, h - label, content, label), self.color);
        }
    }
}

impl Source for Readout {
    fn requires_live_input(&self) -> bool {
        true
    }
    fn always_opaque(&self) -> bool {
        !self.transparent
    }
    fn retained_bytes(&self) -> usize {
        (self.size.0 * self.size.1 * 4) as usize + self.font.retained_bytes()
    }
    fn paint(&self, _: u64, pixels: &mut [Pixel]) {
        let value = match &self.input {
            Input::Counter(data, platform, field) => {
                Reading::Count(*platform, data.0.lock().unwrap()[*field].count)
            }
            Input::Weather(data) => Reading::Weather(data.0.lock().unwrap().clone()),
        };
        let mut frame = self.frame.lock().unwrap();
        if frame.0.as_ref() != Some(&value) {
            frame.1.fill(if self.transparent {
                [0; 4]
            } else {
                [0, 0, 0, 255]
            });
            self.draw(&mut frame.1, &value);
            frame.0 = Some(value);
        }
        pixels.copy_from_slice(&frame.1);
    }
}

#[cfg(test)]
mod tests;
