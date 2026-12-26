mod jobs;
mod matches;
mod packing;
mod replay;
mod store;
pub(super) use store::visit_reports;
mod target;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::history_fixture;
mod viewer;

use super::{Editor, I18n, feed};
use chrono::{Local, NaiveDate};
use eframe::egui::{self, Ui};
use jobs::{Job, Task};
use pixel_football::live::{Fixture, LEAGUES};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::atomic::Ordering,
    time::Duration,
};
use viewer::{Action, Viewer};

pub(super) fn saved_lineup(
    target: &feed::Target,
) -> anyhow::Result<Option<pixel_football::archive::Match>> {
    let path = crate::startup::dirs()?
        .data_local_dir()
        .join("football/matches.sqlite3");
    store::latest_lineup(&path, target)
}

pub(super) fn final_report(
    m: &pixel_football::archive::Match,
    options: &feed::Options,
) -> Vec<pixel_show::playback::Interrupt> {
    let report = replay::Options {
        mode: replay::Mode::Summary,
        symbols: options.commentary.symbols.clone(),
        presentation: options.commentary.presentation.clone(),
        ..Default::default()
    };
    let mut clips: Vec<_> = report
        .styled(m, Some(options))
        .unwrap_or_default()
        .into_iter()
        .skip(1)
        .collect();
    replay::fit_live_report(&mut clips);
    clips
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Playback {
    board: target::Hold,
    speed: u32,
    #[serde(deserialize_with = "read_filters")]
    hidden: BTreeSet<&'static str>,
    #[serde(deserialize_with = "read_filters")]
    highlight_hidden: BTreeSet<&'static str>,
    #[serde(deserialize_with = "read_filters")]
    report_hidden: BTreeSet<&'static str>,
    presentation: feed::symbols::Presentation,
    use_visuals: bool,
}

fn read_filters<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<BTreeSet<&'static str>, D::Error> {
    let keys: BTreeSet<String> = serde::Deserialize::deserialize(input)?;
    Ok(feed::symbols::kinds()
        .filter(|key| keys.contains(*key))
        .collect())
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            board: Default::default(),
            speed: 100,
            hidden: BTreeSet::new(),
            highlight_hidden: feed::symbols::highlight_defaults(),
            report_hidden: feed::symbols::highlight_defaults(),
            presentation: Default::default(),
            use_visuals: true,
        }
    }
}

#[derive(Default)]
pub struct Library {
    pub playback: Playback,
    matches: matches::MatchList,
    viewer: Option<Viewer>,
    job: Option<Job>,
    pending: VecDeque<Fixture>,
    opened: bool,
    league: usize,
    all_leagues: bool,
    from: String,
    until: String,
    team: String,
    id: String,
    notice: String,
    error: String,
    playlist: String,
}

impl Drop for Library {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Library {
    pub(crate) fn writing(&self) -> bool {
        !self.pending.is_empty() || self.job.as_ref().is_some_and(|job| !job.reload)
    }

    pub(super) fn selected_match(&self) -> Option<(&pixel_football::archive::Match, u64)> {
        let viewer = self.viewer.as_ref()?;
        self.matches.position(&viewer.data.game.id)?;
        (!self.job.as_ref().is_some_and(|job| job.reload)).then_some(viewer.example())
    }

    pub fn new(playback: Playback) -> Self {
        let mut library = Self::default();
        library.playback = playback;
        library
    }

    fn start(&mut self, task: Task, ctx: &egui::Context) {
        if self.job.is_some() {
            return;
        }
        if !matches!(task, Task::Live(_)) {
            self.error.clear();
            if !matches!(task, Task::Load(_)) {
                self.notice.clear();
            }
        }
        match Job::spawn(task, ctx.clone()) {
            Ok(job) => self.job = Some(job),
            Err(e) => self.error = e.to_string(),
        }
    }

