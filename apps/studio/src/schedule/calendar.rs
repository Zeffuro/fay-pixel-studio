use crate::{Editor, Project, Tab};
use chrono::{DateTime, Datelike, Local, NaiveDateTime, TimeZone};
use eframe::egui::{self, Ui};
use pixel_show::{
    playback::{CalendarStatus, ScheduleRun, SequenceEnd},
    schedule::{Batch, CalendarEvent},
};
use pixel_timeline::{Cue, Target};
use std::sync::Arc;

pub(crate) const FORMAT: &str = "%Y-%m-%d %H:%M:%S";

pub(crate) fn parse(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text.trim(), FORMAT)
        .ok()
        .filter(|d| (1970..=9999).contains(&d.year()))
}

fn occurrence(event: &CalendarEvent, now: DateTime<Local>) -> Option<DateTime<Local>> {
    let date = parse(&event.at)?;
    let local = |d: NaiveDateTime| Local.from_local_datetime(&d).earliest();
    if !event.yearly {
        return local(date);
    }
    [now.year(), now.year() - 1]
        .into_iter()
        .filter_map(|year| local(date.with_year(year)?))
        .find(|at| *at <= now)
}

type Occurrence = (i64, Target);

#[derive(Default)]
pub(super) struct Calendar {
    claimed: Vec<Occurrence>,
    preparing: Vec<(Occurrence, Arc<CalendarStatus>)>,
    retry: Option<Occurrence>,
}

impl Calendar {
    pub(super) fn cancel_preloads(&mut self) {
        self.preparing.clear();
        self.retry = None;
    }

    fn reconnect(&mut self) {
        if let Some((key, _)) = self
            .preparing
            .drain(..)
            .find(|(_, status)| status.preload_failed())
        {
            self.retry = Some(key);
        }
    }

    fn due(
        &mut self,
        doc: &Project,
        now: DateTime<Local>,
    ) -> Option<(CalendarEvent, DateTime<Local>, Batch)> {
        let age_limit = 86_400;
        self.claimed
            .retain(|(at, _)| now.timestamp() - at <= age_limit);
        for event in doc.schedule.calendar.iter().take(128).filter(|e| e.enabled) {
            let Some(start) = occurrence(event, now) else {
                continue;
            };
            let age = now.signed_duration_since(start);
            if start > now || age.num_seconds() >= age_limit {
                continue;
            }
            let key = (start.timestamp(), event.cue.target.clone());
            if self.retry.as_ref() == Some(&key) {
                self.claimed.retain(|k| k != &key);
            } else if self.claimed.contains(&key) {
                continue;
            }
            self.claimed.push(key);
            let batch = doc.compile_rows([&event.cue]);
            if batch.errors.is_empty()
                && age.num_milliseconds() as u64
                    >= batch.items.iter().map(|c| c.duration_ms).sum::<u64>()
            {
                if self.retry.as_ref() == self.claimed.last() {
                    self.retry = None;
                }
                continue;
            }
            return Some((event.clone(), start, batch));
        }
        None
    }
}

pub(crate) fn group_loops(doc: &Project, registry: &pixel_core::Registry, batch: &mut Batch) {
    let mut periods = std::collections::BTreeMap::new();
    let mut cues: Vec<Cue> = Vec::with_capacity(batch.items.len());
    for cue in batch.items.drain(..) {
        if let Some(last) = cues.last_mut()
            && let Target::Scene(id) = &cue.target
            && last.target == cue.target
            && last.duration_ms + cue.duration_ms <= 3_600_000
            && (2000..=10_000).contains(&cue.duration_ms)
            && last.duration_ms.is_multiple_of(cue.duration_ms)
        {
            let period = periods.entry(id.clone()).or_insert_with(|| {
                doc.prepare(registry, id)
                    .ok()
                    .filter(|s| !s.requires_live_input() && !s.holds_last_frame())
                    .and_then(|s| s.loop_duration_ms())
            });
            if *period == Some(cue.duration_ms) {
                last.duration_ms += cue.duration_ms;
                continue;
            }
        }
        cues.push(cue);
    }
    batch.items = cues;
}

