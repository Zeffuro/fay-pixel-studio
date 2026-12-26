use super::{Options, intro, styled_board};
use crate::I18n;
use anyhow::{Context, Result};
use eframe::egui::{self, Ui};
use pixel_core::{Layer, Registry, Scene};
use pixel_football::live::Fixture;
use pixel_show::playback::Interrupt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub(crate) const MEDIA: &str = "football.alert-media";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::football) enum Visual {
    #[default]
    Studio,
    Panel,
    Image(String),
    Snapshot(Scene),
}

impl Visual {
    fn select(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        step: Step,
        project: &pixel_show::Project,
    ) -> Option<PathBuf> {
        let t = |key| lang.t(key);
        let media = if step == Step::Intro {
            "stream-intro-media"
        } else {
            "live-image"
        };
        let label = match self {
            Self::Studio => "live-built-in",
            Self::Panel => "live-panel-text",
            Self::Image(_) => media,
            Self::Snapshot(_) => "live-scene",
        };
        let mut pick = false;
        let failed = ui.make_persistent_id((step.label(), "copy-error"));
        egui::ComboBox::from_id_salt(step.label())
            .selected_text(t(label))
            .width(132.)
            .show_ui(ui, |ui| {
                ui.selectable_value(self, Self::Studio, t("live-built-in"));
                ui.selectable_value(self, Self::Panel, t("live-panel-text"))
                    .on_hover_text(t("live-panel-hint"));
                pick = ui
                    .selectable_label(matches!(self, Self::Image(_)), t(media))
                    .on_hover_text(t("live-image-hint"))
                    .clicked();
                if !project.scenes.is_empty() {
                    ui.separator();
                    ui.weak(t("live-copy-scene"));
                    for (id, scene) in &project.scenes {
                        let selected =
                            matches!(self, Self::Snapshot(existing) if project.matches_snapshot(id,existing));
                        if ui.selectable_label(selected, &scene.name).clicked() {
                            let copy=super::conditions::Rule::copy_scene(project,id);
                            ui.data_mut(|d| d.insert_temp(failed,copy.is_none()));
                            if let Some(copy)=copy { *self = Self::Snapshot(copy); }
                        }
                    }
                }
            });
        if ui.data(|d| d.get_temp::<bool>(failed)).unwrap_or_default() {
            ui.colored_label(ui.visuals().warn_fg_color, t("conditions-copy-error"));
        }
        if let Self::Snapshot(scene) = self {
            ui.label(&scene.name).on_hover_text(t("live-scene-hint"));
        }
        if let Self::Image(path) = self {
            let name = Path::new(path)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("…");
            pick |= ui
                .add(egui::Button::new(name).truncate())
                .on_hover_text(&*path)
                .clicked();
        }
        if pick {
            let mut dialog = rfd::FileDialog::new();
            if step == Step::Intro {
                dialog = dialog
                    .add_filter(
                        t(media),
                        &[crate::drops::IMAGES, crate::video::VIDEOS].concat(),
                    )
                    .add_filter(t("video-files"), crate::video::VIDEOS);
            }
            let file = dialog
                .add_filter(t("images"), crate::drops::IMAGES)
                .pick_file()?;
            if step == Step::Intro && crate::video::is_video(&file) {
                return Some(file);
            }
            *self = Self::Image(file.to_string_lossy().into_owned());
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GoalIntro(Visual, IntroOptions);

impl Options {
    pub(crate) fn goal_intro(&self) -> GoalIntro {
        GoalIntro(
            self.visuals.intro.clone(),
            self.visuals.intro_options.clone(),
        )
    }

    pub(crate) fn accepts_intro(&self, before: &GoalIntro) -> bool {
        self.visuals.intro == before.0 && self.visuals.intro_options == before.1
    }

    pub(crate) fn install_intro(&mut self, before: &GoalIntro, scene: Scene) {
        if self.accepts_intro(before) {
            self.visuals.intro = Visual::Snapshot(scene);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::football) struct Visuals {
    pub palette: Option<super::Palette>,
    pub intro: Visual,
    #[serde(default = "IntroOptions::legacy")]
    pub intro_options: IntroOptions,
    pub score: Visual,
    pub kickoff: Visual,
    pub half: Visual,
    pub end: Visual,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::football) struct IntroOptions {
    pub duration_ms: u64,
    pub fit: String,
    #[serde(default)]
    pub trim_intro: bool,
}

impl Default for IntroOptions {
    fn default() -> Self {
        Self {
            duration_ms: super::INTRO_MS,
            fit: "fit".into(),
            trim_intro: true,
        }
    }
}

impl IntroOptions {
    fn legacy() -> Self {
        Self {
            trim_intro: false,
            ..Default::default()
        }
    }

    fn ui(&mut self, ui: &mut Ui, lang: &I18n, choice: &Visual) {
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("duration"));
            let mut seconds = self.duration_ms as f64 / 1000.;
            if ui
                .add(
                    egui::DragValue::new(&mut seconds)
                        .range(0.1..=10.)
                        .speed(0.1)
                        .suffix(" s"),
                )
                .changed()
            {
                self.duration_ms = (seconds * 1000.).round() as u64;
            }
            if matches!(choice, Visual::Image(_)) {
                for (value, label) in [
                    ("fit", "sources-fit"),
                    ("cover", "sources-cover"),
                    ("stretch", "sources-stretch"),
                ] {
                    ui.selectable_value(&mut self.fit, value.to_owned(), lang.t(label));
                }
            }
            if matches!(choice, Visual::Image(_))
                || matches!(choice, Visual::Snapshot(s) if crate::media::is_intro(s))
            {
                ui.checkbox(&mut self.trim_intro, lang.t("stream-trim-intro"));
            }
        });
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::football) enum Step {
    Intro,
    Score,
    Kickoff,
    Half,
    End,
}

impl Step {
    fn sample(self) -> Fixture {
        Fixture {
            home: "TST".into(),
            away: "DEM".into(),
            home_score: u8::from(self != Step::Kickoff),
            clock: "TEST".into(),
            ..Default::default()
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Intro => "live-intro",
            Self::Score => "live-after-goal",
            Self::Kickoff => "live-kickoff",
            Self::Half => "live-half",
            Self::End => "live-final",
        }
    }

    fn native(self, f: &Fixture) -> Option<Layer> {
        let text = match self {
            Self::Intro => "GOAL!",
            Self::Kickoff => "KICK-OFF",
            Self::Half => "HT",
            Self::End => "FT",
            Self::Score => {
                return (f.home_score <= 99 && f.away_score <= 99).then(|| {
                    Layer::new(
                        "panel-score",
                        json!({"home": f.home_score, "away": f.away_score}),
                    )
                });
            }
        };
        Some(Layer::new(
            pixel_sources::PANEL_TEXT,
            json!({"text": text, "effect": "fixed", "speed": 80, "foreground": [233, 255, 247]}),
        ))
    }
}

impl Options {
    pub(super) fn phase(&self, step: Step, game: &Fixture) -> Interrupt {
        let (choice, code, period) = match step {
            Step::Kickoff => (&self.visuals.kickoff, "kickoff", 1),
            Step::Half => (&self.visuals.half, "halftime", 1),
            Step::End => (&self.visuals.end, "end-regular-time", 2),
            _ => return self.visuals.event(step, game, None),
        };
        if *choice != Visual::Studio || !self.commentary.presentation.scrolling() {
            return self.visuals.event(step, game, None);
        }
        let event = pixel_football::archive::Event {
            code: code.into(),
            clock: game.clock.clone(),
            period: if game.period == 0 {
                period
            } else {
                game.period
            },
            ..Default::default()
        };
        self.commentary.card(game, None, &event)
    }

    pub(super) fn test_visual(
        &self,
        step: Step,
        game: Option<&Fixture>,
        summary: Option<&super::live::Summary>,
        slot: Option<u8>,
        label: &str,
    ) -> Vec<Interrupt> {
        let mut fixture = game.cloned().unwrap_or_else(|| step.sample());
        let f = &mut fixture;
        let detail = summary
            .filter(|s| {
                game.is_some()
                    && s.game.id == f.id
                    && s.game.home_id == f.home_id
                    && s.game.away_id == f.away_id
            })
            .and_then(|s| {
                let i = s.events.iter().rposition(|e| match step {
                    Step::Intro | Step::Score => e.score == Some([f.home_score, f.away_score]),
                    Step::Kickoff => super::symbols::category(e) == "kickoff",
                    Step::Half => super::symbols::category(e) == "half",
                    Step::End => super::symbols::event_category(&s.events, e) == "final",
                })?;
                let event = &s.events[i];
                [f.home_score, f.away_score] = super::symbols::historical_score(f, &s.events, i);
                f.period = event.period;
                f.clock = match step {
                    Step::Kickoff => "0'".into(),
                    Step::Half => "HT".into(),
                    Step::End => "FT".into(),
                    _ => event.clock.clone(),
                };
                Some(event.clone())
            });
        let mut cues = if matches!(step, Step::Intro | Step::Score) {
            self.visuals.test(step, Some(f), slot, label)
        } else {
            vec![self.phase(step, f)]
        };
        for cue in &mut cues {
            if game.is_none() {
                cue.scene.name = format!("{label} - {}", cue.scene.name);
            }
            let event = match step {
                Step::Kickoff => super::MatchEvent::Kickoff,
                Step::Half => super::MatchEvent::HalfTime,
                Step::End => super::MatchEvent::Final,
                _ => super::MatchEvent::Goal {
                    home: detail.as_ref().is_none_or(|e| !e.away),
                },
            };
            let notice = super::live::Notice {
                game: f.clone(),
                event,
                detail: detail.clone(),
                suppressed: false,
            };
            crate::football::score::freeze(
                &mut cue.scene,
                &notice,
                Default::default(),
                self.visuals.palette,
            );
        }
        cues
    }

    pub(in crate::football) fn reserve_intro(&self) -> bool {
        self.enabled
            && self.goals
            && self.target.is_some()
            && self.plan.uses_intro()
            && self.visuals.intro == Visual::Studio
    }
}

impl Visuals {
    pub(in crate::football) fn event(
        &self,
        step: Step,
        f: &Fixture,
        slot: Option<u8>,
    ) -> Interrupt {
        let choice = match step {
            Step::Intro => &self.intro,
            Step::Score => &self.score,
            Step::Kickoff => &self.kickoff,
            Step::Half => &self.half,
            Step::End => &self.end,
        };
        let mut event = if step == Step::Intro {
            intro(slot.filter(|_| *choice == Visual::Studio))
        } else {
            Interrupt {
                scene: styled_board(f, self.palette),
                duration_ms: 4500,
                slot: None,
            }
        };
        let is_intro = step == Step::Intro;
        if is_intro && matches!(choice, Visual::Image(_) | Visual::Snapshot(_)) {
            event.duration_ms = self.intro_options.duration_ms.clamp(100, 10_000);
        }
        let layer = &mut event.scene.layers[0];
        match choice {
            Visual::Studio => {}
            Visual::Snapshot(scene) => event.scene = scene.clone(),
            Visual::Panel => {
                if let Some(native) = step.native(f) {
                    *layer = native;
                }
            }
            Visual::Image(path) => {
                let fit = if is_intro {
                    self.intro_options.fit.as_str()
                } else {
                    "fit"
                };
                *layer = Layer::new(
                    MEDIA,
                    json!({
                        "path": path,
                        "fit": fit,
                        "repeat": !is_intro,
                        "fallback": layer.kind,
                        "settings": layer.settings
                    }),
                );
            }
        }
        if is_intro {
            crate::media::set_intro_trim(&mut event.scene, self.intro_options.trim_intro);
        }
        event
    }

    pub(in crate::football) fn test(
        &self,
        step: Step,
        game: Option<&Fixture>,
        slot: Option<u8>,
        sample_label: &str,
    ) -> Vec<Interrupt> {
        let sample = step.sample();
        let f = game.unwrap_or(&sample);
        let mut result = vec![self.event(step, f, slot)];
        if step == Step::Intro {
            result.push(self.event(Step::Score, f, None));
        }
        if game.is_none() {
            for event in &mut result {
                event.scene.name = format!("{sample_label} - {}", event.scene.name);
            }
        }
        result
    }

    pub(in crate::football) fn ui(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        media: &AlertMedia,
        ready: bool,
        project: &pixel_show::Project,
    ) -> (Option<Step>, Option<PathBuf>) {
        let t = |key| lang.t(key);
        let mut test = None;
        let mut video = None;
        eframe::egui::CollapsingHeader::new(t("live-visuals"))
            .default_open(true)
            .show(ui, |ui| {
                for (step, choice) in [
                    (Step::Intro, &mut self.intro),
                    (Step::Score, &mut self.score),
                    (Step::Kickoff, &mut self.kickoff),
                    (Step::Half, &mut self.half),
                    (Step::End, &mut self.end),
                ] {
                    ui.horizontal_wrapped(|ui| {
                        let width = ui.available_width();
                        let label = ui.label(t(step.label()));
                        if width >= 270. {
                            ui.add_space((114. - label.rect.width()).max(0.));
                        }
                        if let Some(path) = choice.select(ui, lang, step, project) {
                            video = Some(path);
                        }
                        if ui
                            .add_enabled(ready, egui::Button::new(t("live-try")))
                            .clicked()
                        {
                            test = Some(step);
                        }
                    });
                    if step == Step::Intro
                        && matches!(choice, Visual::Image(_) | Visual::Snapshot(_))
                    {
                        self.intro_options.ui(ui, lang, choice);
                    }
                }
            });
        if [
            &self.intro,
            &self.score,
            &self.kickoff,
            &self.half,
            &self.end,
        ]
        .iter()
        .any(|choice| matches!(choice, Visual::Image(path) if media.failed(path)))
        {
            ui.colored_label(ui.visuals().warn_fg_color, t("live-image-error"));
        }
        (test, video)
    }
}

#[derive(Clone, Default)]
pub(in crate::football) struct AlertMedia(Arc<Mutex<std::collections::BTreeSet<String>>>);

impl AlertMedia {
    pub(super) fn failed(&self, path: &str) -> bool {
        self.0.lock().unwrap().contains(path)
    }

    pub(in crate::football) fn register(&self, registry: &mut Registry) -> Result<()> {
        let media = registry
            .get("media")
            .context("Missing image source")?
            .prepare;
        let goal = registry.get("goal").context("Missing goal source")?.prepare;
        let board = registry
            .get("football.scoreboard")
            .context("Missing scoreboard")?
            .prepare;
        let failed = self.0.clone();
        registry.bind_private(MEDIA, move |settings, size| {
            let path = settings["path"].as_str().context("Missing alert image")?;
            let result = media(settings, size);
            {
                let mut paths = failed.lock().unwrap();
                if result.is_err() {
                    paths.insert(path.to_owned());
                } else {
                    paths.remove(path);
                }
            }
            result.or_else(|_| {
                let fallback = if settings["fallback"] == "goal" {
                    goal
                } else {
                    board
                };
                fallback(&settings["settings"], size)
            })
        })
    }
}
