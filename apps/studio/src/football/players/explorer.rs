use super::{
    I18n, Match, Player, Roster, Thumbnails, Ui, egui, player_name, role, row_height, stats,
};
use crate::football::archive::visit_reports;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const PAGE: usize = 5;
const BUDGET: usize = 128 * 1024 * 1024;
mod season;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct Progress {
    done: AtomicUsize,
    cancel: AtomicBool,
}

#[derive(Default)]
struct History {
    rows: Vec<(usize, usize)>,
    names: Vec<String>,
}

#[derive(Default)]
struct Index {
    reports: Vec<Match>,
    players: Vec<History>,
    failed: usize,
}

fn player_cost(player: &Player) -> usize {
    let stats = player
        .stats
        .iter()
        .map(|[k, v]| k.len() + v.len() + 96)
        .sum::<usize>();
    512 + player.position.len() + player.name.len() * 4 + stats
}

impl Index {
    fn read(path: &Path, progress: &Progress, mut budget: usize) -> Result<Self, &'static str> {
        let mut index = Self::default();
        let mut overflow = false;
        visit_reports(path, |report| {
            if progress.cancel.load(Ordering::Relaxed) {
                return false;
            }
            progress.done.fetch_add(1, Ordering::Relaxed);
            let Ok(Match {
                game,
                mut players,
                formations,
                ..
            }) = report
            else {
                index.failed += 1;
                return true;
            };
            if players.is_empty() {
                return true;
            }
            let cost = 4096 + players.iter().map(player_cost).sum::<usize>();
            let Some(left) = budget.checked_sub(cost) else {
                overflow = true;
                return false;
            };
            budget = left;
            for p in &mut players {
                p.headshot = String::new();
            }
            index.reports.push(Match {
                game,
                players,
                formations,
                ..Default::default()
            });
            true
        })
        .map_err(|_| "lineup-read-error")?;
        if overflow {
            return Err("explorer-limit");
        }
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("archive-stopped");
        }
        index.reports.sort_unstable_by(|a, b| {
            b.game
                .kickoff_unix
                .cmp(&a.game.kickoff_unix)
                .then_with(|| a.game.id.cmp(&b.game.id))
        });
        let mut players = HashMap::<&str, History>::new();
        for (m, report) in index.reports.iter().enumerate() {
            for (p, player) in report.players.iter().enumerate() {
                let person = players.entry(&player.id).or_default();
                person.rows.push((m, p));
                person.names.push(player.name.to_lowercase());
            }
        }
        index.players = players.into_values().collect();
        index.players.sort_unstable_by(|a, b| {
            a.names[0].cmp(&b.names[0]).then_with(|| {
                let id = |(m, p): (usize, usize)| &index.reports[m].players[p].id;
                id(a.rows[0]).cmp(id(b.rows[0]))
            })
        });
        for person in &mut index.players {
            person.names.sort_unstable();
            person.names.dedup();
        }
        Ok(index)
    }

    fn latest(&self, i: usize) -> (&Match, &Player) {
        let (m, p) = self.players[i].rows[0];
        (&self.reports[m], &self.reports[m].players[p])
    }

    fn search(&self, query: &str) -> Vec<usize> {
        let term = query.trim().to_lowercase();
        self.players
            .iter()
            .enumerate()
            .filter_map(|(i, person)| {
                (term.is_empty()
                    || self.latest(i).1.id == term
                    || person.names.iter().any(|name| name.contains(&term)))
                .then_some(i)
            })
            .collect()
    }
}

struct Job {
    progress: Arc<Progress>,
    thread: JoinHandle<Result<Index, &'static str>>,
}

#[derive(Default)]
pub(super) struct Explorer {
    job: Option<Job>,
    error: Option<&'static str>,
    results: Option<Results>,
    query: String,
}

impl Drop for Explorer {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.progress.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Explorer {
    fn load(&mut self, ctx: egui::Context) {
        self.error = None;
        self.results = None;
        let progress = Arc::new(Progress::default());
        let count = Arc::clone(&progress);
        let task = thread::Builder::new()
            .name("player-history".into())
            .spawn(move || {
                let path = crate::startup::dirs()
                    .map_err(|_| "lineup-read-error")?
                    .data_local_dir()
                    .join("football/matches.sqlite3");
                let result = Index::read(&path, &count, BUDGET);
                ctx.request_repaint();
                result
            });
        match task {
            Ok(thread) => self.job = Some(Job { thread, progress }),
            Err(_) => self.error = Some("lineup-read-error"),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui, lang: &I18n, photos: &mut Thumbnails) {
        if self.job.is_none() && self.results.is_none() && self.error.is_none() {
            self.load(ui.ctx().clone());
        }
        if let Some(job) = &self.job {
            if !job.thread.is_finished() {
                ui.horizontal_wrapped(|ui| {
                    ui.spinner();
                    ui.label(lang.t("explorer-loading"));
                    ui.label(job.progress.done.load(Ordering::Relaxed).to_string());
                    if ui.button(lang.t("cancel")).clicked() {
                        job.progress.cancel.store(true, Ordering::Relaxed);
                    }
                });
                ui.ctx().request_repaint_after(Duration::from_millis(150));
                return;
            }
            let job = self.job.take().unwrap();
            match job.thread.join().unwrap_or(Err("lineup-read-error")) {
                Ok(index) => self.results = Some(Results::new(index, &self.query)),
                Err(key) => self.error = Some(key),
            }
        }
        if let Some(error) = self.error {
            ui.colored_label(ui.visuals().warn_fg_color, lang.t(error));
        }
        if let Some(data) = &mut self.results
            && data.roster(ui, lang, photos)
        {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let mut changed = ui
                .add(
                    egui::TextEdit::singleline(&mut self.query)
                        .char_limit(80)
                        .hint_text(lang.t("explorer-search"))
                        .desired_width(ui.available_width().min(220.)),
                )
                .changed();
            if !self.query.is_empty() && ui.small_button(lang.t("settings-clear")).clicked() {
                self.query.clear();
                changed = true;
            }
            if ui.button(lang.t("live-refresh")).clicked() {
                self.load(ui.ctx().clone());
            } else if changed && let Some(data) = &mut self.results {
                data.search(&self.query);
            }
        });
        if let Some(data) = &mut self.results {
            data.show(ui, lang, photos);
        }
    }
}

struct Results {
    index: Index,
    hits: Vec<usize>,
    player: Option<usize>,
    offset: usize,
    lineup: Option<(usize, Option<usize>, bool)>,
    reset_scroll: bool,
    season: season::Comparison,
}

impl Results {
    fn new(index: Index, query: &str) -> Self {
        let hits = index.search(query);
        Self {
            player: hits.first().copied(),
            hits,
            index,
            offset: 0,
            lineup: None,
            reset_scroll: true,
            season: Default::default(),
        }
    }

