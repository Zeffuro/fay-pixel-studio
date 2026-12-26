use pixel_timeline::{
    AlertPolicy, CompileError, Cue, Days, LocalMinute, PlaybackKind, Playlist, ScheduleRow,
    Scheduler, Sequence, Target, Transport, Weekday, compile, compile_once, compile_program,
};
use std::collections::BTreeMap;

fn scene(id: &str, duration_ms: u64) -> Cue {
    Cue {
        target: Target::Scene(id.into()),
        duration_ms,
    }
}

fn nested(id: &str, duration_ms: u64) -> Cue {
    Cue {
        target: Target::Playlist(id.into()),
        duration_ms,
    }
}

fn playlist(items: Vec<Cue>, looped: bool, limit_ms: u64) -> Playlist {
    Playlist {
        items,
        looped,
        limit_ms,
        ..Default::default()
    }
}

fn sequence(items: Vec<Cue>, looped: bool) -> Sequence {
    compile(
        &BTreeMap::from([("root".into(), playlist(items, looped, 0))]),
        "root",
    )
    .unwrap()
}

fn position(transport: &Transport) -> (&str, u64, PlaybackKind) {
    let current = transport.current().unwrap();
    (current.scene_id, current.elapsed_ms, current.kind)
}

#[test]
fn extending_a_live_cue_survives_interruptions_and_expires_at_its_boundary() {
    let mut t = Transport::default();
    t.play(sequence(
        vec![scene("fixture", 500), scene("other", 300)],
        true,
    ));
    t.extend_current(3600);
    t.advance(2010);
    assert_eq!(position(&t), ("fixture", 2010, PlaybackKind::Base));
    assert!(t.alert(
        sequence(vec![scene("goal", 250)], false),
        AlertPolicy::Interrupt
    ));
    t.advance(250);
    assert_eq!(t.current().unwrap().duration_ms, 3600);
    t.advance(1590);
    assert_eq!(position(&t), ("other", 0, PlaybackKind::Base));
    t.advance(300 + 800 * 4);
    assert_eq!(t.current().unwrap().duration_ms, 500);
    t.extend_current(900);
    assert!(t.seek(1, 0));
    assert_eq!(t.current().unwrap().duration_ms, 300);
}

#[test]
fn live_minimum_respects_capped_playlists_and_preserves_a_seek_into_the_extended_part() {
    let mut t = Transport::default();
    let lists = BTreeMap::from([
        (
            "root".into(),
            playlist(vec![nested("short", 750), scene("next", 500)], false, 0),
        ),
        (
            "short".into(),
            playlist(vec![scene("fixture", 1000)], false, 1000),
        ),
    ]);
    for (name, limit) in [("root", 750), ("short", 1000)] {
        t.play(compile(&lists, name).unwrap());
        t.extend_current(8200);
        assert_eq!(t.current().unwrap().duration_ms, limit);
    }
    t.play(sequence(
        vec![scene("base", 700), scene("fixture", 1000)],
        true,
    ));
    assert!(t.seek(1, 4500));
    t.extend_current(8200);
    assert_eq!(position(&t), ("fixture", 4500, PlaybackKind::Base));
    t.advance(3700);
    assert_eq!(position(&t), ("base", 0, PlaybackKind::Base));
}

