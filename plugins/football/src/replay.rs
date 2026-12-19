use crate::{Board, events, field};
use anyhow::{Context, Result};
use pixel_core::{Control, Descriptor, Source, validate_size};
use pixel_sources::draw_label;
use serde_json::{Value, json};
use std::sync::Mutex;

const EXAMPLE: &str = "24 H goal Jansen 1-0; 90+2 A goal Lee 1-1";
const CLEAR_MS: u64 = 420;

pub(super) fn descriptor() -> Descriptor {
    Descriptor {
        id: "football.replay",
        title: "football-replay",
        defaults: json!({
            "events": EXAMPLE, "goal_label": "GOAL!", "show_var": true,
            "speed": "fast", "repeat": false, "no_goal_label": "NO GOAL"
        }),
        fields: vec![
            field("events", "football-events", Control::Text),
            field("goal_label", "football-goal-label", Control::Text),
            field("show_var", "football-show-var", Control::Toggle),
            field("no_goal_label", "football-no-goal-label", Control::Text),
            field(
                "speed",
                "football-replay-speed",
                Control::Choice(&[
                    ("slow", "football-slow"),
                    ("normal", "football-normal"),
                    ("fast", "football-fast"),
                ]),
            ),
            field("repeat", "football-repeat", Control::Toggle),
        ],
        prepare,
    }
}

pub struct Replay {
    board: Board,
    cached: Option<Mutex<BoardFrame>>,
    label: String,
    no_goal: String,
    events: Vec<events::Event>,
    dwell: u64,
    duration: u64,
    repeat: bool,
}

struct BoardFrame {
    event: Option<usize>,
    pixels: Vec<[u8; 4]>,
}

fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    Ok(Box::new(Replay::new(settings, size)?))
}

impl Replay {
    pub fn new(settings: &Value, size: (u32, u32)) -> Result<Self> {
        validate_size(size)?;
        let input = match settings.get("events") {
            None => EXAMPLE,
            Some(v) => v.as_str().context("Expected football events as text")?,
        };
        let events = events::read(input, settings["show_var"].as_bool().unwrap_or(true))?;
        let speed = match settings["speed"].as_str() {
            Some("slow") => 23,
            Some("normal") => 38,
            _ => 48,
        };
        let dwell = (85_000 + speed / 2) / speed;
        let steps = events
            .iter()
            .map(|event| 1 + u64::from(event.score.is_some()))
            .sum::<u64>();
        let board = Board::new(settings, size);
        let cached =
            (!board.score_type.is_classic() || !board.clock_type.is_classic()).then(|| {
                Mutex::new(BoardFrame {
                    event: None,
                    pixels: vec![crate::graphics::BLACK; (size.0 * size.1) as usize],
                })
            });
        Ok(Self {
            board,
            cached,
            label: settings["goal_label"]
                .as_str()
                .unwrap_or("GOAL!")
                .chars()
                .take(24)
                .collect(),
            no_goal: settings["no_goal_label"]
                .as_str()
                .unwrap_or("NO GOAL")
                .chars()
                .take(24)
                .collect(),
            events,
            dwell,
            duration: steps * dwell + CLEAR_MS,
            repeat: settings["repeat"] == true,
        })
    }

    pub fn score(&self) -> [u8; 2] {
        self.events.last().map_or([0, 0], |event| event.standing)
    }

    pub fn playable_ms(&self) -> Option<u64> {
        (!self.events.is_empty()).then_some(self.duration)
    }

    pub fn last_goal(&self) -> Option<std::ops::Range<u64>> {
        let mut end = self.duration - CLEAR_MS;
        for event in self.events.iter().rev() {
            if event.score.is_some() {
                return Some(end - 2 * self.dwell..end);
            }
            end -= self.dwell;
        }
        None
    }
}

impl Source for Replay {
    fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
        pixels.fill([0, 0, 0, 255]);
        let time = if self.repeat { ms % self.duration } else { ms };
        let mut step = time / self.dwell;
        for (index, event) in self.events.iter().enumerate() {
            if step == 0 {
                let (w, h) = self.board.size;
                let label = if event.no_goal {
                    self.no_goal.as_str()
                } else if event.score.is_some() {
                    self.label.as_str()
                } else {
                    "VAR"
                };
                let team = &self.board.teams[event.side];
                let name = if event.name.is_empty() {
                    team
                } else {
                    &event.name
                };
                let top = if label.is_empty() { 0 } else { h / 2 };
                draw_label(
                    pixels,
                    w,
                    (0, 0, w, top),
                    label,
                    self.board.colors[event.side],
                );
                draw_label(pixels, w, (0, top, w, h - top), name, self.board.score);
                return;
            }
            step -= 1;
            if let Some(score) = &event.score {
                if step == 0 {
                    if let Some(cache) = &self.cached {
                        let mut frame = cache.lock().unwrap();
                        if frame.event != Some(index) {
                            frame.pixels.fill(crate::graphics::BLACK);
                            self.board.draw(&mut frame.pixels, score, &event.clock);
                            frame.event = Some(index);
                        }
                        pixels.copy_from_slice(&frame.pixels);
                    } else {
                        self.board.draw(pixels, score, &event.clock);
                    }
                    return;
                }
                step -= 1;
            }
        }
    }

    fn duration_ms(&self) -> Option<u64> {
        Some(self.duration)
    }

    fn retained_bytes(&self) -> usize {
        self.events.capacity() * size_of::<events::Event>()
            + self
                .events
                .iter()
                .map(|e| {
                    e.name.capacity()
                        + e.clock.capacity()
                        + e.score.as_ref().map_or(0, String::capacity)
                })
                .sum::<usize>()
            + self.label.capacity()
            + self.no_goal.capacity()
            + self.board.teams.iter().map(String::capacity).sum::<usize>()
            + self.cached.as_ref().map_or(0, |cache| {
                cache.lock().unwrap().pixels.capacity() * size_of::<[u8; 4]>()
            })
    }
}
