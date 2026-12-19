use super::*;
use crate::football::{
    feed::{Feed, State, alerts, plan::Secondary},
    score::Scores,
};

const DAY: &str = "20261218";

mod corrections;
mod recording;

#[test]
fn primary_yields_at_half_time_but_keeps_its_break_alert() {
    let mut state = State::default();
    state.options.secondary = Secondary::Silent;
    state.options.follow(club("1", "ned.1"));
    state.options.follow(club("3", "ned.1"));
    let now = Instant::now();
    state.watch.configure(&state.options, DAY, now);
    let mut first = game("a", "1", "2");
    let second = game("b", "3", "4");
    let scores = Scores::default();
    for (n, clock) in ["44'", "HT", "46'"].into_iter().enumerate() {
        first.clock = clock.into();
        result(
            &mut state.watch,
            "ned.1",
            Some(vec![first.clone(), second.clone()]),
            now + Duration::from_secs(n as u64 * 15),
        );
        state.publish(&scores);
        assert_eq!(
            state.report.game.as_ref().unwrap().id,
            if n == 1 { "b" } else { "a" }
        );
        assert_eq!(state.secondary(&first), Secondary::Full);
    }
}

#[test]
fn one_lower_poll_preserves_a_pending_scorer_until_the_score_is_confirmed() {
    let mut watch = Watch::default();
    let options = Options {
        target: Some(club("1", "ned.1")),
        ..Default::default()
    };
    let now = Instant::now();
    watch.configure(&options, DAY, now);
    let mut details = live::DetailTracker::default();
    for (n, score) in [0, 1, 0, 1].into_iter().enumerate() {
        let mut f = game("42", "1", "2");
        f.home_score = score;
        let at = now + Duration::from_secs(n as u64 * 15);
        let update = result(&mut watch, "ned.1", Some(vec![f]), at);
        let f = watch.rows(&options)[0].game.clone().unwrap();
        let events = update.events.first().map_or(&[][..], |p| p.1.as_slice());
        assert!(details.observe(&f, events, None, at).is_empty());
        if n > 0 {
            assert_eq!(f.home_score, 1);
        }
        if n == 3 {
            assert_eq!(
                details
                    .observe(&f, &[], None, at + Duration::from_secs(5))
                    .len(),
                1
            );
        }
    }
}

fn club(id: &str, league: &str) -> Target {
    Target::Club {
        id: id.into(),
        name: id.into(),
        league: league.into(),
    }
}

fn game(id: &str, home: &str, away: &str) -> Fixture {
    Fixture {
        id: id.into(),
        home_id: home.into(),
        away_id: away.into(),
        live: true,
        ..Default::default()
    }
}

fn result(watch: &mut Watch, league: &str, games: Option<Vec<Fixture>>, now: Instant) -> Update {
    let query = Query {
        league: league.into(),
        date: DAY.into(),
    };
    let mut update = Update::default();
    watch.receive(watch.generation, &query, games, now, &mut update);
    assert!(update.changed);
    update
}

#[test]
fn legacy_follow_persists_with_new_clubs_and_promotes_the_next_on_removal() {
    let saved = r#"(target:Some(Club(league:"ned.1",id:"142",name:"Feyenoord")),club_only:true)"#;
    let mut options = ron::from_str::<Options>(saved).unwrap();
    options.follow(club("142", "uefa.europa"));
    options.follow(club("2", "ned.1"));
    assert_eq!(options.targets().count(), 2);
    assert_eq!(options.target, Some(Target::main_club()));
    let mut loaded = ron::from_str::<Options>(&ron::to_string(&options).unwrap()).unwrap();
    assert_eq!(loaded, options);
    loaded.unfollow(&Target::main_club());
    assert_eq!(loaded.target, Some(club("2", "ned.1")));
    assert!(loaded.club_only && loaded.reserve_intro());
    loaded.unfollow(&club("2", "ned.1"));
    assert!(!loaded.reserve_intro());
}

#[test]
fn common_fixture_has_one_query_and_one_goal_even_with_match_and_both_clubs_followed() {
    let now = Instant::now();
    let mut options = Options {
        club_only: true,
        ..Default::default()
    };
    options.follow(Target::main_club());
    options.follow(club("2", "ned.1"));
    let direct = Target::Match {
        league: "ned.1".into(),
        date: DAY.into(),
        id: "1".into(),
        name: "AZ - FEY".into(),
    };
    options.follow(direct.clone());
    let mut watch = Watch::default();
    watch.configure(&options, DAY, now);
    assert_eq!(watch.sources.len(), 5);
    let mut az = game("1", "2", "142");
    assert!(
        result(&mut watch, "ned.1", Some(vec![az.clone()]), now)
            .events
            .is_empty()
    );
    assert_eq!(
        watch
            .rows(&options)
            .iter()
            .filter(|row| row.game.is_some())
            .count(),
        3
    );
    az.home_score = 1;
    let update = result(&mut watch, "ned.1", Some(vec![az.clone()]), now);
    assert_eq!(update.events.len(), 1);
    options.unfollow(&direct);
    watch.configure(&options, DAY, now);
    az.home_score += 1;
    let update = result(&mut watch, "ned.1", Some(vec![az.clone()]), now);
    assert_eq!(update.events.len(), 1);
    let events = &update.events[0].1;
    assert_eq!(events, &[MatchEvent::Goal { home: true }]);
    assert_eq!(alerts(&options, &az, events, Some(10)).len(), 2);
    options.unfollow(&club("2", "ned.1"));
    assert_eq!(alerts(&options, &az, events, Some(10)).len(), 1);
    options.follow(direct);
    assert_eq!(alerts(&options, &az, events, Some(10)).len(), 2);
}