#[test]
fn nested_caps_replace_child_limits_and_root_controls_all_repeats() {
    let mut lists = BTreeMap::from([
        (
            "A".into(),
            playlist(vec![nested("B", 5000), scene("end", 2000)], true, 12000),
        ),
        (
            "B".into(),
            playlist(vec![scene("heart", 3000)], false, 1500),
        ),
    ]);
    let data = serde_json::to_string(&lists).unwrap();
    assert_eq!(lists, serde_json::from_str(&data).unwrap());
    let scheduled = compile(&lists, "A").unwrap();
    let clips: Vec<_> = scheduled
        .items()
        .iter()
        .map(|c| (c.scene_id.as_str(), c.duration_ms))
        .collect();
    assert_eq!(
        clips,
        [
            ("heart", 3000),
            ("heart", 2000),
            ("end", 2000),
            ("heart", 3000),
            ("heart", 2000)
        ]
    );
    assert_eq!(scheduled.duration_ms(), 12000);
    assert!(scheduled.looped());
    let intro = compile_once(&lists, "A").unwrap();
    assert_eq!(intro.duration_ms(), 5000);
    assert!(!intro.looped());
    lists.get_mut("A").unwrap().looped = false;
    lists.get_mut("B").unwrap().looped = true;
    assert_eq!(compile(&lists, "A").unwrap(), intro);
    assert_eq!(compile(&lists, "B").unwrap().duration_ms(), 1500);
}

#[test]
fn clamp_source_durations_and_preserve_a_one_millisecond_tail() {
    let clips = sequence(vec![scene("zero", 0), scene("large", u64::MAX)], false);
    assert_eq!(clips.items()[0].duration_ms, 100);
    assert_eq!(clips.items()[1].duration_ms, 3_600_000);
    let lists = BTreeMap::from([("a".into(), playlist(vec![scene("tiny", 100)], true, 101))]);
    let clipped = compile(&lists, "a").unwrap();
    assert_eq!(clipped.items()[1].duration_ms, 1);
}

#[test]
fn invalid_paths_fail_even_after_a_fully_consumed_cap() {
    let mut lists = BTreeMap::from([
        (
            "a".into(),
            playlist(vec![scene("valid", 500), nested("b", 100)], false, 100),
        ),
        ("b".into(), playlist(vec![nested("a", 100)], false, 0)),
    ]);
    assert_eq!(
        compile(&lists, "a"),
        Err(CompileError::Cycle(vec![
            "a".into(),
            "b".into(),
            "a".into()
        ]))
    );
    lists.remove("b");
    assert_eq!(
        compile(&lists, "a"),
        Err(CompileError::MissingPlaylist("b".into()))
    );
}

#[test]
fn limits_cover_deep_empty_paths_and_fanout_without_output() {
    let mut lists = BTreeMap::from([("12".into(), Playlist::default())]);
    for level in 0..12 {
        lists.insert(
            level.to_string(),
            playlist(vec![nested(&(level + 1).to_string(), 100)], true, 0),
        );
    }
    assert_eq!(compile(&lists, "0"), Err(CompileError::TooDeep));
    assert!(compile(&lists, "1").unwrap().items().is_empty());
    for list in lists.values_mut() {
        if let Some(cue) = list.items.first() {
            list.items = vec![cue.clone(); 8];
        }
    }
    assert_eq!(compile(&lists, "1"), Err(CompileError::ExpansionLimit));
}

#[test]
fn expansion_and_program_enforce_the_cue_budget() {
    let lists = BTreeMap::from([
        (
            "full".into(),
            playlist(vec![scene("A", 100)], true, 500_000),
        ),
        (
            "overflow".into(),
            playlist(vec![scene("B", 100)], true, 500_001),
        ),
        ("empty".into(), Playlist::default()),
        ("one".into(), playlist(vec![scene("C", 100)], false, 0)),
    ]);
    assert_eq!(compile(&lists, "overflow"), Err(CompileError::TooManyCues));
    let program = compile_program(&lists, ["missing", "full", "empty", "one"], false);
    assert_eq!(program.sequence.items().len(), 5000);
    assert!(!program.sequence.looped());
    assert_eq!(
        program.failures,
        [
            (
                "missing".into(),
                CompileError::MissingPlaylist("missing".into())
            ),
            ("empty".into(), CompileError::EmptyPlaylist),
            ("one".into(), CompileError::TooManyCues)
        ]
    );
}

