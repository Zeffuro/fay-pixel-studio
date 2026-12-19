use super::*;
use crate::football::score::Scores;
use serde_json::{Value, json};
use std::time::Duration;

fn payload() -> Value {
    json!({
        "header": {
            "id": "123",
            "competitions": [
                {
                    "date": "2026-12-16T17:45Z",
                    "status": {
                        "type": {"name": "STATUS_FULL_TIME", "state": "post", "completed": true}
                    },
                    "competitors": [
                        {
                            "homeAway": "away",
                            "team": {"id": 20, "displayName": "Away", "abbreviation": "AWY"},
                            "score": 1
                        },
                        {
                            "homeAway": "home",
                            "team": {"id": 10, "displayName": "Home", "abbreviation": "HME"},
                            "score": 0
                        }
                    ]
                }
            ]
        },
        "boxscore": {
            "teams": [
                {"team": {"id": 20}, "statistics": [{"name": "Corners", "displayValue": "4"}]},
                {"team": {"id": 10}, "statistics": [{"name": "Corners", "displayValue": "2"}]}
            ]
        }
    })
}

#[test]
fn scoreboard_fills_a_missing_recap_clock_without_overwriting_the_report() {
    let mut data = payload();
    let mut report = fetch(&archive::parse("ned.1", &data).unwrap().game).unwrap();
    let status = &mut data["header"]["competitions"][0]["status"];
    status["period"] = json!(2);
    status["displayClock"] = json!("90'+7'");
    let game = archive::parse("ned.1", &data).unwrap().game;
    assert_eq!(
        verified(&game, &report)
            .unwrap()
            .game
            .whistle_time()
            .unwrap()
            .clock,
        "90+7'"
    );
    data["header"]["competitions"][0]["status"]["displayClock"] = json!("90'+8'");
    report.json = Some(data.to_string().into());
    assert_eq!(
        verified(&game, &report)
            .unwrap()
            .game
            .whistle_time()
            .unwrap()
            .clock,
        "90+8'"
    );
}

fn fetch(game: &Fixture) -> anyhow::Result<live::Summary> {
    Ok(live::Summary {
        game: game.clone(),
        json: Some(payload().to_string().into()),
        ..Default::default()
    })
}

fn observed(
    fetch: fn(&Fixture) -> anyhow::Result<live::Summary>,
) -> (State, live::Notice, Instant) {
    let game = archive::parse("ned.1", &payload()).unwrap().game;
    let mut state = State::default();
    state.report.game = Some(game.clone());
    state.summary.select(&mut state.report);
    let start = Instant::now();
    let mut events = vec![(game, vec![MatchEvent::Final])];
    loop {
        let now = Instant::now();
        let mut delay = Duration::from_secs(30);
        let mut notices =
            state
                .summary
                .tick(&mut state.report, now, false, &mut delay, fetch, &events);
        if let Some(notice) = notices.pop() {
            assert_eq!(notice.event, MatchEvent::Final);
            return (state, notice, now);
        }
        events.clear();
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn automatic_report_uses_banners_for_both_sides_before_the_final_score() {
    let (mut state, notice, now) = observed(fetch);
    state.options.final_report = true;
    state.options.commentary.presentation = ron::from_str("(mode:Ticker,speed:12)").unwrap();
    let clips = state.final_report(&notice, now).unwrap();
    assert_eq!(clips.len(), 3);
    for (cue, stat) in clips.iter().zip([" Corners: 2", " Corners: 4"]) {
        assert!(cue.duration_ms <= 10_000);
        let v = &cue.scene.layers[0].settings;
        assert_eq!(v["duration_ms"], cue.duration_ms);
        assert_eq!(v["ticker_parts"][3], stat);
    }
    assert_eq!(
        clips.last().unwrap().scene.layers[0].settings["clock"],
        "FT"
    );
}

#[test]
fn fresh_report_follows_the_merged_score_once_and_drops_stale_data() {
    let (mut state, notice, now) = observed(fetch);
    assert!(state.final_report(&notice, now).is_none());
    state.options.final_report = true;
    let goal = live::Notice {
        event: MatchEvent::Goal { home: false },
        ..notice.clone()
    };
    let notices = [goal, notice];
    let batches = state.batches(&notices, None, &Scores::default());
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].0.len(), 2);
    assert_eq!(batches[0].2, Some(1));
    let final_notice = &notices[batches[0].2.unwrap()];
    let tail = state.final_report(final_notice, now).unwrap();
    assert_eq!(tail.len(), 2);
    assert!(tail[0].scene.name.contains("2 Corners 4"));
    assert_eq!(tail[1].scene.name, batches[0].0[1].scene.name);
    assert!(state.final_report(&notices[0], now).is_none());
    assert!(
        state
            .final_report(final_notice, now + Duration::from_secs(60))
            .is_none()
    );
}

#[test]
fn a_score_only_summary_leaves_the_normal_final_unchanged() {
    let (mut state, notice, now) = observed(|game| {
        let mut summary = fetch(game)?;
        let mut raw = payload();
        raw.as_object_mut().unwrap().remove("boxscore");
        summary.json = Some(raw.to_string().into());
        Ok(summary)
    });
    state.options.final_report = true;
    assert!(state.final_report(&notice, now).is_none());
    let batches = state.batches(&[notice], None, &Scores::default());
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].0.len(), 1);
    assert_eq!(batches[0].0[0].scene.name, "HME 0-1 AWY");
}

#[test]
fn opt_in_respects_final_plan_and_suppression() {
    let (mut state, mut notice, now) = observed(fetch);
    state.options.final_report = true;
    notice.suppressed = true;
    assert!(state.final_report(&notice, now).is_none());
    notice.suppressed = false;
    state.muted = true;
    assert!(state.final_report(&notice, now).is_none());
    state.muted = false;
    state.options.end = false;
    assert!(state.final_report(&notice, now).is_none());
    state.options.end = true;
    state.options.visuals.end = Visual::Panel;
    assert!(state.final_report(&notice, now).is_none());
    state.options.visuals.end = Visual::Studio;
    state.options.plan = ron::from_str("(end:Board)").unwrap();
    assert!(state.final_report(&notice, now).is_none());
    state.options.plan = Default::default();
    for role in [Secondary::Brief, Secondary::Silent] {
        state.finishing.insert(notice.game.id.clone(), role);
        assert!(state.final_report(&notice, now).is_none());
    }
    state.finishing.clear();
    assert!(state.final_report(&notice, now).is_some());
}

#[test]
fn both_live_detail_and_archived_payload_must_confirm_the_fixture_and_score() {
    let game = archive::parse("ned.1", &payload()).unwrap().game;
    let mut summary = fetch(&game).unwrap();
    summary.game.finished = false;
    assert!(verified(&game, &summary).is_none());
    summary.game.finished = true;
    summary.game.away_score = 2;
    assert!(verified(&game, &summary).is_none());
    summary.game = game.clone();
    for (field, value) in [
        ("/header/id", json!("456")),
        ("/header/competitions/0/status/type/completed", json!(false)),
        ("/header/competitions/0/competitors/0/score", json!(0)),
        ("/header/competitions/0/competitors/1/team/id", json!(30)),
    ] {
        let mut raw = payload();
        *raw.pointer_mut(field).unwrap() = value;
        summary.json = Some(raw.to_string().into());
        assert!(verified(&game, &summary).is_none());
    }
    summary.json = None;
    assert!(verified(&game, &summary).is_none());
}
