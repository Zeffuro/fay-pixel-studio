use super::feed::{self, Feed, Options, Target, visuals::Step};
use super::score::{self, Scores};
use crate::{Editor, I18n, INK, Tab, preview::led::Leds};
use eframe::egui::{self, Color32, Ui};
use pixel_core::Scene;
use pixel_football::live::{self, Club, Fixture, LEAGUES};
use pixel_show::playback::{Interrupt, Playback};
use std::thread::JoinHandle;
use std::time::Duration;

mod dashboard;
pub(super) mod diagnostics;
mod lineup;
mod operator;
mod schedule;
mod today;
pub use schedule::match_schedule_ui;

pub struct LiveMatch {
    pub options: Options,
    pub(super) feed: Feed,
    pub(super) players: super::players::Browser,
    scores: Scores,
    pub(super) page: super::Page,
    leds: Leds,
    browse: Browser,
    lineup: lineup::Controls,
    diagnostics: diagnostics::Inspector,
    automatic: schedule::Automatic,
    prematch: super::prematch::Preview,
}

impl LiveMatch {
    pub(super) fn take_finals(&self) -> Vec<Fixture> {
        self.feed.take_finals()
    }

    pub(super) fn live_report(&self) -> Option<std::sync::Arc<live::Summary>> {
        self.feed.live_report()
    }

    pub fn allow_alerts(&self, allowed: bool) {
        self.feed.allow_alerts(allowed);
    }

    pub fn release_schedule(&mut self) {
        self.automatic = Default::default();
    }

    pub fn deck_alert(&self, status: &pixel_show::playback::Snapshot, repeat: bool) -> bool {
        self.options.enabled && self.feed.deck_alert(status, repeat)
    }

    pub fn match_active(&self) -> bool {
        self.options.enabled
            && self
                .feed
                .report()
                .rows
                .iter()
                .any(|row| row.game.as_ref().is_some_and(|f| f.live && f.clock != "HT"))
    }

    pub fn score_status(&self, output: &pixel_show::playback::Snapshot) -> Option<String> {
        self.scores.status(output)
    }

    pub fn new(
        ctx: egui::Context,
        player: &Playback,
        scores: Scores,
        options: Options,
    ) -> anyhow::Result<Self> {
        let feed = Feed::new(ctx, player, scores.clone())?;
        let state = Self {
            options,
            feed,
            players: Default::default(),
            scores,
            page: super::Page::Live,
            leds: Default::default(),
            browse: Browser::default(),
            lineup: Default::default(),
            diagnostics: Default::default(),
            automatic: Default::default(),
            prematch: Default::default(),
        };
        state.apply();
        Ok(state)
    }
    pub fn apply(&self) {
        self.feed.apply(&self.options, &self.scores);
    }
    pub fn preload(&self) -> Vec<Interrupt> {
        if self.options.reserve_intro() {
            vec![feed::intro(None)]
        } else {
            vec![]
        }
    }
}

struct Browser {
    league: usize,
    date: String,
    filter: String,
    job: Option<JoinHandle<anyhow::Result<Rows>>>,
    rows: Option<Rows>,
    error: Option<String>,
}
enum Rows {
    Clubs(Vec<Club>),
    Matches(Vec<Fixture>),
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            league: 0,
            date: live::today(),
            filter: String::new(),
            job: None,
            rows: None,
            error: None,
        }
    }
}

impl Browser {
    fn search(&mut self, clubs: bool, ctx: &egui::Context) {
        let league = LEAGUES[self.league].0;
        let date = self.date.clone();
        let ctx = ctx.clone();
        self.filter.clear();
        self.error = None;
        self.rows = None;
        let job = std::thread::Builder::new()
            .name("football-search".into())
            .spawn(move || {
                let result = if clubs {
                    live::clubs(league).map(Rows::Clubs)
                } else {
                    live::fixtures(league, &date).map(Rows::Matches)
                };
                ctx.request_repaint();
                result
            });
        match job {
            Ok(j) => self.job = Some(j),
            Err(err) => self.error = Some(err.to_string()),
        }
    }

