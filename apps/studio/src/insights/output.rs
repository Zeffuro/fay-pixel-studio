use super::{Windows, origin_name};
use crate::{Editor, I18n, Snapshot, Tab, theme, toolbar};
use chrono::{DateTime, Local};
use eframe::egui::{self, Ui};

pub(super) struct Control {
    at: DateTime<Local>,
    source: &'static str,
    command: &'static str,
}

impl Windows {
    pub(crate) fn remote(&mut self, source: &'static str, command: &'static str) {
        self.control = Some(Control {
            at: Local::now(),
            source,
            command,
        });
    }
}

pub(super) fn delivery(s: &Snapshot) -> &'static str {
    if s.blanked {
        "tray-blanked"
    } else if s.paused {
        "tray-paused"
    } else if s.starting_slot {
        "slot-starting"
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
    }
}

fn cause(s: &Snapshot, lang: &I18n, base: &'static str) -> String {
    if s.scheduled {
        lang.t("schedule-playing")
    } else if s.live_scene {
        lang.t(base)
    } else if let Some(origin) = s.event_origin {
        origin_name(lang, origin.source, origin.kind)
    } else if s.event.is_some() {
        lang.t("tray-interrupt")
    } else {
        lang.t(base)
    }
}

fn row(ui: &mut Ui, label: String, value: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.weak(label);
        ui.strong(value);
    });
}

