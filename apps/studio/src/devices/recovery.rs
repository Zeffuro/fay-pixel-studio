use super::{Editor, Project, Request, Startup, Ui, egui};
use crate::I18n;
use std::time::{Duration, Instant};

#[derive(Debug)]
struct ConnectError;
impl std::fmt::Display for ConnectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Bluetooth")
    }
}

pub(super) fn connect_error(error: anyhow::Error) -> anyhow::Error {
    error.context(ConnectError)
}

pub(super) fn is_connect_error(error: &anyhow::Error) -> bool {
    error.is::<ConnectError>()
}

#[derive(Default)]
pub(crate) struct Recovery {
    target: Option<(Project, Option<Request>)>,
    limit: u8,
    attempt: u8,
    next: Option<Instant>,
    healthy: Option<Instant>,
    draining: bool,
    suspended: bool,
}

impl Recovery {
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn arm(
        &mut self,
        doc: &Project,
        scene: Option<&Request>,
        transient: bool,
        limit: u8,
    ) {
        self.clear();
        if limit > 0
            && !transient
            && scene.is_none_or(|r| r.id.is_some())
            && doc.panels.iter().any(|p| !p.address.trim().is_empty())
        {
            self.limit = limit.min(8);
            self.target = Some((doc.clone(), scene.cloned()));
        }
    }

    pub fn attempt(&self) -> u8 {
        self.attempt
    }

    pub fn waiting(&self) -> bool {
        self.next.is_some()
    }

    pub fn label(&self, lang: &I18n) -> String {
        match self.next {
            None => lang.t("connecting"),
            Some(at) => format!(
                "{} · {}/{} · {} s",
                lang.t("connecting"),
                self.attempt,
                self.limit,
                at.saturating_duration_since(Instant::now()).as_secs() + 1
            ),
        }
    }

    pub(super) fn fail(&mut self, now: Instant) {
        if self.target.is_none() || self.suspended || self.attempt >= self.limit {
            self.clear();
            return;
        }
        self.next = Some(now + Duration::from_secs(2 << self.attempt.min(4)));
        self.attempt += 1;
        self.healthy = None;
        self.draining = false;
    }

    fn observe(&mut self, s: &pixel_show::playback::Snapshot, now: Instant) -> bool {
        if self.target.is_none() || self.waiting() {
            return false;
        }
        if !s.playing {
            if !s.suspension_requested && (s.output_failed || self.draining) {
                self.fail(now)
            } else {
                self.clear()
            }
            return false;
        }
        self.suspended = s.suspension_requested || s.paused || s.blanked || s.schedule_standalone;
        if self.suspended || self.draining {
            return false;
        }
        if s.routes
            .iter()
            .any(|r| r.consecutive_failures >= 3 || (r.consecutive_failures > 0 && r.stopped))
        {
            self.draining = true;
            return true;
        }
        if s.uploading || s.routes.iter().any(|r| r.consecutive_failures > 0) {
            self.healthy = None;
        } else if s.sent > 0
            && now.duration_since(*self.healthy.get_or_insert(now)) >= Duration::from_secs(30)
        {
            self.attempt = 0;
        }
        false
    }
}

impl Editor {
    pub(crate) fn observe_output(&mut self) {
        self.observe_support();
        let s = &self.snapshot;
        self.insights.observe(s);
        if !self.devices.live {
            return;
        }
        let retry = &mut self.devices.recovery;
        if s.playing
            && let Some((_, request)) = &mut retry.target
        {
            if let Some(active) = self.held.request().filter(|r| r.id.is_some()) {
                if request.as_ref() != Some(active) {
                    *request = Some(active.clone());
                }
            } else if self.held.active() {
                retry.clear();
            } else if !s.live_scene && s.event.is_none() {
                *request = None;
            }
        }
        if retry.observe(s, Instant::now()) {
            self.player.stop();
        }
        if !s.playing && s.output_failed && retry.waiting() {
            self.retry_calendar_preload();
        }
    }

