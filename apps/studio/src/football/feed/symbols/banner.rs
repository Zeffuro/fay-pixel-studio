use super::*;
use pixel_show::playback::Interrupt;
use serde_json::Value;

pub(super) mod template;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Motion {
    #[default]
    Always,
    Overflow,
    Still,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Mode {
    #[default]
    Cards,
    Ticker,
    Both,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::football) struct Presentation {
    pub(in crate::football) lettering: crate::football::feed::Lettering,
    #[serde(skip)]
    pub(in crate::football) size: Option<(u32, u32)>,
    pub(in crate::football) all_stats: bool,
    mode: Mode,
    panel_banner: bool,
    skip_duplicates: bool,
    speed: u32,
}

impl Default for Presentation {
    fn default() -> Self {
        Self {
            mode: Mode::Cards,
            panel_banner: false,
            skip_duplicates: true,
            speed: 38,
            lettering: Default::default(),
            size: None,
            all_stats: false,
        }
    }
}

impl Presentation {
    pub(super) fn show_banners(&mut self) {
        if self.mode == Mode::Cards {
            self.mode = Mode::Ticker;
        }
    }

    pub(super) fn same_mode(&self, other: &Self) -> bool {
        self.mode == other.mode
    }

    pub(in crate::football) fn scrolling(&self) -> bool {
        self.mode != Mode::Cards
    }

    pub(in crate::football) fn replay_hold_ms(&self) -> u64 {
        let rate = u64::from(self.speed.clamp(12, 100));
        ((85_000 + rate / 2) / rate).clamp(1250, 5000)
    }

    pub(in crate::football) fn replay_cue(
        &self,
        styles: &Styles,
        m: &Match,
        e: &Event,
        score: [u8; 2],
        default_ms: u64,
    ) -> Interrupt {
        let ms = if self.scrolling() {
            self.replay_hold_ms()
        } else {
            default_ms
        };
        let mut cue = self.cue(styles, m, e, score, ms, false);
        if self.mode == Mode::Both {
            let v = &mut cue.scene.layers[0].settings;
            let count = v["cards"].as_array().map_or(1, Vec::len).clamp(1, 4) as u64;
            let extra = (ms * (count - 1)).min(60_000 - cue.duration_ms);
            cue.duration_ms += extra;
            v["card_ms"] = (ms + extra).into();
            v["duration_ms"] = cue.duration_ms.into();
        }
        cue
    }

    pub(in crate::football) fn ui(&mut self, ui: &mut Ui, lang: &I18n, live: bool, lineup: bool) {
        ui.horizontal_wrapped(|ui| {
            for (mode, key) in [
                (Mode::Cards, "cards"),
                (Mode::Ticker, "banner"),
                (Mode::Both, "both"),
            ] {
                ui.selectable_value(&mut self.mode, mode, lang.t(&format!("live-show-{key}")));
            }
            if self.mode != Mode::Cards {
                if !live {
                    for (rate, key) in [
                        (23, "archive-slow"),
                        (38, "archive-normal"),
                        (48, "archive-fast"),
                    ] {
                        ui.selectable_value(&mut self.speed, rate, lang.t(key));
                    }
                }
                ui.add(
                    egui::DragValue::new(&mut self.speed)
                        .range(12..=100)
                        .suffix(" px/s"),
                )
                .on_hover_text(lang.t("live-banner-rate"));
            }
        });
        if self.mode == Mode::Both && !lineup {
            ui.checkbox(
                &mut self.skip_duplicates,
                lang.t("live-banner-skip-portraits"),
            );
        }
        if self.mode == Mode::Ticker {
            ui.checkbox(&mut self.panel_banner, lang.t("live-banner-panel"))
                .on_hover_text(lang.t("live-banner-panel-tip"));
            if self.panel_banner && (self.speed > 50 || self.size.is_some_and(|s| s != (64, 16))) {
                ui.weak(lang.t("live-banner-rendered"));
            }
        }
        if live && self.mode != Mode::Cards {
            ui.weak(lang.t("live-banner-hint"));
        }
    }

    pub(in crate::football) fn stats_ui(&mut self, ui: &mut Ui, lang: &I18n) {
        if self.scrolling() {
            ui.checkbox(&mut self.all_stats, lang.t("live-report-all-stats"))
                .on_hover_text(lang.t("live-report-all-stats-hint"));
        }
    }

