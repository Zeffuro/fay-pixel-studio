use super::*;
use pixel_show::schedule::Timed;
use pixel_timeline::{Days, Target, Weekday};

fn fixture() -> Project {
    let mut doc = Project::default();
    let scene = doc.add_scene(
        pixel_core::Scene {
            name: "Clock".into(),
            layers: vec![],
        },
        1000,
    );
    doc.playlist_mut().looped = true;
    let direct = Cue {
        target: Target::Scene(scene),
        duration_ms: 2300,
    };
    let list = Cue {
        target: Target::Playlist("Main".into()),
        duration_ms: 0,
    };
    doc.schedule.enabled = true;
    doc.schedule.repeat = true;
    doc.schedule.base = vec![direct.clone(), list.clone()];
    for (cue, days, enabled) in [
        (list.clone(), Days::EveryDay, true),
        (direct.clone(), Days::Weekdays, true),
        (list, Days::Weekend, true),
        (direct, Days::On(Weekday::Monday), false),
    ] {
        doc.schedule.timed.push(Timed {
            cue,
            days,
            minute: 0,
            enabled,
        })
    }
    doc
}

#[test]
fn same_minute_runs_in_order_and_survives_profile_reload() -> anyhow::Result<()> {
    let t = NaiveDate::from_ymd_opt(2026, 12, 21)
        .unwrap()
        .and_hms_opt(0, 0, 45)
        .unwrap();
    let doc = fixture();
    let mut runtime = Runtime::default();
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("fired.json");
    assert_eq!(minute(t).weekday(), Weekday::Monday);
    assert!(runtime.collect(&doc, minute(t)));
    assert_eq!(
        runtime
            .waiting
            .iter()
            .map(|c| c.duration_ms)
            .collect::<Vec<_>>(),
        [1000, 2300]
    );
    write_history(&file, &runtime.fired)?;
    let mut reloaded = Runtime {
        fired: read_history(&file)?,
        ..Default::default()
    };
    assert!(!reloaded.collect(&doc, minute(t)));
    assert!(!reloaded.collect(&doc, minute(t + chrono::Duration::minutes(1))));
    let tomorrow = t + chrono::Duration::days(1);
    assert_eq!(
        panel::upcoming(&doc.schedule.timed, t, &reloaded.fired)
            .unwrap()
            .0
            .date(),
        tomorrow.date()
    );
    assert!(reloaded.collect(&doc, minute(tomorrow)));
    Ok(())
}

#[test]
fn saturday_and_next_week_do_not_replay_disabled_rows() {
    let mut doc = fixture();
    let t = NaiveDate::from_ymd_opt(2026, 12, 19)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap();
    let mut runtime = Runtime::default();
    assert!(runtime.collect(&doc, minute(t)));
    assert_eq!(
        runtime
            .waiting
            .iter()
            .map(|c| c.duration_ms)
            .collect::<Vec<_>>(),
        [1000, 1000]
    );
    doc.schedule
        .timed
        .retain(|r| r.days == Days::On(Weekday::Monday));
    assert!(panel::upcoming(&doc.schedule.timed, t, &runtime.fired).is_none());
    doc.schedule.timed[0].enabled = true;
    let monday = t + chrono::Duration::days(2);
    assert!(runtime.collect(&doc, minute(monday)));
    assert_eq!(
        panel::upcoming(&doc.schedule.timed, monday, &runtime.fired),
        Some((monday + chrono::Duration::days(7), 0))
    );
    disarm(&mut doc);
    assert!(!runtime.collect(&doc, minute(monday + chrono::Duration::days(7))));
}

#[test]
fn limited_playlist_tail_meets_scene_minimum_in_inserts_and_rotation() -> anyhow::Result<()> {
    let mut doc = fixture();
    let tail = doc.schedule.base.remove(0);
    doc.playlist_mut().items.push(tail);
    doc.playlist_mut().limit_ms = 1005;
    let batch = doc.compile_rows(&doc.schedule.base);
    assert!(batch.errors.is_empty());
    let items = doc.inserts(batch)?;
    assert_eq!(
        items.iter().map(|i| i.duration_ms).collect::<Vec<_>>(),
        [1000, 100]
    );
    assert_eq!(
        doc.rotation("Rotation")
            .0
            .unwrap()
            .sequence()?
            .duration_ms(),
        1100
    );
    Ok(())
}

#[test]
fn rotation_and_inserts_keep_source_project_unchanged() -> anyhow::Result<()> {
    let mut doc = fixture();
    doc.schedule.base.insert(
        1,
        Cue {
            target: Target::Playlist("Missing".into()),
            duration_ms: 0,
        },
    );
    let (rotation, errors) = doc.rotation("Main");
    assert_eq!(errors.len(), 1);
    let seq = rotation.unwrap().sequence()?;
    assert!(seq.looped());
    assert_eq!(seq.duration_ms(), 3300);
    assert_eq!(doc.sequence()?.duration_ms(), 1000);
    let cues = doc.inserts(doc.compile_rows(&doc.schedule.base))?;
    assert_eq!(cues.len(), 2);
    assert!(
        cues.iter()
            .all(|i| i.scene.name == "Clock" && i.slot.is_none())
    );
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("project.pixelproject");
    doc.save(&path)?;
    assert_eq!(Project::load(&path)?, doc);
    doc.schedule.forget_scene("scene-1");
    assert!(!doc.schedule.references("scene-1"));
    assert_eq!(doc.schedule.timed.len(), 2);
    Ok(())
}

#[test]
fn import_python_rows_and_sources_without_arming() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("python.json");
    std::fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "playlists": {"Main": {"items": []}},
            "selected_list": "Main",
            "program": {
                "enabled": true,
                "loop": true,
                "rows": [
                    {"playlist": "Main", "time": ""},
                    {"playlist": "Main", "days": "Zondag", "time": "19:02"},
                    {"playlist": "Main", "time": "24:00"},
                    {"playlist": "Gone", "time": "20:00"}
                ],
                "sources": {"twitch": false, "football": true},
                "auto_scoreboard": true
            }
        }))?,
    )?;
    let mut report = pixel_show::migration::import(&path)?;
    disarm(&mut report.project);
    let s = report.project.schedule;
    assert!(!s.enabled && !s.football.enabled && s.repeat);
    assert_eq!(s.base.len(), 1);
    assert_eq!(s.timed.len(), 1);
    assert_eq!(s.timed[0].days, Days::On(Weekday::Sunday));
    assert_eq!(s.timed[0].minute, 1142);
    assert!(!s.sources.twitch && s.sources.streamelements);
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|w| w.contains("Skipped schedule"))
            .count(),
        2
    );
    Ok(())
}
