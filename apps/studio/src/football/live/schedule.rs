use super::lineup::clips;
use super::{Editor, Fixture, I18n, Scene, Ui, egui, feed};
#[cfg(test)]
use chrono::Local;
#[cfg(test)]
use pixel_core::Layer;
use pixel_show::{
    playback::{LiveScene, Playback, Snapshot},
    schedule::MatchSchedule,
};
#[cfg(test)]
use serde_json::json;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(test)]
mod tests;
mod warmup;

fn duration_parts(seconds: u32) -> [u32; 3] {
    [seconds / 3600, seconds / 60 % 60, seconds % 60]
}

fn duration_input(input: &str, max: u32) -> Option<f64> {
    let value = input.trim().parse::<u32>().ok()?;
    (value <= max).then_some(f64::from(value))
}

fn announcement_input(input: &str) -> Option<f64> {
    let value = input.trim().replace(',', ".").parse::<f64>().ok()?;
    (value.fract() == 0. && (1.0..=120.0).contains(&value)).then_some(value)
}

pub fn match_schedule_ui(ui: &mut Ui, lang: &I18n, settings: &mut MatchSchedule) {
    ui.checkbox(&mut settings.enabled, lang.t("match-auto"));
    ui.weak(lang.t("match-auto-help"));
    let (mut lead, mut board, mut announcement) = settings.timing();
    let mut edited = false;
    for (label, duration) in [("match-warmup", &mut lead), ("match-board", &mut board)] {
        ui.label(lang.t(label));
        ui.horizontal(|ui| {
            let mut parts = duration_parts(*duration);
            for (i, part) in parts.iter_mut().enumerate() {
                if i > 0 {
                    ui.label(":");
                }
                let max = if i == 0 { 999 } else { 59 };
                let field = egui::DragValue::new(part)
                    .range(0..=max)
                    .update_while_editing(false)
                    .custom_parser(|input| duration_input(input, max));
                edited |= ui.add(field).changed();
            }
            *duration = parts[0] * 3600 + parts[1] * 60 + parts[2];
        });
    }
    ui.weak(lang.t("match-times"));
    ui.checkbox(
        &mut settings.scrolling_lineups,
        lang.t("match-scroll-lineups"),
    );
    ui.horizontal_wrapped(|ui| {
        ui.label(lang.t("match-announce"));
        edited |= ui
            .add(
                egui::DragValue::new(&mut announcement)
                    .range(1..=120)
                    .suffix(" s")
                    .update_while_editing(false)
                    .custom_parser(announcement_input),
            )
            .changed();
    });
    if edited {
        settings.prematch_lead_seconds = lead;
        settings.preboard_lead_seconds = board.min(lead);
        settings.prematch_seconds = announcement;
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    Announcement,
    Warmup,
    Board,
    Final,
}

fn select<'a>(
    report: &'a feed::Report,
    settings: &MatchSchedule,
    now: i64,
) -> Option<(&'a Fixture, Phase)> {
    let (lead, board, _) = settings.timing();
    let games = || {
        report
            .rows
            .iter()
            .flat_map(|row| {
                row.game.iter().chain(row.next.iter().filter(|next| {
                    next.kickoff_unix > now && next.kickoff_unix - now <= i64::from(lead)
                }))
            })
            .filter(|game| !game.finished)
            .filter(|game| !report.pending_finals.iter().any(|g| g.id == game.id))
    };
    if let Some(game) = games().find(|f| f.live && f.clock != "HT") {
        return Some((game, Phase::Board));
    }
    if games().any(|f| f.live) {
        return None;
    }
    let game = games()
        .filter(|f| matches!(f.status.as_str(), "STATUS_SCHEDULED" | "STATUS_DELAYED"))
        .filter(|f| f.kickoff_unix > 0 && f.kickoff_unix >= now - 900)
        .filter(|f| {
            !report.rows.iter().any(|row| {
                row.game
                    .as_ref()
                    .is_some_and(|g| g.finished && g.id == f.id)
            })
        })
        .min_by_key(|f| f.kickoff_unix)?;
    let remaining = game.kickoff_unix - now;
    let phase = if remaining <= i64::from(board) {
        Phase::Board
    } else if remaining <= i64::from(lead) {
        Phase::Warmup
    } else {
        Phase::Announcement
    };
    Some((game, phase))
}

#[cfg(test)]
fn text(name: String, ticker: bool) -> Scene {
    let settings = json!({"text": name, "ticker": ticker, "speed": 28, "repeat": true});
    Scene {
        name,
        layers: vec![Layer::new("text", settings)],
    }
}