    pub(in crate::football) fn cue(
        &self,
        styles: &Styles,
        m: &Match,
        e: &Event,
        score: [u8; 2],
        ms: u64,
        live: bool,
    ) -> Interrupt {
        let mut scene = styles.event(m, e, ms);
        self.lettering.apply(&mut scene);
        let mut duration_ms = ms;
        if self.mode != Mode::Cards {
            let v = &mut scene.layers[0].settings;
            let style = styles
                .style(replay_category(m, e))
                .cloned()
                .unwrap_or_default();
            if let Some(font) = style.font {
                font.write(v);
            }
            let (text, parts) = caption(&style, m, e, score, v);
            v["ticker"] = text.into();
            if style.motion != Motion::Always {
                v["banner_motion"] = serde_json::json!(style.motion);
                v["banner_hold_ms"] = style.hold_ms.unwrap_or(ms).clamp(100, 45_000).into();
            }
            if style.right {
                v["banner_right"] = true.into();
            }
            if let Some(color) = style.banner_color {
                v["ticker_color"] = color.into();
            }
            if let Some(mut parts) = parts {
                if v["cards"][0]["role"] == "info" {
                    for part in &mut parts {
                        if part["art"] == "icon" {
                            part["art"] = format!("icon:{}", replay_category(m, e)).into();
                        }
                    }
                }
                if self.mode == Mode::Both && self.skip_duplicates {
                    v["skip_portrait_cards"] = true.into();
                }
                styles.attach_parts(v, m, parts);
            }
            let card_ms = match (self.mode, live) {
                (Mode::Both, true) => ms.min(6000),
                (Mode::Both, false) => ms,
                _ => 0,
            };
            let speed = match style.speed {
                Some(rate) if !live => (rate.clamp(12, 100) * self.speed.clamp(12, 100) + 19) / 38,
                Some(rate) => rate,
                None => self.speed,
            };
            let banner_ms = self.banner_ms(v, speed.clamp(12, 100));
            duration_ms = (card_ms + banner_ms).min(if live { 10000 } else { 60000 });
            v["card_ms"] = card_ms.into();
            v["duration_ms"] = duration_ms.into();
        }
        Interrupt {
            scene,
            duration_ms,
            slot: None,
        }
    }
}

impl Styles {
    fn attach_parts(&self, v: &mut Value, m: &Match, parts: Vec<Value>) {
        if let Some(player) = self.style("player")
            && (player.icon.is_some() || player.color.is_some())
            && parts
                .iter()
                .any(|part| matches!(part["art"].as_str(), Some("portrait" | "second_portrait")))
        {
            v["banner_icons"]["player"] = serde_json::json!({
                "role": "player_icon", "icon": player.icon, "color": player.color
            });
        }
        for part in &parts {
            if let Some(name) = part["art"].as_str().and_then(|k| k.strip_prefix("icon:")) {
                let style = self.style(name);
                v["banner_icons"][name] = serde_json::json!({
                    "role": icon_role(name),
                    "icon": style.and_then(|s| s.icon),
                    "color": style.and_then(|s| s.color)
                });
            }
        }
        for (prefix, name, id) in [
            ("home", &m.game.home, &m.game.home_id),
            ("away", &m.game.away, &m.game.away_id),
        ] {
            let key = format!("{prefix}_badge");
            if parts.iter().any(|part| part["art"] == key) {
                v[format!("{prefix}_name")] = name.clone().into();
                v[format!("{prefix}_id")] = id.clone().into();
            }
        }

        v["ticker_parts"] = parts.into();
    }
}

impl Presentation {
    fn banner_ms(&self, v: &mut Value, speed: u32) -> u64 {
        if self.prefers_panel() {
            v["panel_banner_speed"] = speed.into();
        }
        cards::ticker_ms_for_size(v, speed, self.size.unwrap_or((64, 16)))
    }

    pub(super) fn prefers_panel(&self) -> bool {
        self.panel_banner && self.mode == Mode::Ticker
    }

    pub(in crate::football) fn banner_only(&self) -> bool {
        self.mode == Mode::Ticker
    }

