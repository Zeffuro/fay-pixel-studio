use crate::graphics::{BLACK, Pixel, Rect, Rgb, Sprite, Text, digits};
use anyhow::{Context, Result, ensure};
use pixel_core::{Source, validate_size};
use serde_json::Value;

mod ticker;
use ticker::Ticker;
pub use ticker::{ticker_ms, ticker_ms_for_size, ticker_pass_ms};
#[cfg(test)]
mod tests;

const WHITE: Rgb = [255; 3];
const GOLD: Rgb = [255, 230, 101];
const RED: Rgb = [255, 58, 64];
const GREEN: Rgb = [70, 255, 144];
const BLUE: Rgb = [103, 226, 255];

pub fn symbol(role: &str, team: Rgb) -> ([u8; 7], Rgb) {
    match role {
        "goal" | "shot" => ([20, 62, 99, 65, 99, 62, 20], GREEN),
        "own_goal" => ([20, 62, 99, 65, 99, 62, 20], RED),
        "penalty" => ([62, 33, 33, 62, 32, 32, 32], GOLD),
        "miss" => ([65, 34, 20, 8, 20, 34, 65], RED),
        "yellow" => ([62, 62, 62, 62, 62, 62, 62], GOLD),
        "red" => ([62, 62, 62, 62, 62, 62, 62], RED),
        "in" => ([8, 28, 62, 107, 8, 8, 8], GREEN),
        "out" => ([8, 8, 8, 107, 62, 28, 8], RED),
        "assist" => ([0, 4, 2, 127, 2, 4, 0], BLUE),
        "kickoff" => ([32, 48, 56, 60, 56, 48, 32], GREEN),
        "half" => ([54, 54, 54, 54, 54, 54, 54], GOLD),
        "final" => ([127, 85, 106, 85, 106, 64, 64], WHITE),
        "save" => ([8, 42, 42, 107, 62, 62, 28], BLUE),
        "shootout" => ([127, 65, 65, 73, 65, 65, 127], GOLD),
        "var" => ([127, 65, 65, 65, 127, 8, 62], [210, 146, 255]),
        "added_time" | "extra_time" => ([28, 42, 73, 77, 65, 34, 28], RED),
        "injury" => ([28, 28, 127, 127, 127, 28, 28], RED),
        "corner" | "offside" => ([62, 60, 56, 32, 32, 32, 32], GOLD),
        "foul" | "fouled" | "free_kick" => ([8, 28, 28, 8, 8, 0, 8], GOLD),
        "other" => ([8, 0, 24, 8, 8, 8, 28], team),
        "player_icon" => ([28, 62, 62, 28, 0, 62, 127], [175, 199, 220]),
        _ => ([0; 7], team),
    }
}

fn card_font(value: &Value) -> &'static str {
    pixel_sources::CLOCK_FONTS[1..]
        .iter()
        .find_map(|&(id, _)| (value == id).then_some(id))
        .unwrap_or("tiny5")
}

fn display_name(name: &str, mode: &str, room: u32, font: &str) -> Text {
    let px = match font {
        "tiny" => 5,
        "medium" => 7,
        "arcade" => 12,
        _ => 8,
    };
    let render = |text: &str| Text::styled(text, font, px);
    let full = render(name);
    let words: Vec<_> = name.split_whitespace().collect();
    if words.len() < 2 || mode == "full" {
        return full;
    }
    let mut tail = words.len() - 1;
    while tail > 1
        && matches!(
            words[tail - 1].to_ascii_lowercase().as_str(),
            "van" | "de" | "den" | "der" | "da" | "dos" | "del" | "di" | "von" | "ter" | "ten"
        )
    {
        tail -= 1;
    }
    let surname = words[tail..].join(" ");
    if mode == "surname" {
        return render(&surname);
    }
    if mode != "initial" && full.width <= room {
        return full;
    }
    let initial = render(&format!("{}. {surname}", words[0].chars().next().unwrap()));
    if mode == "initial" || initial.width <= room {
        initial
    } else {
        render(&surname)
    }
}

struct Line {
    rect: Rect,
    text: Text,
    tint: Rgb,
}

impl Line {
    fn travel(&self) -> u32 {
        self.text.width.saturating_sub(self.rect.2)
    }

