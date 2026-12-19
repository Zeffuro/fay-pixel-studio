use pixel_core::{Layer, Registry, Scene};
use pixel_show::playback::Interrupt;
use pixel_stream::{Event, Kind, Provider};
use pixel_timeline::AlertPolicy;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(crate) type Rules = BTreeMap<String, Rule>;

pub(super) fn kinds(source: Provider) -> &'static [Kind] {
    use Kind::*;
    match source {
        Provider::Chat => &[Chat],
        Provider::Twitch => &[Chat, Sub, Gift, Bits],
        Provider::YouTube => &[Chat, Donation, Sub, Gift],
        Provider::Tipeee | Provider::Streamlabs => &[Donation, Sub, Gift, Bits],
        Provider::StreamElements => &[Donation, Chat, Sub, Gift, Bits],
    }
}

pub(super) fn route(source: Provider, kind: Kind) -> String {
    format!("{}.{}", provider(source), key(kind))
}

pub(super) fn migrate(rules: &mut Rules) {
    for rule in rules.values_mut() {
        if std::mem::take(&mut rule.wait) {
            rule.policy = AlertPolicy::WaitForCue;
        }
        if let Some(scene) = rule.intro.take() {
            rule.opening = super::intro::Intro::Scene(scene);
        }
    }
    for source in [Provider::Twitch, Provider::Tipeee, Provider::StreamElements] {
        for &kind in kinds(source) {
            if source == Provider::Tipeee && matches!(kind, Kind::Gift | Kind::Bits) {
                continue;
            }
            if let Some(old) = rules.get(key(kind)).cloned() {
                rules.entry(route(source, kind)).or_insert(old);
            }
        }
    }
    for kind in [
        Kind::Chat,
        Kind::Sub,
        Kind::Gift,
        Kind::Bits,
        Kind::Donation,
    ] {
        rules.remove(key(kind));
    }
}

pub(super) fn key(kind: Kind) -> &'static str {
    match kind {
        Kind::Chat => "chat",
        Kind::Sub => "sub",
        Kind::Gift => "gift",
        Kind::Bits => "bits",
        Kind::Donation => "donation",
    }
}

pub(super) fn provider(source: Provider) -> &'static str {
    match source {
        Provider::Chat | Provider::Twitch => "Twitch",
        Provider::Tipeee => "TipeeeStream",
        Provider::YouTube => "YouTube",
        Provider::Streamlabs => "Streamlabs",
        Provider::StreamElements => "StreamElements",
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Rule {
    pub viewer_colors: bool,
    pub moderators: bool,
    pub subscribers: bool,
    pub twitch_emotes: bool,
    pub third_party: bool,
    pub lettering: BTreeMap<String, Value>,
    pub enabled: bool,
    pub template: String,
    pub color: [u8; 3],
    pub native: bool,
    pub duration: u8,
    pub fit_pass: bool,
    pub prefix: String,
    pub min: f64,
    pub priority: u8,
    pub expiry: u16,
    #[serde(skip_serializing)]
    pub(super) wait: bool,
    pub policy: AlertPolicy,
    pub hold_during_match: bool,
    pub speed: u16,
    #[serde(skip_serializing)]
    pub(super) intro: Option<Scene>,
    pub(super) opening: super::intro::Intro,
    pub intro_ms: u64,
    pub trim_intro: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            viewer_colors: true,
            moderators: true,
            subscribers: true,
            twitch_emotes: true,
            third_party: true,
            lettering: Default::default(),
            enabled: false,
            template: String::new(),
            color: [233, 255, 247],
            native: false,
            duration: 8,
            fit_pass: false,
            prefix: String::new(),
            min: 0.,
            priority: 5,
            expiry: 30,
            wait: false,
            policy: AlertPolicy::Interrupt,
            hold_during_match: false,
            speed: 23,
            intro: None,
            opening: Default::default(),
            intro_ms: 3000,
            trim_intro: false,
        }
    }
}

impl Rule {
    pub fn applies(&self, e: &Event) -> bool {
        self.enabled
            && e.amount >= self.min
            && (e.kind != Kind::Chat || e.message.starts_with(&self.prefix))
    }

    #[cfg(test)]
    pub(super) fn text(&self, e: &Event) -> Option<String> {
        self.formatted(e).map(|f| f.text)
    }

    fn formatted(&self, e: &Event) -> Option<super::rich::Formatted> {
        super::template::format_alert(&self.template, e)
            .ok()
            .filter(|f| !f.text.trim().is_empty())
    }

    pub fn text_settings(&self, registry: &Registry) -> Value {
        let mut settings =
            json!({"color": self.color, "scroll": true, "speed": self.speed, "repeat": true});
        if let Some(d) = registry.get("text") {
            for f in &d.fields {
                if !matches!(f.key, "text" | "input" | "path" | "speed" | "color") {
                    settings[f.key] = self
                        .lettering
                        .get(f.key)
                        .unwrap_or_else(|| settings.get(f.key).unwrap_or(&d.defaults[f.key]))
                        .clone();
                }
            }
        }
        settings
    }

