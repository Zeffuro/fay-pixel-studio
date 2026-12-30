use crate::{Editor, Project, Tab, preview::Timeline, toolbar};
use chrono::{Local, NaiveDate, Timelike};
use eframe::egui::{self, Ui};
use pixel_show::schedule::Batch;
use pixel_timeline::{Cue, LocalMinute, Scheduler};
use std::time::{Duration, Instant};

mod browser;
pub(crate) mod calendar;
mod panel;
pub(crate) mod planner;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub struct Runtime {
    fired: Scheduler,
    calendar: calendar::Calendar,
    browser: browser::Browser,
    check: Option<Instant>,
    waiting: Vec<Cue>,
    error: String,
    armed: bool,
    inhibited: bool,
    stop_after: Option<u64>,
    panel: panel::Panel,
}

pub fn disarm(doc: &mut Project) {
    doc.schedule.enabled = false;
    doc.schedule.startup = false;
    doc.schedule.football.enabled = false;
}

fn minute(t: chrono::NaiveDateTime) -> LocalMinute {
    let day = (t.date() - NaiveDate::from_ymd_opt(1970, 1, 1).unwrap()).num_days();
    LocalMinute::new(day as i32, t.hour() as u8, t.minute() as u8).unwrap()
}

impl Runtime {
    pub(crate) fn inhibited(&self) -> bool {
        self.inhibited
    }

    pub fn stop_waiting(&mut self) {
        self.waiting.clear();
    }

    fn collect(&mut self, doc: &Project, now: LocalMinute) -> bool {
        if !doc.schedule.enabled
            || self.fired.fired(now)
            || doc.schedule.matching(now).next().is_none()
        {
            return false;
        }
        let batch = doc.compile_rows(doc.schedule.matching(now));
        self.error = batch.errors.join("\n");
        if self.waiting.len() + batch.items.len() > 5000 {
            self.error = pixel_timeline::CompileError::TooManyCues.to_string();
        } else {
            self.waiting.extend(batch.items);
        }
        self.fired.claim(now)
    }
}

impl Editor {
    pub fn load_schedule(&mut self) {
        self.scheduler = Runtime::default();
        self.scheduler.armed = self.doc.schedule.enabled;
        self.scheduler.inhibited = !self.profiles.managed
            && (self.doc.schedule.enabled || self.doc.schedule.football.enabled);
        if let Some(path) = self.profiles.schedule_path()
            && path.exists()
        {
            match read_history(&path) {
                Ok(fired) => self.scheduler.fired = fired,
                Err(err) => {
                    self.scheduler.inhibited = true;
                    self.scheduler.error = err.to_string();
                }
            }
        }
    }

    pub fn save_schedule_history(&mut self) {
        if let Some(path) = self.profiles.schedule_path()
            && let Err(error) = write_history(&path, &self.scheduler.fired)
        {
            self.scheduler.error = format!("{error:#}");
        }
    }

    pub fn cancel_inserts(&mut self) {
        self.scheduler.waiting.clear();
        self.scheduler.calendar.cancel_preloads();
        self.devices.cancel_insert();
        self.player.cancel_schedule();
    }

    pub fn alert_sources(&self) -> pixel_show::schedule::Sources {
        if self.scheduler.inhibited {
            Default::default()
        } else {
            self.doc.schedule.sources.clone()
        }
    }

    pub fn stop_schedule(&mut self) {
        disarm(&mut self.doc);
        self.cancel_inserts();
        self.live_match.release_schedule();
        self.devices.cancel_rotation();
        if self.running.rotation && self.snapshot.playing && !self.held.active() {
            self.scheduler.stop_after = Some(self.snapshot.playback_id);
        }
    }

