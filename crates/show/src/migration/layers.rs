use anyhow::{Context, Result, bail, ensure};
use pixel_core::{Layer, validate_size};
use serde_json::{Value, json};
use std::path::Path;

use super::{Importer, number, string};

fn color(value: &Value, fallback: [u8; 3]) -> [u8; 3] {
    let hex = string(value).trim_start_matches('#');
    if hex.len() == 6
        && let Ok(rgb) = u32::from_str_radix(hex, 16)
    {
        return [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
    }
    fallback
}

fn equalizer(audio: &Value) -> Layer {
    let mode = match string(&audio["mode"]) {
        "Spiegel" => "mirror",
        "Golfvorm" => "wave",
        "Piekmeter" => "peak",
        _ => "spectrum",
    };
    let palette = match string(&audio["palette"]) {
        "Kleurverloop" => "gradient",
        "Regenboog" => "rainbow",
        _ => "solid",
    };
    Layer::new(
        "audio-eq",
        json!({
            "mode": mode, "palette": palette, "native": false, "style": 0,
            "smooth": audio["smooth_eq"].as_bool().unwrap_or(true),
            "color": color(&audio["color"], [101, 214, 255]),
            "accent": color(&audio["accent"], [247, 85, 175]),
        }),
    )
}

fn effect(name: &str, board: &Value) -> Result<Layer> {
    let id = name.to_ascii_lowercase();
    let settings = match id.as_str() {
        "heart" => json!({"color": [255, 32, 77]}),
        "pulse" => json!({"color": [255, 27, 98]}),
        "alarm" => json!({
            "color": color(&board["alarm_first"], [166, 0, 9]),
            "secondary": color(&board["alarm_second"], [12, 38, 172]),
        }),
        "clock" => json!({"color": color(&board["color"], [211, 255, 242])}),
        "rainbow" | "fire" | "matrix" | "goal" => json!({}),
        _ => bail!("unsupported effect"),
    };
    Ok(Layer::new(&id, settings))
}

fn text(src: &Value, standalone: bool) -> Layer {
    let direction = match string(&src["direction"]) {
        "Rechts →" | "right" => "right",
        _ => "left",
    };
    let size = if standalone { "size" } else { "font_size" };
    let tiny5 = string(&src["font"]).eq_ignore_ascii_case("Tiny5");
    let mut px = number(&src[size], 0.).clamp(0., 256.) as u32;
    if tiny5 && px != 0 {
        px = px.max(8) / 8 * 8;
    }
    let default = if standalone {
        [255, 57, 88]
    } else {
        [233, 255, 247]
    };
    Layer::new(
        "text",
        json!({
            "text": string(&src["value"]),
            "color": color(&src["color"], default),
            "size": px,
            "font": if tiny5 { "tiny5" } else { "hack" },
            "edges": if tiny5 { "crisp" } else { "smooth" },
            "speed": number(&src["speed"], 23.).round().clamp(1., 500.) as u32,
            "direction": direction,
            "gap": number(&src["gap"], 6.).clamp(0., 1000.) as u32,
            "scroll": src["scroll"].as_bool().unwrap_or(standalone),
            "ticker": src["ticker"] == true,
            "repeat": src["repeat"] == true,
        }),
    )
}

fn crop(src: &Value, size: (u32, u32)) -> [u32; 4] {
    let margins = |a: &str, b: &str, n: u32| {
        let edge = |fraction: f64| (fraction * f64::from(n)).round_ties_even() as u32;
        let start = edge(number(&src[a], 0.)).min(n - 1);
        let end = edge(1. - number(&src[b], 0.)).clamp(start + 1, n);
        (start, n - end)
    };
    let (left, right) = margins("crop_left", "crop_right", size.0);
    let (top, bottom) = margins("crop_top", "crop_bottom", size.1);
    [left, top, right, bottom]
}

impl Importer<'_> {
    fn media(&mut self, src: &Value, standalone: bool) -> Result<Layer> {
        let value = string(&src["value"]);
        ensure!(!value.trim().is_empty(), "missing media path");
        ensure!(
            !value.contains("://") && !value.replace(r"\", "/").starts_with("//"),
            "network or device path, choose a local image"
        );
        let path = Path::new(value);
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        ensure!(
            matches!(
                ext.as_str(),
                "png" | "apng" | "jpg" | "jpeg" | "bmp" | "gif" | "webp"
            ),
            "unsupported media format, convert to PNG or animated GIF"
        );
        let project_fit = if standalone {
            self.root["fit"].as_str()
        } else {
            None
        };
        let fit = src["fit"].as_str().or(project_fit);
        let fit = match fit {
            Some("cover") => "cover",
            Some("stretch") => "stretch",
            _ => "fit",
        };
        let full = self.base.join(path);
        let filename = full.to_str().context("media path requires Unicode")?;
        self.used_media.insert(full.clone());
        Ok(Layer::new(
            "media",
            json!({"path": filename, "repeat": src["repeat"] == true, "fit": fit}),
        ))
    }

    pub(super) fn layer(&mut self, src: &Value, scene_tempo: Option<f64>) -> Result<Layer> {
        let value = string(&src["value"]);
        let standalone = scene_tempo.is_none();
        let board = &self.root["board_modes"];
        let mut layer = match string(&src["kind"]) {
            "color" => Layer::new(
                "solid",
                json!({
                    "color": color(&src["color"], [233, 255, 247])
                }),
            ),
            "text" => {
                self.text_used = true;
                text(src, standalone)
            }
            "board" if src["board_mode"] == "clock" => effect("clock", board)?,
            "effect" => effect(
                value,
                if value == "ALARM" {
                    &Value::Null
                } else {
                    board
                },
            )?,
            "media" if value.starts_with("fx:") => effect(&value[3..], board)?,
            "media" => self.media(src, standalone)?,
            "pixels" => {
                let clip = (self.pixels)(&src["value"])
                    .map_err(|_| anyhow::anyhow!("invalid pixel art"))?;
                Layer::new(
                    "pixel-art",
                    json!({"clip": clip, "repeat": src["repeat"] == true}),
                )
            }
            "eq" => equalizer(&self.root["audio"]),
            "board" => bail!("unsupported display mode"),
            "social" => bail!("social counter is unavailable"),
            "scoreboard" | "fixture" | "countdown" | "player_card" | "player_cards" => {
                bail!("live football data, recreate as a manual scoreboard")
            }
            _ => bail!("unknown source type"),
        };
        let tempo = (number(&src["tempo"], 1.) * scene_tempo.unwrap_or(1.) * 100.).round();
        ensure!((1.0..=1000.0).contains(&tempo), "tempo outside 1–1000%");
        layer.tempo = tempo as u16;
        if !standalone {
            let size = (
                number(&src["width"], 0.) as u32,
                number(&src["height"], 0.) as u32,
            );
            validate_size(size)?;
            layer.size = Some(size);
            layer.origin = ["x", "y"].map(|k| number(&src[k], 0.).round_ties_even() as i32);
            layer.angle = (number(&src["angle"], 0.) % 360.) as f32;
            layer.opacity = number(&src["opacity"], 100.).clamp(0., 100.) as u8;
            layer.visible = src["visible"].as_bool().unwrap_or(true);
            layer.locked = src["locked"] == true;
            layer.flip = [src["flip_x"] == true, src["flip_y"] == true];
            layer.crop = crop(src, size);
        }
        Ok(layer)
    }
}