    #[cfg(test)]
    pub fn alert(&self, e: &Event, registry: &Registry) -> Option<Interrupt> {
        self.prepare(
            e,
            registry,
            &mut Default::default(),
            (64, 16),
            &Default::default(),
        )
        .map(|r| r.0)
    }

    pub fn prepare(
        &self,
        e: &Event,
        registry: &Registry,
        cache: &mut pixel_stream::emotes::Emotes,
        size: (u32, u32),
        icons: &super::EventIcons,
    ) -> Option<(Interrupt, bool)> {
        let formatted = self.formatted(e)?;
        let text = &formatted.text;
        let mut settings = self.text_settings(registry);
        settings["text"] = json!(text);
        let pending = formatted.decorate(e, self, cache, &mut settings, icons);
        let mut layer = Layer::new("text", settings);
        let mut duration_ms = u64::from(self.duration.clamp(1, 10)) * 1000;
        if self.native {
            (layer, duration_ms) = self.panel_alert(registry, size, layer, duration_ms);
        }
        if (self.native || self.fit_pass)
            && layer.kind == "text"
            && layer.settings["repeat"] == false
        {
            let minimum = if self.fit_pass { 0 } else { duration_ms };
            duration_ms = fit_scroll(registry, size, &mut layer, duration_ms, minimum)?;
        }
        Some((
            Interrupt {
                scene: Scene {
                    name: format!("{} / {}", provider(e.provider), e.name),
                    layers: vec![layer],
                },
                duration_ms,
                slot: None,
            },
            pending,
        ))
    }

    fn panel_alert(
        &self,
        registry: &Registry,
        size: (u32, u32),
        mut layer: Layer,
        duration: u64,
    ) -> (Layer, u64) {
        let once = layer.settings["repeat"] == false;
        let mut settings = json!({
            "text": layer.settings["text"],
            "foreground": self.color,
            "speed": 80,
            "native": true,
            "effect": "left"
        });
        if once {
            settings["single_pass"] = true.into();
        }
        let rich = layer.settings.get("_runs").is_some();
        if !rich
            && let Ok(source) = registry.prepare(pixel_sources::PANEL_TEXT, &settings, size)
            && let Some(ms) = source.duration_ms()
            && (!once || ms + CLEAR <= LIMIT)
        {
            let duration = match (once, self.fit_pass) {
                (true, true) => ms + CLEAR,
                (true, false) => duration.max(ms + CLEAR),
                _ => duration,
            };
            return (Layer::new(pixel_sources::PANEL_TEXT, settings), duration);
        }
        if !once && !rich {
            return (layer, duration);
        }
        // Hidden Built-in lettering can be wider than a complete panel alert.
        let speed = if rich { 56 } else { self.speed.clamp(1, 500) };
        let mut compact = json!({
            "text": layer.settings["text"], "color": self.color, "font": "hack",
            "size": size.1.min(12), "speed": speed,
            "ticker": true, "direction": "left", "repeat": !once
        });
        if rich {
            for key in ["_runs", "_icons"] {
                compact[key] = layer.settings[key].take();
            }
        }
        layer.settings = compact;
        (layer, duration)
    }
}

const LIMIT: u64 = 10_000;
const CLEAR: u64 = 240;