    fn controls(&mut self, ui: &mut Ui, lang: &I18n, options: &mut Options) {
        ui.horizontal_wrapped(|ui| {
            if options.target.is_none() {
                ui.strong(lang.t("live-browse"));
            }
            ui.weak(lang.t("live-provider"));
            if !options.following(&Target::main_club())
                && ui.small_button(lang.t("live-feyenoord")).clicked()
            {
                options.follow(Target::main_club());
            }
        });
        ui.weak(lang.t("nav-live"));
        let t = |key| lang.t(key);
        if self.job.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.job.take().unwrap().join() {
                Ok(Ok(rows)) => self.rows = Some(rows),
                Ok(Err(err)) => self.error = Some(format!("{err:#}")),
                Err(_) => self.error = Some(t("error")),
            }
        }
        let busy = self.job.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("competition")
                    .selected_text(LEAGUES[self.league].1)
                    .width(165.)
                    .show_ui(ui, |ui| {
                        for (i, (_, name)) in LEAGUES.iter().enumerate() {
                            changed |= ui.selectable_value(&mut self.league, i, *name).changed();
                        }
                    });
                if ui.button(t("live-clubs")).clicked() {
                    self.search(true, ui.ctx());
                }
            });
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut self.date)
                            .char_limit(8)
                            .desired_width(77.)
                            .hint_text(t("live-date")),
                    )
                    .on_hover_text(t("live-date"))
                    .changed();
                if ui.button(t("live-today")).clicked() {
                    self.date = live::today();
                    changed = true;
                }
                if changed {
                    self.rows = None;
                    self.error = None;
                }
                if ui.button(t("live-matches")).clicked() {
                    self.search(false, ui.ctx());
                }
            });
        });
        if self.job.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
        if let Some(err) = &self.error {
            ui.colored_label(
                Color32::LIGHT_RED,
                format!("{} ({err})", t("live-load-failed")),
            );
        }
        let Some(rows) = &self.rows else { return };
        ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t("live-filter")));
        let term = self.filter.trim().to_lowercase();
        let code = LEAGUES[self.league].0;
        let mut count = 0;
        egui::ScrollArea::vertical()
            .id_salt("football-results")
            .max_height(172.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut row = |ui: &mut Ui, text: String, item: Target| {
                    if !text.to_lowercase().contains(&term) {
                        return;
                    }
                    count += 1;
                    ui.horizontal_wrapped(|ui| {
                        if options.following(&item) {
                            ui.colored_label(crate::theme::accent(ui), t("live-following"));
                        } else if ui.small_button(t("live-follow")).clicked() {
                            options.follow(item);
                        }
                        ui.label(text);
                    });
                };
                match rows {
                    Rows::Clubs(clubs) => {
                        for club in clubs {
                            row(
                                ui,
                                club.name.clone(),
                                Target::Club {
                                    league: code.into(),
                                    id: club.id.clone(),
                                    name: club.name.clone(),
                                },
                            );
                        }
                    }
                    Rows::Matches(games) => {
                        for f in games {
                            let name = format!("{} - {}", f.home_name, f.away_name);
                            let details = if f.live || f.finished {
                                format!("{}  {}-{}", f.clock, f.home_score, f.away_score)
                            } else {
                                f.kickoff.clone()
                            };
                            row(
                                ui,
                                format!("{details}   {name}"),
                                Target::Match {
                                    league: code.into(),
                                    date: self.date.clone(),
                                    id: f.id.clone(),
                                    name,
                                },
                            );
                        }
                    }
                }
            });
        if count == 0 {
            ui.weak(t("live-none"));
        }
    }
}

