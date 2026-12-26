use super::{AlertPolicy, Alerts, Editor, Event, Instant, Interrupt, allowed, route};
use pixel_show::playback::{IdleAlert, Playback};

pub(crate) struct IdleRequest {
    pub batch: IdleAlert,
    event: Event,
}

impl Alerts {
    #[cfg(test)]
    fn idle_request(
        &mut self,
        event: Event,
        alert: Interrupt,
        player: &Playback,
        id: u64,
    ) -> Option<IdleRequest> {
        let ticket = player
            .history()
            .track(super::provider(event.provider), super::key(event.kind));
        self.tracked_request(event, alert, player, id, ticket)
    }
    fn tracked_request(
        &mut self,
        event: Event,
        alert: Interrupt,
        player: &Playback,
        id: u64,
        ticket: super::Ticket,
    ) -> Option<IdleRequest> {
        let rule = &self.rules[&route(event.provider, event.kind)];
        let sender = self
            .senders
            .entry((event.provider, Some(event.kind)))
            .or_insert_with(|| player.interrupts());
        let batch =
            sender
                .tracked(ticket)
                .idle_alert(id, rule.sequence(alert), rule.remaining(&event))?;
        Some(IdleRequest { batch, event })
    }
}

impl Editor {
    fn idle_display(&self) -> bool {
        self.has_display() && self.profiles.managed && self.profiles.owns_lock()
    }

    pub(crate) fn idle_allowed(&self, request: &IdleRequest) -> bool {
        let e = &request.event;
        !self.closing
            && self.stream.armed
            && request.batch.valid()
            && self.idle_display()
            && allowed(&self.alert_sources(), e.provider)
            && self
                .stream
                .rules
                .get(&route(e.provider, e.kind))
                .is_some_and(|rule| {
                    rule.policy == AlertPolicy::IgnoreDuringPlayback
                        && rule.applies(e)
                        && !(rule.hold_during_match && self.live_match.match_active())
                })
    }

