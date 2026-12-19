use super::{Counters, Fixture, Lineup, MatchEvent, lineup};
use crate::archive::{self, Event, Player};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
    sync::Arc,
    time::{Duration, Instant},
};

#[cfg(test)]
mod capture;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub game: Fixture,
    pub lineups: [Lineup; 2],
    pub events: Vec<Event>,
    pub players: Vec<Player>,
    pub stats: Counters,
    pub key_events: bool,
    pub boxscore: bool,
    pub json: Option<Arc<String>>,
    pub received_at: chrono::DateTime<chrono::Utc>,
}

impl Fixture {
    pub fn recover_clock(&mut self, data: Option<&Summary>, previous: &Self) {
        if matches!(self.clock.as_str(), "HT" | "FT") {
            let compatible = |game: &Self| {
                same_match(self, game)
                    && self.clock == game.clock
                    && score(self) == score(game)
                    && game
                        .whistle_time()
                        .is_some_and(|time| self.period == 0 || self.period == time.period)
            };
            if let Some(game) = data.map(|s| &s.game).filter(|game| compatible(game)) {
                self.whistle.clone_from(&game.whistle);
            } else if self.whistle.is_none() && compatible(previous) {
                self.whistle.clone_from(&previous.whistle);
            }
            return;
        }
        if !self.live {
            return;
        }
        let data =
            data.filter(|s| same_match(self, &s.game) && s.game.live && s.game.clock != "HT");
        let period = |s: &Summary| {
            if s.game.period > 0 {
                s.game.period
            } else {
                s.stats.period
            }
        };
        if self.period == 0
            && let Some(s) = data
        {
            self.period = period(s);
        }
        if !self.clock.is_empty() {
            return;
        }
        let valid = |period: u8| self.period == period || self.period == 0;
        let recent = data.and_then(|s| {
            if valid(period(s)) && !s.game.clock.is_empty() {
                return Some(&s.game.clock);
            }
            s.events
                .iter()
                .rev()
                .find(|e| valid(e.period) && !e.clock.is_empty())
                .map(|e| &e.clock)
        });
        let last = (same_match(self, previous)
            && previous.live
            && previous.clock != "HT"
            && valid(previous.period))
        .then_some(&previous.clock);
        if let Some(clock) = recent.into_iter().chain(last).max_by_key(|value| {
            let (_, minute, extra) = archive::clock(value);
            let seconds = value
                .split_once(':')
                .and_then(|(_, sec)| sec.parse::<u8>().ok());
            (minute, extra, seconds)
        }) {
            self.clock.clone_from(clock);
        }
    }
}