fn pregame(report: &feed::Report, game: &Fixture, scrolling: Option<&I18n>) -> Vec<(Scene, u64)> {
    let mut cards = Vec::new();
    let matches = |g: &Fixture| {
        g.id == game.id
            && g.home_id == game.home_id
            && g.away_id == game.away_id
            && g.league == game.league
    };
    let sides = if report.game.as_ref().is_some_and(matches) {
        report
            .lineups
            .as_ref()
            .and_then(|result| result.as_ref().ok())
    } else {
        report
            .rows
            .iter()
            .find(|row| row.game.as_ref().is_some_and(matches))
            .and_then(|row| row.lineup.as_ref())
    };
    if let Some(lang) = scrolling {
        cards = warmup::banners(report, game, sides.map(|s| s.as_ref()), lang);
    } else if let Some(sides) = sides {
        for players in [false, true] {
            for (index, team) in [&game.home, &game.away].into_iter().enumerate() {
                let before = cards.len();
                cards.extend(
                    clips(game, sides, players, Some(index), report.lettering)
                        .into_iter()
                        .filter(|(scene, _)| {
                            !players || scene.layers[0].settings["cards"].is_array()
                        }),
                );
                if cards.len() == before {
                    let fixture = pixel_football::archive::Match {
                        game: game.clone(),
                        ..Default::default()
                    };
                    let label = if players { "XI ?" } else { "Formation ?" };
                    let mut scene =
                        pixel_football::cards::info(&fixture, index == 1, team, label, 3000);
                    report.lettering.apply(&mut scene);
                    crate::football::art::decorate(&mut scene);
                    cards.push((scene, 3000));
                }
            }
        }
    }
    cards.push((feed::styled_board(game, report.palette), 8000));
    cards
}

struct Run {
    fixture: String,
    kickoff: i64,
    phase: Phase,
    started: Instant,
    suspended: Option<Instant>,
    cards: Vec<(Scene, u64)>,
    display: Option<Display>,
}

struct Display {
    key: i64,
    game: Fixture,
    style: super::super::prematch::Styles,
    size: (u32, u32),
    generation: u64,
    scene: Scene,
}

impl Run {
    fn new(game: &Fixture, phase: Phase, now: Instant) -> Self {
        Self {
            fixture: game.id.clone(),
            kickoff: game.kickoff_unix,
            phase,
            started: now,
            suspended: None,
            cards: vec![],
            display: None,
        }
    }

    fn scene(
        &mut self,
        game: &Fixture,
        report: &feed::Report,
        settings: &MatchSchedule,
        lang: &I18n,
        now: Instant,
        unix: i64,
    ) -> Option<Scene> {
        let elapsed = now.saturating_duration_since(self.started);
        match self.phase {
            // Match the detail tracker's confirmation window even if the feed stalls.
            Phase::Final if elapsed >= Duration::from_secs(60) => None,
            Phase::Board | Phase::Final => Some(feed::styled_board(game, report.palette)),
            Phase::Announcement => {
                let window = u64::from(settings.timing().2) * 1000;
                let scene = self.display(game, report, -(window as i64), now, |size| {
                    report.prematch.announcement(game, size, window)
                });
                let pass = scene.layers[0].settings["duration_ms"]
                    .as_u64()
                    .unwrap_or(window);
                let elapsed = now.saturating_duration_since(self.started);
                (elapsed < Duration::from_millis(pass + 200)).then_some(scene)
            }
            Phase::Warmup => {
                if elapsed >= Duration::from_secs(6) {
                    if self.cards.is_empty() {
                        self.cards =
                            pregame(report, game, settings.scrolling_lineups.then_some(lang));
                    }
                    let mut ms = elapsed.as_millis() as u64 - 6000;
                    for (scene, duration) in &self.cards {
                        if ms < *duration {
                            return Some(scene.clone());
                        }
                        ms -= duration;
                    }
                    self.cards.clear();
                    self.started = now;
                }
                let seconds = game.kickoff_unix.saturating_sub(unix).max(0);
                Some(self.display(game, report, seconds, now, |size| {
                    report.prematch.countdown(seconds, size)
                }))
            }
        }
    }
    fn display(
        &mut self,
        game: &Fixture,
        report: &feed::Report,
        key: i64,
        now: Instant,
        build: impl FnOnce((u32, u32)) -> Scene,
    ) -> Scene {
        let size = report.size.unwrap_or((64, 16));
        let generation = super::super::art::generation();
        if let Some(previous) = &self.display
            && previous.key == key
            && previous.size == size
            && previous.style == report.prematch
            && (key >= 0 || (previous.generation == generation && previous.game == *game))
        {
            return previous.scene.clone();
        }
        let scene = build(size);
        if self.phase == Phase::Announcement
            && self.display.as_ref().is_some_and(|d| d.scene != scene)
        {
            self.started = now;
        }
        self.display = Some(Display {
            key,
            size,
            generation,
            game: game.clone(),
            style: report.prematch.clone(),
            scene: scene.clone(),
        });
        scene
    }
}

#[derive(Default)]
pub(super) struct Automatic {
    handle: Option<(LiveScene, Scene)>,
    run: Option<Run>,
    last: Option<(u64, usize, u64, u64)>,
    dismissed: Option<String>,
}

