use super::{EventIcons, Rule};
use base64::{Engine, engine::general_purpose::STANDARD};
use pixel_stream::{
    Event, Kind, Provider,
    emotes::{Emotes, Lookup},
};
use serde_json::{Value, json};
use std::ops::Range;

pub(super) struct Formatted {
    pub text: String,
    pub spans: Vec<(Range<usize>, Field)>,
}

#[derive(Clone, Copy)]
pub(super) enum Field {
    Name,
    Message,
    Icon(&'static str),
    Gap,
}

pub(super) fn nickname(e: &Event) -> [u8; 3] {
    if let Some(rgb) = e.chatter.color {
        let peak = *rgb.iter().max().unwrap();
        if peak > 0 {
            return rgb.map(|value| {
                (u16::from(value) * u16::from(peak.max(192)) / u16::from(peak)) as u8
            });
        }
    }
    const COLORS: [[u8; 3]; 10] = [
        [255, 98, 133],
        [78, 236, 206],
        [255, 186, 60],
        [179, 133, 255],
        [125, 211, 255],
        [204, 255, 90],
        [255, 131, 64],
        [255, 109, 247],
        [80, 255, 126],
        [125, 148, 255],
    ];
    let name = e.name.to_lowercase();
    let identity = if e.chatter.user.is_empty() {
        &name
    } else {
        &e.chatter.user
    };
    let hash = identity
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    COLORS[hash as usize % COLORS.len()]
}

pub(super) fn lookup(e: &Event, rule: &Rule, cache: &mut Emotes, word: &str) -> Lookup {
    if word.is_empty()
        || e.provider == Provider::YouTube
        || (!matches!(e.provider, Provider::Chat | Provider::Twitch)
            && e.chatter.channel.is_empty())
    {
        return Lookup::Missing;
    }
    let id = e
        .chatter
        .emotes
        .iter()
        .find(|(code, _)| code == word)
        .map(|(_, id)| id.as_str());
    if id.is_some() && !rule.twitch_emotes {
        return Lookup::Missing;
    }
    cache.lookup(&e.chatter.channel, word, id, rule.third_party)
}

pub(super) fn loading(e: &Event, rule: &Rule, cache: &mut Emotes) -> bool {
    if rule.native || e.kind != Kind::Chat || !(rule.twitch_emotes || rule.third_party) {
        return false;
    }
    let mut pending = false;
    for word in e.message.split_whitespace().take(150) {
        pending |= matches!(lookup(e, rule, cache, word), Lookup::Pending);
    }
    pending
}

#[derive(Default)]
struct Line {
    runs: Vec<Value>,
    icons: Vec<Value>,
    ids: Vec<String>,
    frames: usize,
    pending: bool,
}

impl Line {
    fn text(&mut self, text: &str) {
        if !text.is_empty() {
            self.runs.push(json!({"text": text}));
        }
    }

    fn icon(&mut self, id: &str, frames: &[(u32, Vec<u8>)]) -> bool {
        let index = if let Some(i) = self.ids.iter().position(|k| k == id) {
            i
        } else {
            if self.icons.len() >= 16 || self.frames >= 480 || frames.is_empty() {
                return false;
            }
            let n = frames.len().min(480 - self.frames);
            self.frames += n;
            let icon: Vec<_> = frames[..n]
                .iter()
                .map(|(delay, data)| json!([delay, STANDARD.encode(data)]))
                .collect();
            self.icons.push(Value::Array(icon));
            self.ids.push(id.into());
            self.icons.len() - 1
        };
        self.runs.push(json!({"icon": index}));
        true
    }

    fn badge(&mut self, moderator: bool) {
        let rows = if moderator {
            [1, 3, 7, 14, 92, 56, 48, 72]
        } else {
            [0, 16, 56, 254, 124, 108, 198, 0]
        };
        let rgb = if moderator {
            [47, 249, 136]
        } else {
            [255, 209, 46]
        };
        let mut pixels = vec![0; 1024];
        for (i, p) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if rows[i / 32] & (128 >> ((i % 16) / 2)) != 0 {
                p[..3].copy_from_slice(&rgb);
                p[3] = 255;
            }
        }
        self.icon(if moderator { " mod" } else { " sub" }, &[(100, pixels)]);
    }

