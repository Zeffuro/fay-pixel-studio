use super::{Editor, Project, wall};
use crate::{
    Preferences,
    i18n::I18n,
    theme::{self, Theme},
};
use anyhow::{Result, ensure};
use eframe::egui::{self, Ui};
use pixel_bk_light::ble;
use pixel_outputs::Panel;
mod choices;
use choices::Choices;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Welcome,
    Display,
    Scenes,
    Plugins,
    Options,
    Review,
}

const STEPS: &[(Page, &str)] = &[
    (Page::Welcome, "setup-title"),
    (Page::Display, "setup-display"),
    (Page::Scenes, "setup-scenes"),
    (Page::Plugins, "setup-plugins"),
    (Page::Options, "setup-options"),
    (Page::Review, "setup-review"),
];

enum Action {
    Skip,
    Save,
    Play,
}

pub(super) struct Wizard {
    page: Page,
    lang: I18n,
    theme: Theme,
    choices: Choices,
    panel: Option<Panel>,
    bluetooth: bool,
    scanned: bool,
    verified: Option<String>,
    error: Option<String>,
    check: Option<JoinHandle<Result<()>>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Wizard {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(check) = self.check.take() {
            let _ = check.join();
        }
    }
}

impl Wizard {
    fn testing(&self) -> bool {
        self.check.is_some()
    }

    fn welcome(&mut self, ui: &mut Ui) {
        ui.label(self.lang.t("setup-intro"));
        ui.add_space(8.);
        let before = self.lang.choice;
        ui.horizontal_wrapped(|ui| {
            ui.label(self.lang.t("language"));
            self.lang.picker(ui);
        });
        if before != self.lang.choice {
            self.lang.install_fonts(ui.ctx());
        }
        ui.weak(self.lang.t("settings-language"));
        ui.horizontal_wrapped(|ui| {
            ui.label(self.lang.t("settings-theme"));
            self.theme.picker(ui, &self.lang);
        });
    }

    fn display(&mut self, ui: &mut Ui, editor: &mut Editor) {
        let t = |key| self.lang.t(key);
        let Some(panel) = &mut self.panel else {
            ui.label(t("setup-keep"));
            ui.weak(t("setup-advanced"));
            return;
        };
        let address = &editor.doc.panels[0].address;
        let keep = if address.is_empty() {
            t("setup-preview")
        } else {
            t("setup-keep")
        };
        ui.radio_value(&mut self.bluetooth, false, keep);
        ui.radio_value(&mut self.bluetooth, true, t("setup-bluetooth"));
        if self.bluetooth {
            ui.label(t("setup-hint"));
            wall::dimensions(ui, panel);
            if wall::bluetooth(ui, &self.lang, panel, &editor.devices.devices) {
                self.error = None;
                self.scanned = true;
                editor.message.clear();
                editor.devices.devices.clear();
                editor.devices.scan = Some(thread::spawn(ble::scan));
            }
            if self.scanned && editor.devices.scan.is_none() && editor.devices.devices.is_empty() {
                ui.weak(t("setup-empty"));
                if editor.message != t("no-devices") {
                    ui.label(&editor.message);
                }
            }
            let id = panel.address.trim();
            if self.verified.as_deref() != Some(id) {
                self.verified = None;
            }
            if ui
                .add_enabled(
                    !id.is_empty() && !editor.busy(),
                    egui::Button::new(t("setup-test")),
                )
                .clicked()
            {
                self.error = None;
                self.verified = None;
                let id = id.to_owned();
                let transfer = editor.devices.startup.transfer;
                let cancel = self.cancel.clone();
                self.check = Some(thread::spawn(move || {
                    ble::check_connection(&id, transfer, &cancel)
                }));
            }
            if self.verified.is_some() {
                ui.colored_label(theme::accent(ui), t("setup-tested"));
            } else {
                ui.weak(t("setup-check"));
            }
            ui.weak(t("setup-profile"));
        }
        ui.weak(t("setup-advanced"));
    }

