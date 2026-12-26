use super::*;

#[test]
fn pending_goal_uses_corrected_final_when_yesterdays_row_disappears() {
    let now = Instant::now();
    let mut state = State::default();
    let mut g = game("42", "1", "2");
    let mut delay = Duration::from_secs(60);
    let offline = |_: &Fixture| anyhow::bail!("offline");
    state.report.game = Some(g.clone());
    state.summary.select(&mut state.report);
    state
        .summary
        .tick(&mut state.report, now, false, &mut delay, offline, &[]);
    g.home_score = 1;
    state.summary.tick(
        &mut state.report,
        now,
        false,
        &mut delay,
        offline,
        &[(g.clone(), vec![MatchEvent::Goal { home: true }])],
    );
    state.report.game = None;
    state.summary.select(&mut state.report);
    g.home_score = 0;
    g.live = false;
    g.finished = true;
    assert!(
        state
            .summary
            .tick(
                &mut state.report,
                now,
                false,
                &mut delay,
                offline,
                &[(g.clone(), vec![MatchEvent::Final])]
            )
            .is_empty()
    );
    let got = state.summary.tick(
        &mut state.report,
        now + Duration::from_secs(61),
        false,
        &mut delay,
        offline,
        &[],
    );
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].event, MatchEvent::Final);
    assert_eq!(got[0].game, g);
}

#[test]
fn correcting_an_opponents_goal_preserves_the_named_replay() {
    let scores = Scores::default();
    let mut state = State::default();
    let mut g = game("42", "1", "2");
    g.home_score = 1;
    g.away_score = 1;
    let notice = live::Notice {
        game: g.clone(),
        event: MatchEvent::Goal { home: false },
        suppressed: false,
        detail: Some(pixel_football::archive::Event {
            kind: pixel_football::archive::Kind::Goal,
            player: "Lee".into(),
            away: true,
            score: Some([1, 1]),
            ..Default::default()
        }),
    };
    state.batches(&[notice], None, &scores);
    g.home_score = 0;
    state.correct_replay(&g);
    assert_eq!(state.report.last_goal.as_ref(), Some(&g));
    let card = &state.report.last_card.unwrap().scene.layers[0].settings["cards"][0];
    assert_eq!(card["name"], "Lee");
    assert_eq!(card["label"], "0-1");
}

fn following_home_club(now: Instant) -> State {
    let mut state = State::default();
    state.options.follow(club("1", "ned.1"));
    state.watch.configure(&state.options, DAY, now);
    state
}

#[test]
fn one_missing_live_game_preserves_pending_goals_without_refreshing_last_seen() {
    let now = Instant::now();
    let mut state = following_home_club(now);
    let scores = Scores::default();
    let mut g = game("42", "1", "2");
    let mut delay = Duration::from_secs(100);
    for (time, missing) in [
        (0, false),
        (15, false),
        (30, true),
        (45, false),
        (50, false),
    ] {
        let at = now + Duration::from_secs(time);
        g.home_score = u8::from(time > 0);
        let update = result(
            &mut state.watch,
            "ned.1",
            Some(if missing { vec![] } else { vec![g.clone()] }),
            at,
        );
        state.publish(&scores);
        assert_eq!(state.report.game.as_ref(), Some(&g));
        if missing {
            assert_eq!(
                state.report.rows[0].checked,
                Some(now + Duration::from_secs(15))
            );
            assert_eq!(state.report.rows[0].failed, ["ned.1"]);
        }
        let got = state.summary.tick(
            &mut state.report,
            at,
            false,
            &mut delay,
            |_| anyhow::bail!("offline"),
            &update.events,
        );
        assert_eq!(got.len(), usize::from(time == 50));
    }
    let at = now + Duration::from_secs(50) + STALE + Duration::from_secs(1);
    result(&mut state.watch, "ned.1", Some(vec![]), at);
    state.publish(&scores);
    assert!(state.report.game.is_none());
}

#[test]
fn invalidated_scorer_and_replay_clear_only_after_confirmation() {
    let now = Instant::now();
    let mut state = following_home_club(now);
    let scores = Scores::default();
    let mut g = game("42", "1", "2");
    g.home_score = 1;
    result(&mut state.watch, "ned.1", Some(vec![g.clone()]), now);
    state.publish(&scores);
    let notice = live::Notice {
        game: g.clone(),
        event: MatchEvent::Goal { home: true },
        suppressed: false,
        detail: Some(pixel_football::archive::Event {
            player: "Alex".into(),
            ..Default::default()
        }),
    };
    state.batches(&[notice], None, &scores);
    assert_eq!(scores.events_for(&g)[5], "Alex");
    g.home_score = 0;
    for valid in [true, false] {
        result(&mut state.watch, "ned.1", Some(vec![g.clone()]), now);
        state.publish(&scores);
        assert_eq!(state.report.last_goal.is_some(), valid);
        assert_eq!(scores.events_for(&g)[5], if valid { "Alex" } else { "" });
    }
    assert!(state.report.last_card.is_none());
}
