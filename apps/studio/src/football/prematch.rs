use super::{art, feed::Row};
use crate::alert_template::{self, Issue, Token, Value};
use chrono::{DateTime, Local};
use pixel_core::{Layer, Scene};
use pixel_football::{cards, live::Fixture};
use serde::{Deserialize, Serialize};
use serde_json::json;

mod clock;
mod source;
#[cfg(test)]
mod tests;
mod ui;
pub(crate) use source::ID;
pub(super) use source::Upcoming;
pub(super) use ui::Preview;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Styles {
    pub notice: Notice,
    clock: Clock,
}

impl Styles {
    pub(super) fn restore(&mut self, saved: &Self, wording: bool) {
        let mut next = saved.clone();
        if !wording {
            next.notice.template = std::mem::take(&mut self.notice.template);
            next.clock.caption = std::mem::take(&mut self.clock.caption);
        }
        *self = next;
    }

    pub(super) fn recolor(&mut self, color: [u8; 3], accent: [u8; 3]) {
        self.notice.color = color;
        self.clock.color = color;
        self.clock.accent = accent;
        self.notice.font = "tiny5".into();
        self.clock.font = "tiny5".into();
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Notice {
    template: String,
    logos: bool,
    speed_tenths: u32,
    color: [u8; 3],
    font: String,
    size: u8,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            template: "{home} – {away}  ·  {date} {time}".into(),
            logos: true,
            speed_tenths: 290,
            color: [255, 242, 188],
            font: "hack".into(),
            size: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Clock {
    caption: String,
    font: String,
    size: u8,
    color: [u8; 3],
    accent: [u8; 3],
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            caption: "KICKOFF IN".into(),
            font: "medium".into(),
            size: 0,
            color: [255; 3],
            accent: [255, 231, 167],
        }
    }
}

pub(super) fn next(rows: &[Row], unix: i64) -> Option<&Fixture> {
    upcoming(rows, unix).min_by_key(|f| f.kickoff_unix)
}

pub(super) fn upcoming(rows: &[Row], unix: i64) -> impl Iterator<Item = &Fixture> {
    rows.iter()
        .flat_map(|row| row.game.iter().chain(&row.next))
        .filter(move |f| f.kickoff_unix > unix && !f.live && !f.finished)
        .filter(|f| matches!(f.status.as_str(), "STATUS_SCHEDULED" | "STATUS_DELAYED"))
        .filter(move |f| {
            !rows
                .iter()
                .filter_map(|row| row.game.as_ref())
                .any(|g| g.id == f.id && (g.finished || g.live))
        })
}

fn date_time(game: &Fixture) -> (String, String) {
    DateTime::from_timestamp(game.kickoff_unix, 0)
        .filter(|_| game.kickoff_unix > 0)
        .map(|at| at.with_timezone(&Local))
        .map(|at| {
            (
                at.format("%d-%m-%Y").to_string(),
                at.format("%H:%M").to_string(),
            )
        })
        .unwrap_or_else(|| (String::new(), game.kickoff.clone()))
}

fn message<'a>(pattern: &'a str, game: &Fixture) -> Result<String, Issue<'a>> {
    let (date, time) = date_time(game);
    let mut label = String::new();
    for token in alert_template::tokens(pattern) {
        match token? {
            Token::Text(text) => label.push_str(text),
            Token::Field(field) => {
                let value = match field.name {
                    "home" | "thuis" => &game.home,
                    "away" | "uit" => &game.away,
                    "date" | "datum" => &date,
                    "time" | "tijd" => &time,
                    "home_name" => &game.home_name,
                    "away_name" => &game.away_name,
                    _ => return Err(Issue::Unknown(field.raw)),
                };
                label.push_str(&field.render(Value::Text(value))?);
            }
            Token::Gap(count) => label.push_str(&" ".repeat(count as usize)),
            Token::Icon(key) => return Err(Issue::Icon(key)),
        }
        if label.len() > 1120 {
            return Err(Issue::Limit);
        }
    }
    let label = label.trim();
    if label.is_empty() {
        return Err(Issue::Empty);
    }
    if label.chars().count() > 280 {
        return Err(Issue::Limit);
    }
    Ok(label.to_owned())
}

impl Notice {
    pub(super) fn logos_enabled(&self) -> bool {
        self.logos
    }
    fn banner(&self, game: Option<&Fixture>, size: (u32, u32), fallback: &str) -> (Scene, u64) {
        let px = if self.size == 0 && size.1 > size.0 {
            size.0.clamp(5, 16)
        } else {
            u32::from(self.size.min(64))
        };
        let mut v = json!({
            "cards": [{"role": "info", "name": ""}], "card_ms": 0,
            "banner_font": self.font, "banner_size": px, "ticker_color": self.color
        });
        let name = if let Some(game) = game {
            let (date, time) = date_time(game);
            let name = format!("{} - {}  {date} {time}", game.home, game.away);
            let label =
                message(&self.template, game).unwrap_or_else(|_| name.chars().take(280).collect());
            if self.logos {
                v["home_name"] = json!(game.home);
                v["away_name"] = json!(game.away);
                v["home_id"] = json!(game.home_id);
                v["away_id"] = json!(game.away_id);
                v["ticker_parts"] = json!([
                    {"art": "home_badge"},
                    {"gap": 3},
                    label,
                    {"gap": 3},
                    {"art": "away_badge"}
                ]);
            } else {
                v["ticker_parts"] = json!([label]);
            }
            name
        } else {
            v["ticker_parts"] = json!([fallback]);
            fallback.into()
        };
        let duration = cards::ticker_pass_ms(&v, self.speed_tenths, size).unwrap_or(1500);
        v["duration_ms"] = duration.into();
        let mut scene = Scene {
            name,
            layers: vec![Layer::new(cards::ID, v)],
        };
        art::decorate(&mut scene);
        (scene, duration)
    }
}

impl Styles {
    pub(super) fn countdown(&self, seconds: i64, size: (u32, u32)) -> Scene {
        let mut style = self.clock.clone();
        if style.size == 0 && style.font == "medium" && size.0 <= 40 {
            style.font = "tiny".into();
            if style.caption == Clock::default().caption {
                style.caption = if size.0 <= 24 { "KO" } else { "KICKOFF" }.into();
            }
        }
        clock::countdown(seconds, size, &style)
    }

    pub(super) fn announcement(&self, game: &Fixture, size: (u32, u32), window_ms: u64) -> Scene {
        let (mut scene, natural) = self.notice.banner(Some(game), size, "");
        let v = &mut scene.layers[0].settings;
        v["duration_ms"] = natural.max(window_ms.saturating_sub(200)).into();
        scene
    }
}
