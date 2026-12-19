use super::{
    BLACK, BLUE, Pixel, Rgb, Sprite, Text, WHITE, bytes, card_font, event_icon, icon, team_color,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

pub(super) mod native;

pub fn ticker_ms(settings: &Value, speed: u32) -> u64 {
    ticker_ms_for_size(settings, speed, (64, 16))
}

pub fn ticker_pass_ms(settings: &Value, speed_tenths: u32, size: (u32, u32)) -> Option<u64> {
    pixel_core::validate_size(size).ok()?;
    let ticker = Ticker::new(settings, size).ok()??;
    Some(
        (ticker.travel() * 10_000)
            .div_ceil(u64::from(speed_tenths.clamp(100, 1000)))
            .clamp(100, 120_000),
    )
}

pub fn ticker_ms_for_size(settings: &Value, speed: u32, size: (u32, u32)) -> u64 {
    if pixel_core::validate_size(size).is_err() {
        return 0;
    }
    let Ok(Some(ticker)) = Ticker::new(settings, size) else {
        return 0;
    };
    if ticker.still {
        return settings["banner_hold_ms"]
            .as_u64()
            .unwrap_or(3600)
            .clamp(100, 45_000);
    }
    if settings["panel_banner_speed"] == speed
        && let Some(banner) = ticker.panel_banner(speed)
    {
        return banner.duration_ms;
    }
    (ticker.travel() * 1000)
        .div_ceil(u64::from(speed.clamp(12, 100)))
        .clamp(1500, 45_000)
}

pub(super) struct Ticker {
    pub(super) embedded: u8,
    pub(super) still: bool,
    right: bool,
    size: (u32, u32),
    parts: Vec<Part>,
    width: u32,
    font: &'static str,
    px: u32,
    scale: u32,
    tint: Rgb,
}

struct Part {
    start: u32,
    width: u32,
    content: Content,
}

enum Content {
    Image(Vec<Pixel>),
    Text(Text),
}

struct Artwork<'a> {
    settings: &'a Value,
    primary: &'a Value,
    second: &'a Value,
    edge: u32,
    team: Rgb,
}

impl Artwork<'_> {
    fn draw_square(&self, key: &str, pixels: &mut [Pixel]) -> Result<()> {
        let s = self.settings;
        let sprite = match key {
            "badge" => Sprite::decode(&s[key])
                .unwrap_or_else(|| Sprite::shield(&crate::team(&s["team"], "?"), self.team)),
            "home_badge" | "away_badge" => Sprite::decode(&s[key]).unwrap_or_else(|| {
                let (name, side, color, fallback) = if key == "home_badge" {
                    ("home_name", "home", "home_color", BLUE)
                } else {
                    ("away_name", "away", "away_color", [255, 159, 115])
                };
                let name = s.get(name).unwrap_or(&s[side]);
                Sprite::shield(&crate::team(name, "?"), bytes(&s[color], fallback))
            }),
            "portrait" | "second_portrait" => {
                let player = match key {
                    "second_portrait" => self.second,
                    "portrait" if self.primary["role"] == "out" => &Value::Null,
                    _ => self.primary,
                };
                if let Some(photo) = Sprite::decode(&player["portrait"]) {
                    photo
                } else if self.draw_player_icon(pixels) {
                    return Ok(());
                } else {
                    let number = player["number"]
                        .as_str()
                        .filter(|s| s.len() <= 16)
                        .unwrap_or("");
                    Sprite::shirt(number, self.team)
                }
            }
            _ => bail!("Unknown ticker artwork"),
        };
        sprite.draw(pixels, self.edge, 0, 0, self.edge);
        Ok(())
    }

    fn draw_player_icon(&self, pixels: &mut [Pixel]) -> bool {
        let player = &self.settings["banner_icons"]["player"];
        let custom = |key: &str, len: usize| {
            player[key].as_array().is_some_and(|values| {
                values.len() == len && values.iter().all(|v| v.as_u64().is_some_and(|n| n <= 255))
            })
        };
        let edge = self.edge;
        if edge < 7 || player["role"] != "player_icon" || !(custom("icon", 7) || custom("color", 3))
        {
            return false;
        }
        let (bits, color) = event_icon(player, self.team);
        if bits.iter().all(|b| b & 127 == 0) {
            return false;
        }
        icon(pixels, edge, (0, 0, edge, edge), bits, color);
        true
    }
}

