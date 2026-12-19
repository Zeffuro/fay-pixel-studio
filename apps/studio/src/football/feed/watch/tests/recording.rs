use super::*;
use crate::football::feed::commentary::KINDS;
use anyhow::{Context, Result};
use pixel_core::{Canvas, Registry};
use pixel_football::archive;
use std::{collections::BTreeMap, fs, path::PathBuf, sync::Mutex};

static NEXT: Mutex<Option<live::Summary>> = Mutex::new(None);

fn fetch(game: &Fixture) -> Result<live::Summary> {
    let report = NEXT
        .lock()
        .unwrap()
        .take()
        .context("unexpected details request")?;
    assert_eq!(report.game.id, game.id);
    Ok(report)
}

#[test]
#[ignore = "Replay a directory of paired live scoreboards and reports through Studio"]
fn verify_live_captures() -> Result<()> {
    let root = PathBuf::from(std::env::var("FAY_TEST_LIVE")?);
    let mut groups = BTreeMap::<String, Vec<String>>::new();
    for file in fs::read_dir(&root)? {
        let name = file?.file_name();
        if let Some(prefix) = name.to_str().and_then(|s| s.strip_suffix("-row.json")) {
            let (_, id) = prefix.split_once('-').context("missing match id")?;
            groups.entry(id.into()).or_default().push(prefix.into());
        }
    }
    assert!(!groups.is_empty());
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    pixel_sources::register(&mut registry)?;
    for (id, mut prefixes) in groups {
        prefixes.sort();
        let scores = Scores::default();
        let mut state = State::default();
        state.options.follow(Target::Match {
            league: "all".into(),
            date: DAY.into(),
            id: id.clone(),
            name: id.clone(),
        });
        state
            .options
            .import_stages(&KINDS.into_iter().map(|k| (k.to_string(), true)).collect());
        state.options.commentary.presentation = ron::from_str("(mode:Both)")?;
        let start = Instant::now();
        state.watch.configure(&state.options, DAY, start);
        let mut count = 0;
        let mut goals = 0;
        let mut finals = 0;
        let mut expected = 0;
        let mut last = None;
        for (i, prefix) in prefixes.iter().enumerate() {
            let read = |key| -> Result<_> {
                let bytes = fs::read(root.join(format!("{prefix}-{key}.json")))?;
                archive::parse("all", &serde_json::from_slice(&bytes)?)
            };
            let mut game = read("row")?.game;
            game.league = "all".into();
            let score = game.home_score as usize + game.away_score as usize;
            if let Some(previous) = last.replace(score) {
                expected += score.saturating_sub(previous);
            }
            let mut data = read("summary")?;
            data.game.league = "all".into();
            let stamp = chrono::DateTime::from_timestamp(i as i64, 0).unwrap();
            let sample = live::Summary {
                game: data.game,
                events: data.events,
                players: data.players,
                received_at: stamp,
                ..Default::default()
            };
            assert!(NEXT.lock().unwrap().replace(sample).is_none());
            let now = start + Duration::from_secs(i as u64 * 15);
            let update = result(&mut state.watch, "all", Some(vec![game]), now);
            state.publish(&scores);
            let mut delay = Duration::from_secs(60);
            let mut notices = state.summary.tick(
                &mut state.report,
                now,
                true,
                &mut delay,
                fetch,
                &update.events,
            );
            let until = Instant::now() + Duration::from_secs(5);
            while state
                .report
                .summary
                .as_ref()
                .is_none_or(|m| m.received_at != stamp)
            {
                assert!(Instant::now() < until, "missing details for {prefix}");
                std::thread::sleep(Duration::from_millis(1));
                notices.extend(state.summary.tick(
                    &mut state.report,
                    now,
                    false,
                    &mut delay,
                    fetch,
                    &[],
                ));
            }
            if i == 0 {
                assert!(notices.is_empty(), "old incidents on join");
            }
            let batches = state.batches(&notices, None, &scores);
            for notice in &notices {
                if matches!(notice.event, MatchEvent::Goal { .. })
                    && let Some(scorer) = notice
                        .detail
                        .as_ref()
                        .map(|p| &p.player)
                        .filter(|s| !s.is_empty())
                {
                    let group = batches
                        .iter()
                        .find(|(batch, _, _)| {
                            batch.iter().any(|cue| cue.scene.name.contains(scorer))
                        })
                        .context("scorer missing from goal sequence")?;
                    let position = group
                        .0
                        .iter()
                        .position(|cue| cue.scene.name.contains(scorer))
                        .unwrap();
                    assert!(position > 0 && position + 1 < group.0.len());
                    assert_eq!(group.0[position - 1].scene.layers[0].kind, "goal");
                    assert_eq!(
                        group.0[position + 1].scene.layers[0].kind,
                        "football.scoreboard"
                    );
                }
            }
            for (batch, _, final_index) in batches {
                finals += usize::from(final_index.is_some());
                for cue in batch {
                    let is_goal = cue.scene.layers[0].kind == "goal";
                    goals += usize::from(is_goal);
                    assert!(cue.duration_ms > 0 && cue.duration_ms <= 10_000);
                    for size in [(64, 16), (32, 32)] {
                        let source = cue.scene.prepare(&registry, size)?;
                        let mut canvas = Canvas::default();
                        source.render(cue.duration_ms / 2, &mut canvas);
                        assert!(
                            canvas.rgb.iter().any(|&p| p != [0; 3]),
                            "{} {}",
                            prefix,
                            cue.scene.name
                        );
                    }
                    println!("{prefix} {} {}", cue.duration_ms, cue.scene.name);
                    count += 1;
                }
            }
        }
        println!("{id} {count} Studio cues, {goals} goals, {finals} finals");
        assert_eq!(finals, 1);
        assert_eq!(goals, expected);
    }
    Ok(())
}
