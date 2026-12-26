use super::*;
use crate::{i18n::Language, test_ui};
use pixel_core::Layer;
use pixel_show::schedule::{Sources, Timed};
use pixel_timeline::{Cue, Days, Playlist, Weekday};
use serde_json::json;

fn scan() -> Checks {
    let mut registry = test_ui::registry();
    pixel_football::register(&mut registry).unwrap();
    Checks {
        sources: registry.source_ids().collect(),
        ..Default::default()
    }
}

#[test]
fn private_replay_sources_and_missing_plugins_are_checked_in_scenes_and_copies() {
    let replay = scene(vec![
        Layer::new("football.card", json!({})),
        Layer::new("football.lineup", json!({})),
        Layer::new("unknown-source", json!({})),
    ]);
    let mut doc = Project::default();
    doc.add_scene(replay.clone(), 1000);
    let mut checks = scan();
    checks
        .copies
        .push((Place::new(Tab::Stream, "stream-chat", ""), replay));
    let issues = checks.run(&doc);
    assert_eq!(count(&issues, "missing"), 2, "{issues:?}");
    assert!(issues.iter().any(|issue| issue.place.tab == Tab::Stream));
}

fn scene(layers: Vec<Layer>) -> Scene {
    Scene {
        name: "Studio".into(),
        layers,
    }
}

fn count(list: &[Issue], reason: &str) -> usize {
    list.iter().filter(|i| i.reason == reason).count()
}

#[test]
fn missing_local_files_are_rechecked_without_disclosing_paths_or_mutating_the_project()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("private-path.txt");
    let other = dir.path().join("other.txt");
    std::fs::write(&file, "private text")?;
    let mut doc = Project::default();
    doc.add_scene(
        scene(vec![
            Layer::new("text", json!({"input":"file", "path":file})),
            Layer::new("text", json!({"input":"literal", "path":other})),
            Layer::new("media", json!({"path":other})),
            Layer::new("media", json!({"path":dir.path()})),
            Layer::new("media", json!({"path":"//remote/private-path"})),
            Layer::new("media", json!({})),
            Layer::new("unknown-source", json!({})),
        ]),
        900,
    );
    let unchanged = doc.clone();
    let issues = scan().run(&doc);
    assert_eq!(count(&issues, "preflight-file"), 4);
    assert_eq!(count(&issues, "missing"), 1);
    assert!(!format!("{issues:?}").contains("private"));
    assert_eq!(unchanged, doc);
    std::fs::remove_file(&file)?;
    assert_eq!(count(&scan().run(&doc), "preflight-file"), 5);
    Ok(())
}

#[test]
fn stale_targets_in_copies_playlists_obs_and_rotations_are_distinct() {
    let mut doc = Project::default();
    let id = doc.add_scene(
        scene(vec![Layer::new("scene", json!({"id":"gone"}))]),
        1_000,
    );
    doc.playlists.insert("Empty".into(), Playlist::default());
    doc.playlist_mut().items.push(Cue {
        target: Target::Playlist("Empty".into()),
        duration_ms: 100,
    });
    doc.schedule.base.push(Cue {
        target: Target::Scene("gone".into()),
        duration_ms: 900,
    });
    let mut checks = scan();
    checks.obs.push(Target::Playlist("Empty".into()));
    let issues = checks.run(&doc);
    for tab in [Tab::Scenes, Tab::Schedule, Tab::Broadcast, Tab::Playlist] {
        assert!(
            issues.iter().any(|issue| issue.place.tab == tab),
            "{issues:?}"
        );
    }
    doc.scenes.get_mut(&id).unwrap().layers[0].settings = json!({"id":id});
    assert_eq!(count(&scan().run(&doc), "scene-component-invalid"), 1);
}

fn insert(target: Target, minute: u16, days: Days) -> Timed {
    Timed {
        cue: Cue {
            target,
            duration_ms: 60_000,
        },
        minute,
        days,
        enabled: true,
    }
}

