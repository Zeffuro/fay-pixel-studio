use super::super::package::Scope;
use chrono::{Datelike, Local, TimeZone};
use pixel_core::{Layer, Scene};
use pixel_outputs::Panel;
use pixel_show::{Project, schedule::CalendarEvent};
use pixel_sources::art::Clip;
use pixel_timeline::{Cue, Target};
use serde_json::json;

mod finale;

pub(super) const MIDNIGHT: u64 = 3_600_000;

#[derive(Clone, PartialEq)]
pub(super) struct Celebration {
    pub greeting: String,
    pub color: [u8; 3],
    pub minutes: u64,
    pub protect: bool,
    pub panel_loops: bool,
}

impl Default for Celebration {
    fn default() -> Self {
        Self {
            greeting: "Happy New Year!".into(),
            color: [255, 213, 83],
            minutes: 14,
            protect: true,
            panel_loops: true,
        }
    }
}

fn bubbles((w, h): (u32, u32)) -> Layer {
    let mut clip = Clip::blank(w, h);
    let gold = [255, 179, 35, 255];
    let ivory = [255, 247, 197, 255];
    for i in 0..8 {
        let mut frame = pixel_sources::art::Frame {
            ms: 180,
            ..Default::default()
        };
        for x in 0..5 {
            for y in 0..11 {
                let px = match (x, y) {
                    (0 | 4, 0..=4) | (1 | 3, 5) | (2, 6..=9) | (0..=4, 10) => ivory,
                    (1..=3, 3..=4) | (2, 5) => gold,
                    (1..=3, 2) if (x + i) % 3 != 0 => gold,
                    _ => continue,
                };
                let idx = (y + (h - 11) / 2 + 1) * w;
                frame.pixels.insert(idx + 1 + x, px);
                frame.pixels.insert(idx + w - 2 - x, px);
            }
        }
        let idx = ((h - 11) / 2 - i % 3) * w;
        frame.pixels.insert(idx + 2 + i % 3, gold);
        frame.pixels.insert(idx + w - 3 - i % 3, gold);
        clip.frames.push(frame);
    }
    clip.frames.remove(0);
    Layer::new("pixel-art", json!({"clip":clip.encode(),"repeat":true}))
}

pub(super) fn particles(style: &str, density: u32, opacity: u8) -> Layer {
    let mut layer = Layer::new(
        "particles",
        json!({
            "style": style, "density": density, "speed": 100, "trail": 100,
            "gravity": 100, "seed": 42, "color": [255,255,255]
        }),
    );
    layer.opacity = opacity;
    layer
}

fn scene(name: &str, layers: Vec<Layer>) -> Scene {
    Scene {
        name: name.into(),
        layers,
    }
}

impl Celebration {
    pub fn build(&self, size: (u32, u32), year: i32) -> Project {
        let name = "New Year's Eve";
        let mut doc = Project {
            panels: vec![Panel::new("one", 0, size.0, size.1)],
            selected: name.into(),
            playlists: [(name.into(), Default::default())].into(),
            ..Default::default()
        };
        let clock = |color| {
            Layer::new(
                "countdown",
                json!({
                    "target": format!("{year}-01-01 00:00:00"),
                    "yearly": true, "message": "{year}", "font": "tiny", "size": 0,
                    "hold": 900, "color": color, "final_ten": true, "transparent": true
                }),
            )
        };
        let mut intro = vec![particles("stars", 60, 55)];
        let mut toast = clock(self.color);
        if size.0 >= 56 && size.1 >= 16 && size.0 <= 512 && size.1 <= 512 {
            toast.origin = [7, 0];
            toast.size = Some((size.0 - 14, size.1));
            intro.push(bubbles(size));
        }
        intro.push(toast);
        doc.add_scene(scene("A toast to midnight", intro), 3_300_000);
        doc.add_scene(
            scene(
                "Five minutes",
                vec![particles("sparks", 55, 48), clock(self.color)],
            ),
            240_000,
        );
        doc.add_scene(
            scene(
                "Final minute",
                vec![particles("stars", 105, 60), clock([217, 255, 255])],
            ),
            50_000,
        );
        doc.add_scene(
            scene(
                "Ten seconds",
                vec![particles("sparks", 120, 65), clock(self.color)],
            ),
            10_000,
        );
        doc.add_scene(
            scene(
                "Midnight",
                vec![particles("fireworks", 140, 88), clock([255, 248, 211])],
            ),
            15_000,
        );
        let text = Layer::new(
            "text",
            json!({
                "text": self.greeting, "font": "tiny5", "color": self.color,
                "scroll": true, "repeat": true, "speed": 22, "repeat_mode": "continuous",
                "gap": 10, "size": 0
            }),
        );
        doc.add_scene(
            scene("New Year wishes", vec![particles("confetti", 70, 55), text]),
            45_000,
        );
        finale::add(&mut doc, self.panel_loops.then_some(size));
        let mut left = self.minutes.clamp(1, 60) * 60_000;
        while left > 0 {
            let duration_ms = left.min(36_000);
            doc.playlist_mut().items.push(Cue {
                target: Target::Playlist("Fireworks".into()),
                duration_ms,
            });
            left -= duration_ms;
        }
        doc.schedule.calendar.push(CalendarEvent {
            at: format!("{}-12-31 23:00:00", year - 1),
            yearly: true,
            protect: self.protect,
            enabled: false,
            cue: Cue {
                target: Target::Playlist(name.into()),
                duration_ms: 0,
            },
        });
        doc
    }

    pub fn pack(&self, id: &str, size: (u32, u32), year: i32) -> (Project, Scope) {
        let mut doc = self.build(size, year);
        let scope = match id {
            "nye" => Scope::Event,
            "finale" => Scope::Playlist("Fireworks".into()),
            "countdown" => Scope::Scene(
                doc.scene_ids()
                    .into_iter()
                    .find(|k| doc.scenes[*k].name == "Final minute")
                    .unwrap()
                    .into(),
            ),
            _ => Scope::Scene(doc.insert_scene(scene(id, vec![particles(id, 100, 100)]))),
        };
        (doc, scope)
    }
}

pub(super) fn preview_epoch() -> i64 {
    Local
        .with_ymd_and_hms(Local::now().year() + 1, 1, 1, 0, 0, 0)
        .earliest()
        .unwrap()
        .timestamp_millis()
}