fn fit_scroll(
    registry: &Registry,
    size: (u32, u32),
    layer: &mut Layer,
    still: u64,
    minimum: u64,
) -> Option<u64> {
    for compact in [false, true] {
        if compact {
            layer.settings["size"] = size.1.min(12).into();
        }
        let Some(ms) = registry
            .prepare("text", &layer.settings, size)
            .ok()?
            .duration_ms()
        else {
            return Some(still);
        };
        let speed = layer.settings["speed"].as_u64().unwrap_or(23).clamp(1, 500);
        // Below 1000 px/s, rounding travel up to whole milliseconds adds less than a pixel.
        let pixels = ms.checked_sub(CLEAR)? * speed / 1000;
        let needed = (pixels * 1000).div_ceil(LIMIT - CLEAR).max(speed);
        if needed > 5000 {
            continue;
        }
        let speed = needed.min(500);
        let tempo = (needed * 100).div_ceil(speed);
        layer.settings["speed"] = speed.into();
        layer.tempo = tempo as u16;
        let travel = (pixels * 1000).div_ceil(speed);
        let duration = (travel * 100).div_ceil(tempo) + CLEAR;
        if duration <= LIMIT {
            return Some(duration.max(minimum));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_alert_lettering_is_literal_and_keeps_old_scroll_defaults() {
        let mut reg = Registry::default();
        pixel_sources::register(&mut reg).unwrap();
        let mut rule: Rule = ron::from_str(r#"(speed:34,template:"{message}")"#).unwrap();
        let settings = rule.text_settings(&reg);
        assert_eq!(settings["scroll"], true);
        assert_eq!(settings["repeat"], true);
        assert_eq!(settings["speed"], 34);
        rule.lettering.insert("font".into(), json!("tiny"));
        rule.lettering.insert("letter_spacing".into(), json!(-1));
        rule.lettering.insert("shadow".into(), json!(true));
        rule.lettering.insert("input".into(), json!("file"));
        let saved: Rule = ron::from_str(&ron::to_string(&rule).unwrap()).unwrap();
        let settings = saved.text_settings(&reg);
        assert_eq!(settings["font"], "tiny");
        assert_eq!(settings["letter_spacing"], -1);
        assert_eq!(settings["shadow"], true);
        assert!(settings.get("input").is_none());
    }

    #[test]
    fn chat_and_financial_rules_bound_and_escape_provider_text() {
        let mut e = pixel_stream::sample(Provider::Tipeee, Kind::Donation);
        e.message = "{naam}".into();
        let mut rule = Rule {
            enabled: true,
            min: 11.,
            template: "{{{bron}}} {bedrag:.2f} {currency} {bericht} {leeg:2}!".into(),
            ..Default::default()
        };
        assert!(!rule.applies(&e));
        assert_eq!(
            rule.text(&e).unwrap(),
            "{TipeeeStream} 10.00 EUR {naam}   !"
        );
        rule.min = 0.;
        rule.prefix = "!".into();
        assert!(rule.applies(&e));
        e.kind = Kind::Chat;
        assert!(!rule.applies(&e));
        for bad in ["{unknown}", "{leeg:81}", "{amount:.999f}", "}", "{"] {
            rule.template = bad.into();
            assert!(rule.text(&e).is_none());
        }
    }

    #[test]
    fn one_shot_alert_pads_the_packet_and_respects_the_interrupt_limit() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let event = pixel_stream::sample(Provider::Twitch, Kind::Sub);
        let mut r = Rule {
            native: true,
            duration: 1,
            template: "Een volledige voetbalmelding".into(),
            ..Default::default()
        };
        let width = r.template.chars().count();
        let looping = r.alert(&event, &registry).unwrap();
        let scene = looping.scene.prepare(&registry, (64, 16)).unwrap();
        assert_eq!(looping.duration_ms, 1000);
        assert_eq!(scene.native_text().unwrap().tiles.len(), width);
        r.lettering.insert("repeat".into(), json!(false));
        let alert = r.alert(&event, &registry).unwrap();
        let scene = alert.scene.prepare(&registry, (64, 16)).unwrap();
        let packet = pixel_bk_light::text_packet(scene.native_text().unwrap()).unwrap();
        assert_eq!(alert.duration_ms, (width as u64 + 8) * 144 + 240);
        assert!(usize::from(packet[15]) * 8 >= width * 8 + 144);
        let (tail, extra) = packet[29 + 20 * width..].as_chunks::<20>();
        assert!(extra.is_empty());
        assert!(tail.iter().all(|cell| cell[4..].iter().all(|b| *b == 0)));
        r.lettering.insert("letter_spacing".into(), json!(32));
        r.lettering.insert("size".into(), json!(256));
        for (size, last_native) in [((64, 16), 59), ((32, 32), 65), ((128, 16), 51)] {
            r.template = "A".repeat(last_native);
            let (alert, _) = r
                .prepare(
                    &event,
                    &registry,
                    &mut Default::default(),
                    size,
                    &Default::default(),
                )
                .unwrap();
            assert_eq!(alert.duration_ms, 67 * 144 + 240);
            assert_eq!(alert.scene.layers[0].kind, pixel_sources::PANEL_TEXT);
            for count in [last_native + 1, 200, 300] {
                r.template = "A".repeat(count);
                let (alert, _) = r
                    .prepare(
                        &event,
                        &registry,
                        &mut Default::default(),
                        size,
                        &Default::default(),
                    )
                    .unwrap();
                let scene = alert.scene.prepare(&registry, size).unwrap();
                assert!(scene.native_text().is_none());
                assert_eq!(alert.scene.layers[0].settings["ticker"], true);
                assert!(scene.suggested_duration_ms().unwrap() <= alert.duration_ms);
                assert!(alert.duration_ms <= 10_000);
            }
        }
        let size = (4096, 64);
        let (alert, _) = r
            .prepare(
                &event,
                &registry,
                &mut Default::default(),
                size,
                &Default::default(),
            )
            .unwrap();
        let scene = alert.scene.prepare(&registry, size).unwrap();
        assert!(alert.scene.layers[0].tempo > 100);
        assert!(scene.suggested_duration_ms().unwrap() <= alert.duration_ms);
    }

    #[test]
    fn stream_text_falls_back_to_built_in_for_large_native_messages() {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let event = pixel_stream::sample(Provider::Twitch, Kind::Sub);
        let mut r = Rule {
            native: true,
            template: "{name}".into(),
            ..Default::default()
        };
        for kind in [pixel_sources::PANEL_TEXT, "text"] {
            let alert = r.alert(&event, &registry).unwrap();
            assert_eq!(alert.scene.layers[0].kind, kind);
            alert.scene.prepare(&registry, (64, 16)).unwrap();
            r.template = "A".repeat(256);
        }
    }
}