    pub(super) fn idle_stream(&mut self, event: Event, alert: Interrupt, ticket: super::Ticket) {
        self.stream.pending.clear();
        let Some(request) = self.stream.tracked_request(
            event,
            alert,
            &self.player,
            self.snapshot.playback_id,
            ticket,
        ) else {
            return;
        };
        if self.idle_display() {
            self.connect_idle_alert(request);
        } else if let Err(error) =
            self.player
                .play_idle_alert(self.doc.clone(), request.batch, vec![], None)
        {
            self.message = error.to_string();
            return;
        } else {
            self.output = true;
        }
        self.stream.last_dispatch = Some(Instant::now());
        self.stream.notice = "stream-queued";
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::{Rule, intro::Intro};
    use pixel_core::{Layer, Registry, Scene};
    use pixel_show::{
        Project,
        playback::{InterruptSender, Snapshot},
    };
    use pixel_stream::{Kind, Provider, sample};
    use serde_json::json;
    use std::{sync::Arc, thread, time::Duration};

    fn setup() -> (Playback, Alerts) {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        let mut state = Alerts::new(Default::default());
        state.set_armed(true);
        state.rules.insert(
            route(Provider::Twitch, Kind::Bits),
            Rule {
                enabled: true,
                policy: AlertPolicy::IgnoreDuringPlayback,
                ..Default::default()
            },
        );
        (Playback::new(Arc::new(registry)), state)
    }

    fn event() -> Event {
        sample(Provider::Twitch, Kind::Bits)
    }

    fn clip(name: &str, ms: u64) -> Interrupt {
        Interrupt {
            scene: Scene {
                name: name.into(),
                layers: vec![Layer::new("solid", json!({"color": [60, 10, 20]}))],
            },
            duration_ms: ms,
            slot: None,
        }
    }

    fn wait(player: &Playback, ready: impl Fn(&Snapshot) -> bool) -> Snapshot {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let s = player.status();
            if ready(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "Alert timeout: {s:?}");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn fill_queue(player: &Playback, active: &Snapshot) -> InterruptSender {
        let blocker = player.interrupts();
        assert!(blocker.enqueue(
            active.playback_id,
            vec![clip("busy", 5000)],
            10,
            Duration::MAX
        ));
        wait(player, |s| s.event.as_deref() == Some("busy"));
        assert!(blocker.enqueue(
            active.playback_id,
            vec![clip("waiting", 5000); 8],
            10,
            Duration::MAX
        ));
        blocker
    }

    #[test]
    fn history_follows_an_alert_from_policy_through_its_first_frame() {
        use pixel_show::playback::history::Decision;
        let (player, mut state) = setup();
        state.history = player.history();
        let decision = || player.history().entries()[0].decision;
        let mut s = player.status();
        s.playing = true;
        state.receive(event(), &s);
        assert_eq!(decision(), Decision::Skipped("history-policy"));
        s.playing = false;
        state.receive(event(), &s);
        let q = state.pending.pop_front().unwrap();
        let request = state
            .tracked_request(q.event, clip("test", 1000), &player, 0, q.ticket)
            .unwrap();
        assert_eq!(decision(), Decision::Queued);
        player
            .play_idle_alert(Project::default(), request.batch, vec![], None)
            .unwrap();
        wait(&player, |s| s.event.is_some());
        assert_eq!(decision(), Decision::Started);
    }

    #[test]
    fn full_player_retries_in_place_with_priority_and_atomic_intros() -> anyhow::Result<()> {
        let (player, mut state) = setup();
        let _scene = player.play_scene(Project::default(), clip("base", 0).scene, vec![])?;
        let active = wait(&player, |s| s.live_scene);
        let blocker = fill_queue(&player, &active);
        for (kind, priority) in [(Kind::Donation, 5), (Kind::Sub, 8)] {
            state.rules.insert(
                route(Provider::Tipeee, kind),
                Rule {
                    enabled: true,
                    hold_during_match: true,
                    priority,
                    expiry: 0,
                    ..Default::default()
                },
            );
        }
        for name in ["first", "second"] {
            let mut donation = sample(Provider::Tipeee, Kind::Donation);
            donation.name = name.into();
            state.receive_live(donation, &active, true);
        }
        assert!(state.next_index(&active, true).is_none());
        let index = state.next_index(&active, false).unwrap();
        let timestamp = state.pending[index].event.received_at;
        state.enqueue_live(index, clip("first", 200), &player);
        assert_eq!(state.pending.len(), 2);
        assert_eq!(state.pending[index].event.received_at, timestamp);
        assert!(state.next_index(&active, false).is_none());
        let history = state.history.entries();
        assert_eq!(
            history[1].decision,
            pixel_show::playback::history::Decision::Waiting("history-retry")
        );
        assert_eq!(
            history[0].decision,
            pixel_show::playback::history::Decision::Queued
        );
        state.receive(sample(Provider::Tipeee, Kind::Sub), &active);
        state
            .rules
            .get_mut(&route(Provider::Tipeee, Kind::Sub))
            .unwrap()
            .opening = Intro::Playlist {
            name: "full".into(),
            clips: vec![(clip("intro", 0).scene, 100); 7],
        };
        state.last_dispatch = None;
        let index = state.next_index(&active, false).unwrap();
        assert_eq!(state.pending[index].event.kind, Kind::Sub);
        state.enqueue_live(index, clip("subscriber", 200), &player);
        assert_eq!(state.pending.len(), 3);
        blocker.cancel_own();
        wait(&player, |s| {
            s.live_scene && s.event.as_deref() == Some("base")
        });
        state.last_dispatch = None;
        let index = state.next_index(&active, false).unwrap();
        state.enqueue_live(index, clip("subscriber", 200), &player);
        wait(&player, |s| s.event.as_deref() == Some("intro"));
        for name in ["first", "second"] {
            state.last_dispatch = None;
            let index = state.next_index(&active, false).unwrap();
            assert_eq!(state.pending[index].event.name, name);
            state.enqueue_live(index, clip(name, 200), &player);
            if name == "first" {
                wait(&player, |s| s.event.as_deref() == Some("subscriber"));
            }
            wait(&player, |s| s.event.as_deref() == Some(name));
        }
        assert!(state.pending.is_empty());
        Ok(())
    }

    #[test]
    fn retry_cannot_revive_expired_cancelled_or_invalid_batches() -> anyhow::Result<()> {
        let (player, mut state) = setup();
        let _scene = player.play_scene(Project::default(), clip("base", 0).scene, vec![])?;
        let active = wait(&player, |s| s.live_scene);
        let _blocker = fill_queue(&player, &active);
        let rule = state.rules.get_mut("Twitch.bits").unwrap();
        rule.policy = AlertPolicy::Interrupt;
        rule.expiry = 1;
        state.receive(event(), &active);
        state.enqueue_live(0, clip("invalid", 0), &player);
        assert!(state.pending.is_empty());
        state.receive(event(), &active);
        state.enqueue_live(0, clip("finite", 200), &player);
        state.pending[0].event.received_at -= Duration::from_secs(1);
        assert!(state.next_index(&active, false).is_none());
        assert!(state.pending.is_empty());
        state.receive(event(), &active);
        state.enqueue_live(0, clip("cancelled", 200), &player);
        assert_eq!(state.pending.len(), 1);
        state.set_armed(false);
        assert!(state.pending.is_empty());
        Ok(())
    }

    #[test]
    fn idle_only_skips_busy_playback_and_does_not_cross_a_policy_or_show_change() {
        let (player, mut state) = setup();
        let idle = player.status();
        let active = Snapshot {
            playing: true,
            ..Default::default()
        };
        state.receive(event(), &active);
        assert_eq!(state.recent.len(), 1);
        assert!(state.pending.is_empty());
        state.receive(event(), &idle);
        assert!(state.next(&idle, false).is_some());
        state.receive(event(), &idle);
        assert!(state.next(&active, false).is_none());
        assert!(state.pending.is_empty());
        state.receive(event(), &idle);
        state.rules.get_mut("Twitch.bits").unwrap().policy = AlertPolicy::Interrupt;
        assert!(state.next(&idle, false).is_none());
        state.receive(event(), &idle);
        assert!(state.pending.is_empty());
        state.receive(event(), &active);
        assert!(state.next(&active, false).is_some());
    }

    #[test]
    fn live_goal_bypasses_held_chat_and_expired_chat_never_resumes() -> anyhow::Result<()> {
        let (player, mut state) = setup();
        let _base = player.play_scene(Project::default(), clip("base", 0).scene, vec![])?;
        let active = wait(&player, |s| s.live_scene);
        for (provider, priority, hold) in [(Provider::Chat, 3, false), (Provider::Twitch, 4, true)]
        {
            let rule = Rule {
                enabled: true,
                twitch_emotes: false,
                third_party: false,
                hold_during_match: hold,
                priority,
                expiry: 5,
                ..Default::default()
            };
            state.rules.insert(route(provider, Kind::Chat), rule);
            let mut chat = sample(provider, Kind::Chat);
            chat.message = format!("chat {priority}");
            state.receive(chat, &active);
        }
        assert_eq!(state.pending.len(), 2);
        assert_eq!(state.pending[0].event.provider, Provider::Twitch);
        state.pending[1].event.received_at -= Duration::from_secs(5);
        let football = player.interrupts();
        let goal = crate::football::feed::intro(None);
        assert!(football.enqueue(active.playback_id, vec![goal], 9, Duration::from_secs(5)));
        assert!(state.next(&active, true).is_none());
        assert_eq!(state.pending.len(), 1);
        let scoring = wait(&player, |s| s.event.as_deref() == Some("GOAL!"));
        assert!(state.next(&scoring, true).is_none());
        let resumed = wait(&player, |s| {
            s.live_scene && s.event.as_deref() != Some("GOAL!")
        });
        assert_eq!(state.next(&resumed, false).unwrap().message, "chat 4");
        assert!(state.next(&resumed, false).is_none());
        Ok(())
    }

    #[test]
    fn operator_stop_discards_held_and_in_flight_events_without_disarming() {
        let (player, mut state) = setup();
        let idle = player.status();
        state
            .rules
            .get_mut("Twitch.bits")
            .unwrap()
            .hold_during_match = true;
        state.receive(event(), &idle);
        assert!(state.next(&idle, true).is_none());
        assert_eq!(state.pending.len(), 1);
        let mut before = event();
        before.received_at -= Duration::from_millis(1);
        state.cancel_pending_output();
        state.receive(before, &idle);
        assert!(state.armed && state.pending.is_empty());
        state.receive(event(), &idle);
        assert!(state.next(&idle, false).is_some());
    }

    #[test]
    fn delayed_idle_alerts_use_the_remaining_rule_lifetime() {
        let (player, mut state) = setup();
        for (expiry, age, valid) in [(3600, 3000, true), (3600, 3601, false), (0, 7200, true)] {
            state.rules.get_mut("Twitch.bits").unwrap().expiry = expiry;
            let mut e = event();
            e.received_at -= Duration::from_secs(age);
            let request = state.idle_request(e, clip("message", 100), &player, 0);
            assert_eq!(request.is_some_and(|r| r.batch.valid()), valid);
        }
    }

    #[test]
    fn delayed_connections_cannot_restart_a_cancelled_or_expired_alert() {
        let (player, mut state) = setup();
        for action in 0..5 {
            state.set_armed(true);
            let request = state
                .idle_request(event(), clip("message", 100), &player, 0)
                .unwrap();
            assert!(request.batch.valid());
            match action {
                0 => state.stop_stream_alerts(),
                1 => state.reset_output(),
                2 => state.stop_provider(Provider::Twitch),
                3 => state.set_armed(false),
                _ => player.stop(),
            }
            assert!(!request.batch.valid());
            assert!(
                player
                    .play_idle_alert(Project::default(), request.batch, vec![], None)
                    .is_err()
            );
            assert!(!player.status().playing);
        }
        let sender = player.interrupts();
        let expired = sender
            .idle_alert(0, vec![clip("message", 100)], Duration::from_millis(2))
            .unwrap();
        thread::sleep(Duration::from_millis(10));
        assert!(!expired.valid());
        assert!(
            player
                .play_idle_alert(Project::default(), expired, vec![], None)
                .is_err()
        );
    }

    #[test]
    fn a_new_show_invalidates_an_idle_connection_even_after_it_finishes() -> anyhow::Result<()> {
        let (player, mut state) = setup();
        let request = state
            .idle_request(event(), clip("message", 100), &player, 0)
            .unwrap();
        let (other, _) = setup();
        assert!(request.batch.valid());
        let foreign = state
            .idle_request(event(), clip("other", 100), &player, 0)
            .unwrap();
        assert!(
            other
                .play_idle_alert(Project::default(), foreign.batch, vec![], None)
                .is_err()
        );
        player.play_schedule(Project::default(), vec![clip("owed", 100)], vec![], None)?;
        assert!(!request.batch.valid());
        wait(&player, |s| !s.playing);
        assert!(
            player
                .play_idle_alert(Project::default(), request.batch, vec![], None)
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn idle_alert_renders_intro_then_message_and_stops_without_a_schedule_or_playlist()
    -> anyhow::Result<()> {
        let (player, mut state) = setup();
        state.rules.get_mut("Twitch.bits").unwrap().opening = Intro::Playlist {
            name: "copied".into(),
            clips: vec![(clip("one", 0).scene, 150), (clip("two", 0).scene, 150)],
        };
        let request = state
            .idle_request(event(), clip("message", 150), &player, 0)
            .unwrap();
        player.play_idle_alert(Project::default(), request.batch, vec![], None)?;
        for name in ["one", "two", "message"] {
            let s = wait(&player, |s| s.event.as_deref() == Some(name));
            assert_eq!(s.frame[0], [60, 10, 20]);
            assert!(!s.live_scene && !s.scheduled && s.event_slots.is_empty());
            assert!(
                state
                    .idle_request(event(), clip("other", 100), &player, s.playback_id)
                    .is_none()
            );
        }
        let done = wait(&player, |s| !s.playing);
        assert!(done.error.is_none());
        assert_eq!(done.frame[0], [0; 3]);
        Ok(())
    }

    #[test]
    fn missing_intro_media_keeps_the_message_and_disarming_cancels_active_output()
    -> anyhow::Result<()> {
        let (player, mut state) = setup();
        state.rules.get_mut("Twitch.bits").unwrap().opening = Intro::Image {
            path: "".into(),
            fit: "fit".into(),
            repeat: false,
        };
        let request = state
            .idle_request(event(), clip("message", 10_000), &player, 0)
            .unwrap();
        player.play_idle_alert(Project::default(), request.batch, vec![], None)?;
        let active = wait(&player, |s| s.event.as_deref() == Some("message"));
        assert!(active.error.is_some());
        state.set_armed(false);
        wait(&player, |s| !s.playing);
        Ok(())
    }
}
