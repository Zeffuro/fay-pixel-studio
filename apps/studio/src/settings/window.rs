use super::{Category, Editor, I18n, Preferences, Settings, Ui, egui, theme};
use crate::placement;
use egui::{Key, Modifiers, ViewportClass, ViewportCommand, ViewportId, vec2};
use fluent_bundle::FluentArgs;

pub(super) fn spacing(ui: &mut Ui) {
    ui.spacing_mut().item_spacing = vec2(8., 8.);
    ui.spacing_mut().button_padding = vec2(10., 5.);
    ui.spacing_mut().interact_size.y = 25.;
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Destination(super::Category, super::Setting);

impl Destination {
    pub(crate) fn label(self, lang: &crate::I18n) -> String {
        format!("{}  ›  {}", lang.t(self.0.title()), lang.t(self.1.text().0))
    }
}

impl Settings {
    pub(crate) fn destinations(
        &mut self,
        lang: &crate::I18n,
    ) -> impl Iterator<Item = (Destination, &str)> {
        self.search_index(lang)
            .iter()
            .map(|(category, setting, terms)| (Destination(*category, *setting), terms.as_str()))
    }

    pub(crate) fn show_destination(&mut self, destination: Destination) {
        self.category = destination.0;
        self.query.clear();
        self.show();
        self.scroll_to = Some(destination.1);
    }

    pub fn show_updates(&mut self) {
        self.category = super::Category::Updates;
        self.query.clear();
        self.show();
    }

    pub fn show(&mut self) {
        self.scroll_to = None;
        #[cfg(windows)]
        {
            self.sign_in = crate::signin::Options::load();
        }
        self.open = true;
        self.focus_search = true;
    }

    pub fn dismiss(&mut self) {
        self.open = false;
        self.focus_search = false;
        self.query.clear();
    }

    fn search(&mut self, ui: &mut Ui, lang: &I18n, focus: bool) -> bool {
        let mut reset_scroll = focus;
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let clear = ui
                    .add_enabled(
                        !self.query.is_empty(),
                        egui::Button::new(lang.t("settings-clear")),
                    )
                    .clicked();
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.query)
                        .hint_text(lang.t("settings-search"))
                        .char_limit(128)
                        .desired_width(f32::INFINITY),
                );
                if clear {
                    self.query.clear();
                }
                if focus || clear {
                    search.request_focus();
                }
                reset_scroll |= search.changed() || clear;
            },
        );
        if !self.query.trim().is_empty() {
            return reset_scroll;
        }
        if ui.available_height() < 280. && ui.available_width() < 740. {
            egui::ComboBox::from_id_salt("settings-category")
                .selected_text(lang.t(self.category.title()))
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for category in Category::ALL {
                        reset_scroll |= ui
                            .selectable_value(
                                &mut self.category,
                                category,
                                lang.t(category.title()),
                            )
                            .changed();
                    }
                });
        } else {
            ui.horizontal_wrapped(|ui| {
                for category in Category::ALL {
                    reset_scroll |= theme::tab_value(
                        ui,
                        &mut self.category,
                        category,
                        lang.t(category.title()),
                    )
                    .changed();
                }
            });
        }
        reset_scroll
    }

    fn escape(&mut self) {
        if self.query.is_empty() {
            self.dismiss();
        } else {
            self.query.clear();
        }
    }
}