    fn paint(&self, pixels: &mut [Pixel], stride: u32, elapsed: u64, duration: u64) {
        let hold = 350.min(duration / 5);
        let moving = duration - 2 * hold;
        let progress = elapsed.saturating_sub(hold).min(moving);
        let offset = u64::from(self.travel()) * progress / moving;
        self.text
            .draw(pixels, stride, self.rect, self.tint, offset as u32);
    }
}

struct Card {
    base: Vec<Pixel>,
    head: Line,
    body: Line,
}

struct Layout {
    picture: (u32, u32, u32),
    head: Rect,
    body: Rect,
}

impl Layout {
    fn new((w, h): (u32, u32)) -> Self {
        if 2 * w >= 3 * h {
            let edge = (w / 4).min(h);
            let start = (edge + 1).min(w.saturating_sub(1));
            // Tiny5 accents plus descenders can fill nine rows.
            let split = if h == 16 { 7 } else { h / 2 };
            Self {
                picture: (0, (h - edge) / 2, edge),
                head: (start, 0, w - start, split),
                body: (start, split, w - start, h - split),
            }
        } else if 2 * h >= 3 * w {
            let edge = w.min(h / 3);
            let split = edge + (h - edge) * 2 / 3;
            Self {
                picture: ((w - edge) / 2, 0, edge),
                head: (0, edge, w, split - edge),
                body: (0, split, w, h - split),
            }
        } else {
            let split = 2 * h / 3;
            let edge = split.min(w / 2);
            Self {
                picture: (0, (split - edge) / 2, edge),
                head: (edge, 0, w - edge, split),
                body: (0, split, w, h - split),
            }
        }
    }
}

fn icon(pixels: &mut [Pixel], w: u32, area: Rect, bits: [u8; 7], tint: Rgb) {
    let (x, y, width, height) = area;
    let [r, g, b] = tint;
    let scale = width.min(height) / 7;
    let x = x + (width - 7 * scale) / 2;
    let y = y + (height - 7 * scale) / 2;
    for row in 0..7 * scale {
        for col in 0..7 * scale {
            if bits[(row / scale) as usize] & (64 >> (col / scale)) != 0 {
                pixels[((y + row) * w + x + col) as usize] = [r, g, b, 255];
            }
        }
    }
}

fn bytes<const N: usize>(value: &Value, fallback: [u8; N]) -> [u8; N] {
    let Some(items) = value.as_array().filter(|a| a.len() == N) else {
        return fallback;
    };
    let mut result = [0; N];
    for (byte, item) in result.iter_mut().zip(items) {
        let Some(n) = item.as_u64().and_then(|n| u8::try_from(n).ok()) else {
            return fallback;
        };
        *byte = n;
    }
    result
}

fn event_icon(data: &Value, team: Rgb) -> ([u8; 7], Rgb) {
    let (bits, tint) = symbol(data["role"].as_str().unwrap_or_default(), team);
    (bytes(&data["icon"], bits), bytes(&data["color"], tint))
}

fn team_color(settings: &Value) -> Rgb {
    let away = settings["away"] == true;
    let fallback = if settings["club_id"] == "142" {
        [255, 50, 59]
    } else if away {
        [255, 159, 115]
    } else {
        BLUE
    };
    bytes(
        &settings[if away { "away_color" } else { "home_color" }],
        fallback,
    )
}