impl Editor {
    pub fn plugin_menu(&mut self, ui: &mut Ui) {
        crate::toolbar::Icon::Plugins.menu(ui, self.lang.t("plugins"), |ui| {
            ui.set_min_width(176.);
            if ui.button(self.lang.t("board-title")).clicked() {
                self.focus = Some(Tab::Widgets);
                ui.close();
            }
            if ui.button(self.lang.t("stream-title")).clicked() {
                self.focus = Some(Tab::Stream);
                ui.close();
            }
            if ui.button(self.lang.t("schedule")).clicked() {
                self.focus = Some(Tab::Schedule);
                ui.close();
            }
            if ui.button(self.lang.t("test-panel")).clicked() {
                self.quick_text.open = true;
                self.quick_text.kind = "panel-clock";
                ui.close();
            }
            if ui.button(self.lang.t("art-edit")).clicked() {
                self.open_drawing();
                ui.close();
            }
            if ui.button(self.lang.t("audio-title")).clicked() {
                self.audio.show();
                ui.close();
            }
            ui.separator();
            ui.checkbox(
                &mut self.live_match.options.enabled,
                self.lang.t("live-football"),
            );
            ui.separator();
            for (page, key) in [
                (super::Page::Live, "live-open"),
                (super::Page::Players, "archive-players"),
                (super::Page::Manual, "football-manual"),
                (super::Page::Archive, "archive-title"),
            ] {
                if ui.button(self.lang.t(key)).clicked() {
                    self.open_football(page);
                    ui.close();
                }
            }
        });
        if self.live_match.options.enabled
            && let Some(target) = &self.live_match.options.target
        {
            let report = self.live_match.feed.report();
            let text = match report.game.as_ref() {
                Some(f) if f.live || f.finished => {
                    format!("{} {}-{} {}", f.home, f.home_score, f.away_score, f.away)
                }
                _ if report.rows.len() > 1 => {
                    format!("{} +{}", target.name(), report.rows.len() - 1)
                }
                _ => target.name().to_owned(),
            };
            let tint = if report.rows.iter().all(|row| row.failed.is_empty()) {
                crate::theme::accent(ui)
            } else {
                Color32::LIGHT_YELLOW
            };
            if ui
                .button(egui::RichText::new(text).color(tint))
                .on_hover_text(self.lang.t("live-open"))
                .clicked()
            {
                self.open_football(super::Page::Live);
            }
        }
    }