    fn select_report(
        &mut self,
        m: pixel_football::archive::Match,
        json: Option<std::sync::Arc<String>>,
        auto: bool,
        ctx: &egui::Context,
    ) {
        if auto
            && self
                .viewer
                .as_ref()
                .is_none_or(|v| v.data.game.id != m.game.id)
        {
            return;
        }
        if let Some(index) = LEAGUES.iter().position(|v| v.0 == m.game.league) {
            self.league = index;
        }
        super::art::warm_archive(&m, ctx);
        if let Some(view) = self.viewer.as_mut().filter(|v| v.data.game.id == m.game.id) {
            view.refresh(m, json);
        } else {
            let mut view = Viewer::new(m, &self.playback);
            view.json = json;
            self.viewer = Some(view);
        }
    }

    fn poll(&mut self, ctx: &egui::Context, lang: &I18n) {
        if let Some(job) = &self.job {
            if !job.thread.is_finished() {
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
            let job = self.job.take().unwrap();
            let failed = job.progress.failed.load(Ordering::Relaxed);
            match job
                .thread
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Archive worker stopped")))
            {
                Ok(result) => {
                    self.matches.replace(result.rows);
                    if let Some((m, json)) = result.selection {
                        self.select_report(m, json, job.auto, ctx);
                    } else if job.reload {
                        self.viewer = None;
                    }
                    if !job.reload && !job.interim {
                        self.notice = format!("{} {}", result.saved, lang.t("archive-saved"));
                        for (count, label) in [
                            (result.score_only, "archive-score-only"),
                            (result.unchanged, "archive-unchanged"),
                        ] {
                            if count > 0 {
                                self.notice
                                    .push_str(&format!("  ·  {count} {}", lang.t(label)));
                            }
                        }
                        if job.progress.cancel.load(Ordering::Relaxed) {
                            self.notice
                                .push_str(&format!("  {}", lang.t("archive-stopped")));
                        }
                    }
                    if let Some(problem) = result.issue {
                        self.error =
                            format!("{} {}   {}", failed, lang.t("archive-failed"), problem);
                    }
                }
                Err(e) => {
                    if job.reload {
                        self.viewer = None;
                    }
                    self.error = e.to_string();
                }
            }
        }
        if let Some(f) = self.pending.pop_front() {
            self.start(Task::Final(Box::new(f)), ctx);
        }
    }

    fn downloads(&mut self, ui: &mut Ui, lang: &I18n, options: &feed::Options) {
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("archive-league")
                .selected_text(LEAGUES[self.league].1)
                .show_ui(ui, |ui| {
                    for (i, &(_, label)) in LEAGUES.iter().enumerate() {
                        ui.selectable_value(&mut self.league, i, label);
                    }
                });
            let clubs: Vec<_> = options
                .targets()
                .filter_map(|target| match target {
                    feed::Target::Club { id, name, .. } => Some((id, name)),
                    _ => None,
                })
                .collect();
            let name = clubs
                .iter()
                .find(|(id, _)| **id == self.team)
                .map(|p| p.1.as_str());
            if name.is_none() {
                self.team.clear();
            }
            let all = t("archive-all");
            egui::ComboBox::from_id_salt("archive-club")
                .selected_text(name.unwrap_or(&all))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.team, String::new(), all);
                    for (id, name) in clubs {
                        ui.selectable_value(&mut self.team, id.clone(), name);
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("archive-last-month")).clicked() {
                let today = Local::now().date_naive();
                self.from = month_start(today).to_string();
                self.until = today.to_string();
            }
            ui.label(t("archive-from"));
            ui.add(egui::TextEdit::singleline(&mut self.from).desired_width(86.));
            ui.label(t("archive-until"));
            ui.add(egui::TextEdit::singleline(&mut self.until).desired_width(86.));
            ui.checkbox(&mut self.all_leagues, t("archive-all-leagues"))
                .on_hover_text(t("archive-all-leagues-hint"));
            if ui.button(t("archive-fetch")).clicked() {
                let leagues = if self.all_leagues {
                    LEAGUES.iter().map(|l| l.0).collect()
                } else {
                    vec![LEAGUES[self.league].0]
                };
                match (
                    self.from.parse::<NaiveDate>(),
                    self.until.parse::<NaiveDate>(),
                ) {
                    (Ok(a), Ok(b)) => {
                        self.start(Task::Dates(leagues, a, b, self.team.clone()), ui.ctx())
                    }
                    _ => self.error = t("archive-date-error"),
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.id)
                    .hint_text(t("archive-id"))
                    .desired_width(140.),
            );
            if ui
                .add_enabled(
                    !self.id.trim().is_empty(),
                    egui::Button::new(t("archive-get")),
                )
                .clicked()
            {
                self.start(
                    Task::Refresh(LEAGUES[self.league].0.into(), self.id.trim().into()),
                    ui.ctx(),
                );
            }
        });
    }

    fn browser(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        options: &mut feed::Options,
        managed: bool,
    ) -> bool {
        let t = |key| lang.t(key);
        self.ensure_open(ui);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(self.job.is_none(), egui::Button::new(t("archive-import")))
                .clicked()
                && let Some(paths) = rfd::FileDialog::new()
                    .add_filter("ESPN / Python", &["json", "sqlite3", "sqlite", "db"])
                    .pick_files()
            {
                self.start(Task::Import(paths), ui.ctx());
            }
            if managed {
                ui.checkbox(&mut options.archive_finals, t("archive-auto"))
                    .on_hover_text(t("archive-auto-hint"));
                if options.archive_finals {
                    ui.checkbox(&mut options.archive_live, t("archive-live"))
                        .on_hover_text(t("archive-live-hint"));
                }
            }
        });
        ui.add_enabled_ui(self.job.is_none(), |ui| {
            ui.collapsing(t("archive-download"), |ui| {
                self.downloads(ui, lang, options)
            });
        });
        if let Some(j) = &self.job {
            ui.horizontal_wrapped(|ui| {
                let p = &j.progress;
                let n = p.done.load(Ordering::Relaxed);
                let total = p.total.load(Ordering::Relaxed);
                ui.spinner();
                if total > 0 {
                    ui.label(format!("{n} / {total}"));
                } else if n > 0 {
                    ui.label(n.to_string());
                }
                if !j.reload && ui.button(t("cancel")).clicked() {
                    p.cancel.store(true, Ordering::Relaxed);
                }
            });
        }
        if !self.notice.is_empty() {
            ui.weak(&self.notice);
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
        self.match_picker(ui, lang)
    }

    fn ensure_open(&mut self, ui: &Ui) {
        if !self.opened {
            self.opened = true;
            let today = Local::now().date_naive();
            self.from = (today - chrono::Days::new(6)).to_string();
            self.until = today.to_string();
            self.start(Task::List(None), ui.ctx());
        }
    }

    pub(super) fn player_match(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
    ) -> Option<&pixel_football::archive::Match> {
        self.ensure_open(ui);
        if self.job.is_some() {
            ui.spinner();
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, &self.error);
        }
        if !self.match_picker(ui, lang) {
            return None;
        }
        self.viewer.as_ref().map(|v| &v.data)
    }

    fn match_picker(&mut self, ui: &mut Ui, lang: &I18n) -> bool {
        let selected = self
            .viewer
            .as_ref()
            .map(|viewer| viewer.data.game.id.as_str());
        let (visible, task) = self.matches.show(ui, lang, selected, self.job.is_none());
        if let Some(task) = task {
            self.start(task, ui.ctx());
        }
        visible && !self.job.as_ref().is_some_and(|job| job.reload)
    }
}