fn heading(
    pixels: &mut [Pixel],
    w: u32,
    area: Rect,
    data: &Value,
    team: Rgb,
    badge: Option<&Sprite>,
    clock: &str,
) -> Line {
    let (mut x, mut y, mut width, mut height) = area;
    let role = data["role"].as_str().unwrap_or_default();
    let (bits, tint) = event_icon(data, team);
    let title = data["label"].as_str().unwrap_or_default();
    let number = data["number"].as_str().unwrap_or_default();
    let stack = height >= 14 && width < 30;
    if stack {
        let top = height / 2;
        if role == "info"
            && bits == [0; 7]
            && let Some((period, minutes)) = title.split_once(" +")
            && matches!(period, "1H" | "2H" | "ET1" | "ET2")
            && minutes.ends_with('m')
        {
            let first = Text::new(period);
            let second = Text::new(&format!("+{}", minutes.trim_end_matches('m')));
            if first.width <= width && second.width <= width {
                first.draw(pixels, w, (x, y, width, top), tint, 0);
                return Line {
                    rect: (x, y + top, width, height - top),
                    text: second,
                    tint: GOLD,
                };
            }
        }
        let edge = if bits != [0; 7] && width >= 8 { 8 } else { 0 };
        let icon_width = if clock.is_empty() && role != "player" {
            width
        } else {
            edge
        };
        icon(pixels, w, (x, y, icon_width, top), bits, tint);
        if role == "player" {
            digits(pixels, w, (x, y, width, top), number, GOLD);
        } else {
            digits(pixels, w, (x + edge, y, width - edge, top), clock, WHITE);
        }
        y += top;
        height -= top;
    } else {
        if bits != [0; 7] && width > 10 && height >= 7 {
            let size = (height / 7 * 7).min((width / 4).max(7));
            icon(pixels, w, (x, y, size, height), bits, tint);
            x += size + 2;
            width -= size + 2;
        }
        if role == "player" && !number.is_empty() && width >= 20 {
            let n = (number.len() as u32 * 4 + 1).min(width / 2);
            digits(pixels, w, (x + width - n, y, n, height), number, GOLD);
            width -= n + 1;
        }
    }
    let title = if !stack && !clock.is_empty() {
        format!("{clock}' {title}")
    } else {
        title.into()
    };
    let text = Text::new(&title);
    if let Some(badge) = badge
        && width >= 30
        && height >= 7
        && text.width + 10 <= width
    {
        let size = height.min(width / 4);
        badge.draw(pixels, w, x + width - size, y, size);
        width -= size + 1;
    }
    Line {
        rect: (x, y, width, height),
        text,
        tint,
    }
}

impl Card {
    fn new(size: (u32, u32), settings: &Value, data: &Value) -> Self {
        let (w, h) = size;
        let mut layout = Layout::new(size);
        let mut base = vec![BLACK; (w * h) as usize];
        let mut clock = data["clock"]
            .as_str()
            .unwrap_or_default()
            .trim_end_matches(['\'', '′', '’']);
        let (left, _, width, height) = layout.head;
        if left > 0
            && width < 30
            && height >= 20
            && data["role"] != "player"
            && clock.len() as u32 * 4 > width.saturating_sub(8) + 1
        {
            digits(&mut base, w, (0, 0, w, 5), clock, WHITE);
            clock = "";
            let edge = (height - 6).min(left);
            layout.picture = ((left - edge) / 2, 6, edge);
            layout.head = (left, 6, width, height - 6);
        }
        let team = team_color(settings);
        let (x, y, edge) = layout.picture;
        let banner = data["banner"] == true || data["role"] == "info";
        let mut badge = Sprite::decode(&settings["badge"]);
        let number = data["number"].as_str().unwrap_or_default();
        let portrait = Sprite::decode(&data["portrait"]);
        let name = data["name"].as_str().unwrap_or_default();
        let mut rect = layout.body;
        if banner {
            badge
                .take()
                .unwrap_or_else(|| Sprite::shield(&crate::team(&settings["team"], "?"), team))
                .draw(&mut base, w, x, y, edge);
        } else {
            if portrait.is_some() && !number.is_empty() && data["role"] != "player" && rect.2 >= 16
            {
                let width = (number.len() as u32 * 4).min(rect.2 / 2);
                digits(&mut base, w, (rect.0, rect.1, width, rect.3), number, GOLD);
                rect.0 += width + 1;
                rect.2 -= width + 1;
            }
            portrait
                .unwrap_or_else(|| Sprite::shirt(number, team))
                .draw(&mut base, w, x, y, edge);
        }
        let head = heading(&mut base, w, layout.head, data, team, badge.as_ref(), clock);
        let body = Line {
            rect,
            text: if banner {
                Text::new(name)
            } else {
                let style = settings["name_style"].as_str().unwrap_or("auto");
                let mut text =
                    display_name(name, style, rect.2, card_font(&settings["player_font"]));
                if style == "compact" && text.width > rect.2 && rect.2 > 0 {
                    let mask =
                        image::GrayImage::from_raw(text.width, text.height, text.mask).unwrap();
                    text.width = rect.2;
                    text.mask = image::imageops::resize(
                        &mask,
                        text.width,
                        text.height,
                        image::imageops::FilterType::Triangle,
                    )
                    .into_raw();
                }
                text
            },
            tint: bytes(&settings["name_color"], WHITE),
        };
        Self { base, head, body }
    }
}