#[test]
fn shared_scoreboard_prefers_live_then_scheduled_in_follow_order() {
    let now = Instant::now();
    let mut state = State::default();
    state.options.follow(Target::main_club());
    state.options.follow(club("3", "ned.1"));
    state.watch.configure(&state.options, DAY, now);
    let board = Scores::default();
    let mut first = Fixture {
        live: false,
        finished: true,
        ..game("1", "142", "2")
    };
    let mut second = Fixture {
        live: false,
        ..game("2", "3", "4")
    };
    result(
        &mut state.watch,
        "ned.1",
        Some(vec![first.clone(), second.clone()]),
        now,
    );
    state.publish(&board);
    assert_eq!(state.report.game.as_ref(), Some(&second));
    first.finished = false;
    second.live = true;
    result(
        &mut state.watch,
        "ned.1",
        Some(vec![first.clone(), second.clone()]),
        now,
    );
    state.publish(&board);
    assert_eq!(state.report.game.as_ref(), Some(&second));
    first.live = true;
    result(
        &mut state.watch,
        "ned.1",
        Some(vec![second, first.clone()]),
        now,
    );
    state.publish(&board);
    assert_eq!(state.report.game, Some(first));
}

#[test]
fn reordering_live_favorites_preserves_baselines_and_only_changes_the_main_board()
-> anyhow::Result<()> {
    use std::sync::{Arc, Mutex, mpsc};

    let scores = Scores::default();
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    scores.register(&mut registry)?;
    let score = registry
        .variables
        .compile("{football.home} {football.score}");
    let player = pixel_show::playback::Playback::new(Arc::new(registry));
    let (refresh, _rx) = mpsc::sync_channel(1);
    let mut state = State::default();
    let now = Instant::now();
    state.options.follow(Target::main_club());
    state.options.follow(club("3", "ned.1"));
    state.options.follow(club("5", "ned.1"));
    state.options.secondary = Secondary::Brief;
    state.watch.configure(&state.options, DAY, now);
    let main = Fixture {
        home: "FEY".into(),
        ..game("1", "142", "2")
    };
    let mut second = Fixture {
        home: "ABC".into(),
        away: "DEF".into(),
        ..game("2", "3", "4")
    };
    let first = result(
        &mut state.watch,
        "ned.1",
        Some(vec![main.clone(), second.clone()]),
        now,
    );
    assert!(first.events.is_empty());
    state.publish(&scores);
    assert_eq!(score.render(100), "FEY 0-0");
    second.home_score = 1;
    let update = result(
        &mut state.watch,
        "ned.1",
        Some(vec![second.clone(), main.clone()]),
        now,
    );
    state.publish(&scores);
    let short = state.incoming(&second, &update.events[0].1, Some(10));
    assert_eq!(short.len(), 1);
    assert_eq!(short[0].duration_ms, 2500);
    assert_eq!(short[0].slot, None);
    assert_eq!(short[0].scene.name, "ABC 1-0 DEF");
    assert_eq!(score.render(100), "FEY 0-0");
    assert!(
        state
            .incoming(&second, &[MatchEvent::HalfTime], None)
            .is_empty()
    );
    let generation = state.watch.generation;
    let mut options = state.options.clone();
    let feed = Feed {
        state: Arc::new(Mutex::new(state)),
        refresh,
        player: player.interrupts(),
        automatic: player.interrupts(),
    };
    options.move_up(0);
    options.move_up(3);
    options.move_up(1);
    options.move_up(2);
    assert_eq!(
        options.targets().map(Target::name).collect::<Vec<_>>(),
        ["3", "5", "Feyenoord"]
    );
    let saved: Options = ron::from_str(&ron::to_string(&options)?)?;
    feed.apply(&saved, &scores);
    assert_eq!(score.render(100), "ABC 1-0");
    assert_eq!(feed.report().last_goal, Some(second.clone()));
    let mut state = feed.state.lock().unwrap();
    assert_eq!(state.watch.generation, generation);
    second.home_score = 2;
    let update = result(
        &mut state.watch,
        "ned.1",
        Some(vec![main.clone(), second.clone()]),
        now,
    );
    state.publish(&scores);
    assert_eq!(update.events.len(), 1);
    let full = state.incoming(&second, &update.events[0].1, Some(10));
    assert_eq!(full.len(), 2);
    assert_eq!(full[0].slot, Some(10));
    state.options.secondary = Secondary::Silent;
    assert!(
        state
            .incoming(&main, &[MatchEvent::Goal { home: false }], Some(10))
            .is_empty()
    );
    second.finished = true;
    second.live = false;
    let update = result(
        &mut state.watch,
        "ned.1",
        Some(vec![main, second.clone()]),
        now,
    );
    state.publish(&scores);
    assert_eq!(score.render(100), "FEY 0-0");
    assert_eq!(state.incoming(&second, &update.events[0].1, None).len(), 1);
    Ok(())
}

