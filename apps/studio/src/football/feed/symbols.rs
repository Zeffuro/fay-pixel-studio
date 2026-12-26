use super::commentary::KINDS;
use crate::{I18n, inspector};
use eframe::egui::{self, Color32, Sense, Ui, vec2};
use pixel_core::Scene;
use pixel_football::{
    archive::{Event, Kind, Match},
    cards, live,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod banner;
mod designs;
mod profile;
mod sample;
pub(in crate::football) use banner::Presentation;
pub(crate) use profile::MatchMessages;
pub(in crate::football) use sample::{Examples, Preview, PreviewMode, historical_score, sample};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Styles(BTreeMap<String, Style>);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Style {
    label: String,
    extra: String,
    template: String,
    banner_color: Option<[u8; 3]>,
    motion: banner::Motion,
    #[serde(skip_serializing_if = "Option::is_none")]
    font: Option<super::typeface::BannerType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    speed: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hold_ms: Option<u64>,
    right: bool,
    icon: Option<[u8; 7]>,
    color: Option<[u8; 3]>,
}

pub(in crate::football) fn category(event: &Event) -> &'static str {
    match event.kind {
        Kind::OwnGoal => "own_goal",
        Kind::Penalty => "scored_penalty",
        _ => match live::category(event) {
            "" => match event.code.as_str() {
                "kickoff" => "kickoff",
                "halftime" => "half",
                "end-regular-time" => "final",
                _ if event.detail.to_ascii_lowercase().starts_with("match ends")
                    || event
                        .detail
                        .to_ascii_lowercase()
                        .starts_with("second half ends") =>
                {
                    "final"
                }
                _ if event.period == 5 => "shootout",
                _ => "other",
            },
            key => key,
        },
    }
}

pub(in crate::football) fn replay_category(m: &Match, e: &Event) -> &'static str {
    event_category(&m.events, e)
}

pub(in crate::football) fn event_category(events: &[Event], e: &Event) -> &'static str {
    let key = category(e);
    if key == "final" && events.iter().any(|other| other.period > e.period.max(2)) {
        "extra_time"
    } else {
        key
    }
}

pub(crate) fn label(lang: &I18n, key: &str) -> String {
    match key {
        "goal" => lang.t("live-goals"),
        "player" => lang.t("var-player"),
        "kickoff" | "half" | "final" => lang.t(&format!("live-{key}")),
        _ => lang.t(&format!("live-play-{}", key.replace('_', "-"))),
    }
}

pub(in crate::football) fn kinds() -> impl Iterator<Item = &'static str> {
    ["goal", "own_goal", "scored_penalty"]
        .into_iter()
        .chain(KINDS)
        .chain(["kickoff", "half", "final"])
}

pub(in crate::football) fn replay_events(data: &Match) -> impl Iterator<Item = (usize, &Event)> {
    let period = data
        .events
        .iter()
        .map(|e| e.period)
        .max()
        .unwrap_or_default();
    let mut phases = BTreeSet::new();
    data.events
        .iter()
        .enumerate()
        .filter(move |(_, e)| match category(e) {
            "final" => {
                (e.period == period || (e.period == 0 && period <= 2)) && phases.insert("final")
            }
            phase @ ("kickoff" | "half") => phases.insert(phase),
            _ => true,
        })
}

pub(in crate::football) fn highlight_defaults() -> BTreeSet<&'static str> {
    kinds()
        .filter(|k| {
            !matches!(
                *k,
                "goal"
                    | "own_goal"
                    | "scored_penalty"
                    | "red"
                    | "yellow"
                    | "miss"
                    | "substitution"
                    | "var"
                    | "shootout"
            )
        })
        .collect()
}

pub(in crate::football) fn filters(
    ui: &mut Ui,
    lang: &I18n,
    data: &Match,
    hidden: &mut BTreeSet<&'static str>,
    compact: bool,
) {
    let mut totals = BTreeMap::new();
    let mut selected = 0;
    let mut count = 0;
    for (_, event) in replay_events(data) {
        let key = category(event);
        *totals.entry(key).or_insert(0) += 1;
        count += 1;
        selected += usize::from(!hidden.contains(key));
    }
    let title = format!("{}  ({selected}/{count})", lang.t("live-replay-filter"));
    egui::CollapsingHeader::new(title)
        .id_salt("replay-filter")
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for key in kinds() {
                    let caption = match totals.get(key) {
                        Some(n) => format!("{} ({n})", label(lang, key)),
                        None if key == "final" && !compact => lang.t("live-final"),
                        None => continue,
                    };
                    let mut show = !hidden.contains(key);
                    if ui.checkbox(&mut show, caption).changed() {
                        if show {
                            hidden.remove(key);
                        } else {
                            hidden.insert(key);
                        }
                    }
                }
                if ui.button(lang.t("theme-reset")).clicked() {
                    *hidden = if compact {
                        highlight_defaults()
                    } else {
                        BTreeSet::new()
                    };
                }
            });
        });
}

