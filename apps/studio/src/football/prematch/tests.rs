use super::*;
use pixel_core::{Canvas, Registry};
use std::sync::Arc;

fn upcoming(id: &str, kickoff_unix: i64) -> Fixture {
    Fixture {
        id: id.into(),
        home: "AZ".into(),
        away: "FEY".into(),
        home_name: "AZ".into(),
        away_name: "Feyenoord".into(),
        kickoff_unix,
        status: "STATUS_SCHEDULED".into(),
        ..Default::default()
    }
}

fn registry(feed: &Upcoming) -> Registry {
    let mut registry = Registry::default();
    pixel_football::register(&mut registry).unwrap();
    feed.register(&mut registry).unwrap();
    registry
}

#[test]
fn badge_colors_fonts_and_local_fields_reach_the_renderer() {
    use chrono::TimeZone;
    let game = upcoming(
        "1",
        Local
            .with_ymd_and_hms(2026, 12, 24, 20, 45, 0)
            .single()
            .unwrap()
            .timestamp(),
    );
    assert_eq!(
        message("{thuis} – {away_name} {datum} {time}", &game).unwrap(),
        "AZ – Feyenoord 24-12-2026 20:45"
    );
    assert!(matches!(message("{goal}", &game), Err(Issue::Unknown(_))));
    assert!(matches!(message("{home", &game), Err(Issue::Braces(_))));
    assert!(matches!(
        message(&"x".repeat(281), &game),
        Err(Issue::Limit)
    ));
    let reg = registry(&Upcoming::default());
    let mut notice = Notice {
        font: "tiny".into(),
        size: 5,
        color: [0, 255, 0],
        logos: false,
        ..Default::default()
    };
    for size in [(64, 16), (32, 32), (16, 64)] {
        let (scene, pass) = notice.banner(Some(&game), size, "");
        let plain = scene.prepare(&reg, size).unwrap();
        let mut frame = Canvas::default();
        plain.render(pass / 2, &mut frame);
        assert!(frame.rgb.contains(&[0, 255, 0]));
        assert!(frame.rgb.iter().all(|c| c[0] == 0 && c[2] == 0));
        notice.speed_tenths = 105;
        let (_, slower) = notice.banner(Some(&game), size, "");
        assert!(slower > pass * 2);
        notice.speed_tenths = 290;
        let (scene, with_badges) = Notice {
            logos: true,
            ..notice.clone()
        }
        .banner(Some(&game), size, "");
        assert!(with_badges > pass);
        let styled = scene.prepare(&reg, size).unwrap();
        for ms in [500, with_badges - 500] {
            styled.render(ms, &mut frame);
            assert!(frame.rgb.iter().any(|c| c[0] != 0 || c[2] != 0));
        }
    }
}

#[test]
fn earliest_future_fixture_skips_stale_live_and_postponed_rows() {
    let game = upcoming("A", 300);
    let mut rows = vec![
        Row {
            game: Some(game.clone()),
            next: Some(upcoming("B", 400)),
            ..Default::default()
        },
        Row {
            game: Some(upcoming("C", 200)),
            next: Some(game.clone()),
            ..Default::default()
        },
    ];
    assert_eq!(next(&rows, 100).unwrap().id, "C");
    assert_eq!(next(&rows, 200).unwrap().id, "A");
    rows[0].game.as_mut().unwrap().live = true;
    rows[1].game.as_mut().unwrap().status = "STATUS_POSTPONED".into();
    assert_eq!(next(&rows, 100).unwrap().id, "B");
    assert!(next(&rows, 400).is_none());
}

#[test]
fn saved_layer_tracks_new_matches_and_can_override_shared_style() -> anyhow::Result<()> {
    let feed = Upcoming::default();
    let registry = registry(&feed);
    let size = (64, 16);
    let game = upcoming("1", chrono::Utc::now().timestamp() + 3600);
    let mut rows = [Row {
        next: Some(game.clone()),
        ..Default::default()
    }];
    let cue = Upcoming::cue("Next".into(), 1000);
    let encoded = serde_json::to_string(&cue.scene)?;
    let mut scene: Scene = serde_json::from_str(&encoded)?;
    let mut live = scene.prepare(&registry, size)?;
    assert!(live.requires_live_input());
    let style = Notice {
        template: "{home_name} vs {away_name}  {date}  {time}".into(),
        ..Default::default()
    };
    feed.publish(&rows, &style);
    let (wanted, pass) = style.banner(Some(&game), size, "");
    assert!(pass > cue.duration_ms);
    assert_eq!(live.begin_cue(), Some(pass + 200));
    let mut frame = Canvas::default();
    let mut expected = Canvas::default();
    for ms in [pass / 3, pass, pass + 180] {
        live.render(ms, &mut frame);
        wanted.prepare(&registry, size)?.render(ms, &mut expected);
        assert_eq!(frame.rgb, expected.rgb);
    }
    let custom = Notice {
        template: "CUSTOM".into(),
        ..Default::default()
    };
    scene.layers[0].settings["notice"] = json!(custom);
    let local = scene.prepare(&registry, size)?;
    let custom_ms = custom.banner(Some(&game), size, "").1;
    assert_eq!(local.suggested_duration_ms(), Some(custom_ms + 200));
    rows[0].next = None;
    feed.publish(&rows, &Notice::default());
    assert_eq!(live.suggested_duration_ms(), Some(pass + 200));
    let missing = Notice::default().banner(None, size, "TBD").1;
    assert_eq!(live.begin_cue(), Some(missing + 200));
    Ok(())
}

#[test]
fn fixture_shorter_than_a_pass_extends_preview_without_changing_the_project() -> anyhow::Result<()>
{
    let feed = Upcoming::default();
    let mut doc = pixel_show::Project::default();
    let cue = Upcoming::cue("Next".into(), 1000);
    doc.add_scene(cue.scene, 500);
    let rows = [Row {
        game: Some(upcoming("C", chrono::Utc::now().timestamp() + 1200)),
        ..Default::default()
    }];
    feed.publish(&rows, &Notice::default());
    let player = pixel_show::playback::Playback::new(Arc::new(registry(&feed)));
    player.preview_at(doc.clone(), 0, 1800)?;
    let now = std::time::Instant::now();
    loop {
        let status = player.status();
        if status.elapsed_ms > 0 {
            assert_eq!(status.playlist_kinds.as_slice(), [ID]);
            assert!(status.duration_ms > cue.duration_ms);
            assert!(status.elapsed_ms >= 1800);
            assert_eq!(doc.playlist().items[0].duration_ms, 500);
            break;
        }
        assert!(now.elapsed().as_secs() < 3, "{status:?}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    Ok(())
}

#[test]
fn legacy_defaults_and_local_time() {
    let styles: Styles = serde_json::from_str("{}").unwrap();
    assert_eq!(styles, Styles::default());
    let game = Fixture {
        home: "AZ".into(),
        away: "FEY".into(),
        kickoff: "18:00".into(),
        ..Default::default()
    };
    assert_eq!(
        message("{thuis} - {away} {tijd}", &game).unwrap(),
        "AZ - FEY 18:00"
    );
}