impl Ticker {
    pub(super) fn new(settings: &Value, (w, h): (u32, u32)) -> Result<Option<Self>> {
        let parts = settings.get("ticker_parts");
        let caption = match settings.get("ticker") {
            Some(v) => v.as_str().context("Expected ticker text")?,
            None => "",
        };
        ensure!(caption.chars().take(281).count() <= 280, "Ticker too long");
        if parts.is_none() && caption.trim().is_empty() {
            return Ok(None);
        }
        let cards = settings["cards"].as_array().context("Missing cards")?;
        ensure!((1..=4).contains(&cards.len()), "Invalid card count");
        let primary = cards.iter().position(|c| c["role"] == "in").unwrap_or(0);
        let second = cards
            .iter()
            .position(|c| c["role"] == "out")
            .unwrap_or(if primary == 0 { 1 } else { 0 });
        let art = Artwork {
            settings,
            primary: &cards[primary],
            second: cards.get(second).unwrap_or(&Value::Null),
            edge: w.min(h).min(16),
            team: team_color(settings),
        };
        let font = card_font(&settings["banner_font"]);
        let requested = settings["banner_size"].as_u64().unwrap_or(0).min(64) as u32;
        // Existing Tiny5 banners expand an eight-pixel mask by an integer factor.
        let (px, scale) = if font == "tiny5" && requested == 0 {
            (8, if w >= 32 && h >= 14 { 2 } else { 1 })
        } else {
            let px = if requested == 0 {
                let grid = match font {
                    "tiny" => 5,
                    "medium" => 7,
                    "arcade" => 12,
                    _ => 1,
                };
                let target = (h * 7 / 10).clamp(8, 64);
                ((target + grid / 2) / grid).max(1) * grid
            } else {
                requested
            };
            (px.min(h), 1)
        };
        let mut ticker = Self {
            embedded: 0,
            still: false,
            right: settings["banner_right"] == true,
            size: (w, h),
            parts: Vec::new(),
            width: 0,
            font,
            px,
            scale,
            tint: bytes(
                &settings["ticker_color"],
                bytes(&settings["name_color"], WHITE),
            ),
        };
        if let Some(parts) = parts {
            let parts = parts.as_array().context("Expected ticker parts")?;
            let portraits = ticker.inline(parts, &art)?;
            if settings["skip_portrait_cards"] == true {
                for (slot, index) in [primary, second].into_iter().enumerate() {
                    if let Some(player) = cards.get(index)
                        && !(slot == 0 && player["role"] == "out")
                        && portraits[slot]
                        && Sprite::decode(&player["portrait"]).is_some()
                    {
                        ticker.embedded |= 1 << index;
                    }
                }
            }
        } else {
            let gap = art.edge.div_ceil(8);
            ticker.image("badge", &art)?;
            ticker.width += gap;
            if ticker.image("icon", &art)? {
                ticker.width += gap;
            }
            ticker.text(caption.trim());
        }
        ticker.still = settings["banner_motion"] == "still"
            || (settings["banner_motion"] == "overflow" && ticker.width <= w);
        Ok(Some(ticker))
    }

    fn inline(&mut self, parts: &[Value], art: &Artwork<'_>) -> Result<[bool; 2]> {
        ensure!((1..=64).contains(&parts.len()), "Invalid ticker part count");
        let mut portraits = [false; 2];
        let mut chars = 0;
        let mut visible = false;
        let mut empty_icon = false;
        for part in parts {
            if let Some(value) = part.as_str() {
                chars += value.chars().take(281).count();
                ensure!(chars <= 280, "Ticker too long");
                visible |= !value.trim().is_empty();
                if !value.is_empty() {
                    self.text(value);
                }
                continue;
            }
            ensure!(
                part.as_object().is_some_and(|o| o.len() == 1),
                "Invalid ticker part"
            );
            if let Some(key) = part["art"].as_str() {
                if self.image(key, art)? {
                    visible = true;
                    if art.settings["banner_motion"] != "still" || self.width <= self.size.0 {
                        match key {
                            "portrait" => portraits[0] = true,
                            "second_portrait" => portraits[1] = true,
                            _ => {}
                        }
                    }
                } else {
                    empty_icon = true;
                }
            } else {
                let gap = part["gap"]
                    .as_u64()
                    .filter(|n| (1..=80).contains(n))
                    .context("Invalid ticker gap")?;
                self.width += gap as u32;
            }
        }
        if !visible && empty_icon {
            self.image("badge", art)?;
        } else {
            ensure!(visible, "Empty ticker");
        }
        Ok(portraits)
    }

