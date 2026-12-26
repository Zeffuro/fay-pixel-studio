use super::*;

impl Queued {
    fn current(&self, snapshot: &Snapshot, now: Instant) -> bool {
        if now.duration_since(self.event.received_at) >= self.lifetime {
            self.ticket.set(Decision::Expired);
        } else if self.playback != snapshot.playback_id {
            self.ticket.set(Decision::Skipped("history-previous"));
        } else {
            return true;
        }
        false
    }
}

impl Alerts {
    pub(crate) fn waiting_count(&self) -> usize {
        self.pending.len()
    }

    pub(super) fn receive_live(&mut self, e: Event, snapshot: &Snapshot, match_live: bool) {
        self.session.record(&e);
        if self.router.accept(&e) {
            self.recent.push_front(e.clone());
            self.recent.truncate(20);
        }
        let ticket = self.history.track(provider(e.provider), key(e.kind));
        let Some(rule) = self.rules.get(&route(e.provider, e.kind)) else {
            ticket.set(Decision::Skipped("history-disabled"));
            return;
        };
        let lifetime = rule.lifetime();
        let skipped = if !self.armed {
            Some("history-unarmed")
        } else if !allowed(&self.allowed, e.provider) {
            Some("history-filtered")
        } else if snapshot.blanked {
            Some("tray-blanked")
        } else if !policy_applies(rule.policy, snapshot) {
            Some("history-policy")
        } else if e.received_at < self.accept_after {
            Some("history-previous")
        } else if !rule.enabled {
            Some("history-disabled")
        } else if !rule.applies(&e) {
            Some("history-rule")
        } else if e.received_at.elapsed() >= lifetime {
            Some("history-expired")
        } else if !self.output_router.accept(&e) {
            Some("history-duplicate")
        } else {
            None
        };
        if let Some(reason) = skipped {
            ticket.set(Decision::Skipped(reason));
            return;
        }
        let priority = rule.priority;
        self.pending.retain(|q| q.current(snapshot, Instant::now()));
        let blocked = |q: &Queued| {
            q.wait
                || (match_live
                    && self
                        .rules
                        .get(&route(q.event.provider, q.event.kind))
                        .is_some_and(|r| r.hold_during_match))
        };
        let ready =
            rule.policy != AlertPolicy::WaitForCue && !(match_live && rule.hold_during_match);
        if e.kind == Kind::Chat
            && self
                .pending
                .iter()
                .filter(|q| !ready || !blocked(q))
                .count()
                >= 5
        {
            ticket.set(Decision::Skipped("history-full"));
            return;
        }
        if !ready {
            ticket.set(Decision::Waiting(
                if rule.policy == AlertPolicy::WaitForCue {
                    "history-cue"
                } else {
                    "history-match"
                },
            ));
        }
        rich::loading(&e, rule, &mut self.emotes);
        let pos = self
            .pending
            .iter()
            .position(|q| q.priority < priority)
            .unwrap_or(self.pending.len());
        self.pending.insert(
            pos,
            Queued {
                ticket,
                event: e,
                playback: snapshot.playback_id,
                lifetime,
                wait: rule.policy == AlertPolicy::WaitForCue,
                retry: false,
                policy: rule.policy,
                priority,
            },
        );
        if self.pending.len() > 16 {
            let drop = self.pending.iter().rposition(blocked).unwrap_or(16);
            if let Some(q) = self.pending.remove(drop) {
                q.ticket.set(Decision::Displaced);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn next(&mut self, s: &Snapshot, match_live: bool) -> Option<Event> {
        let index = self.next_index(s, match_live)?;
        self.pending.remove(index).map(|q| q.event)
    }

    pub(super) fn next_index(&mut self, s: &Snapshot, match_live: bool) -> Option<usize> {
        let now = Instant::now();
        let boundary = self.previous.0 == s.playback_id
            && (self.previous.1 != s.index
                || self.previous.2 > s.elapsed_ms
                || self.previous.3 != s.schedule_cue
                || (self.previous.4 && s.schedule_pending == 0));
        self.previous = (
            s.playback_id,
            s.index,
            s.elapsed_ms,
            s.schedule_cue,
            s.schedule_pending > 0,
        );
        let throttled = self
            .last_dispatch
            .is_some_and(|at| now.duration_since(at) < Duration::from_millis(300));
        self.pending.retain_mut(|q| {
            q.wait &= !boundary;
            if !q.current(s, now) {
                return false;
            }
            let rule = self.rules.get(&route(q.event.provider, q.event.kind));
            if !self.armed
                || !policy_applies(q.policy, s)
                || !rule.is_some_and(|r| r.policy == q.policy && r.applies(&q.event))
            {
                q.ticket.set(Decision::Skipped("history-policy"));
                return false;
            }
            q.ticket.set(if q.wait {
                Decision::Waiting("history-cue")
            } else if match_live && rule.is_some_and(|r| r.hold_during_match) {
                Decision::Waiting("history-match")
            } else if s.paused {
                Decision::Waiting("tray-paused")
            } else if s.uploading {
                Decision::Waiting("uploading")
            } else if throttled && q.retry {
                Decision::Waiting("history-retry")
            } else {
                Decision::Queued
            });
            true
        });
        if s.paused || s.uploading || throttled {
            return None;
        }
        self.pending.iter().position(|q| {
            let rule = &self.rules[&route(q.event.provider, q.event.kind)];
            !q.wait
                && !(match_live && rule.hold_during_match)
                && !(q.event.received_at.elapsed() < Duration::from_millis(1500)
                    && rule.expiry != 1
                    && rich::loading(&q.event, rule, &mut self.emotes))
        })
    }

    pub(super) fn enqueue_live(&mut self, index: usize, alert: Interrupt, player: &Playback) {
        let q = &mut self.pending[index];
        let e = &q.event;
        let rule = &self.rules[&route(e.provider, e.kind)];
        let sender = self
            .senders
            .entry((e.provider, Some(e.kind)))
            .or_insert_with(|| player.interrupts());
        let batch = rule.sequence(alert);
        let remaining = q
            .lifetime
            .min(rule.lifetime())
            .saturating_sub(e.received_at.elapsed());
        let result = sender
            .tracked(q.ticket.clone())
            .try_enqueue(q.playback, batch, q.priority, remaining);
        match result {
            EnqueueResult::Rejected if remaining.is_zero() => q.ticket.set(Decision::Expired),
            EnqueueResult::Rejected => q.ticket.set(Decision::Skipped("live-busy")),
            EnqueueResult::Busy => {
                q.retry = true;
                q.ticket.set(Decision::Waiting("history-retry"));
            }
            EnqueueResult::Queued => {}
        }
        if result != EnqueueResult::Rejected {
            self.last_dispatch = Some(Instant::now());
        }
        if result != EnqueueResult::Busy {
            self.pending.remove(index);
            self.notice = if result == EnqueueResult::Queued {
                "stream-queued"
            } else {
                "quick-busy"
            };
        }
    }
}
