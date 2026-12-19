use super::*;
use pixel_stream::sample;

fn setup(expiry: u16) -> (Alerts, Snapshot) {
    let mut state = Alerts::new(Default::default());
    state.armed = true;
    state.accept_after -= Duration::from_secs(10_000);
    for kind in [Kind::Donation, Kind::Sub] {
        state.rules.insert(
            route(Provider::Tipeee, kind),
            Rule {
                enabled: true,
                expiry,
                hold_during_match: true,
                ..Default::default()
            },
        );
    }
    (
        state,
        Snapshot {
            playing: true,
            playback_id: 1,
            ..Default::default()
        },
    )
}

#[test]
fn match_hold_counts_toward_one_hour_unless_expiry_is_disabled() {
    for (expiry, age, live) in [
        (3600, 3300, true),
        (3600, 3600, false),
        (65535, 3601, false),
        (0, 7200, true),
    ] {
        let (mut state, s) = setup(expiry);
        for kind in [Kind::Donation, Kind::Sub] {
            let mut e = sample(Provider::Tipeee, kind);
            e.received_at -= Duration::from_secs(age);
            state.receive_live(e, &s, true);
        }
        assert!(state.next(&s, true).is_none());
        assert_eq!(state.pending.len(), if live { 2 } else { 0 });
        if live {
            for kind in [Kind::Donation, Kind::Sub] {
                let e = state.next(&s, false).unwrap();
                assert_eq!(e.kind, kind);
                let remaining = state.rules[&route(e.provider, e.kind)].remaining(&e);
                if expiry == 0 {
                    assert!(remaining > Duration::from_secs(3600));
                } else {
                    assert!((299..=300).contains(&remaining.as_secs()));
                }
            }
        }
    }
}

#[test]
fn full_held_queue_allows_ready_chat_and_keeps_oldest_equal_priority_donations() {
    let (mut state, s) = setup(0);
    for i in 0..20 {
        let mut e = sample(Provider::Tipeee, Kind::Donation);
        e.name = format!("Donor {i}");
        state.receive_live(e, &s, true);
    }
    assert_eq!(state.pending.len(), 16);
    state.rules.insert(
        route(Provider::Twitch, Kind::Chat),
        Rule {
            enabled: true,
            priority: 1,
            twitch_emotes: false,
            third_party: false,
            ..Default::default()
        },
    );
    state.receive_live(sample(Provider::Twitch, Kind::Chat), &s, true);
    state.receive_live(sample(Provider::Tipeee, Kind::Sub), &s, true);
    assert_eq!(state.pending.len(), 16);
    assert_eq!(state.next(&s, true).unwrap().kind, Kind::Chat);
    for i in 0..15 {
        assert_eq!(state.next(&s, false).unwrap().name, format!("Donor {i}"));
    }
    assert!(state.pending.is_empty());
}