impl Styles {
    pub(crate) fn icon_names() -> impl Iterator<Item = &'static str> {
        kinds().chain(["player"])
    }

    pub(crate) fn icon_name(name: &str) -> Option<&'static str> {
        let name = match name {
            "vrije_trap" => "free_kick",
            "hoekschop" => "corner",
            "gele_kaart" => "yellow",
            "rode_kaart" => "red",
            "doelpunt" => "goal",
            "blessure" => "injury",
            "buitenspel" => "offside",
            "wissel" => "substitution",
            "aftrap" => "kickoff",
            "rust" => "half",
            "schot" => "shot",
            "strafschop" => "penalty",
            "eindstand" => "final",
            "blessuretijd" => "added_time",
            other => other,
        };
        Self::icon_names().find(|&key| key == name)
    }

    pub(crate) fn artwork(&self, name: &str) -> ([u8; 7], [u8; 3]) {
        let style = self.style(name);
        let (icon, color) = cards::symbol(icon_role(name), [103, 226, 255]);
        (
            style.and_then(|s| s.icon).unwrap_or(icon),
            style.and_then(|s| s.color).unwrap_or(color),
        )
    }

    fn style(&self, key: &str) -> Option<&Style> {
        match key {
            "scored_penalty" => self.0.get(key).or_else(|| self.0.get("goal")),
            _ => self.0.get(key),
        }
    }

    pub(in crate::football) fn event(&self, m: &Match, e: &Event, ms: u64) -> Scene {
        let mut scene = cards::event(m, e, ms);
        if let Some(style) = self.style(replay_category(m, e))
            && let Some(entries) = scene.layers[0].settings["cards"].as_array_mut()
        {
            for card in entries {
                if matches!(card["role"].as_str(), Some("assist" | "out" | "fouled")) {
                    continue;
                }
                if !style.label.trim().is_empty() {
                    card["label"] = style
                        .label
                        .trim()
                        .chars()
                        .take(24)
                        .collect::<String>()
                        .into();
                }
                if let Some(icon) = style.icon {
                    card["icon"] = icon.into();
                }
                if let Some(color) = style.color {
                    card["color"] = color.into();
                }
            }
        }
        scene
    }

    pub(in crate::football) fn ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        mut preview: Preview<'_>,
    ) -> Option<pixel_show::playback::Interrupt> {
        ui.collapsing(lang.t("live-symbols"), |ui| {
            ui.weak(lang.t("live-symbols-hint"));
            let id = ui.make_persistent_id("event-symbol");
            let all = kinds().collect::<Vec<_>>();
            let mut index = ui
                .data_mut(|d| d.get_temp::<usize>(id))
                .unwrap_or_default()
                .min(all.len() - 1);
            if let Some(next) = inspector::stepper(ui, lang, Some(index), all.len(), |ui, width| {
                egui::ComboBox::from_id_salt(id)
                    .width(width)
                    .selected_text(label(lang, all[index]))
                    .show_ui(ui, |ui| {
                        for (i, key) in all.iter().enumerate() {
                            ui.selectable_value(&mut index, i, label(lang, key));
                        }
                    });
            }) {
                index = next;
            }
            ui.data_mut(|d| d.insert_temp(id, index));
            let key = all[index];
            self.designs_ui(ui, lang, key, &mut preview);
            let original = self.0.get(key).cloned().unwrap_or_default();
            let mut style = original.clone();
            ui.push_id(key, |ui| style.ui(ui, lang, key, &preview));
            if style != original {
                if style == Style::default() {
                    self.0.remove(key);
                } else {
                    self.0.insert(key.into(), style);
                }
            }
            ui.collapsing(lang.t("live-player-icon"), |ui| {
                ui.weak(lang.t("live-player-icon-hint"));
                let mut player = self.0.get("player").cloned().unwrap_or_default();
                player.icon_ui(ui, lang, "player");
                if player == Style::default() {
                    self.0.remove("player");
                } else {
                    self.0.insert("player".into(), player);
                }
            });
            preview.draw(ui, lang, self, key)
        })
        .body_returned
        .flatten()
    }
}

fn icon_role(key: &str) -> &str {
    match key {
        "substitution" => "in",
        "scored_penalty" => "penalty",
        "player" => "player_icon",
        _ => key,
    }
}

