use super::{DetailTracker, Event, Fixture, MatchEvent, Notice, Summary, parse, score};
use crate::live::{Tracker, category, read_fixtures};
use anyhow::{Context, Result, ensure};
use chrono::{Local, NaiveDate, NaiveTime, Timelike};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn sample(dir: &Path, stamp: NaiveTime, id: &str) -> Result<(Fixture, Summary)> {
    let read = |suffix: &str| -> Result<Value> {
        let path = dir.join(format!("{}-{id}-{suffix}.json", stamp.format("%H%M%S")));
        serde_json::from_slice(&fs::read(&path).with_context(|| path.display().to_string())?)
            .with_context(|| path.display().to_string())
    };
    let row = read("row")?;
    let mut game = read_fixtures(&[row], NaiveDate::MIN..=NaiveDate::MAX, &Local)?
        .pop()
        .context("Missing fixture")?;
    ensure!(game.id == id, "Wrong match in scoreboard");
    game.league = "all".into();
    let summary = parse(&game, &read("summary")?)?;
    Ok((game, summary))
}

#[derive(Default)]
struct Line {
    ids: HashSet<String>,
    occurrences: usize,
    announced: usize,
}

fn line(play: &Event) -> (u8, String, String) {
    (play.period, play.clock.clone(), play.detail.clone())
}

#[derive(Default)]
struct Commentary(HashMap<(u8, String, String), Line>);

impl Commentary {
    fn record(&mut self, summary: &Summary, baseline: bool) {
        let mut counts = HashMap::new();
        for play in summary.events.iter().filter(|e| !e.detail.is_empty()) {
            let count = counts.entry(line(play)).or_insert(0);
            *count += 1;
            let entry = self.0.entry(line(play)).or_default();
            if !play.id.is_empty() && !play.id.starts_with("seq:") {
                entry.ids.insert(play.id.clone());
            }
            // Consecutive corners can have identical wording at the same minute.
            entry.occurrences = entry.occurrences.max(*count).max(entry.ids.len());
            if baseline {
                entry.announced = entry.occurrences;
            }
        }
    }

    fn repeated(&mut self, play: &Event) -> bool {
        let Some(entry) = self.0.get_mut(&line(play)) else {
            return false;
        };
        entry.announced += 1;
        entry.announced > entry.occurrences
    }
}

fn named_incident(play: &Event) -> Option<(&'static str, String, String)> {
    let kind = category(play);
    (matches!(kind, "yellow" | "red" | "substitution") && !play.player.is_empty())
        .then(|| (kind, play.clock.clone(), play.player.clone()))
}