pub(crate) fn snapshot(data: &Value, limit: usize) -> Option<Arc<String>> {
    struct Buffer(Vec<u8>, usize);
    impl Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.len() > self.1 - self.0.len() {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    // Indentation can grow much larger than the response for nested arrays.
    let mut buffer = Buffer(Vec::new(), limit);
    if serde_json::to_writer_pretty(&mut buffer, data).is_err() {
        buffer.0.clear();
        serde_json::to_writer(&mut buffer, data).ok()?;
    }
    String::from_utf8(buffer.0).ok().map(Arc::new)
}

fn parse(game: &Fixture, data: &Value) -> Result<Summary> {
    let received_at = chrono::Utc::now();
    let lineups = lineup::parse(data, game)?;
    let mut details = archive::parse(&game.league, data)?;
    ensure!(
        same_match(game, &details.game),
        "Unexpected teams in match summary"
    );
    if game.league == "all" {
        details.game.league.clone_from(&game.league);
    }
    let mut stats = Counters::read(game, data);
    if details.game.period > 0 {
        stats.period = details.game.period;
    }
    Ok(Summary {
        game: details.game,
        lineups,
        events: details.events,
        players: details.players,
        stats,
        key_events: data["keyEvents"]
            .as_array()
            .is_some_and(|events| !events.is_empty()),
        boxscore: data["boxscore"]
            .as_object()
            .is_some_and(|fields| !fields.is_empty()),
        json: snapshot(data, super::MAX_RESPONSE as usize),
        received_at,
    })
}

#[test]
fn snapshot_keeps_unicode_and_falls_back_to_complete_compact_json() {
    let data = serde_json::json!({"commentary": [{"text": "Pröpper"}]});
    let compact = data.to_string();
    let pretty = snapshot(&data, 1024).unwrap();
    assert!(pretty.contains('\n') && pretty.contains("Pröpper"));
    assert_eq!(serde_json::from_str::<Value>(&pretty).unwrap(), data);
    assert_eq!(snapshot(&data, compact.len()).unwrap().as_str(), compact);
    assert!(snapshot(&data, compact.len() - 1).is_none());
}

#[test]
fn unnamed_extra_time_uses_the_header_period_even_with_a_stale_competition_clock() {
    use serde_json::json;
    let mut game = Fixture {
        id: "123".into(),
        league: "all".into(),
        home_id: "10".into(),
        away_id: "20".into(),
        live: true,
        ..Default::default()
    };
    let data = json!({"header": {"id": "123",
        "status": {"period": 3, "displayClock": "102'", "type": {"state": "in"}},
        "competitions": [{
            "date": "2026-12-16T17:45Z",
            "status": {"period": 2, "displayClock": "90'", "type": {"state": "in"}},
            "competitors": [
                {"homeAway": "away", "team": {"id": 20, "displayName": "Away"}, "score": 1},
                {"homeAway": "home", "team": {"id": 10, "displayName": "Home"}, "score": 0}
            ]
        }]
    }});
    let mut summary = parse(&game, &data).unwrap();
    assert_eq!(summary.stats.period, 3);
    summary.stats.period = 0;
    game.recover_clock(Some(&summary), &Fixture::default());
    assert_eq!((game.period, game.clock.as_str()), (3, "102'"));
}

#[test]
fn diagnostics_preserve_unmodeled_fields_and_order_stats_by_team() {
    use serde_json::json;
    let game = Fixture {
        id: "123".into(),
        league: "all".into(),
        home_id: "10".into(),
        away_id: "20".into(),
        ..Default::default()
    };
    let data = json!({
        "header": {
            "id": "123",
            "competitions": [
                {
                    "date": "2026-12-16T17:45Z",
                    "status": {
                        "period": 2,
                        "type": {"name": "STATUS_IN_PROGRESS", "state": "in"}
                    },
                    "competitors": [
                        {
                            "homeAway": "away",
                            "team": {"id": 20, "displayName": "Away"},
                            "score": 1
                        },
                        {
                            "homeAway": "home",
                            "team": {"id": 10, "displayName": "Home"},
                            "score": 0
                        }
                    ]
                }
            ]
        },
        "boxscore": {
            "teams": [
                {
                    "team": {"id": 20},
                    "statistics": [{"name": "wonCorners", "displayValue": "4", "value": 2}]
                },
                {"team": {"id": 10}, "statistics": [{"name": "penaltyKickShots", "value": 0}]}
            ]
        },
        "commentary": [{"text": "Second half"}],
        "keyEvents": [],
        "extra": {"field": "public data"}
    });
    let summary = parse(&game, &data).unwrap();
    assert_eq!(summary.stats.period, 2);
    assert!(summary.stats.commentary && summary.boxscore && !summary.key_events);
    assert_eq!(summary.stats.totals[0], [None, None, None, Some(0)]);
    assert_eq!(summary.stats.totals[1], [Some(4), None, None, None]);
    assert_eq!(
        serde_json::from_str::<Value>(&summary.json.unwrap()).unwrap(),
        data
    );
}

pub fn summary(game: &Fixture) -> Result<Summary> {
    parse(game, &archive::fetch(&game.league, &game.id)?)
}

fn same_match(a: &Fixture, b: &Fixture) -> bool {
    a.id == b.id && a.home_id == b.home_id && a.away_id == b.away_id
}

fn score(game: &Fixture) -> [u8; 2] {
    [game.home_score, game.away_score]
}

#[derive(Clone, Debug)]
pub struct Notice {
    pub suppressed: bool,
    pub game: Fixture,
    pub event: MatchEvent,
    pub detail: Option<Event>,
}

impl Notice {
    fn new(game: &Fixture, event: MatchEvent, detail: Option<Event>) -> Self {
        let mut game = game.clone();
        if let Some(play) = &detail {
            if !play.clock.is_empty() {
                game.clock.clone_from(&play.clock);
                game.period = play.period;
            }
            if let Some([home, away]) = play.score {
                game.home_score = home;
                game.away_score = away;
            }
        }
        Self {
            game,
            event,
            detail,
            suppressed: false,
        }
    }
}

struct Goal {
    suppressed: bool,
    game: Fixture,
    side: usize,
    due: Instant,
    lower: u8,
}

fn key(play: &Event) -> String {
    let category = super::category(play);
    if matches!(category, "added_time" | "extra_time" | "shootout") {
        format!("{category}/{}", play.period)
    } else if !play.id.is_empty() {
        format!("{category}/{}", play.id)
    } else {
        format!(
            "{category}/{}/{}/{}/{}/{}",
            play.period, play.clock, play.away, play.player, play.detail
        )
    }
}

impl Goal {
    fn matches(&self, play: &Event) -> bool {
        let Some(next) = play.score else { return false };
        let other = 1 - self.side;
        let target = score(&self.game);
        usize::from(play.away) == self.side
            && !play.player.is_empty()
            && next[self.side] == target[self.side]
            && (self.lower..=target[other]).contains(&next[other])
    }
}

#[derive(Default)]
pub struct DetailTracker {
    previous: Option<Fixture>,
    loaded: bool,
    seen: HashSet<String>,
    stats: Counters,
    goals: Vec<Goal>,
    scorers: Vec<Event>,
    reversed: [bool; 2],
    final_due: Option<Instant>,
    final_suppressed: bool,
    finished: bool,
}

impl DetailTracker {
    pub fn suppress_pending(&mut self) {
        for goal in &mut self.goals {
            goal.suppressed = true;
        }
        self.final_suppressed |= self.final_due.is_some();
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.goals.iter().map(|g| g.due).chain(self.final_due).min()
    }

    pub fn observe(
        &mut self,
        game: &Fixture,
        events: &[MatchEvent],
        summary: Option<&Summary>,
        now: Instant,
    ) -> Vec<Notice> {
        if self
            .previous
            .as_ref()
            .is_some_and(|last| !same_match(last, game))
        {
            *self = Self::default();
        }
        if self.finished {
            return vec![];
        }
        let mut result = Vec::new();
        let current = score(game);
        let previous = self.previous.replace(game.clone());
        let before = previous.as_ref().map(score);
        if game.finished && !events.contains(&MatchEvent::Final) && self.final_due.is_none() {
            self.finished = true;
            return result;
        }
        if game.live || game.finished {
            self.track_goals(game, before, events, now);
            if events.contains(&MatchEvent::Final) {
                self.final_due.get_or_insert(now + Duration::from_secs(60));
            }
            if events.contains(&MatchEvent::Kickoff) {
                result.push(Notice::new(game, MatchEvent::Kickoff, None));
            }
        }
        let summary = summary.filter(|s| same_match(&s.game, game));
        let end = self.final_due.is_some_and(|due| {
            now >= due || summary.is_some_and(|s| s.game.finished && score(&s.game) == current)
        });
        if let Some(s) = summary {
            self.scorers = s
                .events
                .iter()
                .filter(|e| e.score.is_some())
                .cloned()
                .collect();
            for play in &self.scorers {
                let side = usize::from(play.away);
                if self.reversed[side] && play.score.is_some_and(|p| p[side] > current[side]) {
                    self.seen.insert(key(play));
                }
            }
            for (reversed, (reported, confirmed)) in self
                .reversed
                .iter_mut()
                .zip(score(&s.game).into_iter().zip(current))
            {
                if reported == confirmed {
                    *reversed = false;
                }
            }
        }
        self.resolve(now, end, &mut result);
        if let Some(s) = summary {
            self.details(game, s, &mut result);
        }
        if events.contains(&MatchEvent::HalfTime) {
            result.push(Notice::new(game, MatchEvent::HalfTime, None));
        }
        if end {
            self.finished = true;
            self.final_due = None;
            let mut notice = Notice::new(game, MatchEvent::Final, None);
            notice.suppressed = self.final_suppressed;
            result.push(notice);
        }
        result
    }

    fn track_goals(
        &mut self,
        game: &Fixture,
        before: Option<[u8; 2]>,
        events: &[MatchEvent],
        now: Instant,
    ) {
        let current = score(game);
        for side in 0..2 {
            if before.is_some_and(|s| current[side] < s[side]) {
                self.reversed[side] = true;
                // A later valid goal can restore the same score while ESPN still lists the overturned play.
                for play in &self.scorers {
                    if usize::from(play.away) == side
                        && play.score.is_some_and(|s| s[side] > current[side])
                    {
                        self.seen.insert(key(play));
                    }
                }
                self.goals.retain_mut(|g| {
                    if g.side == side {
                        return score(&g.game)[side] <= current[side];
                    }
                    g.lower = g.lower.min(current[side]);
                    let other = if side == 0 {
                        &mut g.game.home_score
                    } else {
                        &mut g.game.away_score
                    };
                    *other = (*other).min(current[side]);
                    true
                });
            }
            if !events.contains(&MatchEvent::Goal { home: side == 0 }) {
                continue;
            }
            self.reversed[side] = false;
            let old = before.map_or(current[side].saturating_sub(1), |s| s[side]);
            for number in old.saturating_add(1)..=current[side] {
                let mut game = game.clone();
                if side == 0 {
                    game.home_score = number;
                } else {
                    game.away_score = number;
                }
                let lower = before.map_or(0, |s| s[1 - side].min(current[1 - side]));
                self.goals.push(Goal {
                    game,
                    side,
                    lower,
                    due: now + Duration::from_secs(35),
                    suppressed: false,
                });
            }
        }
    }

    fn resolve(&mut self, now: Instant, end: bool, result: &mut Vec<Notice>) {
        let start = result.len();
        // Keep one scoreboard update together so a late scorer cannot send the displayed score backwards.
        let detail = |goal: &Goal| {
            self.scorers
                .iter()
                .find(|p| goal.matches(p) && !self.seen.contains(&key(p)))
        };
        let waiting = self
            .goals
            .iter()
            .find(|g| !end && now < g.due && detail(g).is_none());
        let ready = waiting.map_or(self.goals.len(), |first| {
            self.goals.partition_point(|g| g.due < first.due)
        });
        for batch in self.goals[..ready].chunk_by(|a, b| a.due == b.due) {
            let mut remaining = batch.iter().map(|g| (g, detail(g))).collect::<Vec<_>>();
            let mut running = batch.iter().fold([0u8; 2], |[h, a], g| {
                [h.max(g.game.home_score), a.max(g.game.away_score)]
            });
            for goal in batch {
                running[goal.side] = running[goal.side].saturating_sub(1);
            }
            while !remaining.is_empty() {
                let next = remaining
                    .iter()
                    .enumerate()
                    .filter_map(|(i, (g, p))| Some((i, g.side, (*p)?.score?)))
                    .min_by_key(|(_, _, s)| u16::from(s[0]) + u16::from(s[1]));
                let index = next.map_or(0, |(index, side, mut before)| {
                    before[side] = before[side].saturating_sub(1);
                    remaining
                        .iter()
                        .position(|(g, p)| p.is_none() && running[g.side] < before[g.side])
                        .unwrap_or(index)
                });
                let (goal, play) = remaining.remove(index);
                running[goal.side] = running[goal.side].saturating_add(1);
                let mut notice = Notice::new(
                    &goal.game,
                    MatchEvent::Goal {
                        home: goal.side == 0,
                    },
                    play.cloned(),
                );
                [notice.game.home_score, notice.game.away_score] = running;
                notice.suppressed = goal.suppressed;
                result.push(notice);
            }
        }
        self.goals.drain(..ready);
        for notice in &result[start..] {
            if let Some(play) = &notice.detail {
                self.seen.insert(key(play));
            }
        }
    }

    fn new_detail(&mut self, play: &Event, ordinal: usize) -> bool {
        if play.detail.is_empty()
            || matches!(
                super::category(play),
                "added_time" | "extra_time" | "shootout"
            )
        {
            return self.seen.insert(key(play));
        }
        // ESPN inserts lines before earlier commentary, then assigns play IDs on a later poll.
        let line = format!(
            "line/{}/{}/{ordinal}/{}",
            play.period, play.clock, play.detail
        );
        let first = self.seen.insert(line.clone());
        if play.id.is_empty() || play.id.starts_with("seq:") {
            return first;
        }
        let linked = self.seen.insert(format!("linked/{line}"));
        self.seen.insert(key(play)) && (first || !linked)
    }

    fn details(&mut self, game: &Fixture, summary: &Summary, result: &mut Vec<Notice>) {
        if !game.live && !game.finished && (summary.game.live || summary.game.finished) {
            return;
        }
        let fallback = self.stats.fallback(&summary.stats, game, &summary.events);
        let mut occurrences = HashMap::new();
        for play in summary.events.iter().chain(&fallback) {
            let category = super::category(play);
            if matches!(category, "" | "goal") {
                continue;
            }
            let ordinal = occurrences
                .entry((play.period, &play.clock, &play.detail))
                .or_insert(0);
            *ordinal += 1;
            if self.new_detail(play, *ordinal) && self.loaded && (game.live || game.finished) {
                result.push(Notice::new(game, MatchEvent::Detail, Some(play.clone())));
            }
        }
        self.loaded = true;
    }
}