impl Style {
    fn ui(&mut self, ui: &mut Ui, lang: &I18n, key: &str, preview: &Preview<'_>) {
        self.template_ui(ui, lang, key, preview);
        self.icon_ui(ui, lang, key);
    }

    fn icon_ui(&mut self, ui: &mut Ui, lang: &I18n, key: &str) {
        let (default_icon, default_color) = cards::symbol(icon_role(key), [103, 226, 255]);
        ui.horizontal(|ui| {
            let mut color = self.color.unwrap_or(default_color);
            let mut bits = self.icon.unwrap_or(default_icon);
            let (rect, response) = ui.allocate_exact_size(vec2(98., 98.), Sense::click_and_drag());
            if let Some(pos) = response
                .interact_pointer_pos()
                .filter(|p| rect.contains(*p))
            {
                let cell = (pos - rect.min) / 14.;
                let row = (cell.y as usize).min(6);
                let bit = 64 >> (cell.x as usize).min(6);
                if response.secondary_clicked()
                    || response.dragged_by(egui::PointerButton::Secondary)
                {
                    bits[row] &= !bit;
                    self.icon = Some(bits);
                } else if response.clicked() || response.dragged_by(egui::PointerButton::Primary) {
                    bits[row] |= bit;
                    self.icon = Some(bits);
                }
            }
            let [r, g, b] = color;
            for (y, row) in bits.iter().enumerate() {
                for x in 0..7 {
                    let pos = rect.min + vec2(x as f32, y as f32) * 14.;
                    let fill = if row & (64 >> x) != 0 {
                        Color32::from_rgb(r, g, b)
                    } else {
                        Color32::from_gray(9)
                    };
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(pos, vec2(13., 13.)),
                        1.,
                        fill,
                    );
                }
            }
            ui.vertical(|ui| {
                if key != "player" {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.label)
                            .char_limit(24)
                            .desired_width(f32::INFINITY)
                            .hint_text(lang.t("live-symbol-label")),
                    );
                }
                if inspector::edit_color(ui, lang, &mut color) {
                    self.color = Some(color);
                }
                ui.horizontal_wrapped(|ui| {
                    if key != "player" && ui.button(lang.t("live-symbol-clear")).clicked() {
                        self.icon = Some([0; 7]);
                    }
                    if ui.button(lang.t("live-icon-reset")).clicked() {
                        self.icon = None;
                        self.color = None;
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_core::{Canvas, Registry};

    #[test]
    fn custom_goal_is_identical_in_live_and_replay_and_keeps_assist() -> anyhow::Result<()> {
        let mut settings = super::super::commentary::Settings::default();
        let color = [113, 41, 237];
        settings.symbols.0.insert(
            "goal".into(),
            Style {
                label: "GOL".into(),
                icon: Some([64, 32, 16, 8, 4, 2, 1]),
                color: Some(color),
                ..Default::default()
            },
        );
        let saved = ron::to_string(&settings)?;
        let settings: super::super::commentary::Settings = ron::from_str(&saved)?;
        let m = Match::default();
        let e = Event {
            kind: Kind::Goal,
            player: "Kim".into(),
            assist: "Ali".into(),
            score: Some([2, 0]),
            ..Default::default()
        };
        let live = settings.card(&m.game, None, &e);
        let replay = settings.symbols.event(&m, &e, live.duration_ms);
        assert_eq!(live.scene, replay);
        let data = &replay.layers[0].settings["cards"];
        assert_eq!(data[0]["label"], "GOL");
        assert_eq!(data[1]["label"], "AST");
        assert!(data[1]["icon"].is_null());
        let mut registry = Registry::default();
        pixel_football::register(&mut registry)?;
        let mut canvas = Canvas::default();
        replay.prepare(&registry, (64, 16))?.render(0, &mut canvas);
        for y in 0..7 {
            for x in 0..7 {
                assert_eq!(canvas.rgb[64 * y + 17 + x] == color, x == y);
            }
        }
        assert_eq!(
            Styles::default().event(&m, &e, 4000),
            cards::event(&m, &e, 4000)
        );
        Ok(())
    }

    #[test]
    fn filters_distinguish_scores_from_awards_and_translate_each_category() {
        use crate::i18n::Language;
        let award = Event {
            code: "penalty-awarded".into(),
            ..Default::default()
        };
        assert_eq!(category(&award), "penalty");
        assert_eq!(
            category(&Event {
                kind: Kind::Penalty,
                ..award
            }),
            "scored_penalty"
        );
        for language in Language::ALL {
            let lang = I18n::new(language);
            for key in kinds() {
                let name = label(&lang, key);
                assert!(!name.is_empty() && !name.starts_with("live-"), "{key}");
            }
        }
    }
}
