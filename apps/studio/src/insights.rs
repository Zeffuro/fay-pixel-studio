use crate::{Editor, I18n, theme};
use eframe::egui::{self, Ui};
use pixel_show::playback::{
    Snapshot,
    history::{Decision, Entry},
};
use std::time::{Duration, Instant};
mod quality;

#[derive(Default)]
pub(super) struct Windows {
    history: bool,
    diagnostics: bool,
    filter: String,
    skipped: bool,
    rate: Rate,
    quality: quality::History,
}

impl Editor {
    pub(crate) fn open_history(&mut self) {
        self.insights.history = true;
    }
    pub(crate) fn open_diagnostics(&mut self) {
        self.insights.diagnostics = true;
    }

    pub(super) fn insights_ui(&mut self, ui: &mut Ui) {
        let connecting = self.connecting();
        let w = &mut self.insights;
        let lang = &self.lang;
        if w.history {
            let history = self.player.history();
            egui::Window::new(lang.t("history-title"))
                .id(egui::Id::new("activity-log"))
                .open(&mut w.history)
                .default_size([572., 360.])
                .show(ui.ctx(), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut w.filter)
                                .hint_text(lang.t("schedule-search"))
                                .desired_width(180.),
                        );
                        ui.checkbox(&mut w.skipped, lang.t("history-skipped"));
                        if ui.button(lang.t("settings-clear")).clicked() {
                            history.clear();
                        }
                    });
                    ui.weak(lang.t("history-hint"));
                    ui.separator();
                    let query = w.filter.trim().to_lowercase();
                    let mut visible = false;
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for row in history.entries() {
                                let skipped = matches!(
                                    row.decision,
                                    Decision::Skipped(_)
                                        | Decision::Failed
                                        | Decision::Expired
                                        | Decision::Canceled
                                        | Decision::Displaced
                                );
                                if w.skipped && !skipped {
                                    continue;
                                }
                                let title = event_name(lang, &row);
                                let reason = lang.t(reason(row.decision));
                                if !query.is_empty()
                                    && !format!("{title} {reason}").to_lowercase().contains(&query)
                                {
                                    continue;
                                }
                                visible = true;
                                let time: chrono::DateTime<chrono::Local> = row.received.into();
                                ui.horizontal_wrapped(|ui| {
                                    ui.monospace(time.format("%H:%M:%S").to_string());
                                    ui.strong(title);
                                    let color = if skipped {
                                        ui.visuals().warn_fg_color
                                    } else if row.decision == Decision::Started {
                                        theme::accent(ui)
                                    } else {
                                        ui.visuals().weak_text_color()
                                    };
                                    ui.colored_label(color, reason);
                                });
                            }
                            if !visible {
                                ui.weak(lang.t("stream-empty"));
                            }
                        });
                });
        }
        if w.diagnostics {
            egui::Window::new(lang.t("diagnostics-title"))
                .id(egui::Id::new("output-monitor"))
                .open(&mut w.diagnostics)
                .default_width(430.)
                .vscroll(true)
                .show(ui.ctx(), |ui| {
                    diagnostics(
                        ui,
                        lang,
                        &self.snapshot,
                        &mut w.rate,
                        self.devices.live,
                        connecting,
                    );
                    w.quality.show(ui, lang, &self.snapshot);
                });
        }
    }
}

fn event_name(lang: &I18n, row: &Entry) -> String {
    if row.source == "football" {
        format!("{} · {}", lang.t("football"), lang.t(row.kind))
    } else {
        format!(
            "{} · {}",
            row.source,
            lang.t(&format!("stream-{}", row.kind))
        )
    }
}

fn reason(decision: Decision) -> &'static str {
    match decision {
        Decision::Skipped(reason) | Decision::Waiting(reason) => reason,
        Decision::Started => "history-started",
        Decision::Queued => "stream-queued",
        Decision::Expired => "history-expired",
        Decision::Failed => "live-busy",
        Decision::Canceled => "history-canceled",
        Decision::Displaced => "history-displaced",
    }
}

#[derive(Default)]
struct Rate {
    sample: Option<(u64, Instant, Vec<u64>)>,
    fps: Vec<f32>,
}

impl Rate {
    fn update(&mut self, s: &Snapshot, now: Instant) {
        if let Some((id, at, counts)) = &self.sample
            && *id == s.playback_id
            && s.routes.len() == counts.len()
        {
            let elapsed = now.duration_since(*at).as_secs_f32();
            if elapsed < 1. {
                return;
            }
            self.fps = s
                .routes
                .iter()
                .zip(counts)
                .map(|(r, prev)| r.sent.saturating_sub(*prev) as f32 / elapsed)
                .collect();
        } else {
            self.fps.clear();
        }
        self.sample = Some((
            s.playback_id,
            now,
            s.routes.iter().map(|r| r.sent).collect(),
        ));
    }
}

