use super::{I18n, Instant, Snapshot, Ui, Windows, egui};
use crate::startup::Startup;
use pixel_core::Registry;
use pixel_show::Project;
use std::collections::VecDeque;

struct Cue {
    name: String,
    slot: u8,
    reason: &'static str,
    observed: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct History {
    cues: Vec<Cue>,
    playback: Option<u64>,
    samples: Vec<VecDeque<(Instant, f32)>>,
    errors: VecDeque<(Instant, String)>,
}

impl Windows {
    pub(crate) fn plan(
        &mut self,
        doc: &Project,
        reg: &Registry,
        order: Option<&[u8]>,
        prefs: &Startup,
    ) {
        self.quality.cues.clear();
        let Ok(seq) = doc.sequence() else {
            return;
        };
        for (i, item) in seq.items().iter().enumerate() {
            let slot = order
                .and_then(|slots| slots.get(i))
                .copied()
                .unwrap_or_default();
            let reason = if slot != 0 {
                "scene-slot"
            } else if doc.panels.len() != 1 {
                "slot-display"
            } else if prefs.stream {
                "stream-frames"
            } else if doc.playlist().transition.active() {
                "delivery-transition"
            } else if live(doc, reg, &item.scene_id, 0) {
                "delivery-data"
            } else if order.is_none() {
                "scene-frames"
            } else if !seq.looped() {
                "slot-loop"
            } else if prefs.capacity(&doc.panels[0].address) == 0 {
                "slot-assign"
            } else if item.duration_ms > 10_000 || !item.duration_ms.is_multiple_of(10) {
                "delivery-duration"
            } else {
                "delivery-other"
            };
            self.quality.cues.push(Cue {
                name: doc.scenes[&item.scene_id].name.clone(),
                slot,
                reason,
                observed: None,
            });
        }
    }

    pub(crate) fn start_plan(&mut self, id: u64) {
        self.quality.playback = Some(id);
        self.quality.samples.clear();
    }

    pub(super) fn delivery_reason(&self, status: &Snapshot) -> Option<&'static str> {
        let plan = &self.quality;
        let cue = plan.cues.get(status.index)?;
        (plan.playback == Some(status.playback_id)
            && status.event.is_none()
            && !status.live_scene
            && !status.scheduled
            && cue.slot == 0
            && cue.reason != "scene-frames")
            .then_some(cue.reason)
    }

    pub(crate) fn record_error(&mut self, error: &str) {
        let errors = &mut self.quality.errors;
        if errors.back().is_some_and(|(_, last)| last == error) {
            return;
        }
        self.support.failure(error);
        if errors.len() >= 8 {
            errors.pop_front();
        }
        errors.push_back((Instant::now(), error.to_owned()));
    }

    pub(crate) fn observe(&mut self, s: &Snapshot) {
        if let Some(error) = &s.error {
            self.record_error(error);
        }
        if !s.playing {
            return;
        }
        self.rate.update(s, Instant::now());
        let q = &mut self.quality;
        if q.playback != Some(s.playback_id) {
            q.samples.clear();
            q.cues.clear();
            q.playback = Some(s.playback_id);
        }
        if !s.paused
            && !s.blanked
            && !s.live_scene
            && s.event.is_none()
            && !s.scheduled
            && !s.uploading
            && !s.starting_slot
            && let Some(cue) = q.cues.get_mut(s.index)
            && !s.scene.is_empty()
        {
            cue.observed = Some(if s.can_align(s.index) || s.recalled_slot.is_some() {
                "scene-slot"
            } else if s.native_program {
                "program-playing"
            } else if s.native_text {
                "native-playing"
            } else if s.native && !s.live_frames {
                "slot-temporary"
            } else {
                "scene-frames"
            });
        }
        q.samples.resize_with(s.routes.len(), VecDeque::new);
        for (samples, r) in q.samples.iter_mut().zip(&s.routes) {
            if let Some((at, duration)) = r.last_write
                && samples.back().is_none_or(|(last, _)| *last != at)
            {
                if samples.len() >= 90 {
                    samples.pop_front();
                }
                samples.push_back((at, duration.as_secs_f32() * 1000.));
            }
        }
    }
}

