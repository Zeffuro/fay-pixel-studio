use super::{Editor, I18n, Leds, Page, Project, Registry, Ui, egui, feed, score::Scores};
use crate::{
    preview::led::mini_size,
    stream::{Rules, StreamSample},
};
use pixel_football::{
    archive::Match,
    live::{Fixture, MatchEvent, Notice},
};
use pixel_show::playback::{Interrupt, Playback, Snapshot};
use std::time::Duration;

mod queue;
#[cfg(test)]
mod tests;

const LIMIT: usize = 32;

#[derive(Clone, PartialEq)]
struct Play {
    kind: &'static str,
    away: bool,
    minute: u8,
    player: String,
    id: String,
    assist: String,
}

impl Play {
    fn new(kind: &'static str, away: bool, minute: u8) -> Self {
        Self {
            kind,
            away,
            minute,
            player: if away { "Lee de Wit" } else { "Kim Vos" }.into(),
            id: String::new(),
            assist: String::new(),
        }
    }

    fn phase(&self) -> bool {
        matches!(self.kind, "kickoff" | "half" | "final")
    }

    fn notice(&self, game: &mut Fixture) -> Notice {
        let credited_away = self.away != (self.kind == "own_goal");
        if self.kind == "kickoff" {
            game.home_score = 0;
            game.away_score = 0;
        }
        let event = match self.kind {
            "kickoff" => MatchEvent::Kickoff,
            "half" => MatchEvent::HalfTime,
            "final" => MatchEvent::Final,
            "goal" | "scored_penalty" | "own_goal" => {
                if credited_away {
                    game.away_score += 1;
                } else {
                    game.home_score += 1;
                }
                MatchEvent::Goal {
                    home: !credited_away,
                }
            }
            _ => MatchEvent::Detail,
        };
        game.live = event != MatchEvent::Final;
        game.finished = !game.live;
        game.period = match event {
            MatchEvent::Kickoff | MatchEvent::HalfTime => 1,
            MatchEvent::Final => 2,
            _ => 1 + u8::from(self.minute > 45),
        };
        game.clock = match event {
            MatchEvent::Kickoff => "0'".into(),
            MatchEvent::HalfTime => "HT".into(),
            MatchEvent::Final => "FT".into(),
            _ => format!("{}'", self.minute),
        };
        let detail = (!self.phase()).then(|| {
            let (_, mut event) = feed::symbols::sample(self.kind);
            event.away = credited_away;
            event.clock.clone_from(&game.clock);
            event.period = game.period;
            event.score = Some([game.home_score, game.away_score]);
            event.player = self.player.trim().into();
            event.player_id = self.id.trim().into();
            event.assist = if self.kind == "goal" {
                self.assist.trim().into()
            } else {
                String::new()
            };
            event.second.clear();
            event.detail = format!("{} {}", event.label, event.player);
            event
        });
        Notice {
            game: game.clone(),
            event,
            detail,
            suppressed: false,
        }
    }

    fn controls(&mut self, ui: &mut Ui, lang: &I18n, saved: Option<&Match>) {
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("play")
                .selected_text(feed::stage_label(lang, self.kind))
                .show_ui(ui, |ui| {
                    for key in [
                        "kickoff",
                        "goal",
                        "scored_penalty",
                        "own_goal",
                        "red",
                        "yellow",
                        "var",
                        "miss",
                        "half",
                        "final",
                    ] {
                        ui.selectable_value(&mut self.kind, key, feed::stage_label(lang, key));
                    }
                });
            if !self.phase() {
                ui.add(
                    egui::DragValue::new(&mut self.minute)
                        .range(1..=130)
                        .suffix("'"),
                );
            }
        });
        if self.phase() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (away, label) in [(false, "football-side-home"), (true, "football-side-away")] {
                ui.selectable_value(&mut self.away, away, t(label));
            }
            if let Some(data) = saved {
                egui::ComboBox::from_id_salt("saved-player")
                    .selected_text(t("archive-players"))
                    .show_ui(ui, |ui| {
                        for player in data.players.iter().filter(|p| p.away == self.away) {
                            if ui
                                .selectable_label(
                                    player.id == self.id,
                                    super::rows::player_name(player),
                                )
                                .clicked()
                            {
                                self.player.clone_from(&player.name);
                                self.id.clone_from(&player.id);
                            }
                        }
                    });
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.player)
                        .char_limit(80)
                        .desired_width(140.)
                        .hint_text(t("lineup-player")),
                )
                .changed()
            {
                self.id.clear();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.id)
                    .char_limit(20)
                    .desired_width(92.)
                    .hint_text("ESPN ID"),
            );
            if self.kind == "goal" {
                ui.add(
                    egui::TextEdit::singleline(&mut self.assist)
                        .char_limit(80)
                        .desired_width(130.)
                        .hint_text(t("archive-assist")),
                );
            }
        });
    }
}