    fn text(&mut self, value: &str) {
        let text = Text::styled(value, self.font, self.px);
        let width = text.width * self.scale;
        self.parts.push(Part {
            start: self.width,
            width,
            content: Content::Text(text),
        });
        self.width += width;
    }

    fn image(&mut self, key: &str, art: &Artwork<'_>) -> Result<bool> {
        let edge = art.edge;
        let (width, pixels) = if key == "icon" || key.starts_with("icon:") {
            let symbol = if let Some(name) = key.strip_prefix("icon:") {
                let data = &art.settings["banner_icons"][name];
                ensure!(
                    data.is_object() && !name.is_empty() && name.len() <= 32,
                    "Unknown banner icon"
                );
                data
            } else {
                art.primary
            };
            let (bits, color) = event_icon(symbol, art.team);
            let width = edge / 7 * 7;
            if width == 0 || bits.iter().all(|b| b & 127 == 0) {
                return Ok(false);
            }
            let mut pixels = vec![BLACK; (width * edge) as usize];
            icon(&mut pixels, width, (0, 0, width, edge), bits, color);
            (width, pixels)
        } else {
            let mut pixels = vec![BLACK; (edge * edge) as usize];
            art.draw_square(key, &mut pixels)?;
            (edge, pixels)
        };
        self.parts.push(Part {
            start: self.width,
            width,
            content: Content::Image(pixels),
        });
        self.width += width;
        Ok(true)
    }

    fn travel(&self) -> u64 {
        u64::from(self.size.0 + self.width)
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.parts.capacity() * size_of::<Part>()
            + self
                .parts
                .iter()
                .map(|p| match &p.content {
                    Content::Image(pixels) => pixels.capacity() * size_of::<Pixel>(),
                    Content::Text(text) => text.mask.capacity(),
                })
                .sum::<usize>()
    }

    pub(super) fn paint(&self, pixels: &mut [Pixel], elapsed: u64, duration: u64) {
        pixels.fill(BLACK);
        let (w, h) = self.size;
        // Distance measures the strip's left edge from the panel's right edge.
        let distance = if self.still {
            w - w.saturating_sub(self.width) / 2
        } else {
            let step = self.travel() * elapsed / (duration - 1);
            (if self.right {
                self.travel() - step
            } else {
                step
            }) as u32
        };
        for part in &self.parts {
            if part.start >= distance {
                break;
            }
            let left = (w + part.start).saturating_sub(distance);
            let skip = distance.saturating_sub(w + part.start);
            let count = part.width.saturating_sub(skip).min(w - left);
            if count == 0 {
                continue;
            }
            match &part.content {
                Content::Image(image) => {
                    let top = (h - image.len() as u32 / part.width) / 2;
                    for (row, source) in image.chunks_exact(part.width as usize).enumerate() {
                        let dst = ((top + row as u32) * w + left) as usize;
                        pixels[dst..dst + count as usize]
                            .copy_from_slice(&source[skip as usize..(skip + count) as usize]);
                    }
                }
                Content::Text(text) => self.paint_text(pixels, text, left, skip, count),
            }
        }
    }

    fn paint_text(&self, pixels: &mut [Pixel], text: &Text, left: u32, skip: u32, count: u32) {
        let (w, h) = self.size;
        let height = (text.height * self.scale).min(h);
        let top = (h - height) / 2;
        for row in 0..height {
            let y = row * text.height / height;
            let dst = ((top + row) * w + left) as usize;
            for col in 0..count {
                let x = (skip + col) / self.scale;
                let alpha = text.mask[(y * text.width + x) as usize];
                let [r, g, b] = self
                    .tint
                    .map(|c| ((u16::from(c) * u16::from(alpha) + 127) / 255) as u8);
                pixels[dst + col as usize] = [r, g, b, 255];
            }
        }
    }
}