    pub(in crate::football) fn report_line(
        &self,
        styles: &Styles,
        m: &Match,
        mut scene: Scene,
        parts: Vec<Value>,
    ) -> Interrupt {
        self.lettering.apply(&mut scene);
        let v = &mut scene.layers[0].settings;
        styles.attach_parts(v, m, parts);
        let duration_ms = self.banner_ms(v, self.speed);
        v["card_ms"] = 0.into();
        v["duration_ms"] = duration_ms.into();
        Interrupt {
            scene,
            duration_ms,
            slot: None,
        }
    }
}

const FIELDS: [&str; 18] = [
    "clock",
    "event",
    "team",
    "home",
    "away",
    "number",
    "player",
    "other_number",
    "second",
    "assist",
    "score",
    "detail",
    "period",
    "added",
    "home_score",
    "away_score",
    "fouled",
    "extra",
];

impl Style {
    fn overrides_ui(&mut self, ui: &mut Ui, lang: &I18n, preview: &Preview<'_>) {
        let mut custom = self.font.is_some();
        if ui
            .checkbox(&mut custom, lang.t("live-event-font"))
            .changed()
        {
            self.font = custom.then(|| preview.presentation.lettering.banner());
        }
        if let Some(font) = &mut self.font {
            font.ui(ui, lang);
        }
        if self.motion != Motion::Still {
            ui.horizontal_wrapped(|ui| {
                let mut custom = self.speed.is_some();
                if ui
                    .checkbox(&mut custom, lang.t("live-event-rate"))
                    .changed()
                {
                    self.speed = custom.then_some(if preview.mode == PreviewMode::Live {
                        preview.presentation.speed
                    } else {
                        38
                    });
                }
                if let Some(rate) = &mut self.speed {
                    ui.add(egui::DragValue::new(rate).range(12..=100).suffix(" px/s"))
                        .on_hover_text(lang.t("live-banner-rate"));
                }
            });
        }
        if self.motion != Motion::Always {
            ui.horizontal_wrapped(|ui| {
                let mut custom = self.hold_ms.is_some();
                if ui
                    .checkbox(&mut custom, lang.t("live-event-hold"))
                    .changed()
                {
                    self.hold_ms = custom.then_some(preview.dwell);
                }
                if let Some(ms) = &mut self.hold_ms {
                    let mut seconds = *ms as f64 / 1000.;
                    if ui
                        .add(
                            egui::DragValue::new(&mut seconds)
                                .range(0.1..=45.0)
                                .speed(0.1)
                                .max_decimals(3)
                                .suffix(" s"),
                        )
                        .changed()
                    {
                        *ms = (seconds * 1000.).round() as u64;
                    }
                }
            });
        }
    }

    pub(super) fn template_ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        event: &str,
        preview: &Preview<'_>,
    ) {
        let draft = egui::Id::new(("football-template", event));
        crate::alert_template::edit(
            ui,
            draft,
            lang,
            &mut self.template,
            template::validate,
            |ui, text| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(lang.t("live-banner-text"));
                    if text.is_empty() && ui.small_button(lang.t("live-banner-example")).clicked() {
                        *text = template::example(event, lang.dutch());
                    }
                    if ui
                        .add_enabled(
                            !text.is_empty(),
                            egui::Button::new(lang.t("live-clear-text")).small(),
                        )
                        .clicked()
                    {
                        text.clear();
                    }
                });
                let cursor = crate::alert_template::Insertion::show(
                    ui,
                    text,
                    &lang.t("live-banner-auto"),
                    500,
                );
                let mut picked = None;
                ui.collapsing(lang.t("live-banner-fields"), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for key in FIELDS.into_iter().chain(template::ART).chain([
                            "player:.12",
                            "home_score:02d",
                            "away_score:02d",
                        ]) {
                            let token = format!("{{{key}}}");
                            if ui
                                .add_enabled(
                                    token.len() <= cursor.room,
                                    egui::Button::new(&token).small(),
                                )
                                .clicked()
                            {
                                picked = Some(token);
                            }
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button(lang.t("live-banner-named-icon"), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(240.)
                                .show(ui, |ui| {
                                    for kind in Styles::icon_names() {
                                        let token = format!("{{icon:{kind}}}");
                                        if ui
                                            .add_enabled(
                                                token.len() <= cursor.room,
                                                egui::Button::new(label(lang, kind)),
                                            )
                                            .on_hover_text(&token)
                                            .clicked()
                                        {
                                            picked = Some(token);
                                            ui.close();
                                        }
                                    }
                                });
                        });
                        ui.menu_button(lang.t("stream-insert-gap"), |ui| {
                            for n in [5, 10, 20, 30, 40, 60, 80] {
                                let token = format!("{{gap:{n}}}");
                                if ui
                                    .add_enabled(
                                        token.len() <= cursor.room,
                                        egui::Button::new(format!("{n} px")),
                                    )
                                    .on_hover_text(&token)
                                    .clicked()
                                {
                                    picked = Some(token);
                                    ui.close();
                                }
                            }
                        });
                    });
                    ui.weak(lang.t("live-inline-help"));
                    ui.weak(lang.t("alert-literal"));
                });
                if let Some(token) = picked {
                    cursor.insert(ui, text, &token);
                }
            },
        );
        if self.template.is_empty() || template::uses(&self.template, "extra") {
            ui.horizontal(|ui| {
                ui.label(lang.t("live-banner-extra"));
                ui.add(
                    egui::TextEdit::singleline(&mut self.extra)
                        .char_limit(20)
                        .desired_width(f32::INFINITY),
                );
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("live-banner-motion"));
            for (motion, key) in [
                (Motion::Always, "live-banner-always"),
                (Motion::Overflow, "live-banner-overflow"),
                (Motion::Still, "live-banner-still"),
            ] {
                ui.selectable_value(&mut self.motion, motion, lang.t(key));
            }
            if self.motion != Motion::Still {
                ui.separator();
                ui.selectable_value(&mut self.right, false, lang.t("live-banner-left"));
                ui.selectable_value(&mut self.right, true, lang.t("live-banner-right"));
            }
        });
        if self.motion == Motion::Still {
            ui.weak(lang.t("live-banner-clip"));
        }
        self.overrides_ui(ui, lang, preview);
        ui.push_id("banner-tint", |ui| {
            let mut custom = self.banner_color.is_some();
            if ui
                .checkbox(&mut custom, lang.t("live-banner-tint"))
                .changed()
            {
                self.banner_color = custom.then_some([255; 3]);
            }
            if let Some(color) = &mut self.banner_color {
                inspector::edit_color(ui, lang, color);
            }
        });
    }
}

