use super::*;
use crate::i18n::Language;
use std::time::Instant;

#[test]
fn queue_drag_moves_once_on_release_and_preserves_the_draft() {
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, vec2};
    let lang = I18n::new(Language::English);
    let ctx = egui::Context::default();
    let mut sim = Simulator::default();
    let draft = sim.stage.clone();
    sim.queue.insert(2, Action::Stream(StreamSample::default()));
    assert_eq!(
        sim.queue[1].label(&lang, &sim.teams),
        "24' · ABC · Goals · Kim Vos"
    );
    let draw = |sim: &mut Simulator, events| {
        let mut rows = vec![];
        let _ = ctx.run_ui(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280., 320.))),
                ..Default::default()
            },
            |ui| rows = sim.event_rows(ui, &lang),
        );
        rows
    };
    let press = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Default::default(),
    };
    let rows = draw(&mut sim, vec![]);
    assert!(rows.iter().all(|r| r.right() <= 280.));
    let mut expected = sim.queue.clone();
    let start = rows[1].left_center() + vec2(60., 0.);
    let outside = rows[5].center_bottom() + vec2(0., 50.);
    draw(
        &mut sim,
        vec![Event::PointerMoved(start), press(start, true)],
    );
    draw(&mut sim, vec![Event::PointerMoved(outside)]);
    draw(&mut sim, vec![press(outside, false)]);
    assert!(sim.queue == expected && sim.stage == draft);
    for (from, to) in [(2, 0), (0, 5), (1, 1)] {
        let a = rows[from].left_center() + vec2(14., 0.);
        let b = if to > from {
            rows[to].center_bottom() - vec2(0., 2.)
        } else {
            rows[to].center_top() + vec2(0., 2.)
        };
        draw(&mut sim, vec![Event::PointerMoved(a), press(a, true)]);
        draw(&mut sim, vec![Event::PointerMoved(b)]);
        assert!(sim.queue == expected);
        draw(&mut sim, vec![press(b, false)]);
        let item = expected.remove(from);
        expected.insert(to, item);
        assert!(sim.queue == expected);
        assert!(sim.stage == draft && !sim.stream);
    }

    let click = |sim: &mut Simulator, pos| {
        draw(sim, vec![Event::PointerMoved(pos), press(pos, true)]);
        draw(sim, vec![press(pos, false)]);
    };
    click(&mut sim, rows[5].left_center() + vec2(55., 0.));
    assert!(sim.stream && sim.queue == expected);
    click(&mut sim, rows[0].right_center() - vec2(68., 0.));
    click(&mut sim, rows[5].right_center() - vec2(40., 0.));
    assert!(sim.queue == expected);
    click(&mut sim, rows[5].right_center() - vec2(68., 0.));
    expected.swap(4, 5);
    assert!(sim.queue == expected);
    click(&mut sim, rows[4].right_center() - vec2(40., 0.));
    expected.swap(4, 5);
    assert!(sim.queue == expected);
    click(&mut sim, rows[5].right_center() - vec2(12., 0.));
    expected.pop();
    assert!(sim.queue == expected);
}