impl Editor {
    pub(crate) fn retry_calendar_preload(&mut self) {
        self.scheduler.calendar.reconnect();
    }

    pub(super) fn tick_calendar(&mut self) {
        if self.busy() {
            return;
        }
        let status = self.player.status();
        if !status.playing {
            self.scheduler.calendar.cancel_preloads();
        }
        self.scheduler
            .calendar
            .preparing
            .retain(|(_, handle)| Arc::strong_count(handle) > 1 || handle.preload_failed());
        let Some((event, at, mut batch)) = self.scheduler.calendar.due(&self.doc, Local::now())
        else {
            return;
        };
        let key = (at.timestamp(), event.cue.target);
        let calendar = &mut self.scheduler.calendar;
        let retrying = calendar.retry.as_ref() == Some(&key);
        if retrying {
            calendar.retry = None;
        }
        if !batch.errors.is_empty() {
            self.scheduler.error = batch.errors.join("\n");
            return;
        }
        group_loops(&self.doc, &self.registry, &mut batch);
        let cues = match self.doc.inserts(batch) {
            Ok(cues) => cues,
            Err(err) => {
                self.scheduler.error = err.to_string();
                return;
            }
        };
        let countdown = cues
            .iter()
            .any(|cue| cue.scene.visible_kinds().any(|kind| kind == "countdown"));
        let run = ScheduleRun::calendar(cues, at.into(), event.protect);
        let handle = if countdown && !retrying {
            run.preload_loops()
        } else {
            None
        };
        if status.playing {
            if !self
                .player
                .schedule_run(status.playback_id, run, SequenceEnd::Direct)
            {
                calendar.claimed.pop();
                if retrying {
                    calendar.retry = Some(key);
                }
                self.scheduler.error = self.lang.t("schedule-busy");
            } else if let Some(handle) = handle {
                calendar.preparing.push((key, handle));
            }
        } else if self.has_display() {
            self.connect_run(run);
        } else {
            match self.player.play_run(self.doc.clone(), run, vec![], None) {
                Ok(()) => self.output = true,
                Err(err) => self.scheduler.error = err.to_string(),
            }
        }
    }