    pub(crate) fn poll_recovery(&mut self) {
        let retry = &mut self.devices.recovery;
        let Some(at) = retry.next else {
            return;
        };
        if self.closing || self.devices.restart.is_some() || self.player.status().playing {
            retry.clear();
            return;
        }
        if Instant::now() < at {
            return;
        }
        let mut pending = std::mem::take(retry);
        let Some((doc, scene)) = pending.target.take() else {
            return;
        };
        if !doc.same_show(&self.doc) {
            self.message = self.lang.t("project-changed");
            return;
        }
        if !self.busy() && self.has_display() {
            let transient = scene.is_some();
            self.connect_output(scene, None, transient);
            self.devices.recovery.attempt = pending.attempt;
        }
    }
}

pub(super) fn return_picker(ui: &mut Ui, lang: &I18n, prefs: &mut Startup, address: &str) {
    let key = address.trim().to_ascii_uppercase();
    let mut enabled = prefs.direct_returns.contains_key(&key);
    if ui
        .checkbox(&mut enabled, lang.t("direct-after-live"))
        .on_hover_text(lang.t("direct-live-hint"))
        .changed()
    {
        if enabled {
            prefs.direct_returns.insert(key.clone(), 0);
        } else {
            prefs.direct_returns.remove(&key);
        }
    }
    if let Some(delay) = prefs.direct_returns.get_mut(&key) {
        let mut automatic = !prefs.handoff_ms.contains_key(&key);
        if ui
            .checkbox(&mut automatic, lang.t("handoff-auto"))
            .on_hover_text(lang.t("handoff-hint"))
            .changed()
        {
            if automatic {
                prefs.handoff_ms.remove(&key);
            } else {
                prefs
                    .handoff_ms
                    .insert(key.clone(), pixel_bk_light::ble::DEFAULT_LEAD_MS);
            }
        }
        if let Some(ms) = prefs.handoff_ms.get_mut(&key) {
            ui.horizontal_wrapped(|ui| {
                ui.label(lang.t("handoff-lead"));
                ui.add(egui::DragValue::new(ms).range(0..=1000).suffix(" ms"));
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("slot-delay"));
            ui.add(
                egui::DragValue::new(delay)
                    .range(0..=10000)
                    .speed(10.0)
                    .suffix(" ms"),
            );
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use pixel_show::playback::Snapshot;

    fn armed() -> Recovery {
        let mut doc = crate::startup::north_pole().unwrap();
        doc.panels[0].address = "test".into();
        let mut retry = Recovery::default();
        retry.arm(&doc, None, false, 2);
        retry
    }

    #[test]
    fn bounded_retry_backoff_and_cancel() {
        let now = Instant::now();
        let mut r = armed();
        for delay in [2, 4] {
            r.fail(now);
            assert_eq!(r.next.take(), Some(now + Duration::from_secs(delay)));
        }
        r.fail(now);
        assert!(r.target.is_none());
        let mut r = armed();
        r.fail(now);
        r.clear();
        r.fail(now);
        assert!(!r.waiting());
    }

    #[test]
    fn streaming_needs_repeated_failures_and_suspension_wins_while_draining() {
        let mut r = armed();
        let now = Instant::now();
        let mut s = Snapshot {
            playing: true,
            routes: vec![Default::default()],
            ..Default::default()
        };
        s.routes[0].consecutive_failures = 2;
        assert!(!r.observe(&s, now));
        s.routes[0].consecutive_failures = 3;
        assert!(r.observe(&s, now));
        assert!(!r.observe(&s, now));
        s.playing = false;
        s.suspension_requested = true;
        r.observe(&s, now);
        assert!(!r.waiting());
    }

    #[test]
    fn no_reconnect_for_blank_or_intentional_stop_even_if_clear_failed() {
        let mut r = armed();
        let now = Instant::now();
        let mut s = Snapshot {
            playing: true,
            blanked: true,
            ..Default::default()
        };
        r.observe(&s, now);
        s.playing = false;
        s.output_failed = true;
        r.observe(&s, now);
        assert!(!r.waiting());
        let mut r = armed();
        s.output_failed = false;
        s.error = Some("clear failed".into());
        r.observe(&s, now);
        assert!(!r.waiting());
        let mut r = armed();
        s.output_failed = true;
        r.observe(&s, now);
        assert!(r.waiting());
    }
}
