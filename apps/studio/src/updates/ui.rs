use super::{Editor, State, github, install};
use crate::theme;
use eframe::egui::{self, RichText, Ui};
use std::sync::atomic::Ordering;

impl Editor {
    pub(crate) fn updates_ui(&mut self, ui: &mut Ui) {
        let can_restart = self.can_restart();
        let lang = &self.lang;
        let updates = &mut self.updates;
        let busy = updates.busy();
        let options = &mut self.settings.defaults.updates;
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(concat!("Fay Pixel Studio   v", env!("CARGO_PKG_VERSION")));
            ui.hyperlink_to(lang.t("updates-open"), github::RELEASES);
        });
        ui.weak(lang.t("updates-hint"));
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .checkbox(&mut options.daily, lang.t("updates-auto"))
                .changed();
            if ui
                .add_enabled(
                    !busy,
                    egui::Checkbox::new(&mut options.previews, lang.t("updates-preview")),
                )
                .changed()
            {
                changed = true;
                options.skipped.clear();
                updates.check(ui.ctx(), options, true);
            }
        });
        if ui
            .add_enabled(!updates.busy(), egui::Button::new(lang.t("updates-check")))
            .clicked()
        {
            updates.check(ui.ctx(), options, true);
            changed = true;
        }
        match updates.state {
            State::Checking(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(lang.t("updates-checking"));
                });
            }
            State::Failed => {
                ui.colored_label(ui.visuals().error_fg_color, lang.t("updates-failed"));
            }
            State::Current => {
                ui.label(lang.t("updates-current"));
            }
            _ => {}
        }
        if let Some(release) = updates.release.as_ref() {
            ui.separator();
            let version = release.version.to_string();
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    theme::accent(ui),
                    RichText::new(format!("{}   v{version}", lang.t("updates-available"))).strong(),
                );
                if release.preview {
                    ui.weak(lang.t("updates-prerelease"));
                }
                ui.hyperlink_to(lang.t("updates-notes"), release.notes());
            });
            if let Some(package) = release.package.as_ref() {
                ui.weak(format!(
                    "{}   ·   {:.1} MiB",
                    package.name,
                    package.size as f64 / 1048576.
                ));
            }
            if let State::Downloading(progress, _) = &updates.state {
                let total = release.package.as_ref().map_or(1, |a| a.size);
                let current = progress.bytes.load(Ordering::Relaxed);
                ui.label(lang.t("updates-download"));
                ui.add(egui::ProgressBar::new(current as f32 / total as f32).show_percentage());
                if ui.button(lang.t("cancel")).clicked() {
                    progress.cancelled.store(true, Ordering::Relaxed);
                    updates.state = State::Cancelled;
                }
            } else {
                let portable = *updates
                    .portable
                    .get_or_insert_with(|| install::root().is_ok());
                if !portable || release.package.is_none() {
                    ui.weak(lang.t("updates-manual"));
                } else {
                    ui.label(lang.t("updates-restart"));
                    if !can_restart {
                        ui.weak(lang.t("updates-busy"));
                    }
                    match updates.state {
                        State::Refused => {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                lang.t("updates-refused"),
                            );
                        }
                        State::SaveFailed(_) => {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                lang.t(if can_restart {
                                    "updates-save"
                                } else {
                                    "updates-ready"
                                }),
                            );
                        }
                        State::Cancelled => {
                            ui.weak(lang.t("updates-cancelled"));
                        }
                        _ => {}
                    }
                    ui.horizontal_wrapped(|ui| {
                        let retry = matches!(updates.state, State::SaveFailed(_));
                        if ui
                            .add_enabled(can_restart, egui::Button::new(lang.t("updates-install")))
                            .clicked()
                        {
                            if retry {
                                if let State::SaveFailed(data) = std::mem::take(&mut updates.state)
                                {
                                    updates.state = State::Ready(data);
                                }
                            } else {
                                updates.download(ui.ctx(), lang.t("updates-error"));
                            }
                        }
                        if retry && ui.button(lang.t("cancel")).clicked() {
                            updates.state = State::Cancelled;
                        }
                    });
                }
                if !updates.busy()
                    && options.skipped != version
                    && ui.small_button(lang.t("updates-skip")).clicked()
                {
                    options.skipped = version;
                    updates.notify = false;
                    changed = true;
                }
            }
        }
        if changed {
            self.settings.mark_dirty();
        }
    }
}