    fn review(&self, ui: &mut Ui, editor: &Editor) {
        let t = |key| self.lang.t(key);
        ui.label(t("setup-review-hint"));
        self.choices.review(ui, editor, &self.lang);
        if self.bluetooth
            && let Some(panel) = &self.panel
        {
            ui.separator();
            ui.strong(format!(
                "{}   {} × {}",
                panel.address.trim(),
                panel.width,
                panel.height
            ));
            if editor.devices.startup.capacity(&panel.address) == 0 {
                ui.label(t("setup-memory"));
            } else {
                ui.label(t("slot-requirements"));
            }
            if !self.choices.sample && editor.doc.playlist().items.is_empty() {
                ui.weak(t("setup-blank"));
            }
        } else {
            ui.strong(t(
                if editor.doc.panels.iter().all(|p| p.address.is_empty()) {
                    "setup-preview"
                } else {
                    "setup-keep"
                },
            ));
        }
    }

    fn offer_preset(&self, editor: &Editor) -> bool {
        let panel = if self.bluetooth {
            self.panel.as_ref()
        } else {
            editor
                .doc
                .panels
                .first()
                .filter(|_| editor.doc.panels.len() == 1)
        };
        panel.is_some_and(|p| (p.width, p.height) == (64, 16))
    }

    fn show(&mut self, ui: &mut Ui, editor: &mut Editor, first: bool) -> Option<Action> {
        if self.check.as_ref().is_some_and(JoinHandle::is_finished) {
            match self.check.take().unwrap().join() {
                Ok(Ok(())) => {
                    self.verified = self.panel.as_ref().map(|p| p.address.trim().to_owned())
                }
                Ok(Err(err)) => self.error = Some(format!("{err:#}")),
                Err(_) => self.error = Some(self.lang.t("error")),
            }
        }
        let index = STEPS
            .iter()
            .position(|(page, _)| *page == self.page)
            .unwrap();
        let step = index + 1;
        let key = STEPS[index].1;
        ui.horizontal_wrapped(|ui| {
            ui.image((editor.logo.id(), egui::vec2(28., 28.)));
            ui.heading(self.lang.t(key));
            ui.weak(format!("{step} / {}", STEPS.len()));
        });
        ui.add(egui::ProgressBar::new(step as f32 / STEPS.len() as f32).desired_height(4.));
        ui.add_space(6.);
        let mut action = None;
        let blocked = editor.busy() || self.testing() || editor.snapshot.playing;
        let body = (ui.ctx().content_rect().height() - 190.).clamp(100., 276.);
        egui::ScrollArea::vertical()
            .id_salt(index)
            .max_height(body)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(!blocked, |ui| match self.page {
                    Page::Welcome => self.welcome(ui),
                    Page::Display => self.display(ui, editor),
                    Page::Scenes => self.choices.scenes(ui, editor, &self.lang),
                    Page::Plugins => {
                        self.choices
                            .plugins(ui, &self.lang, editor.live_match.options.enabled)
                    }
                    Page::Options => {
                        self.choices
                            .options(ui, editor, &self.lang, self.offer_preset(editor))
                    }
                    Page::Review => self.review(ui, editor),
                });
                let t = |key| self.lang.t(key);
                if editor.snapshot.playing {
                    ui.weak(t("wall-stop"));
                } else if editor.busy() || self.testing() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(t(if self.testing() {
                            "connecting"
                        } else {
                            "scanning"
                        }));
                    });
                }
                if let Some(err) = &self.error {
                    ui.colored_label(ui.visuals().error_fg_color, err);
                }
            });
        let t = |key| self.lang.t(key);
        ui.separator();
        let testing = self.testing();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !testing,
                    egui::Button::new(t(if first { "setup-skip" } else { "cancel" })),
                )
                .clicked()
            {
                action = Some(Action::Skip);
            }
            ui.add_enabled_ui(!blocked && !testing && !editor.busy(), |ui| {
                let current = self.page;
                if current != Page::Welcome && ui.button(t("setup-back")).clicked() {
                    self.error = None;
                    self.page = STEPS[index - 1].0;
                }
                if current == Page::Review {
                    let playable = self.bluetooth
                        && (self.choices.sample || !editor.doc.playlist().items.is_empty())
                        && self
                            .panel
                            .as_ref()
                            .is_some_and(|p| editor.devices.startup.capacity(&p.address) == 0)
                        && !editor.devices.startup.north_pole_slots;
                    if ui
                        .add(egui::Button::new(t("setup-finish")).selected(!playable))
                        .clicked()
                    {
                        action = Some(Action::Save);
                    }
                    if playable
                        && ui
                            .add(egui::Button::new(t("setup-play")).selected(true))
                            .clicked()
                    {
                        action = Some(Action::Play);
                    }
                } else {
                    let ready = current == Page::Welcome
                        || !self.bluetooth
                        || self
                            .panel
                            .as_ref()
                            .is_some_and(|p| !p.address.trim().is_empty());
                    if ui
                        .add_enabled(ready, egui::Button::new(t("next")).selected(true))
                        .clicked()
                    {
                        self.page = STEPS[index + 1].0;
                        self.error = None;
                    }
                }
            });
        });
        action
    }
}