#[derive(Clone, PartialEq)]
enum Action {
    Match(Play),
    Stream(StreamSample),
}

impl Action {
    fn label(&self, lang: &I18n, teams: &[String; 2]) -> String {
        match self {
            Self::Match(play) => {
                let label = feed::stage_label(lang, play.kind);
                if play.phase() {
                    label
                } else {
                    format!(
                        "{}' · {} · {label} · {}",
                        play.minute,
                        teams[usize::from(play.away)],
                        play.player
                    )
                }
            }
            Self::Stream(sample) => sample.label(lang),
        }
    }
}

fn example() -> Vec<Action> {
    [
        ("kickoff", false, 1),
        ("goal", false, 24),
        ("half", false, 45),
        ("goal", true, 81),
        ("final", false, 90),
    ]
    .map(|(key, away, minute)| Action::Match(Play::new(key, away, minute)))
    .into()
}

struct Context<'a> {
    lang: &'a I18n,
    options: &'a feed::Options,
    rules: &'a Rules,
    doc: &'a Project,
}

pub(super) struct Simulator {
    teams: [String; 2],
    ids: [String; 2],
    stage: Play,
    sample: StreamSample,
    stream: bool,
    filter: bool,
    queue: Vec<Action>,
    player: Option<Playback>,
    held: Option<Box<Snapshot>>,
    leds: Leds,
    error: Option<String>,
    skipped: Vec<usize>,
}

impl Default for Simulator {
    fn default() -> Self {
        Self {
            teams: ["ABC".into(), "XYZ".into()],
            ids: Default::default(),
            stage: Play::new("goal", false, 42),
            sample: Default::default(),
            stream: false,
            filter: false,
            queue: example(),
            player: None,
            held: None,
            leds: Default::default(),
            error: None,
            skipped: vec![],
        }
    }
}

impl Simulator {
    fn batch(
        &mut self,
        context: &Context<'_>,
        registry: &Registry,
        size: (u32, u32),
        actions: &[Action],
    ) -> Result<Vec<Interrupt>, String> {
        let mut game = Fixture {
            id: "simulation".into(),
            home: self.teams[0].trim().into(),
            away: self.teams[1].trim().into(),
            home_id: self.ids[0].clone(),
            away_id: self.ids[1].clone(),
            ..Default::default()
        };
        let mut rehearsal = feed::Rehearsal::new(context.options, size, self.filter);
        let mut cues = vec![];
        self.skipped.clear();
        for (i, action) in actions.iter().enumerate() {
            let mut next = match action {
                Action::Match(play) => rehearsal.cues(&play.notice(&mut game)),
                Action::Stream(sample) => sample
                    .cues(
                        context.rules,
                        context.lang,
                        registry,
                        size,
                        context.options.icons(),
                        self.filter,
                    )
                    .map_err(|key| format!("{} · {}", i + 1, context.lang.t(key)))?,
            };
            if next.is_empty() {
                self.skipped.push(i + 1);
            }
            for cue in &mut next {
                cue.scene.name = format!("{} · {}", i + 1, cue.scene.name);
            }
            cues.extend(next);
        }
        Ok(cues)
    }