#[test]
fn overlap_observes_runtime_durations_week_rollover_suppression_and_exact_boundaries() {
    let mut doc = Project::default();
    let id = doc.add_scene(scene(vec![]), 60_001);
    doc.schedule.enabled = true;
    doc.schedule.timed = vec![
        insert(
            Target::Playlist("Main".into()),
            1439,
            Days::On(Weekday::Sunday),
        ),
        insert(Target::Scene(id.clone()), 0, Days::Weekdays),
        insert(Target::Scene(id.clone()), 0, Days::Weekend),
    ];
    assert_eq!(count(&scan().run(&doc), "preflight-overlap"), 1);
    doc.playlist_mut().items[0].duration_ms = 60_000;
    assert!(scan().run(&doc).is_empty());
    doc.schedule
        .timed
        .push(insert(Target::Scene(id), 0, Days::EveryDay));
    assert_eq!(count(&scan().run(&doc), "preflight-overlap"), 2);
    doc.schedule.timed[3].enabled = false;
    assert!(scan().run(&doc).is_empty());
    doc.schedule.timed[3].enabled = true;
    doc.schedule.enabled = false;
    assert!(scan().run(&doc).is_empty());
    doc.schedule.timed[3].cue.target = Target::Playlist("removed".into());
    assert_eq!(count(&scan().run(&doc), "schedule-invalid"), 1);
}

#[test]
fn trigger_checks_respect_first_match_normalization_and_schedule_filters() -> anyhow::Result<()> {
    let rule = |enabled, trigger: &str, player: &str| {
        json!({
            "enabled":enabled, "trigger":trigger, "player":player, "scene":scene(vec![]), "seconds":2
        })
    };
    let football = serde_json::from_value(json!({"conditions":[
        rule(false,"Goal","Alex"), rule(true,"Goal"," Alex "), rule(true,"Goal","aLex"),
        rule(true,"Red","Alex"), rule(true,"Goal","17"), rule(true,"Goal","")
    ]}))?;
    let stream = crate::stream::Alerts::new(ron::from_str(
        r#"{
        "Twitch.chat":(enabled:true,template:"{broken}",opening:Image(path:"",fit:"fit",repeat:false)),
        "Twitch.sub":(enabled:false,template:"{broken}")
    }"#,
    )?);
    let mut checks = scan();
    checks.alerts(
        &football,
        &stream,
        &Sources {
            twitch: false,
            ..Default::default()
        },
    );
    let mut doc = Project::default();
    doc.insert_scene(scene(vec![]));
    let issues = checks.run(&doc);
    assert_eq!(count(&issues, "preflight-shadow"), 1);
    assert!(issues.iter().any(|i| i.place.detail == "#2 → #3"));
    for reason in [
        "preflight-target",
        "stream-invalid",
        "preflight-file",
        "history-filtered",
    ] {
        assert_eq!(count(&issues, reason), 1, "{issues:?}");
    }
    Ok(())
}

#[test]
fn match_plan_checks_its_own_copies_and_respects_visual_overrides() -> anyhow::Result<()> {
    let copy = scene(vec![Layer::new("media", json!({"path":""}))]);
    let playlist = json!({"Playlist":{"name":"Saved","clips":[[copy, 1000]]}});
    let football = serde_json::from_value(json!({
        "plan":{"goal":playlist,"half":"Board"},
        "visuals":{"intro":{"Image":""},"half":{"Image":""}},
        "commentary":{"plans":{"red":playlist}}
    }))?;
    let stream = crate::stream::Alerts::new(Default::default());
    let mut checks = scan();
    checks.alerts(&football, &stream, &Default::default());
    let mut doc = Project::default();
    doc.insert_scene(scene(vec![]));
    let issues = checks.run(&doc);
    assert_eq!(count(&issues, "preflight-file"), 2);
    assert_eq!(issues[0].place.topic, "live-goals");
    assert_eq!(issues[1].place.topic, "live-play-red");
    Ok(())
}

