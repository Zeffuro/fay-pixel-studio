use super::{BUILTINS, Book, Current, GROUPS, I18n, Style, Ui, Wording, egui};
use crate::inspector;

pub(in crate::settings) struct Picker {
    index: usize,
    name: String,
    groups: [bool; 4],
    wording: Wording,
    confirm: Option<String>,
    notice: Option<&'static str>,
    export_error: Option<String>,
}

impl Default for Picker {
    fn default() -> Self {
        Self {
            index: 0,
            name: String::new(),
            groups: [true; 4],
            wording: Wording::default(),
            confirm: None,
            notice: None,
            export_error: None,
        }
    }
}

fn label(lang: &I18n, index: usize) -> String {
    match index {
        1 => lang.t("styles-calm"),
        3 => lang.t("styles-contrast"),
        _ => BUILTINS[index].0.to_owned(),
    }
}

impl Book {
    pub(super) fn valid_name(&self, name: &str) -> bool {
        let name = name.trim().to_lowercase();
        !name.is_empty()
            && name.chars().count() <= 64
            && !name.chars().any(char::is_control)
            && !BUILTINS
                .iter()
                .map(|b| b.0)
                .chain(["Rustig", "Hoog contrast"])
                .chain(self.0.keys().map(String::as_str))
                .any(|s| s.to_lowercase() == name)
    }

    pub(super) fn insert(&mut self, name: &str, style: Style) -> bool {
        let name = name.trim();
        if self.0.len() >= 32 || !self.valid_name(name) {
            return false;
        }
        self.0.insert(name.into(), style);
        if ron::to_string(self).is_ok_and(|s| s.len() <= 1024 * 1024) {
            return true;
        }
        self.0.remove(name);
        false
    }
}

impl Picker {
    pub(super) fn select_saved(&mut self, book: &Book, name: &str) {
        self.index = BUILTINS.len() + book.0.keys().take_while(|key| key.as_str() < name).count();
        self.wording = Wording::default();
        self.confirm = None;
        self.notice = None;
        self.export_error = None;
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, current: &mut Current<'_>) -> bool {
        let lang = current.lang;
        let t = |key| lang.t(key);
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(t("settings-styles"));
            if ui.button(t("pack-import")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(t("settings-styles"), &["faystyle"])
                    .pick_file()
            {
                match current.defaults.styles.read_style(&path) {
                    Ok(name) => {
                        self.select_saved(&current.defaults.styles, &name);
                        changed = true;
                    }
                    Err(err) => self.export_error = Some(err.to_string()),
                }
            }
        });
        ui.weak(t("styles-hint"));
        let names: Vec<_> = (0..BUILTINS.len())
            .map(|i| label(lang, i))
            .chain(current.defaults.styles.0.keys().cloned())
            .collect();
        self.index = self.index.min(names.len() - 1);
        let old = self.index;
        if let Some(index) = inspector::stepper(ui, lang, Some(old), names.len(), |ui, width| {
            egui::ComboBox::from_id_salt("named-style")
                .width(width)
                .truncate()
                .selected_text(&names[old])
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        if i == BUILTINS.len() {
                            ui.separator();
                        }
                        ui.selectable_value(&mut self.index, i, name);
                    }
                });
        }) {
            self.index = index;
        }
        if self.index != old {
            self.confirm = None;
            self.notice = None;
            self.export_error = None;
            self.wording = Wording::default();
        }
        let custom = self.index >= BUILTINS.len();
        let name = &names[self.index];
        ui.horizontal_wrapped(|ui| {
            for (group, key) in self.groups.iter_mut().zip(GROUPS) {
                ui.checkbox(group, t(key));
            }
        });
        if custom && self.groups[2] && !current.defaults.styles.0[name].visuals_only {
            ui.checkbox(&mut self.wording.stream, t("styles-templates"));
        }
        if custom && self.groups[3] && current.defaults.styles.0[name].match_messages.is_some() {
            ui.checkbox(&mut self.wording.football, t("styles-match-templates"));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.groups.contains(&true),
                    egui::Button::new(t("styles-apply")),
                )
                .clicked()
            {
                let style = if custom {
                    current.defaults.styles.0[name].clone()
                } else {
                    let mut style = current.capture();
                    style.recolor(self.index);
                    style
                };
                current.apply(&style, self.groups, &self.wording);
                self.wording = Wording::default();
                self.confirm = None;
                self.notice = Some("styles-done");
                changed = true;
            }
            if custom {
                if ui.button(t("art-export")).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(t("settings-styles"), &["faystyle"])
                        .set_file_name(super::portable::filename(name))
                        .save_file()
                {
                    self.export_error =
                        super::portable::export(&current.defaults.styles.0[name], &path)
                            .err()
                            .map(|error| error.to_string());
                    self.notice = self.export_error.is_none().then_some("pack-saved");
                }
                if self.confirm.as_ref() == Some(name) {
                    if ui.button(t("styles-confirm")).clicked() {
                        current.defaults.styles.0.remove(name);
                        self.index = 0;
                        self.wording = Wording::default();
                        self.confirm = None;
                        self.notice = None;
                        self.export_error = None;
                        changed = true;
                    }
                    if ui.button(t("cancel")).clicked() {
                        self.confirm = None;
                    }
                } else if ui.button(t("styles-remove")).clicked() {
                    self.confirm = Some(name.clone());
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.name)
                    .desired_width(200.)
                    .char_limit(64)
                    .hint_text(t("styles-name")),
            );
            if edit.changed() {
                self.notice = None;
            }
            let valid = current.defaults.styles.valid_name(&self.name);
            if ui
                .add_enabled(valid, egui::Button::new(t("styles-save")))
                .on_hover_text(t("styles-save-hint"))
                .clicked()
            {
                let style = current.capture();
                if current.defaults.styles.insert(&self.name, style) {
                    let name = std::mem::take(&mut self.name);
                    self.select_saved(&current.defaults.styles, name.trim());
                    self.notice = Some("styles-saved");
                    changed = true;
                } else {
                    self.notice = Some("styles-limit");
                }
            }
            if !valid && !self.name.trim().is_empty() {
                ui.weak(t("styles-unique"));
            }
        });
        if let Some(key) = self.notice {
            ui.weak(t(key));
        }
        if let Some(error) = &self.export_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        changed
    }
}