impl Editor {
    pub(crate) fn output_inspector_ui(&mut self, ui: &mut Ui) {
        let s = &self.snapshot;
        let t = |key| self.lang.t(key);
        let connecting = self.connecting();
        let playing = s.playing && !connecting;
        let status = if connecting {
            self.devices.recovery.label(&self.lang)
        } else if !playing {
            t("stream-offline")
        } else if s.blanked || s.paused || s.uploading || s.starting_slot {
            t(delivery(s))
        } else if self.devices.live {
            t("live")
        } else {
            t("preview")
        };
        ui.horizontal_wrapped(|ui| {
            if connecting || (playing && s.uploading) {
                ui.spinner();
            }
            ui.colored_label(theme::accent(ui), status);
            if playing {
                ui.heading(s.event.as_ref().unwrap_or(&s.scene));
            }
        });
        if let Some(error) = &s.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if playing {
            let width = ui.available_width().clamp(1., 560.);
            let height = (width * s.size.1 as f32 / s.size.0.max(1) as f32).clamp(42., 155.);
            let style = self
                .settings
                .defaults
                .monitor_leds
                .then_some(self.preview.leds.spacing);
            if self
                .preview
                .monitor
                .show(ui, s, egui::vec2(width, height), style)
                .on_hover_text(t("program"))
                .clicked()
            {
                self.output = true;
                self.focus = Some(Tab::Stage);
            }
            let (elapsed, duration) = if s.event.is_some() {
                (s.event_elapsed_ms, s.event_duration_ms)
            } else {
                (s.elapsed_ms, s.duration_ms)
            };
            if duration > 0 && !s.blanked {
                ui.horizontal_wrapped(|ui| toolbar::progress(ui, elapsed, duration));
            }
            if self.devices.live {
                if !s.blanked && !s.paused && !s.uploading && !s.starting_slot {
                    let slot = s
                        .recalled_slot
                        .or_else(|| {
                            s.slots_active
                                .then(|| s.slot_order.get(s.index).copied())
                                .flatten()
                        })
                        .filter(|slot| *slot > 0);
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(t(delivery(s)));
                        if let Some(slot) = slot {
                            if s.recalled_slot.is_none() {
                                ui.label(t("scene-slot"));
                            }
                            ui.monospace(slot.to_string());
                        }
                        ui.weak(format!("{} × {}", s.size.0, s.size.1));
                    });
                    if matches!(delivery(s), "scene-frames" | "slot-temporary")
                        && let Some(reason) = self.insights.delivery_reason(s)
                    {
                        ui.weak(t(reason));
                    }
                }
            } else {
                ui.weak(t("preview-note"));
            }
            self.output_context(ui);
        }
        if let Some(control) = &self.insights.control {
            ui.separator();
            ui.weak(t("output-control"));
            ui.horizontal_wrapped(|ui| {
                ui.monospace(control.at.format("%H:%M:%S").to_string());
                ui.label(t(control.source));
                ui.strong(t(control.command));
            });
        }
        ui.separator();
        self.output_actions(ui);
        ui.horizontal_wrapped(|ui| {
            if ui.button(self.lang.t("preflight-title")).clicked() {
                self.open_tool(Tab::Preflight);
            }
            if ui.button(self.lang.t("history-title")).clicked() {
                self.open_history();
            }
            if ui.button(self.lang.t("diagnostics-title")).clicked() {
                self.open_diagnostics();
            }
            if ui.button(self.lang.t("outputs")).clicked() {
                self.focus = Some(Tab::Outputs);
            }
        });
    }

    fn output_context(&self, ui: &mut Ui) {
        let s = &self.snapshot;
        let t = |key| self.lang.t(key);
        let base = if self.held.drawing() {
            "art-edit"
        } else if self.live_match.automatic_active() {
            "football"
        } else if self.held.active() || s.live_scene {
            "scene-mode"
        } else if self.running.rotation {
            "schedule-base"
        } else {
            "playlist-mode"
        };
        ui.separator();
        if !s.blanked {
            row(ui, t("output-reason"), &cause(s, &self.lang, base));
        }
        let waiting = s.queued_alerts + self.stream.waiting_count();
        if s.schedule_pending > 0 || waiting > 0 {
            ui.horizontal_wrapped(|ui| {
                if waiting > 0 {
                    ui.label(format!(
                        "{} · {} {}",
                        t("live-events"),
                        waiting,
                        t("stream-queued")
                    ));
                }
                if s.schedule_pending > 0 {
                    ui.label(format!(
                        "{} · {} {}",
                        t("schedule"),
                        t("schedule-queued"),
                        s.schedule_pending
                    ));
                }
            });
        }
        if let Some(scheduled) = &s.interrupted_schedule {
            row(ui, t("schedule-playing"), scheduled);
        }
        if !s.live_scene
            && let Some(request) = self.held.request()
        {
            row(ui, t("scene-mode"), &request.scene.name);
        }
        if s.duration_ms > 0 && !s.schedule_standalone {
            if let Some(doc) = self.running.captured_program() {
                row(ui, t("playlist"), &doc.selected);
            }
            if s.event.is_some() || s.blanked {
                row(ui, t("output-underneath"), &s.scene);
            }
            if let Some(next) = self.running.next_cue(s.index) {
                row(ui, t("output-next"), next);
            }
        }
    }

    fn output_actions(&mut self, ui: &mut Ui) {
        if self.busy() || self.closing || self.pending.is_some() || self.profiles.editing() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if self.resumable() {
                if toolbar::Icon::Play
                    .primary(ui, self.lang.t("tray-resume"), true)
                    .clicked()
                {
                    self.resume_output();
                }
            } else if self.snapshot.playing {
                if self.snapshot.schedule_pending > 0 {
                    if ui.button(self.lang.t("schedule-return")).clicked() {
                        self.cancel_inserts();
                    }
                } else if self.live_match.automatic_active() {
                    if ui.button(self.lang.t("deck-return")).clicked() {
                        self.live_match.dismiss_match();
                    }
                } else if self.held.active()
                    && !self.held.drawing()
                    && (!self.held.standalone() || !self.doc.playlist().items.is_empty())
                    && ui.button(self.lang.t("audio-return")).clicked()
                {
                    self.return_to_playlist();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use pixel_show::playback::history::Origin;

    #[test]
    fn actual_event_overrides_playlist_and_language_follows_the_ui() {
        let lang = I18n::new(Language::English);
        let mut s = Snapshot {
            event: Some("Alert".into()),
            event_origin: Some(Origin {
                source: "Twitch",
                kind: "chat",
            }),
            ..Default::default()
        };
        assert_eq!(cause(&s, &lang, "playlist-mode"), "Twitch · Chat");
        s.event_origin = None;
        s.scheduled = true;
        assert_eq!(
            cause(&s, &lang, "playlist-mode"),
            lang.t("schedule-playing")
        );
        s.scheduled = false;
        s.live_scene = true;
        assert_eq!(cause(&s, &lang, "scene-mode"), lang.t("scene-mode"));
    }

    #[test]
    fn hold_and_transfer_states_take_priority_over_an_old_slot() {
        let mut s = Snapshot {
            recalled_slot: Some(1),
            ..Default::default()
        };
        assert_eq!(delivery(&s), "slot-playing");
        s.uploading = true;
        assert_eq!(delivery(&s), "uploading");
        s.paused = true;
        assert_eq!(delivery(&s), "tray-paused");
        s.blanked = true;
        assert_eq!(delivery(&s), "tray-blanked");
    }
}