#[test]
fn detached_alert_checks_follow_the_copy_after_its_project_source_is_deleted() -> anyhow::Result<()>
{
    let mut doc = Project::default();
    let child = doc.insert_scene(scene(vec![Layer::new("media", json!({"path":""}))]));
    let parent = doc.insert_scene(scene(vec![]));
    doc.add_component(&parent, &child)?;
    let mut checks = scan();
    checks.copies.push((
        Place::new(Tab::Stream, "stream-chat", "Twitch"),
        doc.resolved_scene(&parent)?.into_owned(),
    ));
    doc.scenes.remove(&child);
    doc.scenes.get_mut(&parent).unwrap().layers.clear();
    let issues = checks.run(&doc);
    assert_eq!(issues.len(), 1);
    assert_eq!(
        (issues[0].place.tab, issues[0].reason),
        (Tab::Stream, "preflight-file")
    );
    Ok(())
}

#[test]
fn display_readiness_distinguishes_virtual_offline_busy_failed_and_recovered() {
    let mut doc = Project::default();
    let mut status = Snapshot::default();
    assert_eq!(
        display_checks(&doc, &status, |_| None, false)[0].reason,
        "preview-note"
    );
    doc.panels[0].address = "private address".into();
    assert_eq!(
        display_checks(&doc, &status, |_| None, false)[0].reason,
        "stream-offline"
    );
    assert_eq!(
        display_checks(&doc, &status, |_| None, true)[0].reason,
        "connecting"
    );
    status.playing = true;
    status.routes.push(pixel_outputs::Status {
        consecutive_failures: 1,
        last_error: Some("private error".into()),
        ..Default::default()
    });
    let opened = doc.panels.clone();
    let issues = display_checks(&doc, &status, |i| opened.get(i), false);
    assert_eq!(issues[0].reason, "error");
    assert!(!format!("{issues:?}").contains("private"));
    status.routes[0].consecutive_failures = 0;
    assert!(display_checks(&doc, &status, |i| opened.get(i), false).is_empty());
    let mut other = opened.clone();
    other[0].address = "another display".into();
    assert_eq!(
        display_checks(&doc, &status, |i| other.get(i), false)[0].reason,
        "stream-offline"
    );
    assert_eq!(
        display_checks(&doc, &status, |_| None, false)[0].reason,
        "stream-offline"
    );
    doc.panels[0].brightness = 0;
    assert_eq!(
        display_checks(&doc, &status, |i| opened.get(i), false)[0].reason,
        "brightness"
    );
    doc.panels[0].brightness = 75;
    doc.panels[0].width = 13;
    assert_eq!(
        display_checks(&doc, &status, |i| opened.get(i), false)[0].reason,
        "wall-unsupported"
    );
}

#[test]
fn narrow_results_expand_in_place_and_link_to_the_affected_panel() {
    let ctx = egui::Context::default();
    let lang = I18n::new(Language::English);
    let mut extra = 0;
    let issues: Vec<_> = (0..21)
        .map(|i| {
            Place::new(Tab::Schedule, "schedule-times", format!("#{i}")).issue("preflight-overlap")
        })
        .collect();
    let mut tab = None;
    let mut draw = |events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(210., 5000.),
                )),
                ..Default::default()
            },
            |ui| {
                ui.set_width(192.);
                tab = results(ui, &lang, &[], &issues, &mut extra).0;
            },
        )
    };
    let first = draw(vec![]);
    assert!(test_ui::visible(&first, "#20").is_none());
    let next = test_ui::visible(&first, &lang.t("preflight-more")).unwrap();
    for events in test_ui::primary_click(next) {
        draw(events);
    }
    let second = draw(vec![]);
    assert!(test_ui::visible(&second, "#0").is_some());
    assert!(test_ui::visible(&second, "#20").is_some());
    let link = test_ui::visible(&second, &lang.t("schedule")).unwrap();
    for events in test_ui::primary_click(link) {
        draw(events);
    }
    assert_eq!(tab, Some(Tab::Schedule));
}