impl Automatic {
    fn pending_final<'a>(&self, report: &'a feed::Report) -> Option<(&'a Fixture, Phase)> {
        self.handle.as_ref()?;
        let run = self.run.as_ref()?;
        if !matches!(run.phase, Phase::Board | Phase::Final) {
            return None;
        }
        report
            .pending_finals
            .iter()
            .find(|game| game.finished && game.id == run.fixture)
            .map(|game| (game, Phase::Final))
    }

    fn stop(&mut self) {
        self.handle = None;
        self.run = None;
        self.last = None;
    }

    fn update(
        &mut self,
        player: &Playback,
        status: &Snapshot,
        settings: &MatchSchedule,
        report: &feed::Report,
        lang: &I18n,
        (now, unix): (Instant, i64),
    ) {
        if !settings.enabled || !status.playing || status.paused || status.schedule_standalone {
            self.stop();
            return;
        }
        if self
            .handle
            .as_ref()
            .is_some_and(|(handle, _)| !handle.active())
        {
            self.stop();
        }
        let selected = match select(report, settings, unix) {
            Some((game, phase)) if game.live => Some((game, phase)),
            other => self.pending_final(report).or(other),
        };
        let Some((game, phase)) = selected else {
            self.stop();
            return;
        };
        if phase == Phase::Announcement
            && status
                .playlist_kinds
                .iter()
                .any(|id| id == super::super::prematch::ID)
        {
            self.stop();
            return;
        }
        if self.dismissed.as_ref() == Some(&game.id) {
            return;
        }
        self.dismissed = None;
        let remaining = status.duration_ms.saturating_sub(status.elapsed_ms);
        let position = (
            status.playback_id,
            status.index,
            status.elapsed_ms,
            remaining,
        );
        let looped = self
            .last
            .replace(position)
            .is_some_and(|(id, index, ms, tail)| {
                id == status.playback_id
                    && status.index == 0
                    && tail <= 1000
                    && status.elapsed_ms < 1000
                    && (index > 0 || ms > status.elapsed_ms)
            });
        if self.run.as_ref().is_none_or(|run| {
            run.fixture != game.id
                || run.phase != phase
                || (phase != Phase::Final && run.kickoff != game.kickoff_unix)
        }) {
            if phase == Phase::Announcement && (!looped || status.event.is_some()) {
                self.handle = None;
                self.run = None;
                return;
            }
            self.run = Some(Run::new(game, phase, now));
        }
        let run = self.run.as_mut().unwrap();
        if matches!(phase, Phase::Announcement | Phase::Warmup)
            && (status.schedule_pending > 0 || (status.event.is_some() && !status.live_scene))
        {
            run.suspended.get_or_insert(now);
            return;
        }
        if let Some(at) = run.suspended.take() {
            run.started += now.saturating_duration_since(at);
        }
        let Some(scene) = run.scene(game, report, settings, lang, now, unix) else {
            self.handle = None;
            self.run = None;
            return;
        };
        if let Some((handle, previous)) = &mut self.handle {
            if *previous != scene {
                handle.update(scene.clone());
                *previous = scene;
            }
        } else if !status.uploading
            && status.event.is_none()
            && status.schedule_pending == 0
            && !status
                .source_kinds
                .iter()
                .any(|kind| matches!(kind.as_str(), "football.live" | "football.scoreboard"))
            && let Some(handle) = player.show_live(status.playback_id, scene.clone())
        {
            if phase == Phase::Announcement {
                run.started = now;
            }
            self.handle = Some((handle, scene));
        }
    }
}

impl super::LiveMatch {
    pub fn automatic_active(&self) -> bool {
        self.automatic
            .handle
            .as_ref()
            .is_some_and(|(handle, _)| handle.active())
    }

    pub fn dismiss_match(&mut self) {
        if let Some(run) = self.automatic.run.take() {
            self.automatic.dismissed = Some(run.fixture);
        } else if let Some(game) = self.feed.report().game.filter(|g| g.live && !g.finished) {
            self.automatic.dismissed = Some(game.id);
        }
        self.automatic.stop();
    }
}

impl Editor {
    pub fn tick_match_schedule(&mut self) {
        let settings = &self.doc.schedule.football;
        if !settings.enabled
            || !self.doc.schedule.sources.football
            || !self.live_match.options.enabled
            || self.closing
        {
            self.live_match.release_schedule();
            return;
        }
        if self.held.active() || !self.snapshot.playing {
            self.live_match.automatic.stop();
            return;
        }
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let mut report = self.live_match.feed.report();
        report.size = pixel_core::validate_size(self.snapshot.size)
            .ok()
            .map(|_| self.snapshot.size);
        self.live_match.automatic.update(
            &self.player,
            &self.snapshot,
            settings,
            &report,
            &self.lang,
            (Instant::now(), unix),
        );
    }
}
