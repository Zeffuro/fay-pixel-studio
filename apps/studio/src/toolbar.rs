use crate::{Editor, Pending, Tab, audio};
use eframe::egui::{self, Color32, RichText, Ui};

mod icons;
pub(crate) use icons::Icon;

pub(crate) fn progress(ui: &mut Ui, elapsed: u64, duration: u64) {
    let fraction = elapsed as f32 / duration.max(1) as f32;
    let time = format!(
        "{:.1} / {:.1} s",
        elapsed as f32 / 1000.,
        duration as f32 / 1000.
    );
    ui.add(
        egui::ProgressBar::new(fraction)
            .desired_width(124.)
            .desired_height(8.)
            .fill(crate::theme::accent(ui)),
    )
    .on_hover_text(format!("{time}   {:.0}%", fraction.clamp(0., 1.) * 100.));
    ui.monospace(time);
}

impl Editor {
    pub(crate) fn open_project(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(self.lang.t("show-files"), &["pixelproject", "json", "fay"])
            .pick_file()
        {
            self.pending = Some(Pending::Open(path));
        }
    }

    pub(super) fn header(&mut self, ui: &mut Ui) {
        egui::Panel::top("commands").show(ui, |ui| {
            self.bar(ui, true, Self::commands);
        });
    }

    fn commands(&mut self, ui: &mut Ui) {
        ui.image((self.logo.id(), egui::vec2(26., 26.)));
        ui.label(RichText::new("Fay Pixel Studio").strong().size(17.));
        ui.separator();
        self.profile_menu(ui);
        self.palette_button(ui);
        let shortcuts = self.palette.is_none()
            && !self.drawing_shortcuts()
            && ui.memory(|m| m.top_modal_layer().is_none());
        if shortcuts && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            self.save(false);
        }
        Icon::Project.menu(ui, self.lang.t("project-menu"), |ui| {
            if ui.button(self.lang.t("open")).clicked() {
                self.open_project();
            }
            if ui.button(self.lang.t("import-python")).clicked() {
                let mut dialog = rfd::FileDialog::new().add_filter("JSON", &["json"]);
                if let Some(dir) = directories::BaseDirs::new()
                    .map(|base| base.data_local_dir().join("FayPixelStudio"))
                    .filter(|dir| dir.is_dir())
                {
                    dialog = dialog.set_directory(dir).set_file_name("project.json");
                }
                if let Some(path) = dialog.pick_file() {
                    self.pending = Some(Pending::Import(path));
                }
            }
            if ui.button(self.lang.t("save")).clicked() {
                self.save(false);
            }
            let save = if self.profiles.managed {
                "profile-export"
            } else {
                "save-as"
            };
            if ui.button(self.lang.t(save)).clicked() {
                self.save(true);
            }
            ui.separator();
            if ui.button(self.lang.t("updates-check")).clicked() {
                self.check_updates(ui.ctx());
                self.settings.show_updates();
            }
            if ui.button(self.lang.t("tray-quit")).clicked() {
                self.pending = Some(Pending::Close);
            }
            if ui.input(|i| i.pointer.any_click()) && ui.ui_contains_pointer() {
                ui.close();
            }
        });
        ui.separator();
        for (redo, icon, key, label) in [
            (false, Icon::Undo, egui::Key::Z, "undo"),
            (true, Icon::Redo, egui::Key::Y, "redo"),
        ] {
            let shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, key);
            let hint = format!(
                "{}  {}",
                self.lang.t(label),
                ui.ctx().format_shortcut(&shortcut)
            );
            let enabled = if redo {
                !self.future.is_empty()
            } else {
                !self.history.is_empty()
            };
            if icon.compact(ui, hint, enabled).clicked()
                || (shortcuts
                    && !ui.ctx().egui_wants_keyboard_input()
                    && ui.input_mut(|i| i.consume_shortcut(&shortcut)))
            {
                self.undo(redo);
            }
        }
        ui.separator();
        self.actions_menu(ui);
        self.plugin_menu(ui);
        if Icon::Display
            .compact(ui, self.lang.t("outputs"), true)
            .clicked()
        {
            self.focus = Some(Tab::Outputs)
        }
        if Icon::Settings
            .compact(ui, self.lang.t("settings"), true)
            .clicked()
        {
            self.settings.show();
        }
        if self.updates.notify()
            && ui
                .small_button(
                    egui::RichText::new(self.lang.t("updates-available"))
                        .color(crate::theme::accent(ui)),
                )
                .clicked()
        {
            self.settings.show_updates();
        }
        if self.dirty() {
            ui.colored_label(crate::theme::accent(ui), "*");
        }
        let studio = self.settings.defaults.studio_mode;
        if Icon::Studio
            .toggle(ui, self.lang.t("studio-mode"), studio)
            .on_hover_text(self.lang.t("studio-hint"))
            .clicked()
        {
            self.settings.defaults.studio_mode = !studio;
            self.settings.mark_dirty();
            if self.settings.defaults.studio_mode {
                self.output = false;
                self.focus_canvas = true;
            }
        }
        self.output_mode(ui);
    }

    pub(super) fn footer(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("transport").show(ui, |ui| {
            self.bar(ui, false, Self::transport);
        });
    }

    fn bar(&mut self, ui: &mut Ui, top: bool, controls: fn(&mut Self, &mut Ui)) {
        ui.spacing_mut().item_spacing.x = 5.;
        ui.spacing_mut().button_padding.x = 6.;
        ui.add_space(4.);
        if (self.settings.defaults.monitor || self.settings.defaults.studio_mode)
            && self.settings.defaults.monitor_top == top
            && self.snapshot.playing
        {
            let size = self.preview.monitor.size(
                ui.available_width(),
                self.snapshot.size,
                self.settings.defaults.monitor_leds,
            );
            ui.horizontal(|ui| {
                let width = (ui.available_width() - size.x - ui.spacing().item_spacing.x).max(0.);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, size.y),
                    egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        ui.set_min_width(width);
                        controls(self, ui);
                    },
                );
                let style = self
                    .settings
                    .defaults
                    .monitor_leds
                    .then_some(self.preview.leds.spacing);
                let monitor = self
                    .preview
                    .monitor
                    .show(ui, &self.snapshot, size, style)
                    .on_hover_text(self.lang.t("panel-monitor-hint"));
                monitor.context_menu(|ui| {
                    self.output_tools(ui);
                    ui.separator();
                    let gaps = ui.checkbox(
                        &mut self.settings.defaults.monitor_leds,
                        self.lang.t("gaps"),
                    );
                    let position = ui.checkbox(
                        &mut self.settings.defaults.monitor_top,
                        self.lang.t("monitor-top"),
                    );
                    if gaps.changed() || position.changed() {
                        self.settings.mark_dirty();
                        ui.close();
                    }
                });
                if monitor.clicked() {
                    self.output = true;
                    self.focus = Some(Tab::Stage);
                }
            });
        } else {
            ui.horizontal_wrapped(|ui| controls(self, ui));
        }
        ui.add_space(4.);
    }

    fn transport(&mut self, ui: &mut Ui) {
        let s = &self.snapshot;
        if self.connecting() {
            ui.spinner();
            ui.label(self.devices.recovery.label(&self.lang));
            if ui.button(self.lang.t("cancel")).clicked() {
                self.scheduler.stop_waiting();
                self.stream.cancel_pending_output();
                self.devices.cancel();
            }
            return;
        }
        if s.blanked {
            if Icon::Play
                .compact(ui, self.lang.t("tray-resume"), true)
                .clicked()
            {
                self.player.resume();
            }
            if Icon::Stop
                .compact(ui, self.lang.t("tray-stop"), true)
                .clicked()
            {
                self.stop_playback();
            }
            ui.strong(self.lang.t("tray-blank"));
            return;
        }
        if s.playing
            && Icon::Blank
                .compact(ui, self.lang.t("tray-blank"), !self.busy())
                .clicked()
        {
            self.blank_display();
            return;
        }
        if !s.playing {
            let ready = self.led_ready();
            if Icon::Play
                .primary(ui, self.lang.t("led-play"), !self.busy())
                .clicked()
            {
                if ready {
                    self.play_on_display();
                } else {
                    self.focus = Some(Tab::Outputs);
                }
            }
            if Icon::PlayList
                .enabled(
                    ui,
                    self.lang.t("play"),
                    !self.doc.playlist().items.is_empty() && !self.connecting(),
                )
                .clicked()
            {
                self.start(false);
            }
            if Icon::Play
                .enabled(
                    ui,
                    self.lang.t("play-one"),
                    self.scene_id().is_some() && !self.connecting(),
                )
                .clicked()
            {
                self.start(true);
            }
        } else if s.scheduled || s.schedule_pending > 0 && s.event.is_some() && !s.live_scene {
            self.scheduled_transport(ui);
        } else if let Some(name) = &s.event
            && s.duration_ms == 0
            && !s.live_scene
            && !self.held.active()
        {
            if Icon::Stop.compact(ui, self.lang.t("stop"), true).clicked() {
                self.stream.cancel_pending_output();
                self.player.stop();
            }
            ui.strong(name);
            progress(ui, s.event_elapsed_ms, s.event_duration_ms);
        } else if self.held.active() {
            if Icon::Stop.compact(ui, self.lang.t("stop"), true).clicked() {
                self.stop_playback();
            }
            ui.strong(self.snapshot.event.as_ref().unwrap_or(&self.snapshot.scene));
            ui.weak(self.lang.t("scene-held"));
        } else {
            let (icon, label) = if s.paused {
                (Icon::Play, "resume")
            } else {
                (Icon::Pause, "pause")
            };
            if icon.compact(ui, self.lang.t(label), true).clicked() {
                if s.paused {
                    self.player.resume()
                } else {
                    self.player.pause()
                }
            }
            if Icon::Next.compact(ui, self.lang.t("next"), true).clicked() {
                self.player.next();
            }
            if Icon::Stop.compact(ui, self.lang.t("stop"), true).clicked() {
                self.stop_playback();
            }
            if Icon::Text.button(ui, self.lang.t("quick-text")).clicked() {
                self.quick_text.open_text();
            }
            let s = &self.snapshot;
            ui.strong(s.event.as_ref().unwrap_or(&s.scene));
            progress(ui, s.elapsed_ms, s.duration_ms);
        }
        if let Some(score) = self.live_match.score_status(&self.snapshot) {
            ui.strong(score);
        }
        ui.separator();
        if self.snapshot.source_kinds.iter().any(|k| k == audio::ID)
            && ui
                .button(self.lang.t(if self.audio.listening() {
                    "audio-active"
                } else {
                    "audio-input"
                }))
                .clicked()
        {
            self.audio.show();
        }
        if self.devices.live {
            let s = &self.snapshot;
            if s.starting_slot {
                ui.spinner();
                ui.label(self.lang.t("slot-starting"));
            } else if s.native_program && !s.uploading {
                ui.colored_label(crate::theme::accent(ui), self.lang.t("program-playing"))
                    .on_hover_text(self.lang.t("program-hint"));
            } else if s.native_text && !s.uploading {
                ui.colored_label(crate::theme::accent(ui), self.lang.t("native-playing"));
            } else if s.event.is_some()
                && !s.live_scene
                && !s.uploading
                && s.recalled_slot.is_none()
            {
                ui.colored_label(crate::theme::accent(ui), self.lang.t("live-alert"));
            } else if s.uploading && s.slot_count > 0 && !s.slots_confirmed {
                ui.spinner();
                if s.slot_writes == 0 {
                    ui.label(self.lang.t("slot-recall"));
                } else {
                    ui.label(format!(
                        "{}  {}/{}",
                        self.lang.t("slot-setup"),
                        s.sent,
                        s.slot_writes
                    ));
                    if let Some(state) = self.devices.uploading_slot() {
                        ui.label(format!(
                            "{} {} · {}%",
                            self.lang.t("scene-slot"),
                            state.slot,
                            state.sent * 100 / state.total.max(1)
                        ))
                        .on_hover_text(&s.scene);
                        if state.waiting {
                            ui.weak(self.lang.t("slots-waiting"));
                        }
                    }
                }
            } else if s.uploading {
                ui.spinner();
                ui.label(self.lang.t("uploading"));
            } else if let Some(slot) = s.recalled_slot {
                ui.colored_label(
                    crate::theme::accent(ui),
                    format!("{} {slot}", self.lang.t("slot-playing")),
                );
            } else if s.slots_active {
                ui.colored_label(crate::theme::accent(ui), self.lang.t("slots-active"))
                    .on_hover_text(self.lang.t("slot-timing"));
            } else {
                ui.colored_label(
                    crate::theme::accent(ui),
                    self.lang.sent(self.snapshot.sent, self.snapshot.native),
                );
            }
        } else {
            ui.weak(self.lang.t("preview-note"));
        }
        if let Some(msg) = self
            .snapshot
            .error
            .as_ref()
            .or_else(|| (!self.message.is_empty()).then_some(&self.message))
        {
            ui.colored_label(Color32::LIGHT_RED, msg);
        }
    }
}