    pub(super) fn live_football(&mut self, ui: &mut Ui) {
        let report = self.live_match.feed.report();
        if self.live_match.options.enabled && self.live_match.options.target.is_some() {
            self.match_dashboard(ui, &report);
        }
        let output_ready = !self.busy()
            && !self.snapshot.paused
            && !self.snapshot.blanked
            && !self.snapshot.uploading;
        let ready = output_ready && self.snapshot.playing;
        let automatic = self.live_match.automatic_active();
        let mut action = None;
        let t = |key| self.lang.t(key);
        let live = &mut self.live_match;
        let options = &mut live.options;
        if !options.enabled {
            return;
        }
        if live.lineup.needs_preview(&report, options) {
            let size = self
                .doc
                .wall()
                .ok()
                .map(|wall| wall.size())
                .filter(|(w, h)| w * h <= 16_384)
                .unwrap_or((64, 16));
            live.leds.spacing = self.preview.leds.spacing;
            live.lineup.draw(
                ui,
                &self.registry,
                report.game.as_ref(),
                size,
                &mut live.leds,
                options.visuals.palette,
            );
        }
        let following = options.target.is_some();
        if !following {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                live.browse.controls(ui, &self.lang, options);
            });
        }
        if options.target.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.strong(t("live-following"))
                    .on_hover_text(t("live-provider"));
                if ui.small_button(t("live-refresh")).clicked() {
                    live.feed.refresh();
                }
            });
            operator::favorites(ui, &self.lang, options, &report);
            if following {
                ui.collapsing(t("live-browse"), |ui| {
                    live.browse.controls(ui, &self.lang, options)
                });
            }
        }
        if options.target.is_some() {
            ui.separator();
            ui.strong(t("live-output-hint"));
            action = operator::controls(
                ui,
                &self.lang,
                &report,
                ready,
                automatic,
                !self.held.active()
                    && self.snapshot.schedule_pending == 0
                    && self.snapshot.event.is_none(),
            );
            if let Some(last) = &report.last_event {
                ui.label(format!(
                    "{}  {last}",
                    t(if report.missed {
                        "live-missed"
                    } else {
                        "live-last"
                    })
                ));
            }
            live.diagnostics.show(ui, &self.lang, &report);
            ui.separator();
        }
        if !automatic && self.snapshot.event.is_some() && ui.button(t("live-stop-alerts")).clicked()
        {
            live.feed.cancel_alerts();
        }
        today::show(ui, &self.lang, &self.doc, &report, &self.snapshot);
        let lineup_action = live
            .lineup
            .ui(ui, &self.lang, &report, options, output_ready);
        if let Some(request) = lineup_action
            && !self.play_lineup(&report, request)
        {
            self.message = self.lang.t("live-busy");
        }
        if let Some(action) = action {
            self.run_live_action(action);
        }
    }

    pub(super) fn football_scoreboard(&mut self, ui: &mut Ui) {
        let t = |key| self.lang.t(key);
        let options = &self.live_match.options;
        if let Some(result) = self.archive.live_board(
            ui,
            &self.lang,
            &mut self.doc,
            options.enabled && options.target.is_some(),
        ) {
            match result {
                Ok(key) => {
                    self.message = format!("{}  {key}", t("archive-added"));
                    if key == self.doc.selected {
                        self.select(self.doc.playlist().items.len() - 1);
                    }
                }
                Err(error) => self.message = error.to_string(),
            }
        }
        ui.weak(self.lang.t("live-help"));
        ui.separator();
        let live = &mut self.live_match;
        let options = &mut live.options;
        let report = live.feed.report();
        options.palette_ui(ui, &self.lang);
        live.prematch.show(
            ui,
            &self.lang,
            &self.registry,
            &self.doc,
            &report.rows,
            &mut options.prematch,
        );
    }

    pub(super) fn football_alerts(&mut self, ui: &mut Ui) {
        let ready = self.live_match.options.enabled
            && self.snapshot.playing
            && !self.busy()
            && !self.snapshot.paused
            && !self.snapshot.blanked
            && !self.snapshot.uploading;
        let t = |key| self.lang.t(key);
        let live = &mut self.live_match;
        let options = &mut live.options;
        let report = live.feed.report();
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("live-events"));
            ui.checkbox(&mut options.kickoff, t("live-kickoff"));
            ui.checkbox(&mut options.goals, t("live-goals"));
            ui.checkbox(&mut options.half, t("live-half"));
            ui.checkbox(&mut options.end, t("live-final"));
        });
        options.condition_ui(ui, &self.lang, &self.doc);
        ui.checkbox(&mut options.black_after_replay, t("live-return-black"))
            .on_hover_text(t("live-return-black-hint"));
        if options.end {
            ui.checkbox(&mut options.final_report, t("live-final-report"))
                .on_hover_text(t("live-final-report-hint"));
            if options.final_report {
                options.commentary.presentation.stats_ui(ui, &self.lang);
            }
        }
        if options.goals
            && options
                .targets()
                .any(|target| matches!(target, Target::Club { .. }))
        {
            ui.checkbox(&mut options.club_only, t("live-own"))
                .on_hover_text(t("live-own-hint"));
        }
        let (mut test, video) =
            options
                .visuals
                .ui(ui, &self.lang, &live.scores.media, ready, &self.doc);
        let examples = feed::symbols::Examples {
            feed: report.summary.as_deref(),
            archive: self.archive.selected_match(),
            selected: None,
            ready,
        };
        let (failed, sample) =
            options
                .commentary
                .ui(ui, &self.lang, &self.doc, &self.registry, examples);
        if let Some(cue) = sample {
            if live.feed.rehearse(&self.snapshot, vec![cue]) {
                self.message = t("archive-queued");
            } else {
                self.message = t("live-busy");
            }
        }
        if options.plan_ui(ui, &self.lang, &self.doc) || failed {
            self.message = t("live-copy-failed");
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(ready, egui::Button::new(t("live-test")))
                .on_hover_text(t(if report.game.is_none() {
                    "live-sample-hint"
                } else {
                    "live-test-hint"
                }))
                .clicked()
            {
                test = Some(Step::Intro);
            }
            if options.reserve_intro() {
                if let Some(slot) = self
                    .snapshot
                    .event_slots
                    .first()
                    .filter(|_| self.snapshot.playing)
                {
                    ui.colored_label(
                        crate::theme::accent(ui),
                        format!("{} {slot}", t("event-slot")),
                    );
                } else {
                    ui.weak(t("live-preload"));
                }
            }
        });
        if let Some(step) = test {
            live.feed.apply(options, &live.scores);
            if !live.feed.play_test(&self.snapshot, step, &t("live-sample")) {
                self.message = t("live-busy");
            } else {
                self.output = true;
                self.focus = Some(Tab::Stage);
            }
        }
        if let Some(path) = video {
            let target =
                crate::video::Target::GoalIntro(Box::new(self.live_match.options.goal_intro()));
            self.import_media(vec![path], target);
        }
    }
}