fn caption(
    style: &Style,
    m: &Match,
    e: &Event,
    score: [u8; 2],
    v: &Value,
) -> (String, Option<Vec<Value>>) {
    let key = replay_category(m, e);
    let g = &m.game;
    let team = if e.away { &g.away } else { &g.home };
    let names = v["cards"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut primary = (&*e.player, "");
    let mut other = (&*e.second, "");
    let mut assist = e.assist.as_str();
    for c in names {
        if c["banner"] == true {
            continue;
        }
        let pair = (
            c["name"].as_str().unwrap_or_default(),
            c["number"].as_str().unwrap_or_default(),
        );
        match c["role"].as_str().unwrap_or_default() {
            "info" => (),
            "out" | "fouled" => other = pair,
            "assist" => {
                other = pair;
                assist = pair.0;
            }
            _ => primary = pair,
        }
    }
    let score = match key {
        "kickoff" => "0-0".to_owned(),
        "half" if !m.half_score.is_empty() => m.half_score.replace('–', "-"),
        "final" => format!("{}-{}", g.home_score, g.away_score),
        _ => {
            let [h, a] = e.score.unwrap_or(score);
            format!("{h}-{a}")
        }
    };
    let event = if !style.label.trim().is_empty() {
        style.label.trim().to_owned()
    } else {
        match key {
            "kickoff" => "KO".into(),
            "half" => "HT".into(),
            "final" => "FT".into(),
            "extra_time" if category(e) == "final" => "90'".into(),
            "own_goal" => "OG".into(),
            "substitution" => "SUB".into(),
            "scored_penalty" => "PEN".into(),
            "other" if !e.label.is_empty() => e.label.clone(),
            _ => key.replace('_', " ").to_uppercase(),
        }
    };
    let period = e.period.to_string();
    let added = e
        .announced_minutes()
        .map(|n| format!("+{n}"))
        .unwrap_or_default();
    let (home_score, away_score) = score.split_once('-').unwrap_or_default();
    let fouled = if key == "foul" && !other.0.is_empty() {
        format!("{} {}", other.1, other.0)
    } else {
        String::new()
    };
    let extra = style.extra.chars().take(20).collect::<String>();
    let values: [&str; FIELDS.len()] = [
        &e.clock,
        &event,
        team,
        &g.home,
        &g.away,
        primary.1,
        primary.0,
        other.1,
        other.0,
        assist,
        &score,
        &e.detail,
        &period,
        &added,
        home_score.trim(),
        away_score.trim(),
        fouled.trim(),
        &extra,
    ];
    let message = template::with_partner(
        &style.template,
        key,
        if key == "goal" { assist } else { other.0 },
    );
    let (mut text, parts) = template::expand(&message, &values);
    if text.trim().is_empty() {
        text = match key {
            _ if matches!(category(e), "kickoff" | "half" | "final") => {
                format!("{event}  {} {score} {}", g.home, g.away)
            }
            "substitution" => {
                let mut line = format!("{} {event} {team}", e.clock);
                for (role, (name, number)) in [("OUT", other), ("IN", primary)] {
                    if !name.is_empty() {
                        line.push_str(&format!(" {role} {number} {name}"));
                    }
                }
                format!("{line} {score}")
            }
            "other" if primary.0.is_empty() && !e.detail.is_empty() => {
                format!("{} {}", e.clock, e.detail)
            }
            _ => {
                let mut line = format!(
                    "{} {event} {added} {team} {} {}",
                    e.clock, primary.1, primary.0
                );
                if !other.0.is_empty() {
                    let role = if assist.is_empty() { "vs" } else { "AST" };
                    line.push_str(&format!("  {role} {} {}", other.1, other.0));
                }
                line.push_str(&format!("  {score}"));
                line
            }
        };
        if style.template.is_empty() && !extra.trim().is_empty() {
            text.push(' ');
            text.push_str(&extra);
        }
    }
    (
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(280)
            .collect(),
        parts,
    )
}