impl Editor {
    pub fn settings_window(&mut self, ui: &mut Ui, frame: &eframe::Frame, prefs: &mut Preferences) {
        if ui.memory(|m| m.top_modal_layer().is_none())
            && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::Comma))
        {
            self.settings.show();
        }
        let mut dragging = false;
        if self.settings.open {
            let id = ViewportId::from_hash_of("studio-settings");
            let bounds = if self.settings.focus_search {
                placement::settings_bounds(frame, ui.pixels_per_point())
            } else {
                None
            };
            let mut builder = egui::ViewportBuilder::default()
                .with_title(self.lang.t("settings"))
                .with_min_inner_size(placement::SETTINGS_MIN);
            if !ui.input(|i| i.raw.viewports.contains_key(&id)) {
                builder = if let Some(bounds) = bounds {
                    builder
                        .with_position(bounds.min / ui.pixels_per_point())
                        .with_inner_size(bounds.size() / ui.pixels_per_point())
                } else {
                    builder.with_inner_size(placement::SETTINGS_SIZE)
                };
            }
            ui.ctx().show_viewport_immediate(id, builder, |ui, class| {
                let native = class == ViewportClass::Immediate;
                if native && ui.input(|i| i.viewport().close_requested()) {
                    self.settings.dismiss();
                    return;
                }
                let focus = std::mem::take(&mut self.settings.focus_search);
                if focus && native {
                    ui.ctx()
                        .send_viewport_cmd(ViewportCommand::Minimized(false));
                    if let Some(bounds) = bounds {
                        // The child can initially be on a monitor with a different scale.
                        ui.ctx().send_viewport_cmd(ViewportCommand::OuterPosition(
                            bounds.min / ui.pixels_per_point(),
                        ));
                    }
                    ui.ctx().send_viewport_cmd(ViewportCommand::Focus);
                }
                dragging = ui.input(|i| i.pointer.any_down());
                egui::CentralPanel::default()
                    .show(ui, |ui| self.settings_contents(ui, prefs, focus));
            });
            if !self.settings.open {
                ui.ctx().request_repaint();
            }
        }
        if self.settings.dirty && (!self.settings.open || !dragging) {
            self.save_settings(prefs);
            if !self.settings.open
                && let Some(error) = &self.settings.error
            {
                self.message.clone_from(error);
            }
        }
    }

    fn settings_contents(&mut self, ui: &mut Ui, prefs: &mut Preferences, mut focus: bool) {
        spacing(ui);
        if !egui::Popup::is_any_open(ui.ctx()) && ui.memory(|m| m.top_modal_layer().is_none()) {
            focus |= ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F));
            if ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.settings.escape();
                if !self.settings.open {
                    return;
                }
                focus = true;
            }
        }
        let reset_scroll = self.settings.search(ui, &self.lang, focus);
        let results = self.settings.results(&self.lang);
        let destination = self.settings.scroll_to.take();
        let searching = !self.settings.query.trim().is_empty();
        if !searching && self.settings.category == super::Category::General {
            let blocked = self.setup_blocker();
            let label = if self.player.status().playing && blocked.is_none() {
                "setup-stop"
            } else {
                "setup-open"
            };
            if ui
                .add_enabled(blocked.is_none(), egui::Button::new(self.lang.t(label)))
                .clicked()
            {
                self.settings.dismiss();
                self.start_setup(false);
                return;
            }
            if let Some(reason) = blocked {
                ui.weak(self.lang.t(reason));
            }
        }
        if searching {
            let mut args = FluentArgs::new();
            args.set("count", results.len());
            ui.weak(self.lang.format("settings-results", Some(&args)));
        }
        if let Some(error) = &self.settings.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            if results.is_empty() {
                ui.add_space(18.);
                ui.vertical_centered(|ui| {
                    ui.strong(self.lang.t("settings-empty"));
                    ui.weak(self.lang.t("settings-try"));
                });
            }
            let mut last = None;
            for (category, setting) in results {
                if last.is_some() {
                    ui.separator();
                }
                if searching && last != Some(category) {
                    ui.colored_label(theme::accent(ui), self.lang.t(category.title()));
                }
                last = Some(category);
                let row = ui.push_id(setting, |ui| self.setting_row(ui, prefs, setting));
                if destination == Some(setting) {
                    row.response.scroll_to_me(Some(egui::Align::Min));
                }
            }
        });
    }
}

#[test]
fn escape_clears_search_before_dismissal_and_reopen_preserves_category_and_pending_edits() {
    let mut settings = Settings {
        category: super::Category::Displays,
        ..Default::default()
    };
    assert!(!settings.open);
    settings.show();
    settings.query = "sync".into();
    settings.mark_dirty();
    settings.escape();
    assert!(settings.open && settings.query.is_empty());
    settings.escape();
    assert!(!settings.open && settings.dirty);
    settings.show();
    assert!(settings.focus_search && settings.category == super::Category::Displays);
    settings.query = "slot".into();
    settings.dismiss();
    assert!(settings.query.is_empty() && !settings.focus_search);
}

#[test]
fn translated_search_and_categories_leave_room_for_results() {
    let ctx = egui::Context::default();
    let mut settings = Settings::default();
    for choice in crate::i18n::Language::ALL {
        let lang = crate::I18n::new(choice);
        for height in [224., 500.] {
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(304.);
                ui.set_max_height(height);
                spacing(ui);
                settings.search(ui, &lang, false);
                assert!(
                    ui.available_height() >= height * 0.55,
                    "{choice:?} {height} remaining {}",
                    ui.available_height()
                );
                assert!(ui.min_rect().width() <= 305.);
            });
        }
    }
}
