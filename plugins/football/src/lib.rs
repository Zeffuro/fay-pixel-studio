#![forbid(unsafe_code)]

pub const EN: &str = include_str!("../locales/en.ftl");
pub const NL: &str = include_str!("../locales/nl.ftl");
pub const DE: &str = include_str!("../locales/de.ftl");
pub const ES: &str = include_str!("../locales/es.ftl");
pub const FR: &str = include_str!("../locales/fr.ftl");
pub const IT: &str = include_str!("../locales/it.ftl");
pub const PL: &str = include_str!("../locales/pl.ftl");
pub const PT_BR: &str = include_str!("../locales/pt-BR.ftl");
pub const RU: &str = include_str!("../locales/ru.ftl");
pub const JA: &str = include_str!("../locales/ja.ftl");
pub const KO: &str = include_str!("../locales/ko.ftl");
pub const ZH_CN: &str = include_str!("../locales/zh-CN.ftl");
pub const ZH_TW: &str = include_str!("../locales/zh-TW.ftl");

use anyhow::Result;
use pixel_core::{Control, Descriptor, Field, Label, Registry, Source, validate_size};
use pixel_sources::{CLOCK_FONTS, color};
use serde_json::{Value, json};

pub mod archive;
pub mod cards;
mod events;
mod graphics;
pub mod lineup;
pub mod live;
mod replay;
mod scoreboard;
pub mod upcoming;
pub use events::event_line;
pub use replay::Replay;

fn team(value: &Value, fallback: &str) -> String {
    let name = value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback);
    name.split_whitespace()
        .find(|word| word.chars().count() > 2)
        .unwrap_or(name)
        .chars()
        .take(3)
        .collect::<String>()
        .to_uppercase()
}

struct Board {
    size: (u32, u32),
    teams: [String; 2],
    colors: [[u8; 3]; 2],
    score: [u8; 3],
    clock: [u8; 3],
    whistle: Option<String>,
    score_type: scoreboard::Face,
    clock_type: scoreboard::Face,
    extra: [u8; 3],
    extra_time: bool,
    badges: [graphics::Sprite; 2],
}

impl Board {
    fn new(settings: &Value, size: (u32, u32)) -> Self {
        let teams = [
            team(&settings["home"], "FAY"),
            team(&settings["away"], "LED"),
        ];
        let colors = [
            color(&settings["home_color"], [103, 226, 255]),
            color(&settings["away_color"], [255, 159, 115]),
        ];
        let badges = std::array::from_fn(|i| {
            let key = ["home_badge", "away_badge"][i];
            graphics::Sprite::decode(&settings[key])
                .unwrap_or_else(|| graphics::Sprite::shield(&teams[i], colors[i]))
        });
        Self {
            size,
            teams,
            colors,
            badges,
            score: color(&settings["score_color"], [255; 3]),
            clock: color(&settings["clock_color"], [245, 242, 187]),
            whistle: settings["whistle"]
                .as_str()
                .filter(|s| s.len() <= 16)
                .and_then(|s| {
                    let phase = settings["clock"].as_str()?;
                    let period = u8::try_from(settings["period"].as_u64()?).ok()?;
                    live::Whistle::read(phase, period, s)
                })
                .map(|w| w.clock),
            score_type: scoreboard::Face::new(&settings["score_font"], &settings["score_size"]),
            clock_type: scoreboard::Face::new(&settings["clock_font"], &settings["clock_size"]),
            extra: color(&settings["extra_color"], [255, 55, 50]),
            extra_time: matches!(settings["period"].as_u64(), Some(3 | 4)),
        }
    }

    fn draw(&self, pixels: &mut [[u8; 4]], score: &str, clock: &str) {
        let (w, h) = self.size;
        let (x, y, width, height) = if h >= w * 3 / 2 && h >= 32 {
            let edge = w.min(h / 4);
            let x = (w - edge) / 2;
            self.badges[0].draw(pixels, w, x, 0, edge);
            self.badges[1].draw(pixels, w, x, h - edge, edge);
            (0, edge, w, h - 2 * edge)
        } else if w < 2 * h && w >= 24 && h >= 24 {
            let edge = (h / 2).min(w / 2);
            self.badges[0].draw(pixels, w, 0, 0, edge);
            self.badges[1].draw(pixels, w, w - edge, 0, edge);
            (0, edge, w, h - edge)
        } else {
            let edge = h.min(w / 4);
            let y = (h - edge) / 2;
            self.badges[0].draw(pixels, w, 0, y, edge);
            self.badges[1].draw(pixels, w, w - edge, y, edge);
            (edge, 0, w - 2 * edge, h)
        };
        let score_height = if clock.is_empty() {
            height
        } else {
            (height * 63 + 50) / 100
        };
        self.score_type
            .draw(pixels, w, (x, y, width, score_height), score, self.score);
        let mut area = (x, y + score_height, width, height - score_height);
        let time = if let Some(time) = &self.whistle {
            let time = time.trim_end_matches('\'');
            area = scoreboard::phase(pixels, w, area, clock, time, self.clock);
            time
        } else {
            clock
        };
        let tint = if self.extra_time || time.contains('+') {
            self.extra
        } else {
            self.clock
        };
        self.clock_type.draw(pixels, w, area, time, tint);
    }
}

