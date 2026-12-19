use super::{Arc, Duration, Fixture, Instant, MatchEvent, Report, live};
use pixel_football::archive::Event;
use std::collections::{HashMap, VecDeque};
use std::thread::{Builder, JoinHandle};

type Fetch = fn(&Fixture) -> anyhow::Result<live::Summary>;
const HISTORY: usize = 500;

struct Job {
    generation: u64,
    task: JoinHandle<anyhow::Result<live::Summary>>,
}

struct Match {
    generation: u64,
    game: Fixture,
    source_period: u8,
    missing_clock: bool,
    due: Instant,
    tracking: live::DetailTracker,
    lineups: Option<Result<Arc<[live::Lineup; 2]>, ()>>,
    data: Option<Arc<live::Summary>>,
    activity: Arc<VecDeque<Arc<str>>>,
    last: Option<Instant>,
    archived: Option<(Instant, u8, u8, u8)>,
    failed: bool,
}

#[derive(Default)]
pub(super) struct Summary {
    games: Vec<Match>,
    generation: u64,
    jobs: Vec<Job>,
}

fn same(a: &Fixture, b: &Fixture) -> bool {
    a.id == b.id && a.home_id == b.home_id && a.away_id == b.away_id && a.league == b.league
}

impl Match {
    fn update(&mut self, game: &Fixture) {
        self.source_period = game.period;
        self.missing_clock = game.live && game.clock.is_empty();
        let mut next = game.clone();
        next.recover_clock(self.data.as_deref(), &self.game);
        self.game = next;
    }

    fn record(&mut self, data: &live::Summary) {
        fn key(play: &Event) -> (&str, u8, &str, &str, &str, &str) {
            if !play.detail.is_empty() {
                return ("", play.period, &play.clock, "", "", &play.detail);
            }
            (
                &play.id,
                play.period,
                &play.clock,
                &play.code,
                &play.player,
                &play.detail,
            )
        }
        let previous = self.data.as_deref();
        let mut seen = HashMap::new();
        for event in previous
            .into_iter()
            .flat_map(|s| s.events.iter().rev().take(HISTORY))
        {
            *seen.entry(key(event)).or_insert(0usize) += 1;
        }
        let mut append = |text: String| {
            let rows = Arc::make_mut(&mut self.activity);
            rows.push_front(text.into());
            rows.truncate(HISTORY);
        };
        let game = &data.game;
        if previous.is_none_or(|s| {
            s.game.home_score != game.home_score
                || s.game.away_score != game.away_score
                || s.game.clock != game.clock
                || s.game.status != game.status
                || s.stats.period != data.stats.period
        }) {
            let period = data.stats.period;
            let period = if period == 0 {
                String::new()
            } else {
                format!("P{period}")
            };
            append(format!(
                "{} {}–{} {}  {}  {period}  {}",
                game.home, game.home_score, game.away_score, game.away, game.clock, game.status
            ));
        }
        for event in data.events.iter().rev().take(HISTORY).rev() {
            if let Some(count) = seen.get_mut(&key(event)).filter(|n| **n > 0) {
                *count -= 1;
            } else {
                if event.detail.is_empty() {
                    append(format!(
                        "{}  {}  {}",
                        event.clock, event.label, event.player
                    ));
                } else {
                    append(format!("{}  {}", event.clock, event.detail));
                }
            }
        }
    }