#[test]
fn pause_next_resume_loop_and_large_delta_obey_exact_boundaries() {
    let mut transport = Transport::default();
    transport.play(sequence(vec![scene("a", 300), scene("b", 200)], true));
    transport.advance(300);
    assert_eq!(position(&transport), ("b", 0, PlaybackKind::Base));
    transport.pause();
    transport.advance(u64::MAX);
    assert_eq!(position(&transport), ("b", 0, PlaybackKind::Base));
    transport.next_cue();
    assert!(transport.is_paused());
    assert_eq!(position(&transport), ("a", 0, PlaybackKind::Base));
    transport.resume();
    transport.advance(u64::MAX);
    assert_eq!(position(&transport), ("a", 115, PlaybackKind::Base));
    transport.set_looped(false);
    transport.advance(385);
    assert_eq!(transport.current(), None);
    assert!(!transport.is_playing() && !transport.is_paused());
}

#[test]
fn local_minutes_keep_row_order_and_survive_a_clock_rollback_and_restart() {
    let rows = [
        ScheduleRow::new("base", "", Days::EveryDay).unwrap(),
        ScheduleRow::new("news", "20:00", Days::Weekend).unwrap(),
        ScheduleRow::new("music", "20:00", Days::EveryDay).unwrap(),
        ScheduleRow::new("work", "20:00", Days::Weekdays).unwrap(),
        ScheduleRow::new("special", "20:00", Days::On(Weekday::Sunday)).unwrap(),
    ];
    assert!(rows[0].is_base());
    let rows_json = serde_json::to_string(&rows).unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<ScheduleRow>>(&rows_json).unwrap(),
        rows
    );
    assert!(
        serde_json::from_str::<Vec<ScheduleRow>>(&rows_json.replace("20:00", "24:00")).is_err()
    );
    for time in ["24:00", "1:23", "10:60", "01:1", "-0:00", "12:00:00"] {
        assert!(ScheduleRow::new("bad", time, Days::EveryDay).is_err());
    }
    assert!(LocalMinute::new(0, 24, 0).is_none());
    let mut scheduler = Scheduler::default();
    let sunday = LocalMinute::new(3, 20, 0).unwrap();
    assert_eq!(scheduler.due(&rows, sunday), ["news", "music", "special"]);
    assert!(
        scheduler
            .due(&rows, LocalMinute::new(3, 20, 1).unwrap())
            .is_empty()
    );
    let data = serde_json::to_string(&scheduler).unwrap();
    let mut restored: Scheduler = serde_json::from_str(&data).unwrap();
    assert!(restored.due(&rows, sunday).is_empty());
    assert_eq!(
        restored.due(&rows, LocalMinute::new(4, 20, 0).unwrap()),
        ["music", "work"]
    );
}

#[test]
fn scheduled_program_plays_nested_rows_once_and_returns_to_idle() {
    let lists = BTreeMap::from([
        ("main".into(), playlist(vec![nested("intro", 250)], true, 0)),
        (
            "intro".into(),
            playlist(vec![scene("heart", 200)], false, 0),
        ),
        (
            "credits".into(),
            playlist(vec![scene("end", 500)], false, 0),
        ),
    ]);
    let rows = [
        ScheduleRow::new("main", "23:59", Days::EveryDay).unwrap(),
        ScheduleRow::new("credits", "23:59", Days::EveryDay).unwrap(),
    ];
    let due = Scheduler::default().due(&rows, LocalMinute::new(0, 23, 59).unwrap());
    let program = compile_program(&lists, due, false);
    assert!(program.failures.is_empty());
    let mut transport = Transport::default();
    assert!(transport.schedule(program.sequence));
    transport.advance(200);
    assert_eq!(position(&transport), ("heart", 0, PlaybackKind::Scheduled));
    assert_eq!(transport.current().unwrap().duration_ms, 50);
    transport.advance(125);
    assert_eq!(position(&transport), ("end", 75, PlaybackKind::Scheduled));
    transport.advance(425);
    assert!(transport.current().is_none());
}