    fn start(&mut self, context: &Context<'_>, actions: &[Action]) -> Result<Playback, String> {
        let doc = Project {
            panels: context.doc.panels.clone(),
            ..Default::default()
        };
        let size = doc.wall().map_err(|e| e.to_string())?.size();
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).map_err(|e| e.to_string())?;
        crate::audio::Audio::new(&mut registry).map_err(|e| e.to_string())?;
        pixel_football::register(&mut registry).map_err(|e| e.to_string())?;
        Scores::default()
            .register(&mut registry)
            .map_err(|e| e.to_string())?;
        let cues = self.batch(context, &registry, size, actions)?;
        if cues.is_empty() {
            return Err(context.lang.t("lineup-unavailable"));
        }
        let player = Playback::new(registry.into());
        player
            .play_schedule(doc, cues, vec![], None)
            .map_err(|e| e.to_string())?;
        Ok(player)
    }

    fn run(&mut self, context: &Context<'_>, actions: &[Action]) {
        self.player = None;
        self.held = None;
        self.error = None;
        match self.start(context, actions) {
            Ok(player) => self.player = Some(player),
            Err(error) => self.error = Some(error),
        }
    }

    fn preview(&mut self, ui: &mut Ui, lang: &I18n) {
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if !self.skipped.is_empty() {
            ui.weak(format!("{} · {:?}", lang.t("live-missed"), self.skipped));
        }
        let Some(player) = &self.player else { return };
        let status = player.status();
        if let Some(error) = &status.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if !status.playing {
            self.held = None;
            return;
        }
        let shown = self.held.as_deref().unwrap_or(&status);
        let (w, h) = shown.size;
        if w > 0 && h > 0 && shown.frame.len() == (w * h) as usize {
            let dims = mini_size(shown.size, egui::vec2(ui.available_width(), 150.));
            let (rect, _) = ui.allocate_exact_size(dims, egui::Sense::hover());
            self.leds
                .draw(&ui.painter_at(rect), rect, w as usize, &shown.frame);
        }
        let toggle = ui
            .horizontal_wrapped(|ui| {
                let label = lang.t(if self.held.is_some() {
                    "resume"
                } else {
                    "pause"
                });
                let toggle = ui
                    .add_enabled(shown.scheduled, egui::Button::new(label))
                    .clicked();
                if ui.button(lang.t("stop")).clicked() {
                    player.stop();
                }
                if let Some(event) = &shown.event {
                    ui.label(event);
                }
                toggle
            })
            .inner;
        if toggle {
            if self.held.take().is_some() {
                player.resume();
            } else {
                // Blank holds a schedule at its current offset. Pause would discard it.
                player.blank();
                self.held = Some(Box::new(status));
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(50));
    }

    fn show(&mut self, ui: &mut Ui, context: &Context<'_>, saved: Option<&Match>) {
        let lang = context.lang;
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.queue.is_empty(), egui::Button::new(t("sim-run")))
                .clicked()
            {
                self.run(context, &self.queue.clone());
            }
            ui.checkbox(&mut self.filter, t("sim-filter"))
                .on_hover_text(t("sim-filter-hint"));
        });
        self.preview(ui, lang);
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            for (stream, label) in [(false, "football"), (true, "stream-title")] {
                if crate::theme::sub_tab(ui, self.stream == stream, t(label)).clicked() {
                    self.stream = stream;
                }
            }
        });
        let action = if self.stream {
            self.sample.controls(ui, lang);
            Action::Stream(self.sample.clone())
        } else {
            ui.horizontal_wrapped(|ui| {
                for (i, key) in ["football-side-home", "football-side-away"]
                    .into_iter()
                    .enumerate()
                {
                    ui.label(t(key));
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut self.teams[i])
                                .char_limit(16)
                                .desired_width(66.),
                        )
                        .changed()
                    {
                        self.ids[i].clear();
                    }
                }
                if let Some(data) = saved
                    && ui.small_button(t("live-preview-archive")).clicked()
                {
                    self.teams = [data.game.home.clone(), data.game.away.clone()];
                    self.ids = [data.game.home_id.clone(), data.game.away_id.clone()];
                }
            });
            self.stage.controls(ui, lang, saved);
            Action::Match(self.stage.clone())
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("archive-preview")).clicked() {
                self.run(context, std::slice::from_ref(&action));
            }
            if ui
                .add_enabled(self.queue.len() < LIMIT, egui::Button::new(t("sim-add")))
                .clicked()
            {
                self.queue.push(action);
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!(
                "{} ({}/{LIMIT})",
                t("archive-events"),
                self.queue.len()
            ));
            if !self.queue.is_empty() && ui.small_button(t("settings-clear")).clicked() {
                self.queue.clear();
            }
            if self.queue.is_empty() && ui.small_button(t("football-example")).clicked() {
                self.queue = example();
            }
        });
        if !self.queue.is_empty() {
            ui.weak(t("nav-sequence"));
            self.event_rows(ui, lang);
        }
    }
}

impl Editor {
    pub(crate) fn open_stream_simulator(&mut self) {
        self.football.simulator.stream = true;
        self.football.simulator.sample = self.stream.simulation_sample();
        self.open_football(Page::Simulator);
    }

    pub(super) fn simulator_ui(&mut self, ui: &mut Ui) {
        let context = Context {
            lang: &self.lang,
            options: &self.live_match.options,
            rules: &self.stream.rules,
            doc: &self.doc,
        };
        self.football.simulator.leds.spacing = self.preview.leds.spacing;
        self.football.simulator.show(
            ui,
            &context,
            self.archive.selected_match().map(|(data, _)| data),
        );
    }
}