fn diagnostics(
    ui: &mut Ui,
    lang: &I18n,
    s: &Snapshot,
    rate: &mut Rate,
    live: bool,
    connecting: bool,
) {
    let t = |key| lang.t(key);
    let status = if connecting {
        "connecting"
    } else if !s.playing {
        "stream-offline"
    } else if live {
        "live"
    } else {
        "preview"
    };
    ui.horizontal_wrapped(|ui| {
        ui.colored_label(theme::accent(ui), t(status));
        if s.playing {
            ui.strong(s.event.as_ref().unwrap_or(&s.scene));
            ui.label(format!("{} × {}", s.size.0, s.size.1));
        }
    });
    if let Some(error) = &s.error {
        ui.colored_label(ui.visuals().warn_fg_color, error);
    }
    if !s.playing || !live {
        *rate = Rate::default();
        ui.weak(t("diagnostics-idle"));
        return;
    }
    let mode = if s.blanked {
        "tray-blanked"
    } else if s.paused {
        "tray-paused"
    } else if s.uploading {
        "uploading"
    } else if s.recalled_slot.is_some() {
        "slot-playing"
    } else if s.slots_active {
        "slots-active"
    } else if s.native_text {
        "native-playing"
    } else if s.native_program {
        "program-playing"
    } else if s.native && !s.live_frames {
        "slot-temporary"
    } else {
        "scene-frames"
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong(t(mode));
        if let Some(slot) = s.recalled_slot
            && mode == "slot-playing"
        {
            ui.label(slot.to_string());
        }
        ui.label(lang.sent(s.sent, s.native));
    });
    if s.slots_confirmed || s.slot_count > 0 {
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("panel-memory"));
            ui.label(format!(
                "{}  ·  {} {}",
                s.slot_count,
                s.slot_writes,
                t("diagnostics-writes")
            ));
        });
        let slots = |ids: &[u8]| {
            let mut list = ids
                .iter()
                .take(20)
                .map(|id| {
                    if *id == 0 {
                        t("slot-temporary")
                    } else {
                        id.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            if ids.len() > 20 {
                list.push_str(" …");
            }
            list
        };
        if !s.slot_order.is_empty() {
            ui.label(format!("{}   {}", t("playlist"), slots(&s.slot_order)));
        }
        if !s.event_slots.is_empty() {
            ui.label(format!("{}   {}", t("live-events"), slots(&s.event_slots)));
        }
    }
    if (s.native && !s.live_frames) || s.blanked || s.paused {
        *rate = Rate::default();
        ui.weak(t("diagnostics-idle"));
        return;
    }
    ui.separator();
    ui.ctx().request_repaint_after(Duration::from_millis(300));
    for (i, r) in s.routes.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("#{}", i + 1));
            if let Some(fps) = rate.fps.get(i) {
                ui.monospace(format!("{fps:.1} FPS"));
            }
            if let Some((at, duration)) = r.last_write {
                ui.label(format!(
                    "{} {:.1} ms  ·  {:.1} s",
                    t("diagnostics-write"),
                    duration.as_secs_f32() * 1000.,
                    at.elapsed().as_secs_f32()
                ));
            }
            if r.busy {
                ui.weak(t("uploading"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.sent(r.sent, false));
            ui.label(format!("{} {}", t("diagnostics-dropped"), r.dropped));
            ui.label(format!("{} {}", t("archive-failed"), r.failed));
        });
        if let Some(error) = &r.last_error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
    }
    ui.weak(t("diagnostics-hint"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_use_completed_frames_per_route_and_reset_between_shows() {
        let start = Instant::now();
        let mut rate = Rate::default();
        let mut snapshot = Snapshot {
            playback_id: 1,
            routes: vec![Default::default(), Default::default()],
            ..Default::default()
        };
        rate.update(&snapshot, start);
        assert!(rate.fps.is_empty());
        snapshot.routes[0].sent = 14;
        snapshot.routes[1].sent = 4;
        rate.update(&snapshot, start + Duration::from_secs(2));
        assert_eq!(rate.fps, [7., 2.]);
        rate.update(&snapshot, start + Duration::from_secs(3));
        assert_eq!(rate.fps, [0., 0.]);
        snapshot.playback_id += 1;
        rate.update(&snapshot, start + Duration::from_secs(4));
        assert!(rate.fps.is_empty());
    }
}