#[test]
fn keyboard_can_reorder_without_a_pointer_or_activating_the_first_row() {
    use egui::{Event, Key, RawInput};
    let lang = I18n::new(Language::English);
    let ctx = egui::Context::default();
    let mut sim = Simulator::default();
    let mut expected = sim.queue.clone();
    let mut draw = |events| {
        let _ = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                sim.event_rows(ui, &lang);
            },
        );
    };
    draw(vec![]);
    for key in [Key::Tab, Key::Tab, Key::Enter] {
        for pressed in [true, false] {
            draw(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
    }
    expected.swap(0, 1);
    assert!(sim.queue == expected);
    assert_eq!(sim.stage.kind, "goal");
}

#[test]
fn own_goal_credits_the_opponent_and_keeps_the_selected_player() {
    for away in [false, true] {
        let mut play = Play::new("own_goal", away, 19);
        play.id = "83".into();
        let notice = play.notice(&mut Fixture::default());
        let detail = notice.detail.unwrap();
        let score = if away { [1, 0] } else { [0, 1] };
        assert_eq!([notice.game.home_score, notice.game.away_score], score);
        assert_eq!(detail.score, Some(score));
        assert_eq!(notice.event, MatchEvent::Goal { home: away });
        assert_eq!(detail.away, !away);
        assert_eq!(detail.player_id, "83");
        assert_eq!(detail.player, play.player);
    }
}

fn wait_for(sim: &Simulator, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let status = sim.player.as_ref().unwrap().status();
        if ready(&status) {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "{:?} {:?}",
            status.error,
            status.event
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn failed_cue_keeps_offline_eq_preview_and_pause_resume_controls_available() {
    use egui::{RawInput, Rect};
    use feed::visuals::Visual;
    use pixel_core::{Layer, Scene};
    use serde_json::json;

    let lang = I18n::new(Language::English);
    let mut options = feed::Options::default();
    options.visuals.kickoff = Visual::Snapshot(Scene {
        name: "Broken".into(),
        layers: vec![Layer::new("missing-source", json!({}))],
    });
    options.visuals.half = Visual::Snapshot(Scene {
        name: "Equalizer".into(),
        layers: vec![
            Layer::new("solid", json!({"color":[12,34,56]})),
            Layer::new(crate::audio::ID, json!({})),
        ],
    });
    let context = Context {
        lang: &lang,
        options: &options,
        rules: &Rules::default(),
        doc: &Project::default(),
    };
    let mut sim = Simulator::default();
    sim.run(
        &context,
        &["kickoff", "half", "final"].map(|kind| Action::Match(Play::new(kind, false, 1))),
    );
    let before = wait_for(&sim, |s| s.scheduled && s.event_elapsed_ms > 0);
    assert!(before.error.as_deref().unwrap().contains("Broken"));
    assert_eq!(before.event.as_deref(), Some("2 · Equalizer"));
    assert!(before.source_kinds.iter().any(|id| id == crate::audio::ID));
    let ctx = egui::Context::default();
    let click = |sim: &mut Simulator, label: &str| {
        let mut draw = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(480., 360.),
                    )),
                    ..Default::default()
                },
                |ui| sim.preview(ui, &lang),
            )
        };
        let frame = draw(vec![]);
        let labels = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text(), t.pos + t.galley.size() * 0.5)),
                _ => None,
            })
            .collect::<Vec<_>>();
        for expected in ["Broken", "Equalizer", "Stop"] {
            assert!(
                labels.iter().any(|(text, _)| text.contains(expected)),
                "{labels:?}"
            );
        }
        let pos = labels.iter().find(|(text, _)| *text == label).unwrap().1;
        for events in crate::test_ui::primary_click(pos) {
            draw(events);
        }
    };
    click(&mut sim, "Pause");
    let paused = wait_for(&sim, |s| s.blanked);
    assert_eq!(paused.schedule_pending, 2);
    let held = sim.held.as_ref().unwrap();
    assert_eq!(held.frame, before.frame);
    assert!(held.frame.contains(&[12, 34, 56]));
    let elapsed = held.event_elapsed_ms;
    click(&mut sim, "Resume");
    let resumed = wait_for(&sim, |s| s.scheduled && !s.blanked);
    assert_eq!(resumed.schedule_pending, 2);
    assert_eq!(resumed.schedule_cue, before.schedule_cue);
    assert!(resumed.event_elapsed_ms >= elapsed);
    assert!(sim.held.is_none());
    click(&mut sim, "Stop");
    wait_for(&sim, |s| !s.playing);
}

#[test]
fn match_day_progresses_and_kickoff_resets_the_score() {
    let mut game = Fixture::default();
    let mut results = Vec::new();
    for action in example() {
        let Action::Match(play) = action else {
            unreachable!()
        };
        let next = play.notice(&mut game);
        results.push((next.game.home_score, next.game.away_score));
    }
    assert_eq!(results, [(0, 0), (1, 0), (1, 0), (1, 1), (1, 1)]);
    assert!(game.finished && !game.live);
    Play::new("kickoff", false, 1).notice(&mut game);
    assert_eq!((game.home_score, game.away_score), (0, 0));
    assert!(!game.finished && game.live);
}

#[test]
fn mixed_rehearsal_respects_filters_and_renders_in_an_isolated_player() -> anyhow::Result<()> {
    let lang = I18n::new(Language::English);
    let mut options = feed::Options::default();
    options.goals = false;
    let rules = Rules::default();
    let doc = Project::default();
    let context = Context {
        lang: &lang,
        options: &options,
        rules: &rules,
        doc: &doc,
    };
    let actions = [
        Action::Match(Play::new("goal", false, 35)),
        Action::Stream(StreamSample::default()),
        Action::Match(Play::new("half", false, 45)),
    ];
    let mut sim = Simulator {
        filter: true,
        ..Default::default()
    };
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    let filtered = sim.batch(&context, &registry, (64, 16), &actions).unwrap();
    assert_eq!(sim.skipped, [1, 2]);
    assert_eq!(filtered.len(), 1);
    assert!(filtered[0].scene.name.starts_with("3 · "));
    assert!(sim.start(&context, &actions[..2]).is_err());
    sim.filter = false;
    let cues = sim.batch(&context, &registry, (64, 16), &actions).unwrap();
    assert!(cues.iter().all(|cue| cue.slot.is_none()));
    assert!(
        cues.iter()
            .any(|cue| cue.scene.name.contains("Twitch") && cue.scene.name.contains("Alex"))
    );
    assert!(
        cues.iter()
            .any(|cue| cue.scene.name.contains("ABC 1-0 XYZ"))
    );
    let player = sim.start(&context, &actions).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let snapshot = player.status();
        assert!(snapshot.error.is_none(), "{:?}", snapshot.error);
        assert!(snapshot.event_slots.is_empty() && !snapshot.native);
        if snapshot.frame.iter().any(|&pixel| pixel != [0; 3]) {
            assert!(snapshot.scheduled && snapshot.schedule_standalone);
            break;
        }
        assert!(Instant::now() < deadline, "{snapshot:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    player.stop();
    assert!(rules.is_empty() && !options.goals);
    Ok(())
}