    fn receive(&mut self, data: Option<live::Summary>, now: Instant) -> bool {
        let Some(data) = data.filter(|s| same(&self.game, &s.game)) else {
            self.failed = true;
            if self
                .last
                .is_none_or(|t| now.saturating_duration_since(t) > super::STALE)
            {
                self.lineups = Some(Err(()));
                self.data = None;
                self.activity = Default::default();
            }
            self.due = now
                + Duration::from_secs(if self.game.live {
                    15
                } else if self.game.kickoff_unix > chrono::Utc::now().timestamp() + 7200 {
                    900
                } else {
                    60
                });
            return false;
        };
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) > super::STALE)
            && self.game.live
            && self.data.as_ref().is_none_or(|previous| previous.game.live)
            && self.tracking.deadline().is_none()
        {
            self.tracking = Default::default();
        }
        self.last = Some(now);
        self.failed = false;
        if !matches!(&self.lineups, Some(Ok(sides)) if **sides == data.lineups) {
            self.lineups = Some(Ok(Arc::new(data.lineups.clone())));
        }
        crate::football::art::live(&data);
        self.record(&data);
        if self.game.live && (self.missing_clock || self.source_period == 0)
            || matches!(self.game.clock.as_str(), "HT" | "FT")
        {
            let mut next = self.game.clone();
            next.period = self.source_period;
            if self.missing_clock {
                next.clock.clear();
            }
            next.recover_clock(Some(&data), &self.game);
            self.game = next;
        }
        let complete = data
            .lineups
            .iter()
            .all(|l| !l.formation.is_empty() && l.starters.len() == 11);
        self.data = Some(Arc::new(data));
        self.due = now
            + Duration::from_secs(if self.game.live {
                15
            } else if self.game.finished
                || self.game.kickoff_unix > chrono::Utc::now().timestamp() + 7200
            {
                1800
            } else if complete {
                300
            } else {
                60
            });
        true
    }
}
impl Summary {
    pub(super) fn checkpoint(&mut self, now: Instant) -> Option<Arc<live::Summary>> {
        self.games.iter_mut().find_map(|entry| {
            let received = entry.last?;
            let report = entry.data.as_ref()?;
            let g = &report.game;
            let minute = Duration::from_secs(60);
            if entry.failed
                || !entry.game.live
                || !g.live
                || report.json.is_none()
                || now.saturating_duration_since(received) > minute
                || entry.archived.is_some_and(|(at, home, away, period)| {
                    received.saturating_duration_since(at) < minute
                        && (home, away, period) == (g.home_score, g.away_score, g.period)
                })
            {
                return None;
            }
            entry.archived = Some((received, g.home_score, g.away_score, g.period));
            Some(report.clone())
        })
    }

    pub(super) fn pending_finals(&self) -> impl Iterator<Item = &Fixture> {
        self.games
            .iter()
            .filter(|entry| entry.game.finished && entry.tracking.deadline().is_some())
            .map(|entry| &entry.game)
    }

    pub fn retain(&mut self, options: &super::Options) {
        self.games
            .retain(|entry| options.targets().any(|target| target.accepts(&entry.game)));
    }

    pub fn select(&mut self, report: &mut Report) {
        let mut wanted = Vec::<&Fixture>::new();
        for game in report
            .game
            .iter()
            .chain(report.rows.iter().filter_map(|row| row.game.as_ref()))
        {
            if !wanted.iter().any(|g| g.id == game.id) {
                wanted.push(game);
            }
        }
        self.games.retain(|entry| {
            wanted.iter().any(|g| same(g, &entry.game)) || entry.tracking.deadline().is_some()
        });
        for fixture in wanted {
            if let Some(entry) = self.games.iter_mut().find(|e| same(&e.game, fixture)) {
                if entry.game.live != fixture.live || entry.game.finished != fixture.finished {
                    entry.due = Instant::now();
                }
                entry.update(fixture);
            } else {
                self.generation = self.generation.wrapping_add(1);
                self.games.push(Match {
                    generation: self.generation,
                    game: fixture.clone(),
                    source_period: fixture.period,
                    missing_clock: fixture.live && fixture.clock.is_empty(),
                    due: Instant::now(),
                    tracking: Default::default(),
                    lineups: None,
                    data: None,
                    activity: Default::default(),
                    last: None,
                    archived: None,
                    failed: false,
                });
            }
        }
        self.publish(report);
    }