    fn message(&mut self, text: &str, e: &Event, rule: &Rule, cache: &mut Emotes) {
        let mut start = 0;
        let mut pos = 0;
        for chunk in text.split_inclusive(char::is_whitespace) {
            let word = chunk.trim_end();
            match lookup(e, rule, cache, word) {
                Lookup::Ready(icon) => {
                    self.text(&text[start..pos]);
                    start = pos;
                    if self.icon(word, &icon.frames) {
                        start += word.len();
                    }
                }
                Lookup::Pending => self.pending = true,
                Lookup::Missing => {}
            }
            pos += chunk.len();
        }
        self.text(&text[start..]);
    }
}

impl Formatted {
    pub fn decorate(
        &self,
        e: &Event,
        rule: &Rule,
        cache: &mut Emotes,
        settings: &mut Value,
        icons: &EventIcons,
    ) -> bool {
        let mut line = Line::default();
        let mut start = 0;
        let chat = e.kind == Kind::Chat && !rule.native;
        let mut artwork = false;
        for (range, field) in &self.spans {
            if range.start >= self.text.len() {
                break;
            }
            line.text(&self.text[start..range.start]);
            start = range.end.min(self.text.len());
            let text = &self.text[range.start..start];
            match field {
                Field::Icon(key) => {
                    let (bits, color) = icons.artwork(key);
                    line.runs.push(json!({"symbol": bits, "color": color}));
                    artwork = true;
                }
                Field::Gap => {
                    line.runs.push(json!({"spaces": text.len()}));
                    artwork = true;
                }
                Field::Name if chat => {
                    if rule.moderators && e.chatter.moderator {
                        line.badge(true);
                    }
                    if rule.subscribers && e.chatter.subscriber {
                        line.badge(false);
                    }
                    if rule.viewer_colors {
                        line.runs.push(json!({"text": text, "color": nickname(e)}));
                    } else {
                        line.text(text);
                    }
                }
                Field::Message if chat => line.message(text, e, rule, cache),
                _ => line.text(text),
            }
        }
        line.text(&self.text[start..]);
        if artwork || !line.icons.is_empty() || line.runs.iter().any(|r| r.get("color").is_some()) {
            settings["_runs"] = Value::Array(line.runs);
            settings["_icons"] = Value::Array(line.icons);
        }
        line.pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::Registry;
    #[test]
    fn only_name_fields_receive_badges_and_color() {
        let mut reg = Registry::default();
        pixel_sources::register(&mut reg).unwrap();
        let mut e = pixel_stream::sample(Provider::Twitch, Kind::Chat);
        e.chatter.moderator = true;
        e.chatter.subscriber = true;
        e.chatter.color = Some([0, 255, 50]);
        e.message = "Alex {name}".into();
        let mut rule = Rule {
            template: "{bericht} {naam}".into(),
            third_party: false,
            ..Default::default()
        };
        let settings = |r: &Rule| r.alert(&e, &reg).unwrap().scene.layers.remove(0).settings;
        let s = settings(&rule);
        assert_eq!(s["_runs"][0]["text"], "Alex {name}");
        assert_eq!(s["_runs"][4]["color"], json!([0, 255, 50]));
        assert_eq!(s["_icons"].as_array().unwrap().len(), 2);
        let source = reg.prepare("text", &s, (256, 16)).unwrap();
        let mut pixels = vec![[0; 4]; 256 * 16];
        source.paint(0, &mut pixels);
        for rgb in [[0, 255, 50], [47, 249, 136], [255, 209, 46], rule.color] {
            assert!(pixels.iter().any(|p| p[..3] == rgb && p[3] > 0), "{rgb:?}");
        }
        rule.moderators = false;
        rule.subscribers = false;
        rule.viewer_colors = false;
        assert!(settings(&rule).get("_runs").is_none());
    }
    #[test]
    fn stable_identity_color_survives_display_name_changes() {
        let mut e = pixel_stream::sample(Provider::Chat, Kind::Chat);
        e.chatter.user = "123".into();
        let first = nickname(&e);
        e.name = "Different".into();
        assert_eq!(nickname(&e), first);
    }
}