struct Sequence {
    cards: Vec<Card>,
    width: u32,
    card_ms: u64,
    ticker: Option<Ticker>,
    panel: Option<ticker::native::Banner>,
    duration_ms: u64,
}

impl Source for Sequence {
    fn native_text(&self) -> Option<&pixel_core::NativeText> {
        self.panel.as_ref().map(|p| &p.text)
    }

    fn retained_bytes(&self) -> usize {
        self.cards.capacity() * size_of::<Card>()
            + self.panel.as_ref().map_or(0, |p| p.retained_bytes())
            + self.ticker.as_ref().map_or(0, Ticker::retained_bytes)
            + self
                .cards
                .iter()
                .map(|card| {
                    card.base.capacity() * size_of::<Pixel>()
                        + card.head.text.mask.capacity()
                        + card.body.text.mask.capacity()
                })
                .sum::<usize>()
    }

    fn always_opaque(&self) -> bool {
        true
    }

    fn animated(&self) -> bool {
        self.ticker
            .as_ref()
            .is_some_and(|t| !t.still || self.card_ms > 0)
            || self.cards.len() > 1
            || self
                .cards
                .first()
                .is_some_and(|card| card.head.travel() > 0 || card.body.travel() > 0)
    }

    fn duration_ms(&self) -> Option<u64> {
        Some(self.duration_ms)
    }

    fn holds_last_frame(&self) -> bool {
        true
    }

    fn paint(&self, ms: u64, pixels: &mut [Pixel]) {
        let ms = ms.min(self.duration_ms - 1);
        if let Some(banner) = &self.panel {
            banner.paint(ms, pixels);
            return;
        }
        if ms >= self.card_ms
            && let Some(ticker) = &self.ticker
        {
            ticker.paint(pixels, ms - self.card_ms, self.duration_ms - self.card_ms);
            return;
        }
        let time = ms * self.cards.len() as u64;
        let card = &self.cards[(time / self.card_ms) as usize];
        pixels.copy_from_slice(&card.base);
        for line in [&card.head, &card.body] {
            line.paint(pixels, self.width, time % self.card_ms, self.card_ms);
        }
    }
}

pub fn prepare(settings: &Value, size: (u32, u32)) -> Result<Box<dyn Source>> {
    validate_size(size)?;
    let cards = settings["cards"].as_array().context("Missing cards")?;
    ensure!((1..=4).contains(&cards.len()), "Invalid card count");
    for card in cards {
        ensure!(
            card["name"]
                .as_str()
                .is_some_and(|s| s.chars().count() <= 180)
                && card["label"].as_str().unwrap_or_default().chars().count() <= 80
                && card["clock"].as_str().unwrap_or_default().len() <= 64
                && card["number"].as_str().unwrap_or_default().chars().count() <= 4,
            "Invalid card"
        );
    }
    let duration_ms = settings["duration_ms"]
        .as_u64()
        .unwrap_or(3600)
        .clamp(100, 3_600_000);
    let ticker = Ticker::new(settings, size)?;
    let card_ms = if ticker.is_some() {
        let intro = settings
            .get("card_ms")
            .map_or(Some(0), Value::as_u64)
            .context("Invalid card duration")?;
        ensure!(intro < duration_ms - 1, "No time for ticker");
        intro
    } else {
        duration_ms
    };
    let hidden = ticker.as_ref().map_or(0, |t| t.embedded);
    let cards = if card_ms == 0 {
        Vec::new()
    } else {
        cards
            .iter()
            .enumerate()
            .filter(|(i, _)| hidden & (1 << i) == 0)
            .map(|(_, card)| Card::new(size, settings, card))
            .collect()
    };
    let card_ms = if cards.is_empty() { 0 } else { card_ms };
    let panel = settings["panel_banner_speed"]
        .as_u64()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|_| card_ms == 0)
        .and_then(|speed| ticker.as_ref()?.panel_banner(speed))
        .filter(|p| p.duration_ms == duration_ms);
    Ok(Box::new(Sequence {
        cards,
        width: size.0,
        card_ms,
        ticker,
        panel,
        duration_ms,
    }))
}