    fn publish(&self, report: &mut Report) {
        for row in &mut report.rows {
            let entry = row
                .game
                .as_ref()
                .and_then(|game| self.games.iter().find(|entry| same(&entry.game, game)));
            if let (Some(game), Some(entry)) = (&mut row.game, entry) {
                game.clock.clone_from(&entry.game.clock);
                game.whistle.clone_from(&entry.game.whistle);
                game.period = entry.game.period;
            }
            row.lineup = entry
                .and_then(|entry| entry.lineups.as_ref()?.as_ref().ok())
                .cloned();
        }
        let current = report
            .game
            .as_ref()
            .and_then(|g| self.games.iter().find(|e| same(&e.game, g)));
        report.lineups = current.and_then(|m| m.lineups.clone());
        if let (Some(game), Some(entry)) = (&mut report.game, current) {
            game.clock.clone_from(&entry.game.clock);
            game.whistle.clone_from(&entry.game.whistle);
            game.period = entry.game.period;
        }
        report.summary = current.and_then(|m| m.data.clone());
        report.activity = current.map(|m| m.activity.clone()).unwrap_or_default();
        report.details_failed = current.is_some_and(|m| m.failed);
    }

    pub fn suppress_pending(&mut self) {
        for entry in &mut self.games {
            entry.tracking.suppress_pending();
        }
    }

    pub fn get(&self, game: &Fixture) -> Option<&live::Summary> {
        self.games
            .iter()
            .find(|e| same(&e.game, game))?
            .data
            .as_deref()
    }

    pub(super) fn fresh(&self, game: &Fixture, now: Instant) -> Option<&live::Summary> {
        self.games
            .iter()
            .find(|e| same(&e.game, game) && !e.failed && e.last == Some(now))?
            .data
            .as_deref()
    }

    pub fn tick(
        &mut self,
        report: &mut Report,
        now: Instant,
        refresh: bool,
        delay: &mut Duration,
        fetch: Fetch,
        events: &[(Fixture, Vec<MatchEvent>)],
    ) -> Vec<live::Notice> {
        let mut notices = Vec::new();
        for (game, _) in events {
            if let Some(entry) = self.games.iter_mut().find(|e| same(&e.game, game)) {
                entry.update(game);
            } else {
                self.generation = self.generation.wrapping_add(1);
                self.games.push(Match {
                    generation: self.generation,
                    game: game.clone(),
                    source_period: game.period,
                    missing_clock: game.live && game.clock.is_empty(),
                    due: now,
                    tracking: Default::default(),
                    lineups: None,
                    data: None,
                    activity: Default::default(),
                    last: None,
                    archived: None,
                    failed: false,
                });
            }
        }
        let mut done = Vec::new();
        for i in (0..self.jobs.len()).rev() {
            if self.jobs[i].task.is_finished() {
                let job = self.jobs.swap_remove(i);
                done.push((job.generation, job.task.join().ok().and_then(Result::ok)));
            }
        }
        self.games
            .sort_by_key(|m| (!m.game.live && m.tracking.deadline().is_none(), m.due));
        for entry in &mut self.games {
            let signals = events
                .iter()
                .find(|(f, _)| same(f, &entry.game))
                .map_or(&[][..], |p| p.1.as_slice());
            let fresh = done
                .iter_mut()
                .find(|(id, _)| *id == entry.generation)
                .is_some_and(|(_, data)| entry.receive(data.take(), now));
            if refresh || !signals.is_empty() {
                entry.due = now;
            }
            let game = &entry.game;
            notices.extend(entry.tracking.observe(
                game,
                signals,
                if fresh { entry.data.as_deref() } else { None },
                now,
            ));
            if let Some(due) = entry.tracking.deadline() {
                entry.due = entry.due.min(now + Duration::from_secs(5)).min(due);
                *delay = (*delay).min(due.saturating_duration_since(now));
            }
            if self.jobs.iter().any(|j| j.generation == entry.generation) {
                continue;
            }
            if entry.due <= now {
                if self.jobs.len() >= 3 {
                    continue;
                }
                let game = game.clone();
                match Builder::new()
                    .name("football-details".into())
                    .spawn(move || fetch(&game))
                {
                    Ok(task) => self.jobs.push(Job {
                        generation: entry.generation,
                        task,
                    }),
                    Err(_) => {
                        entry.failed = true;
                        entry.due = now + Duration::from_secs(60);
                    }
                }
            } else {
                *delay = (*delay).min(entry.due.saturating_duration_since(now));
            }
        }
        if !self.jobs.is_empty() {
            *delay = (*delay).min(Duration::from_millis(250));
        }
        self.publish(report);
        notices
    }
}

#[cfg(test)]
mod tests;
