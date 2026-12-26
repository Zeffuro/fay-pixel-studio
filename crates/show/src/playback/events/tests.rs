use super::*;

fn queue() -> (Arc<Shared>, InterruptSender) {
    let shared = Arc::new(Shared::default());
    shared.state.lock().unwrap().snapshot.playing = true;
    let sender = InterruptSender::new(&shared);
    (shared, sender)
}

fn cue(name: &str, duration_ms: u64) -> Interrupt {
    Interrupt {
        scene: Scene {
            name: name.into(),
            layers: vec![],
        },
        duration_ms,
        slot: None,
    }
}

#[test]
fn match_burst_can_outlast_the_default_queue_window() {
    for (lifetime, remaining) in [
        (MAX_AGE, 0),
        (Duration::from_secs(60), 2),
        (Duration::MAX, 2),
    ] {
        let (shared, sender) = queue();
        for name in ["Free kick", "Delay", "Resume", "Home yellow", "Away yellow"] {
            assert!(sender.enqueue_with_report(0, vec![cue(name, 10_000)], 6, lifetime, vec![]));
        }
        let mut state = shared.state.lock().unwrap();
        for name in ["Free kick", "Delay", "Resume"] {
            assert_eq!(state.next_event().unwrap().event.scene.name, name);
            for event in &mut state.events {
                event.queued -= Duration::from_secs(10);
            }
            state.expire_events();
        }
        assert_eq!(state.events.len(), remaining);
        if remaining > 0 {
            for name in ["Home yellow", "Away yellow"] {
                assert_eq!(state.next_event().unwrap().event.scene.name, name);
            }
        }
    }
}

#[test]
fn match_holds_respect_finite_deadlines_and_cannot_evict_ready_alerts() {
    let (shared, held) = queue();
    let ready = InterruptSender::new(&shared);
    held.hold_pending(true);
    assert!(held.enqueue(0, vec![cue("hour", 100)], 9, Duration::from_secs(3600)));
    assert!(held.enqueue(0, vec![cue("held", 100); CAPACITY - 1], 9, Duration::MAX));
    {
        let mut state = shared.state.lock().unwrap();
        for event in &mut state.events {
            event.queued -= Duration::from_secs(3600);
        }
        state.expire_events();
        assert_eq!(state.events.len(), CAPACITY - 1);
        assert!(state.next_event().is_none());
    }
    assert!(ready.enqueue(0, vec![cue("ready", 100)], 1, MAX_AGE));
    assert!(!held.enqueue(0, vec![cue("later", 100)], 9, Duration::MAX));
    assert_eq!(
        shared
            .state
            .lock()
            .unwrap()
            .next_event()
            .unwrap()
            .event
            .scene
            .name,
        "ready"
    );
    held.hold_pending(false);
    let mut state = shared.state.lock().unwrap();
    for _ in 1..CAPACITY {
        assert_eq!(state.next_event().unwrap().event.scene.name, "held");
    }
    assert!(state.events.is_empty());
}

#[test]
fn rejected_reports_preserve_the_alert_and_respect_slot_and_duration_limits() {
    let (shared, sender) = queue();
    for report in [
        vec![cue("oversize", 10); MAX_REPORT_CARDS + 1],
        vec![cue("too long", 10_000); 31],
        vec![cue("invalid", u64::MAX)],
        vec![cue("invalid", 9)],
        vec![Interrupt {
            slot: Some(1),
            ..cue("slot", 500)
        }],
    ] {
        assert!(!sender.enqueue_with_report(0, vec![cue("FT", 4500)], 7, MAX_AGE, report));
        let mut state = shared.state.lock().unwrap();
        assert_eq!(state.next_event().unwrap().event.scene.name, "FT");
        assert!(state.events.is_empty());
    }
}

#[test]
fn full_queue_keeps_other_alerts_and_expires_a_delayed_report_between_cards() {
    let (shared, sender) = queue();
    assert!(sender.enqueue(0, vec![cue("other", 100); CAPACITY - 1], 6, MAX_AGE));
    let cards = vec![cue("card", 100); MAX_REPORT_CARDS];
    assert!(sender.enqueue_with_report(0, vec![cue("FT", 4500)], 7, MAX_AGE, cards));
    let mut state = shared.state.lock().unwrap();
    assert_eq!(state.next_event().unwrap().event.scene.name, "FT");
    state.release_report();
    assert_eq!(state.events.len(), CAPACITY);
    for _ in 1..CAPACITY {
        assert_eq!(state.next_event().unwrap().event.scene.name, "other");
    }
    assert_eq!(state.next_event().unwrap().event.scene.name, "card");
    state.release_report();
    state.events[0].queued -= MAX_AGE;
    state.expire_events();
    assert!(state.events.is_empty());
}

#[test]
fn replay_clear_does_not_consume_a_card_and_follows_only_the_last_one() {
    let (shared, sender) = queue();
    assert!(sender.enqueue_cards_with_end(0, vec![cue("XI", 100); CAPACITY], SequenceEnd::Black));
    assert!(sender.enqueue_with_report_end(
        0,
        vec![cue("FT", 4500)],
        7,
        MAX_AGE,
        vec![cue("report", 100); MAX_REPORT_CARDS],
        SequenceEnd::Black,
    ));
    let mut state = shared.state.lock().unwrap();
    let mut count = 0;
    let mut ends = Vec::new();
    while let Some(step) = state.next_event() {
        count += 1;
        if step.end == SequenceEnd::Black {
            ends.push(step.event.scene.name);
        }
        state.release_report();
    }
    assert_eq!(count, MAX_REPORT_CARDS + CAPACITY + 1);
    assert_eq!(ends, ["XI", "report"]);
}

#[test]
fn mute_discards_the_report_even_when_a_goal_has_reserved_its_final_score() {
    let (shared, sender) = queue();
    assert!(sender.enqueue_with_report_end(
        0,
        vec![cue("Goal", 1500), cue("FT", 4500)],
        7,
        MAX_AGE,
        vec![cue("card", 2400)],
        SequenceEnd::Black,
    ));
    assert_eq!(
        shared
            .state
            .lock()
            .unwrap()
            .next_event()
            .unwrap()
            .event
            .scene
            .name,
        "Goal"
    );
    sender.clear_pending();
    let mut state = shared.state.lock().unwrap();
    let final_score = state.next_event().unwrap();
    assert_eq!(final_score.event.scene.name, "FT");
    assert!(final_score.end == SequenceEnd::Direct);
    state.release_report();
    assert!(state.events.is_empty());
}

#[test]
fn history_distinguishes_expired_displaced_and_canceled_alerts() {
    let (shared, sender) = queue();
    let history = shared.history.clone();
    let send = |priority| {
        sender.tracked(history.track("example", "goal")).enqueue(
            0,
            vec![cue("goal", 100)],
            priority,
            MAX_AGE,
        )
    };
    assert!(send(2));
    {
        let mut state = shared.state.lock().unwrap();
        state.events[0].queued -= MAX_AGE;
        state.expire_events();
    }
    assert_eq!(history.entries()[0].decision, Decision::Expired);
    assert!(send(1));
    assert!(sender.enqueue(0, vec![cue("full", 100); CAPACITY], 2, MAX_AGE));
    assert_eq!(history.entries()[0].decision, Decision::Displaced);
    assert!(send(3));
    sender.cancel_own();
    assert_eq!(history.entries()[0].decision, Decision::Canceled);
}