fn configured(
    project: &Project,
    panel: Option<&Panel>,
    sample: Option<Project>,
) -> Result<Project> {
    let mut next = if let Some(sample) = sample {
        ensure!(
            *project == Project::default(),
            "Profile changed during setup"
        );
        sample
    } else {
        project.clone()
    };
    if let Some(panel) = panel {
        ensure!(
            next.panels.len() == 1 && !panel.address.trim().is_empty(),
            "Invalid display"
        );
        next.panels[0] = panel.clone();
        next.panels[0].address = panel.address.trim().to_owned();
        wall::output_wall(&next)?;
    }
    Ok(next)
}

impl Editor {
    pub fn can_run_setup(&self) -> bool {
        !self.snapshot.playing && self.setup_blocker().is_none()
    }

    pub(crate) fn setup_blocker(&self) -> Option<&'static str> {
        if !self.profiles.managed || !self.profiles.owns_lock() {
            Some("setup-profile-required")
        } else if self.video.busy() {
            Some("video-busy")
        } else if self.pixels.is_some()
            || self.pending.is_some()
            || self.profiles.editing()
            || self.dialog.is_some()
            || self.quick_text.open
            || self.media_prompt.is_some()
        {
            Some("setup-finish-edits")
        } else if self.busy() || self.closing {
            Some("settings-in-use")
        } else {
            None
        }
    }

    pub fn start_setup(&mut self, first: bool) {
        if !first {
            self.scheduler.stop_waiting();
            self.stream.cancel_pending_output();
            self.player.stop();
        }
        let defaults = &self.settings.defaults;
        let panel = match self.doc.panels.as_slice() {
            [panel] if matches!((panel.width, panel.height), (64, 16) | (32, 32)) => {
                Some(panel.clone())
            }
            _ => None,
        };
        self.devices.setup = Some(Wizard {
            page: Page::Welcome,
            lang: I18n::new(self.lang.choice),
            theme: defaults.theme.clone(),
            choices: Choices::new(self, first),
            panel,
            bluetooth: false,
            scanned: false,
            verified: None,
            error: None,
            check: None,
            cancel: Arc::default(),
        });
    }

    pub fn setup_window(&mut self, ui: &mut Ui, prefs: &mut Preferences) -> bool {
        if self.devices.setup.is_some() && self.player.status().playing {
            egui::Modal::new("setup-stopping".into()).show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(self.lang.t("setup-stop"));
                    if ui.button(self.lang.t("cancel")).clicked() {
                        self.devices.setup = None;
                    }
                });
            });
            return true;
        }
        let Some(mut wizard) = self.devices.setup.take() else {
            return false;
        };
        let response = egui::Modal::new("setup".into()).show(ui.ctx(), |ui| {
            let size = ui.ctx().content_rect().size();
            ui.set_width((size.x - 64.).clamp(240., 530.));
            ui.set_height((size.y - 190.).clamp(100., 276.) + 110.);
            ui.spacing_mut().item_spacing = egui::vec2(8., 7.);
            ui.spacing_mut().button_padding = egui::vec2(11., 6.);
            wizard.show(ui, self, prefs.setup_pending)
        });
        if let Some(action) = response.inner {
            match self.finish_setup(ui.ctx(), prefs, &wizard, action) {
                Ok(()) => {
                    ui.ctx().request_repaint();
                    return true;
                }
                Err(err) => wizard.error = Some(format!("{err:#}")),
            }
        }
        self.devices.setup = Some(wizard);
        true
    }

    fn finish_setup(
        &mut self,
        ctx: &egui::Context,
        prefs: &mut Preferences,
        wizard: &Wizard,
        action: Action,
    ) -> Result<()> {
        if !matches!(action, Action::Skip) {
            let panel = wizard.panel.as_ref().filter(|_| wizard.bluetooth);
            let sample = wizard
                .choices
                .sample
                .then(crate::startup::north_pole)
                .transpose()?;
            let mut next = configured(&self.doc, panel, sample)?;
            let starter = wizard.choices.insert(self, &mut next, &wizard.lang)?;
            if matches!(action, Action::Play) {
                next.sequence()?;
            }
            if next != self.doc {
                self.profiles.flush(&next, &mut self.saved)?;
                self.history.push(std::mem::replace(&mut self.doc, next));
                self.future.clear();
                self.preview.clear();
                if wizard.choices.sample {
                    self.select(0);
                    if prefs.scenes_active() {
                        self.show_scenes();
                    }
                } else if let Some(id) = starter {
                    self.select_library(id);
                    prefs.activate(crate::Tab::Scenes);
                }
                self.focus = Some(crate::Tab::Stage);
            }
            self.lang.choice = wizard.lang.choice;
            prefs.language = self.lang.choice;
            prefs.localize(&self.lang);
            self.settings.defaults.theme = wizard.theme.clone();
            wizard.choices.apply(self, prefs);
            if wizard.offer_preset(self) && (wizard.choices.preset || prefs.setup_pending) {
                self.preview.leds.spacing = if wizard.choices.preset {
                    crate::preview::led::Spacing::bk_light()
                } else {
                    crate::preview::led::Spacing::classic()
                };
                prefs.spacing = self.preview.leds.spacing;
            }
            if wizard.bluetooth {
                self.message = self.lang.t("setup-ready");
            }
        }
        self.lang.install_fonts(ctx);
        self.settings.defaults.theme.apply(ctx);
        if !prefs.setup_pending && matches!(action, Action::Skip) {
            return Ok(());
        }
        prefs.setup_pending = false;
        if let Err(error) = prefs.save() {
            self.message = format!("{error:#}");
            return Ok(());
        }
        if matches!(action, Action::Play) {
            self.play_on_display();
        }
        #[cfg(windows)]
        if !matches!(action, Action::Skip)
            && let Err(error) = wizard.choices.sign_in.save()
        {
            self.message = format!("{} {error}", self.lang.t("settings-signin-error"));
        }
        Ok(())
    }
}

#[cfg(test)]
fn sample_project() -> Result<Project> {
    Project::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../projects/north-pole/north-pole.json"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_and_sample_never_inherit_a_real_address() -> Result<()> {
        let blank = Project::default();
        assert_eq!(configured(&blank, None, None)?, blank);
        let sample = configured(&blank, None, Some(sample_project()?))?;
        assert_eq!(sample.playlist().items.len(), 6);
        assert!(sample.panels[0].address.is_empty());
        assert!(configured(&sample, None, Some(sample_project()?)).is_err());
        Ok(())
    }

    #[test]
    fn setup_checks_panel_size_and_preserves_existing_cues() -> Result<()> {
        let project = sample_project()?;
        let mut panel = project.panels[0].clone();
        panel.address = "  demo  ".into();
        panel.width = 32;
        panel.height = 32;
        let next = configured(&project, Some(&panel), None)?;
        assert_eq!(next.panels[0].address, "demo");
        assert_eq!(next.playlists, project.playlists);
        assert!(project.panels[0].address.is_empty());
        panel.width = 48;
        assert!(configured(&project, Some(&panel), None).is_err());
        panel.address.clear();
        assert!(configured(&project, Some(&panel), None).is_err());
        Ok(())
    }
}