#[test]
fn simultaneous_matches_keep_separate_baselines_and_only_the_failed_score_expires() {
    let now = Instant::now();
    let mut state = State::default();
    state.options.follow(Target::main_club());
    state.options.follow(club("3", "eng.1"));
    let board = Scores::default();
    state.watch.configure(&state.options, DAY, now);
    let mut one = game("1", "142", "2");
    let mut two = game("2", "3", "4");
    result(&mut state.watch, "ned.1", Some(vec![one.clone()]), now);
    result(&mut state.watch, "eng.1", Some(vec![two.clone()]), now);
    state.publish(&board);
    assert_eq!(state.report.game.as_ref(), Some(&one));
    one.home_score = 1;
    two.away_score = 2;
    let later = now + Duration::from_secs(15);
    let first = result(&mut state.watch, "ned.1", Some(vec![one.clone()]), later);
    let second = result(&mut state.watch, "eng.1", Some(vec![two.clone()]), later);
    assert_eq!(first.events[0].1, [MatchEvent::Goal { home: true }]);
    assert_eq!(second.events[0].1, [MatchEvent::Goal { home: false }]);
    result(&mut state.watch, "ned.1", None, later);
    state.publish(&board);
    assert_eq!(state.report.game.as_ref(), Some(&one));
    assert_eq!(state.report.rows[0].failed, ["ned.1"]);
    assert!(state.report.rows[1].failed.is_empty());
    let stale = later + STALE + Duration::from_secs(1);
    result(&mut state.watch, "ned.1", None, stale);
    result(&mut state.watch, "eng.1", Some(vec![two.clone()]), stale);
    state.publish(&board);
    assert_eq!(state.report.game, Some(two));
    one.home_score = 3;
    assert!(
        result(&mut state.watch, "ned.1", Some(vec![one]), stale)
            .events
            .is_empty()
    );
}

#[test]
fn rollover_keeps_live_competition_and_stale_jobs_cannot_publish_after_unfollow() {
    let mut options = Options::default();
    options.follow(Target::main_club());
    let mut watch = Watch::default();
    let now = Instant::now();
    watch.configure(&options, DAY, now);
    let mut fixture = game("77", "142", "2");
    result(&mut watch, "uefa.europa", Some(vec![fixture.clone()]), now);
    watch.configure(&options, "20261219", now);
    assert_eq!(watch.sources.len(), 6);
    fixture.live = false;
    fixture.finished = true;
    let ended = result(&mut watch, "uefa.europa", Some(vec![fixture.clone()]), now);
    assert_eq!(ended.events[0].1, [MatchEvent::Final]);
    let old = watch.generation;
    options.unfollow(&Target::main_club());
    watch.configure(&options, "20261219", now);
    assert!(watch.sources.is_empty() && watch.trackers.is_empty());
    options.follow(Target::main_club());
    watch.configure(&options, DAY, now);
    let mut update = Update::default();
    let query = Query {
        league: "uefa.europa".into(),
        date: DAY.into(),
    };
    watch.receive(old, &query, Some(vec![fixture]), now, &mut update);
    assert!(!update.changed && watch.rows(&options)[0].game.is_none());
}

#[test]
fn bounded_jobs_fetch_each_source_once_and_set_independent_deadlines() {
    let mut options = Options::default();
    options.follow(Target::main_club());
    options.follow(club("3", "eng.1"));
    let mut watch = Watch::default();
    let mut jobs = vec![];
    let now = Instant::now();
    let fetch = |code: &str, _: &str| match code {
        "ned.1" => Ok(vec![game("1", "142", "2")]),
        "eng.1" => Ok(vec![Fixture {
            live: false,
            ..game("2", "3", "4")
        }]),
        "ned.cup" => anyhow::bail!("offline"),
        _ => Ok(vec![]),
    };
    watch.configure(&options, DAY, now);
    assert_eq!(watch.sources.len(), 6);
    watch.tick(&options, DAY, now, false, &mut jobs, fetch);
    assert_eq!(jobs.len(), MAX_JOBS);
    while !jobs.is_empty() {
        assert!(now.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
        watch.tick(&options, DAY, now, false, &mut jobs, fetch);
        assert!(jobs.len() <= MAX_JOBS);
    }
    for source in &watch.sources {
        let delay = match source.query.league.as_str() {
            "ned.1" => 15,
            "eng.1" | "ned.cup" => 60,
            _ => 300,
        };
        assert_eq!(source.due.duration_since(now), Duration::from_secs(delay));
    }
    assert_eq!(watch.rows(&options)[0].failed, ["ned.cup"]);
    assert!(watch.rows(&options)[1].failed.is_empty());
}