fn replay(dir: &Path, id: &str, times: &BTreeSet<NaiveTime>) -> Result<usize> {
    let start = Instant::now();
    let mut board = Tracker::default();
    let mut details = DetailTracker::default();
    let mut previous = Fixture::default();
    let mut seen = Commentary::default();
    let mut incidents = HashSet::new();
    let mut duplicates = 0;
    let mut expected_goals = [0u32; 2];
    let mut goals = [0u32; 2];
    let mut finals = 0;
    let mut total = 0;
    for (index, &stamp) in times.iter().enumerate() {
        let (mut game, summary) =
            sample(dir, stamp, id).with_context(|| format!("{stamp} {id}"))?;
        seen.record(&summary, index == 0);
        let now = start + Duration::from_secs(stamp.num_seconds_from_midnight().into());
        let mut notices = Vec::new();
        while let Some(due) = details.deadline().filter(|&t| t < now) {
            notices.extend(details.observe(&previous, &[], None, due));
            assert_ne!(details.deadline(), Some(due));
        }
        let signals = board.observe(&game);
        [game.home_score, game.away_score] = board.confirmed_score();
        notices.extend(details.observe(&game, &signals, None, now));
        game.recover_clock(Some(&summary), &previous);
        notices.extend(details.observe(&game, &[], Some(&summary), now));
        if index + 1 == times.len() {
            let end = now + Duration::from_secs(61);
            if details.deadline().is_some() {
                println!("{stamp} {id} waiting for remaining deadlines");
                notices.extend(details.observe(&game, &[], None, end));
            }
            assert!(
                board.observe(&game).is_empty(),
                "{id} repeated board signal"
            );
            let repeated = details.observe(&game, &[], Some(&summary), end);
            assert!(repeated.is_empty(), "{id} repeated notices: {repeated:?}");
        }
        if index == 0 {
            assert!(game.live, "{id} must start in progress");
            assert!(
                notices.is_empty(),
                "{id} stale notices on join: {notices:?}"
            );
            incidents.extend(summary.events.iter().filter_map(named_incident));
            println!(
                "{stamp} {id} {}–{} {} {:?} baseline ({} plays)",
                game.home,
                game.away,
                game.clock,
                score(&game),
                summary.events.len()
            );
        } else {
            for (side, expected) in expected_goals.iter_mut().enumerate() {
                *expected += u32::from(score(&game)[side].saturating_sub(score(&previous)[side]));
            }
        }
        for Notice {
            game: shown,
            event,
            detail,
            suppressed,
        } in notices
        {
            let play = detail.as_ref();
            println!(
                "{stamp} {id} {} {:?} {event:?} {} {} {}",
                shown.clock,
                score(&shown),
                play.map_or("", category),
                play.map_or("", |e| &e.id),
                play.map_or("", |e| &e.detail)
            );
            assert!(!suppressed);
            assert_eq!(finals, 0, "{id} notice after full time");
            if play.is_some_and(|p| seen.repeated(p)) {
                println!("Repeated commentary after join or a previous notice");
                duplicates += 1;
            }
            match event {
                MatchEvent::Final => {
                    assert!(game.finished);
                    assert_eq!(score(&shown), score(&game));
                    assert_eq!(goals, expected_goals, "{id} full time before goals");
                    finals += 1;
                }
                MatchEvent::Goal { home } => {
                    goals[usize::from(!home)] += 1;
                    if let Some(scorer) = summary.events.iter().find(|p| {
                        p.away != home && p.score == Some(score(&shown)) && !p.player.is_empty()
                    }) {
                        assert_eq!(
                            play.map(|p| &p.player),
                            Some(&scorer.player),
                            "{id} missing scorer"
                        );
                    }
                }
                MatchEvent::Detail => {
                    if let Some(incident) = named_incident(play.expect("Missing event details")) {
                        incidents.insert(incident);
                    }
                }
                MatchEvent::HalfTime => {}
                MatchEvent::Kickoff => panic!("{id} stale kickoff"),
            }
            total += 1;
        }
        for incident in summary.events.iter().filter_map(named_incident) {
            assert!(
                incidents.contains(&incident),
                "{id} missed incident {incident:?}"
            );
        }
        previous = game;
    }
    println!(
        "{id}: {} polls, {total} notices, {duplicates} repeated, goals {goals:?}, {finals} FT",
        times.len()
    );
    assert_eq!(finals, 1, "{id} missing full time");
    assert!(details.deadline().is_none());
    Ok(duplicates)
}

#[test]
#[ignore = "Replay captured HHmmss-matchid-{row,summary}.json pairs from FAY_TEST_LIVE"]
fn verify_live_captures() -> Result<()> {
    let dir = PathBuf::from(std::env::var("FAY_TEST_LIVE")?);
    let mut games = BTreeMap::<String, BTreeSet<NaiveTime>>::new();
    for entry in fs::read_dir(&dir)? {
        let name = entry?.file_name();
        let name = name.to_string_lossy();
        if let Some(prefix) = name
            .strip_suffix("-row.json")
            .or_else(|| name.strip_suffix("-summary.json"))
        {
            let (time, id) = prefix.split_once('-').context("Expected HHmmss-matchid")?;
            games
                .entry(id.into())
                .or_default()
                .insert(NaiveTime::parse_from_str(time, "%H%M%S")?);
        }
    }
    ensure!(!games.is_empty(), "Missing capture pairs");
    let mut duplicates = 0;
    for (id, times) in games {
        duplicates += replay(&dir, &id, &times)?;
    }
    assert_eq!(duplicates, 0, "Repeated commentary");
    Ok(())
}