    pub(super) fn calendar_ui(&mut self, ui: &mut Ui) {
        let t = |k| self.lang.t(k);
        let rows = &mut self.doc.schedule.calendar;
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.doc.schedule.enabled, t("schedule-enabled"));
            if ui
                .add_enabled(rows.len() < 128, egui::Button::new(t("schedule-add")))
                .clicked()
            {
                rows.push(CalendarEvent {
                    at: (Local::now() + chrono::Duration::minutes(5))
                        .format("%Y-%m-%d %H:%M:00")
                        .to_string(),
                    enabled: false,
                    yearly: false,
                    protect: true,
                    cue: Cue {
                        target: Target::Playlist(self.doc.selected.clone()),
                        duration_ms: 8000,
                    },
                });
            }
            if ui.button(t("gallery-title")).clicked() {
                self.focus = Some(Tab::Library);
            }
        });
        ui.weak(t("calendar-help"));
        if !self.scheduler.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.scheduler.error);
        }
        let mut remove = None;
        for (i, event) in rows.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let before = event.at.clone();
                    ui.label(t("schedule-local"));
                    ui.add(
                        egui::TextEdit::singleline(&mut event.at)
                            .desired_width(159.)
                            .hint_text("YYYY-MM-DD HH:MM:SS"),
                    );
                    let valid = parse(&event.at).is_some();
                    if event.at != before {
                        event.enabled = false;
                    }
                    if ui
                        .checkbox(&mut event.yearly, t("calendar-repeat"))
                        .changed()
                    {
                        event.enabled = false;
                    }
                    ui.checkbox(&mut event.protect, t("calendar-protect"));
                    if !valid {
                        event.enabled = false;
                        ui.colored_label(ui.visuals().error_fg_color, "YYYY-MM-DD HH:MM:SS");
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let target = &mut event.cue.target;
                    let previous = target.clone();
                    let title = match &target {
                        Target::Scene(id) => self
                            .doc
                            .scenes
                            .get(id)
                            .map(|s| s.name.clone())
                            .unwrap_or_default(),
                        Target::Playlist(id) => id.clone(),
                    };
                    egui::ComboBox::from_id_salt("target")
                        .width(200.)
                        .truncate()
                        .selected_text(title)
                        .show_ui(ui, |ui| {
                            ui.strong(t("playlist"));
                            for name in self.doc.playlists.keys() {
                                ui.selectable_value(target, Target::Playlist(name.clone()), name);
                            }
                            ui.strong(t("scenes"));
                            for (id, s) in &self.doc.scenes {
                                ui.selectable_value(target, Target::Scene(id.clone()), &s.name);
                            }
                        });
                    if *target != previous {
                        event.enabled = false;
                    }
                    let usable = match target {
                        Target::Scene(id) => {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut event.cue.duration_ms)
                                        .range(100..=3_600_000)
                                        .suffix(" ms"),
                                )
                                .changed()
                            {
                                event.enabled = false;
                            }
                            self.doc.scenes.contains_key(id)
                        }
                        Target::Playlist(id) => self
                            .doc
                            .playlists
                            .get(id)
                            .is_some_and(|p| !p.items.is_empty()),
                    };
                    let valid = usable && parse(&event.at).is_some();
                    ui.add_enabled(
                        valid,
                        egui::Checkbox::new(&mut event.enabled, t("schedule-row")),
                    );
                    if !usable {
                        ui.weak(t("schedule-invalid"));
                    }
                    if crate::artwork::Action::Remove.button(ui, 25., true, &t("remove")) {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            rows.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconnect_rejoins_only_the_failed_occurrence_until_cancelled_or_expired() {
        let mut doc = Project::default();
        doc.add_scene(
            pixel_core::Scene {
                name: "Intro".into(),
                layers: vec![],
            },
            300_000,
        );
        let now = Local.with_ymd_and_hms(2026, 12, 31, 23, 0, 0).unwrap();
        let target = Target::Playlist("Main".into());
        doc.schedule.calendar.push(CalendarEvent {
            at: now.format(FORMAT).to_string(),
            yearly: false,
            enabled: true,
            protect: true,
            cue: Cue {
                target: target.clone(),
                duration_ms: 0,
            },
        });
        let mut calendar = Calendar::default();
        assert!(calendar.due(&doc, now).is_some());
        let key = (now.timestamp(), target);
        calendar.retry = Some(key.clone());
        let (_, start, _) = calendar
            .due(&doc, now + chrono::Duration::seconds(30))
            .unwrap();
        assert_eq!(start, now);
        calendar.cancel_preloads();
        assert!(calendar.due(&doc, now).is_none());
        calendar.retry = Some(key);
        assert!(
            calendar
                .due(&doc, now + chrono::Duration::minutes(5))
                .is_none()
        );
        assert!(calendar.retry.is_none());
    }

    #[test]
    fn annual_event_crosses_midnight_once_even_when_opened_late() {
        let mut doc = Project::default();
        doc.add_scene(
            pixel_core::Scene {
                name: "Year".into(),
                layers: vec![],
            },
            120_000,
        );
        doc.schedule.calendar.push(CalendarEvent {
            at: "2025-12-31 23:59:00".into(),
            yearly: true,
            enabled: true,
            protect: true,
            cue: Cue {
                target: Target::Playlist("Main".into()),
                duration_ms: 0,
            },
        });
        let mut calendar = Calendar::default();
        let now = Local.with_ymd_and_hms(2027, 1, 1, 0, 0, 22).unwrap();
        let (_, start, _) = calendar.due(&doc, now).unwrap();
        assert_eq!(start.year(), 2026);
        assert!(calendar.due(&doc, now).is_none());
        assert!(
            Calendar::default()
                .due(&doc, now + chrono::Duration::minutes(1))
                .is_none()
        );
        doc.schedule.calendar[0].yearly = false;
        assert!(Calendar::default().due(&doc, now).is_none());
        assert!(parse("2027-02-29 12:00:00").is_none());
        doc.schedule.calendar[0].at = "2027-01-01 00:00:22".into();
        assert!(
            calendar
                .due(&doc, now - chrono::Duration::milliseconds(400))
                .is_none()
        );
        assert!(calendar.due(&doc, now).is_some());
    }
}
