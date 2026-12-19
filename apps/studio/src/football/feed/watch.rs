use super::{Fixture, MatchEvent, Options, Row, STALE, Target, Tracker, changes, live};
use std::collections::HashMap;
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

const MAX_JOBS: usize = 4;

#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Eq, Debug)]
struct Query {
    league: String,
    date: String,
}

struct Source {
    query: Query,
    targets: Vec<Target>,
    games: Vec<Fixture>,
    missing: HashMap<String, Instant>,
    checked: Option<Instant>,
    failed: bool,
    due: Instant,
}

impl Source {
    fn new(query: Query, due: Instant) -> Self {
        Self {
            query,
            targets: vec![],
            games: vec![],
            missing: HashMap::new(),
            checked: None,
            failed: false,
            due,
        }
    }

    fn live_for(&self, target: &Target) -> bool {
        self.games.iter().any(|g| g.live && target.accepts(g))
    }

    fn expire(&mut self, now: Instant) -> bool {
        let count = self.games.len();
        self.games.retain(|g| {
            self.missing
                .get(&g.id)
                .is_none_or(|t| now.duration_since(*t) <= STALE)
        });
        self.missing.retain(|_, t| now.duration_since(*t) <= STALE);
        if self.failed
            && !self.games.is_empty()
            && self
                .checked
                .is_some_and(|then| now.duration_since(then) > STALE)
        {
            self.games.clear();
            return true;
        }
        count != self.games.len()
    }

    fn update(&mut self, result: Option<Vec<Fixture>>, now: Instant) {
        self.failed = result.is_none();
        if let Some(mut games) = result {
            games.retain(|f| self.targets.iter().any(|target| target.accepts(f)));
            // A successful response can omit just one live fixture.
            if let Some(last) = self.checked {
                for old in self.games.drain(..).filter(|g| g.live) {
                    if games.iter().any(|g| g.id == old.id) {
                        self.missing.remove(&old.id);
                    } else {
                        self.missing.entry(old.id.clone()).or_insert(last);
                        games.push(old);
                    }
                }
            }
            self.games = games;
            self.checked = Some(now);
        }
        self.expire(now);
        self.due = now
            + Duration::from_secs(if self.games.iter().any(|g| g.live) {
                15
            } else if self.failed || self.games.iter().any(|g| !g.finished) {
                60
            } else {
                300
            });
    }
}

pub(super) struct Job {
    query: Query,
    generation: u64,
    task: JoinHandle<anyhow::Result<Vec<Fixture>>>,
}

#[derive(Default)]
pub(super) struct Update {
    pub delay: Duration,
    pub changed: bool,
    pub events: Vec<(Fixture, Vec<MatchEvent>)>,
}

#[derive(Default)]
pub(super) struct Watch {
    generation: u64,
    day: String,
    sources: Vec<Source>,
    trackers: HashMap<String, (Tracker, Option<Instant>)>,
}

fn competitions(league: &str) -> impl Iterator<Item = &'static str> {
    live::LEAGUES
        .iter()
        .map(|&(code, _)| code)
        .filter(move |code| {
            *code == league
                || code.starts_with("uefa.")
                || league.starts_with("uefa.")
                || (league.starts_with("ned.") && *code == "ned.cup")
                || (league == "ned.cup" && code.starts_with("ned."))
        })
}

impl Watch {
    pub fn configure(&mut self, options: &Options, today: &str, now: Instant) {
        self.generation = self.generation.wrapping_add(1);
        self.day = today.to_owned();
        let mut previous = std::mem::take(&mut self.sources);
        let mut requests = Vec::new();
        for target in options.targets() {
            match target {
                Target::Match { league, date, .. } => {
                    requests.push((
                        Query {
                            league: league.clone(),
                            date: date.clone(),
                        },
                        target,
                    ));
                }
                Target::Club { league, .. } => {
                    for code in competitions(league) {
                        requests.push((
                            Query {
                                league: code.into(),
                                date: today.into(),
                            },
                            target,
                        ));
                    }
                    // A live match can finish after local midnight.
                    for source in &previous {
                        if source.query.date != today
                            && source.targets.contains(target)
                            && source.live_for(target)
                        {
                            requests.push((source.query.clone(), target));
                        }
                    }
                }
            }
        }
        for (query, target) in requests {
            let source = if let Some(i) = self.sources.iter().position(|s| s.query == query) {
                &mut self.sources[i]
            } else {
                let mut source = previous
                    .iter()
                    .position(|s| s.query == query)
                    .map(|i| previous.swap_remove(i))
                    .unwrap_or_else(|| Source::new(query, now));
                source.targets.clear();
                self.sources.push(source);
                self.sources.last_mut().unwrap()
            };
            source.targets.push(target.clone());
        }
        for source in &mut self.sources {
            source
                .games
                .retain(|f| source.targets.iter().any(|t| t.accepts(f)));
            source
                .missing
                .retain(|id, _| source.games.iter().any(|g| g.id == *id));
        }
        self.trackers.retain(|id, _| {
            self.sources
                .iter()
                .any(|s| s.games.iter().any(|f| f.id == *id))
        });
    }