    fn search(&mut self, query: &str) {
        self.hits = self.index.search(query);
        self.player = self.hits.first().copied();
        self.offset = 0;
        self.reset_scroll = true;
    }

    fn roster(&mut self, ui: &mut Ui, lang: &I18n, photos: &mut Thumbnails) -> bool {
        let Some((m, selection, reveal)) = &mut self.lineup else {
            return false;
        };
        if ui.button(lang.t("explorer-back")).clicked() {
            self.lineup = None;
            return false;
        }
        let report = &self.index.reports[*m];
        heading(ui, report);
        let area = egui::ScrollArea::vertical()
            .id_salt(("history-roster", &report.game.id))
            .max_height((ui.available_height() - 94.).clamp(155., 540.));
        Roster::saved(report).show(ui, area, lang, "", photos, (selection, reveal));
        true
    }

    fn show(&mut self, ui: &mut Ui, lang: &I18n, photos: &mut Thumbnails) {
        let index = &self.index;
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{} / {} {}  ·  {} {}",
                self.hits.len(),
                index.players.len(),
                lang.t("archive-players"),
                index.reports.len(),
                lang.t("archive-games")
            ));
            if index.failed > 0 {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{} {}", index.failed, lang.t("archive-failed")),
                );
            }
        });
        if self.hits.is_empty() {
            ui.weak(lang.t("explorer-no-players"));
            return;
        }
        let mut area = egui::ScrollArea::vertical()
            .id_salt("history-players")
            .max_height(130.);
        if std::mem::take(&mut self.reset_scroll) {
            area = area.vertical_scroll_offset(0.);
        }
        let height = row_height(ui);
        area.show_rows(ui, height, self.hits.len(), |ui, range| {
            for row in range {
                let i = self.hits[row];
                let (report, p) = index.latest(i);
                let team = if p.away {
                    &report.game.away
                } else {
                    &report.game.home
                };
                let text = format!("{}  ·  {team}  ·  ESPN {}", p.name, p.id);
                let button = egui::Button::selectable(
                    self.player == Some(i),
                    (
                        photos.portrait(ui, &p.id),
                        text.as_str(),
                        egui::Atom::grow(),
                    ),
                )
                .min_size(egui::vec2(ui.available_width(), height))
                .truncate();
                if ui
                    .push_id(&p.id, |ui| ui.add(button))
                    .inner
                    .on_hover_text(&text)
                    .clicked()
                {
                    self.player = Some(i);
                    self.offset = 0;
                }
            }
        });
        let Some(i) = self.player else { return };
        let person = &index.players[i];
        let (_, player) = index.latest(i);
        ui.separator();
        ui.strong(format!("{}  ·  ESPN {}", player.name, player.id));
        ui.collapsing(lang.t("season-title"), |ui| {
            self.season.show(ui, lang, index, i);
        });
        let n = person.rows.len();
        ui.horizontal_wrapped(|ui| {
            if n > PAGE
                && ui
                    .add_enabled(self.offset > 0, egui::Button::new("◀"))
                    .clicked()
            {
                self.offset -= PAGE;
            }
            if n > PAGE
                && ui
                    .add_enabled(self.offset + PAGE < n, egui::Button::new("▶"))
                    .clicked()
            {
                self.offset += PAGE;
            }
            ui.weak(format!(
                "{}–{} / {n} {}",
                self.offset + 1,
                (self.offset + PAGE).min(n),
                lang.t("archive-games")
            ));
        });
        for &(m, p) in person.rows.iter().skip(self.offset).take(PAGE) {
            let report = &index.reports[m];
            let player = &report.players[p];
            ui.separator();
            heading(ui, report);
            ui.horizontal_wrapped(|ui| {
                let team = if player.away {
                    &report.game.away_name
                } else {
                    &report.game.home_name
                };
                ui.label(format!(
                    "{team}  ·  {}  {}  {}",
                    player_name(player),
                    player.position,
                    role(lang, player)
                ));
                if ui.small_button(lang.t("explorer-roster")).clicked() {
                    self.lineup = Some((m, Some(p), true));
                }
            });
            stats(ui, lang, player);
        }
    }
}

fn heading(ui: &mut Ui, report: &Match) {
    let g = &report.game;
    let date = chrono::DateTime::from_timestamp(g.kickoff_unix, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default();
    let score = if g.finished || g.live {
        format!("{}–{}", g.home_score, g.away_score)
    } else {
        "–".to_owned()
    };
    ui.weak(date);
    ui.strong(format!("{}  {score}  {}", g.home_name, g.away_name));
}