impl History {
    pub(super) fn planned_slots(&self) -> impl Iterator<Item = u8> + '_ {
        self.cues.iter().map(|cue| cue.slot)
    }

    pub(super) fn show(&self, ui: &mut Ui, lang: &I18n, s: &Snapshot) {
        if !self.cues.is_empty() && self.playback == Some(s.playback_id) {
            ui.collapsing(lang.t("playlist"), |ui| {
                if !s.slots_confirmed && self.cues.iter().any(|cue| cue.slot > 0) {
                    ui.strong(lang.t("slots-planned"));
                    if s.output_failed {
                        ui.label(lang.t("slots-reconnect"));
                    }
                }
                ui.weak(lang.t("slot-requirements"));
                for (i, cue) in self.cues.iter().enumerate() {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(format!("{:02}", i + 1));
                        ui.strong(&cue.name);
                        if cue.slot > 0 {
                            ui.label(format!("{} {}", lang.t(cue.reason), cue.slot));
                            if let Some(key) = cue.observed.filter(|k| *k != "scene-slot") {
                                ui.weak(lang.t(key));
                            }
                        } else {
                            if let Some(key) = cue.observed {
                                ui.label(lang.t(key));
                            }
                            ui.weak(lang.t(cue.reason));
                        }
                    });
                }
            });
        }
        for (i, samples) in self.samples.iter().enumerate() {
            if samples.is_empty() {
                continue;
            }
            let mut values: Vec<_> = samples.iter().map(|(_, ms)| *ms).collect();
            values.sort_unstable_by(f32::total_cmp);
            let max = values[values.len() - 1].max(1.);
            let percentile = |p: usize| values[(p * values.len()).div_ceil(100) - 1];
            ui.monospace(format!(
                "#{}  {}  P50 {:.1} ms   P95 {:.1} ms",
                i + 1,
                lang.t("diagnostics-write"),
                percentile(50),
                percentile(95)
            ));
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.), egui::Sense::hover());
            ui.painter()
                .rect_filled(rect, 3., ui.visuals().extreme_bg_color);
            let step = rect.width() / 90.;
            for (j, (_, ms)) in samples.iter().rev().enumerate() {
                let x = rect.right() - (j as f32 + 0.5) * step;
                ui.painter().line_segment(
                    [
                        egui::pos2(x, rect.bottom()),
                        egui::pos2(x, rect.bottom() - rect.height() * ms / max),
                    ],
                    egui::Stroke::new(step * 0.75, crate::theme::accent(ui)),
                );
            }
        }
        if !self.errors.is_empty() {
            ui.collapsing(lang.t("recent-errors"), |ui| {
                for (at, error) in self.errors.iter().rev() {
                    ui.label(format!("{} s · {}", at.elapsed().as_secs(), error));
                }
            });
        }
    }
}

fn live(doc: &Project, reg: &Registry, id: &str, depth: u8) -> bool {
    depth < 16
        && doc.scenes.get(id).is_some_and(|s| {
            s.layers.iter().any(|l| {
                l.is_visible()
                    && (reg.is_live_layer(l)
                        || l.component_id()
                            .is_some_and(|nested| live(doc, reg, nested, depth + 1)))
            })
        })
}

#[test]
fn plan_retains_assignments_but_reports_the_observed_seek_fallback() {
    let doc = crate::startup::north_pole().unwrap();
    let mut w = Windows::default();
    w.plan(
        &doc,
        &Registry::default(),
        Some(&[1, 2, 3, 4, 5, 6]),
        &Startup::default(),
    );
    w.start_plan(2);
    let mut s = Snapshot {
        playback_id: 2,
        playing: true,
        native: true,
        scene: "Winter".into(),
        uploading: true,
        ..Default::default()
    };
    w.observe(&s);
    assert_eq!(w.quality.cues[0].observed, None);
    s.uploading = false;
    w.observe(&s);
    assert_eq!(w.quality.cues[0].slot, 1);
    assert_eq!(w.quality.cues[0].observed, Some("slot-temporary"));
    s.recalled_slot = Some(1);
    w.observe(&s);
    assert_eq!(w.quality.cues[0].observed, Some("scene-slot"));
}

#[test]
fn history_is_bounded_and_never_counts_a_render_as_a_write() {
    let mut w = Windows::default();
    let mut s = Snapshot {
        playing: true,
        routes: vec![Default::default()],
        ..Default::default()
    };
    for i in 0..100 {
        w.record_error(&i.to_string());
        s.routes[0].last_write = Some((
            Instant::now() + std::time::Duration::from_secs(i),
            std::time::Duration::from_millis(i),
        ));
        w.observe(&s);
        w.observe(&s);
    }
    assert_eq!(w.quality.samples[0].len(), 90);
    assert_eq!(w.quality.errors.len(), 8);
    s.playback_id += 1;
    s.routes.clear();
    w.observe(&s);
    assert!(w.quality.samples.is_empty());
    assert_eq!(w.quality.errors.len(), 8);
}