    pub fn rows(&self, options: &Options) -> Vec<Row> {
        options
            .targets()
            .map(|target| {
                let mut row = Row::default();
                let mut pending = false;
                for source in self.sources.iter().filter(|s| s.targets.contains(target)) {
                    if source.failed
                        || source
                            .games
                            .iter()
                            .any(|g| source.missing.contains_key(&g.id) && target.accepts(g))
                    {
                        row.failed.push(source.query.league.clone());
                    } else if source.checked.is_none() {
                        pending = true;
                    }
                    if row.game.is_none() {
                        row.checked = row.checked.max(source.checked);
                    }
                    for game in source.games.iter().filter(|g| target.accepts(g)) {
                        if row.game.as_ref().is_none_or(|old| {
                            (!game.live, game.clock == "HT", game.finished)
                                < (!old.live, old.clock == "HT", old.finished)
                        }) {
                            row.game = Some(game.clone());
                            row.checked = source.missing.get(&game.id).copied().or(source.checked);
                        }
                    }
                }
                if pending && row.game.is_none() {
                    row.checked = None;
                }
                row
            })
            .collect()
    }

    fn receive(
        &mut self,
        generation: u64,
        query: &Query,
        result: Option<Vec<Fixture>>,
        now: Instant,
        update: &mut Update,
    ) {
        if generation != self.generation {
            return;
        }
        let Some(source) = self.sources.iter_mut().find(|s| &s.query == query) else {
            return;
        };
        source.update(result, now);
        update.changed = true;
        if !source.failed {
            for game in &mut source.games {
                if source.missing.contains_key(&game.id) {
                    continue;
                }
                let (tracker, last) = self.trackers.entry(game.id.clone()).or_default();
                let events = changes(tracker, last, now, game);
                if game.live {
                    [game.home_score, game.away_score] = tracker.confirmed_score();
                }
                if !events.is_empty() {
                    update.events.push((game.clone(), events));
                }
            }
        }
    }

    pub fn tick(
        &mut self,
        options: &Options,
        today: &str,
        now: Instant,
        refresh: bool,
        jobs: &mut Vec<Job>,
        fetch: fn(&str, &str) -> anyhow::Result<Vec<Fixture>>,
    ) -> Update {
        let mut update = Update::default();
        for index in (0..jobs.len()).rev() {
            if jobs[index].task.is_finished() {
                let job = jobs.swap_remove(index);
                let result = job.task.join().ok().and_then(Result::ok);
                self.receive(job.generation, &job.query, result, now, &mut update);
            }
        }
        for source in &mut self.sources {
            update.changed |= source.expire(now);
            if refresh {
                source.due = now;
            }
        }
        if self.day != today
            || self.sources.iter().any(|s| {
                s.query.date != today
                    && s.targets
                        .iter()
                        .any(|t| matches!(t, Target::Club { .. }) && !s.live_for(t))
            })
        {
            self.configure(options, today, now);
            update.changed = true;
        }
        self.trackers
            .retain(|_, (_, last)| last.is_some_and(|then| now.duration_since(then) <= STALE));
        self.sources
            .sort_by_key(|s| (!s.games.iter().any(|f| f.live), s.due));
        for source in &mut self.sources {
            if jobs.len() == MAX_JOBS {
                break;
            }
            if source.due > now || jobs.iter().any(|j| j.query == source.query) {
                continue;
            }
            let query = source.query.clone();
            let task = Builder::new()
                .name("football-fixtures".into())
                .spawn(move || fetch(&query.league, &query.date));
            match task {
                Ok(task) => jobs.push(Job {
                    query: source.query.clone(),
                    generation: self.generation,
                    task,
                }),
                Err(_) => {
                    source.update(None, now);
                    update.changed = true;
                }
            }
        }
        update.delay = if jobs.is_empty() {
            self.sources
                .iter()
                .map(|s| s.due.saturating_duration_since(now))
                .min()
                .map_or(Duration::from_secs(3600), |d| {
                    d.min(Duration::from_secs(30))
                })
        } else {
            Duration::from_millis(250)
        };
        update
    }
}