    pub fn tick_schedule(&mut self, ctx: &egui::Context) {
        if let Some(id) = self.scheduler.stop_after {
            if self.snapshot.playback_id != id || !self.snapshot.playing || self.held.active() {
                self.scheduler.stop_after = None;
            } else if self.snapshot.event.is_none() {
                self.scheduler.stop_after = None;
                self.player.stop();
            }
        }
        self.live_match.allow_alerts(self.alert_sources().football);
        if self.closing || self.scheduler.inhibited || self.devices.setup_open() {
            return;
        }
        if self.scheduler.armed && !self.doc.schedule.enabled {
            self.cancel_inserts();
        }
        self.scheduler.armed = self.doc.schedule.enabled;
        if self.doc.schedule.enabled {
            let at = Instant::now();
            if self.scheduler.check.is_none_or(|t| at >= t) {
                let ms = if self.doc.schedule.calendar.iter().any(|e| e.enabled) {
                    (1000 - u64::from(Local::now().timestamp_subsec_millis())).min(400)
                } else {
                    400
                };
                self.scheduler.check = Some(at + Duration::from_millis(ms));
                self.tick_calendar();
                if self
                    .scheduler
                    .collect(&self.doc, minute(Local::now().naive_local()))
                {
                    self.save_schedule_history();
                }
            }
            if let Some(deadline) = self.scheduler.check {
                ctx.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
            }
            if !self.scheduler.waiting.is_empty() && !self.busy() {
                let items = std::mem::take(&mut self.scheduler.waiting);
                self.send_insert(Batch {
                    items,
                    errors: vec![],
                });
            }
        }
        if self.doc.schedule.football.enabled && self.snapshot.playing {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.tick_match_schedule();
    }

    fn send_insert(&mut self, batch: Batch) {
        if batch.items.is_empty() {
            return;
        }
        let cues = match self.doc.inserts(batch) {
            Ok(cues) => cues,
            Err(error) => {
                self.scheduler.error = error.to_string();
                return;
            }
        };
        let status = self.player.status();
        if status.playing {
            if !self.player.schedule(status.playback_id, cues) {
                self.scheduler.error = self.lang.t("schedule-busy");
            }
        } else if self.has_display() {
            self.connect_insert(cues);
        } else {
            match self
                .player
                .play_schedule(self.doc.clone(), cues, vec![], None)
            {
                Ok(()) => self.output = true,
                Err(error) => self.scheduler.error = error.to_string(),
            }
        }
    }

    pub fn start_rotation(&mut self) -> bool {
        let display = if self.snapshot.playing {
            self.devices.live
        } else {
            self.has_display()
        };
        self.start_rotation_on(display)
    }

    pub(crate) fn start_rotation_on(&mut self, on_panel: bool) -> bool {
        if self.busy() || self.scheduler.inhibited {
            return false;
        }
        let (project, errors) = self.doc.rotation(&self.lang.t("schedule-base"));
        self.scheduler.error = errors.join("\n");
        let Some(project) = project else { return false };
        if on_panel {
            if self.play_project(project, false) {
                return true;
            }
            self.scheduler.error = self.lang.t("schedule-busy");
            return false;
        }
        let timeline = Timeline::new(&project);
        if let Err(e) = self.player.play(project, vec![]) {
            self.scheduler.error = e.to_string();
            return false;
        }
        self.running = timeline;
        self.running.rotation = true;
        self.output = true;
        true
    }

    pub fn scheduled_transport(&mut self, ui: &mut Ui) {
        let s = &self.snapshot;
        if ui.button(self.lang.t("schedule-return")).clicked() {
            self.cancel_inserts();
            return;
        }
        if toolbar::Icon::Stop
            .compact(ui, self.lang.t("stop"), true)
            .clicked()
        {
            self.stream.cancel_pending_output();
            self.player.stop();
        }
        if ui.selectable_label(true, self.lang.t("schedule")).clicked() {
            self.focus = Some(Tab::Schedule);
        }
        if let Some(name) = &s.event {
            ui.strong(name);
        }
        if s.event_duration_ms > 0 {
            toolbar::progress(ui, s.event_elapsed_ms, s.event_duration_ms);
        }
    }
}

fn read_history(path: &std::path::Path) -> anyhow::Result<Scheduler> {
    anyhow::ensure!(
        path.metadata()?.len() <= 16384,
        "Schedule history is too large"
    );
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

fn write_history(path: &std::path::Path, fired: &Scheduler) -> anyhow::Result<()> {
    pixel_show::atomic_write(path, &serde_json::to_vec(fired)?)
}