fn month_start(today: NaiveDate) -> NaiveDate {
    today - chrono::Months::new(1) + chrono::Days::new(1)
}

fn league_name(code: &str) -> &str {
    LEAGUES.iter().find(|p| p.0 == code).map_or(code, |p| p.1)
}

impl Editor {
    pub fn poll_archive(&mut self, ctx: &egui::Context) {
        let finals = self.live_match.take_finals();
        let lib = &mut self.archive;
        let opts = &self.live_match.options;
        let save = self.profiles.managed
            && self.profiles.owns_lock()
            && opts.enabled
            && opts.archive_finals;
        if save {
            lib.pending.extend(finals);
        } else {
            lib.pending.clear();
        }
        lib.poll(ctx, &self.lang);
        if save
            && opts.archive_live
            && lib.job.is_none()
            && let Some(report) = self.live_match.live_report()
        {
            lib.start(Task::Live(report), ctx);
        }
    }

    pub(super) fn archive_ui(&mut self, ui: &mut Ui) {
        let lib = &mut self.archive;
        let visible = lib.browser(
            ui,
            &self.lang,
            &mut self.live_match.options,
            self.profiles.managed && self.profiles.owns_lock(),
        );
        if !visible {
            if (self.snapshot.scheduled || self.snapshot.schedule_pending > 0)
                && ui.button(self.lang.t("archive-stop-all")).clicked()
            {
                self.cancel_inserts();
            }
            return;
        }
        let Some(view) = &mut lib.viewer else {
            return;
        };
        ui.separator();
        let size = self
            .doc
            .wall()
            .ok()
            .map(|w| w.size())
            .filter(|&(w, h)| w.saturating_mul(h) <= 16384)
            .unwrap_or((64, 16));
        view.leds.spacing = self.preview.leds.spacing;
        view.set_hold(lib.playback.board);
        let action = view.show(
            ui,
            &self.lang,
            &self.registry,
            size,
            &mut self.live_match.options,
            lib.job.is_none(),
        );
        lib.playback = view.playback();
        let mut add = false;
        let mut stop = false;
        ui.horizontal_wrapped(|ui| {
            target::picker(ui, &self.lang, &self.doc, &mut lib.playlist);
            let key = if view.is_board() {
                "live-add"
            } else {
                "archive-add"
            };
            add = ui
                .add_enabled(!view.clips.is_empty(), egui::Button::new(self.lang.t(key)))
                .clicked();
            if (self.snapshot.scheduled || self.snapshot.schedule_pending > 0)
                && ui.button(self.lang.t("archive-stop-all")).clicked()
            {
                stop = true;
            }
        });
        if stop {
            self.cancel_inserts();
            return;
        }
        if add {
            match replay::append(&mut self.doc, &lib.playlist, &view.clips) {
                Ok(()) => {
                    lib.notice = format!("{}  {}", self.lang.t("archive-added"), lib.playlist)
                }
                Err(e) => lib.error = e.to_string(),
            }
        }
        match action {
            Action::Refresh => {
                let g = &view.data.game;
                let code = if LEAGUES.iter().any(|v| v.0 == g.league) {
                    g.league.clone()
                } else {
                    "all".into()
                };
                let task = Task::Refresh(code, g.id.clone());
                lib.start(task, ui.ctx());
            }
            Action::Send | Action::Test(_) => {
                let clips = if let Action::Test(cue) = action {
                    vec![*cue]
                } else {
                    view.delivery(&self.registry, size)
                };
                let status = self.player.status();
                if self.busy() || status.paused || status.uploading {
                    self.archive.error = self.lang.t("schedule-busy");
                } else if status.playing {
                    if !self.player.schedule_with_end(
                        status.playback_id,
                        clips,
                        self.live_match.options.replay_end(),
                    ) {
                        self.archive.error = self.lang.t("schedule-busy");
                    } else {
                        self.archive.notice = self.lang.t("archive-queued");
                    }
                } else if self.has_display() {
                    self.connect_insert(clips);
                } else {
                    match self
                        .player
                        .play_schedule(self.doc.clone(), clips, vec![], None)
                    {
                        Ok(()) => self.output = true,
                        Err(e) => self.archive.error = e.to_string(),
                    }
                }
            }
            Action::None => {}
        }
    }
}