#[test]
fn queue_overflow_has_no_side_effect_and_capacity_is_returned_after_dispatch() {
    let mut transport = Transport::default();
    let alert = sequence(vec![scene("alert", 100)], false);
    assert!(transport.alert(alert.clone(), AlertPolicy::Interrupt));
    assert!(transport.schedule(sequence(vec![scene("full", 100); 5000], false)));
    assert!(!transport.alert(alert.clone(), AlertPolicy::Interrupt));
    transport.advance(100);
    assert_eq!(position(&transport), ("full", 0, PlaybackKind::Scheduled));
    assert!(transport.alert(alert, AlertPolicy::Interrupt));
    transport.advance(500_100);
    assert!(transport.current().is_none());
}

#[test]
fn scheduled_rows_queue_during_alert_and_restore_exact_paused_base() {
    let mut transport = Transport::default();
    transport.play(sequence(vec![scene("base", 5000)], true));
    transport.advance(3500);
    transport.pause();
    assert!(transport.alert(
        sequence(vec![scene("intro", 200)], false),
        AlertPolicy::Interrupt
    ));
    assert!(transport.schedule(sequence(vec![scene("news", 400)], true)));
    assert!(transport.schedule(sequence(vec![scene("sports", 500)], false)));
    assert_eq!(position(&transport), ("intro", 0, PlaybackKind::Alert));
    transport.advance(325);
    assert_eq!(position(&transport), ("news", 125, PlaybackKind::Scheduled));
    assert!(transport.alert(
        sequence(vec![scene("goal", 300)], true),
        AlertPolicy::Interrupt
    ));
    transport.advance(300);
    assert_eq!(position(&transport), ("news", 125, PlaybackKind::Scheduled));
    transport.advance(350);
    assert_eq!(
        position(&transport),
        ("sports", 75, PlaybackKind::Scheduled)
    );
    transport.advance(1000);
    assert!(transport.is_paused());
    assert_eq!(position(&transport), ("base", 3500, PlaybackKind::Base));
    transport.resume();
    transport.advance(1500);
    assert_eq!(position(&transport), ("base", 0, PlaybackKind::Base));
}

#[test]
fn urgent_alert_bypasses_waiting_alert_and_waiter_resumes_the_following_cue() {
    let mut transport = Transport::default();
    transport.play(sequence(vec![scene("A", 1000), scene("B", 2000)], true));
    transport.advance(650);
    let notice = sequence(vec![scene("waiter", 150)], false);
    assert!(!transport.alert(notice.clone(), AlertPolicy::IgnoreDuringPlayback));
    assert!(transport.alert(notice, AlertPolicy::WaitForCue));
    assert!(transport.alert(
        sequence(vec![scene("urgent", 200)], false),
        AlertPolicy::Interrupt
    ));
    assert_eq!(position(&transport), ("urgent", 0, PlaybackKind::Alert));
    transport.advance(200);
    assert_eq!(position(&transport), ("A", 650, PlaybackKind::Base));
    transport.advance(350);
    assert_eq!(position(&transport), ("waiter", 0, PlaybackKind::Alert));
    transport.advance(160);
    assert_eq!(position(&transport), ("B", 10, PlaybackKind::Base));
}

#[test]
fn start_during_alert_defers_and_stop_clears_all_pending_work() {
    let mut transport = Transport::default();
    let alert = sequence(vec![scene("alert", 300)], false);
    let base = sequence(vec![scene("base", 500)], true);
    assert!(transport.alert(alert.clone(), AlertPolicy::IgnoreDuringPlayback));
    transport.play(base.clone());
    assert_eq!(position(&transport), ("alert", 0, PlaybackKind::Alert));
    transport.skip_alert();
    assert_eq!(position(&transport), ("base", 0, PlaybackKind::Base));
    assert!(transport.alert(alert.clone(), AlertPolicy::Interrupt));
    assert!(transport.alert(alert, AlertPolicy::WaitForCue));
    assert!(transport.schedule(base.clone()));
    transport.stop();
    transport.play(base);
    transport.advance(510);
    assert_eq!(position(&transport), ("base", 10, PlaybackKind::Base));
}