fn prepare(settings: &Value, (w, h): (u32, u32)) -> Result<Box<dyn Source>> {
    validate_size((w, h))?;
    let mut pixels = vec![[0, 0, 0, 255]; (w * h) as usize];
    let home_score = settings["home_score"].as_u64().unwrap_or(2).min(99);
    let away_score = settings["away_score"].as_u64().unwrap_or(1).min(99);
    let score = format!("{home_score}-{away_score}");
    let clock = settings["clock"]
        .as_str()
        .unwrap_or("74'")
        .trim()
        .trim_end_matches(['\'', '′']);
    Board::new(settings, (w, h)).draw(&mut pixels, &score, clock);
    Ok(Box::new(pixel_core::StillImage(pixels)))
}

fn field(key: &'static str, title: Label, kind: Control) -> Field {
    Field { key, title, kind }
}

pub fn register(registry: &mut Registry) -> Result<()> {
    registry.bind_private(lineup::ID, lineup::prepare)?;
    registry.bind_private(cards::ID, cards::prepare)?;
    let scoreboard = Descriptor {
        id: "football.scoreboard",
        title: "football-scoreboard",
        defaults: json!({
            "home": "FAY", "away": "LED", "home_score": 2, "away_score": 1, "clock": "74'",
            "home_color": [103, 226, 255], "away_color": [255, 159, 115], "score_color": [255, 255, 255],
            "clock_color": [245, 242, 187], "extra_color": [255, 55, 50],
            "score_font": "classic", "clock_font": "classic", "score_size": 0, "clock_size": 0
        }),
        fields: vec![
            field("home", "football-home", Control::Text),
            field("away", "football-away", Control::Text),
            field("home_score", "football-home-goals", Control::Number(0, 99)),
            field("away_score", "football-away-goals", Control::Number(0, 99)),
            field("clock", "football-match-time", Control::Text),
            field("home_color", "football-home-color", Control::Color),
            field("away_color", "football-away-color", Control::Color),
            field("score_color", "football-score-color", Control::Color),
            field(
                "score_font",
                "football-score-font",
                Control::Choice(CLOCK_FONTS),
            ),
            field("score_size", "football-score-size", Control::Number(0, 64)),
            field("clock_color", "football-clock-color", Control::Color),
            field(
                "clock_font",
                "football-clock-font",
                Control::Choice(CLOCK_FONTS),
            ),
            field("clock_size", "football-clock-size", Control::Number(0, 64)),
            field("extra_color", "football-added-time-color", Control::Color),
        ],
        prepare,
    };
    let mut replay = replay::descriptor();
    for shared in &scoreboard.fields {
        if !matches!(shared.key, "home_score" | "away_score" | "clock") {
            replay.defaults[shared.key] = scoreboard.defaults[shared.key].clone();
            replay
                .fields
                .push(field(shared.key, shared.title, shared.kind));
        }
    }
    registry.add(scoreboard)?;
    registry.add(replay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_locales_cover_the_scoreboard_and_its_fields() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let descriptor = registry.get("football.scoreboard").unwrap();
        for id in std::iter::once(descriptor.title)
            .chain(descriptor.fields.iter().map(|field| field.title))
        {
            let prefix = format!("{id} = ");
            for catalog in [EN, NL] {
                assert!(catalog.lines().any(|line| {
                    line.strip_prefix(&prefix)
                        .is_some_and(|text| !text.trim().is_empty())
                }));
            }
        }
    }

    #[test]
    fn manual_board_is_static_and_edits_change_the_frame_in_both_orientations() {
        let mut registry = Registry::default();
        register(&mut registry).unwrap();
        let descriptor = registry.get("football.scoreboard").unwrap();
        for size in [(64, 16), (16, 64)] {
            let board = (descriptor.prepare)(&descriptor.defaults, size).unwrap();
            assert!(!board.animated());
            let mut first = vec![[0; 4]; 1024];
            let mut later = first.clone();
            board.paint(0, &mut first);
            board.paint(60_000, &mut later);
            assert_eq!(first, later);
            assert!(first.contains(&[255, 255, 255, 255]));
            for (key, value) in [
                ("home_score", json!(3)),
                ("away", json!("RED")),
                ("clock", json!("90+2'")),
            ] {
                let mut settings = descriptor.defaults.clone();
                settings[key] = value;
                (descriptor.prepare)(&settings, size)
                    .unwrap()
                    .paint(0, &mut later);
                assert_ne!(first, later);
            }
        }
    }

    #[test]
    fn stoppage_time_uses_solid_custom_pixels() {
        let mut pixels = vec![[0; 4]; 1024];
        let mut settings = json!({"clock": "90+5'", "extra_color": [91, 12, 212]});
        prepare(&settings, (64, 16)).unwrap().paint(0, &mut pixels);
        assert!(pixels.contains(&[91, 12, 212, 255]));
        assert!(!pixels.contains(&[245, 242, 187, 255]));
        settings["clock"] = json!("90'");
        prepare(&settings, (64, 16)).unwrap().paint(0, &mut pixels);
        assert!(pixels.contains(&[245, 242, 187, 255]));
        assert!(!pixels.contains(&[91, 12, 212, 255]));
    }
}
