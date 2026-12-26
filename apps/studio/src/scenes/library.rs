use crate::{Editor, i18n::I18n};
use eframe::egui::{self, Ui};
use pixel_show::{Project, SceneLibrary};

#[derive(Clone, Default, PartialEq)]
enum Folder {
    #[default]
    All,
    Loose,
    Named(String),
}

#[derive(Clone, Default, PartialEq)]
struct Filter {
    query: String,
    favorites: bool,
    folder: Folder,
}

#[derive(Clone)]
enum Edit {
    New,
    Rename(String),
    Delete(String),
}

#[derive(Clone)]
enum Change {
    Star(String),
    Move(String, Option<String>),
}

#[derive(Clone, Default)]
pub(super) struct Browser {
    filter: Filter,
    selected: Option<String>,
    edit: Option<Edit>,
    draft: String,
    change: Option<Change>,
}

impl Browser {
    fn key(ui: &Ui, editor: &Editor) -> egui::Id {
        ui.make_persistent_id(("scene-browser", &editor.path, editor.profiles.title()))
    }

    pub(super) fn load(ui: &Ui, editor: &Editor) -> Self {
        let key = Self::key(ui, editor);
        let mut browser = ui.data(|d| d.get_temp::<Self>(key)).unwrap_or_default();
        let library = &editor.doc.scene_library;
        if let Folder::Named(name) = &browser.filter.folder
            && !library.folders.contains(name)
        {
            browser.filter.folder = Folder::All;
        }
        if let Some(Edit::Rename(name) | Edit::Delete(name)) = &browser.edit
            && !library.folders.contains(name)
        {
            browser.edit = None;
        }
        browser
    }

    pub(super) fn created(&mut self, editor: &mut Editor) {
        self.filter.query.clear();
        self.filter.favorites = false;
        if let Folder::Named(folder) = &self.filter.folder
            && let Some(id) = editor.scene_id().map(str::to_owned)
        {
            editor
                .doc
                .scene_library
                .assignments
                .insert(id, folder.clone());
        }
    }

    pub(super) fn store(mut self, ui: &Ui, editor: &mut Editor) {
        self.selected = editor.scene_id().map(str::to_owned);
        self.apply_change(&mut editor.doc.scene_library);
        let key = Self::key(ui, editor);
        ui.data_mut(|d| d.insert_temp(key, self));
    }

    fn apply_change(&mut self, library: &mut SceneLibrary) {
        match self.change.take() {
            Some(Change::Star(id)) => {
                if !library.favorites.remove(&id) {
                    library.favorites.insert(id);
                }
            }
            Some(Change::Move(id, Some(folder))) => {
                library.assignments.insert(id, folder);
            }
            Some(Change::Move(id, None)) => {
                library.assignments.remove(&id);
            }
            None => {}
        }
    }

    pub(super) fn filtered<'a>(&self, doc: &Project, ids: &[&'a str]) -> Vec<&'a str> {
        let library = &doc.scene_library;
        let query = self.filter.query.trim().to_lowercase();
        ids.iter()
            .copied()
            .filter(|&id| {
                let folder = library.assignments.get(id);
                let included = match &self.filter.folder {
                    Folder::All => true,
                    Folder::Loose => folder.is_none(),
                    Folder::Named(name) => folder == Some(name),
                };
                included
                    && (!self.filter.favorites || library.favorites.contains(id))
                    && (query.is_empty()
                        || doc.scenes[id].name.to_lowercase().contains(&query)
                        || id.to_lowercase().contains(&query)
                        || folder.is_some_and(|s| s.to_lowercase().contains(&query)))
            })
            .collect()
    }

    pub(super) fn star(&mut self, ui: &mut Ui, lang: &I18n, library: &SceneLibrary, id: &str) {
        let favorite = library.favorites.contains(id);
        if ui
            .add_sized(
                [26., 24.],
                egui::Button::selectable(favorite, if favorite { "★" } else { "☆" }),
            )
            .on_hover_text(lang.t(if favorite {
                "library-unstar"
            } else {
                "library-star"
            }))
            .clicked()
        {
            self.change = Some(Change::Star(id.into()));
        }
    }

    pub(super) fn move_menu(&mut self, ui: &mut Ui, lang: &I18n, library: &SceneLibrary, id: &str) {
        if library.folders.is_empty() {
            return;
        }
        let current = library.assignments.get(id);
        ui.menu_button(lang.t("library-move"), |ui| {
            if ui
                .selectable_label(current.is_none(), lang.t("library-loose"))
                .clicked()
            {
                self.change = Some(Change::Move(id.into(), None));
                ui.close();
            }
            egui::ScrollArea::vertical()
                .max_height(240.)
                .show(ui, |ui| {
                    for name in &library.folders {
                        if ui.selectable_label(current == Some(name), name).clicked() {
                            self.change = Some(Change::Move(id.into(), Some(name.clone())));
                            ui.close();
                        }
                    }
                });
        });
    }

    pub(super) fn controls(&mut self, ui: &mut Ui, editor: &mut Editor) -> bool {
        let before = self.filter.clone();
        if let Some(id) = editor.scene_id()
            && self.selected.as_deref() != Some(id)
            && self.filtered(&editor.doc, &[id]).is_empty()
        {
            self.filter = Filter::default();
        }
        let lang = &editor.lang;
        self.search(ui, lang);
        self.folders(ui, lang, &editor.doc, editor.scene_id());
        self.edit_folder(ui, lang, &mut editor.doc.scene_library);
        self.filter != before
    }

    fn search(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let width = (ui.available_width() - 72.).max(40.);
            ui.add(
                egui::TextEdit::singleline(&mut self.filter.query)
                    .hint_text(lang.t("library-search"))
                    .desired_width(width),
            );
            let favorites = &mut self.filter.favorites;
            if ui
                .add_sized([26., 24.], egui::Button::selectable(*favorites, "★"))
                .on_hover_text(lang.t("assets-favorites"))
                .clicked()
            {
                *favorites = !*favorites;
            }
            if ui
                .add_sized([26., 24.], egui::Button::new("×"))
                .on_hover_text(lang.t("library-reset"))
                .clicked()
            {
                self.filter = Filter::default();
            }
        });
    }

    fn folders(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project, selected: Option<&str>) {
        let library = &doc.scene_library;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let text = match &self.filter.folder {
                Folder::All => lang.t("library-all"),
                Folder::Loose => lang.t("library-loose"),
                Folder::Named(name) => name.clone(),
            };
            let button_width = (ui.available_width() * 0.4).min(105.);
            let width = (ui.available_width() - button_width - 4.).max(50.);
            ui.allocate_ui(egui::vec2(width, 24.), |ui| {
                egui::ComboBox::from_id_salt("scene-folder")
                    .selected_text(&text)
                    .width(width)
                    .truncate()
                    .show_ui(ui, |ui| {
                        let folder = &mut self.filter.folder;
                        ui.selectable_value(folder, Folder::All, lang.t("library-all"));
                        ui.selectable_value(folder, Folder::Loose, lang.t("library-loose"));
                        ui.separator();
                        for name in &library.folders {
                            ui.selectable_value(folder, Folder::Named(name.clone()), name);
                        }
                    })
                    .response
                    .on_hover_text(text);
            });
            let label = lang.t("library-folders");
            let menu = ui
                .add_sized([button_width, 24.], egui::Button::new(&label).truncate())
                .on_hover_text(label);
            egui::Popup::menu(&menu).show(|ui| {
                if let Some(id) = selected
                    && !library.folders.is_empty()
                {
                    ui.strong(&doc.scenes[id].name);
                    self.move_menu(ui, lang, library, id);
                    ui.separator();
                }
                if ui.button(lang.t("library-new")).clicked() {
                    self.draft.clear();
                    self.edit = Some(Edit::New);
                    ui.close();
                }
                if let Folder::Named(name) = &self.filter.folder {
                    ui.strong(name);
                    if ui.button(lang.t("library-rename")).clicked() {
                        self.draft.clone_from(name);
                        self.edit = Some(Edit::Rename(name.clone()));
                        ui.close();
                    }
                    if ui.button(lang.t("library-delete")).clicked() {
                        self.edit = Some(Edit::Delete(name.clone()));
                        ui.close();
                    }
                }
            });
        });
    }

    fn edit_folder(&mut self, ui: &mut Ui, lang: &I18n, library: &mut SceneLibrary) {
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let mut done = false;
        match edit {
            Edit::Delete(name) => {
                ui.strong(name);
                ui.label(lang.t("library-keep"));
                if ui.button(lang.t("library-delete")).clicked() {
                    library.remove_folder(name);
                    self.filter.folder = Folder::All;
                    done = true;
                }
            }
            Edit::New | Edit::Rename(_) => {
                let label = if matches!(edit, Edit::New) {
                    "library-new"
                } else {
                    "library-rename"
                };
                ui.label(lang.t(label));
                let input = ui
                    .add(egui::TextEdit::singleline(&mut self.draft).desired_width(f32::INFINITY));
                let name = self.draft.trim();
                let valid = library.available(name);
                if !valid && !name.is_empty() && !matches!(edit, Edit::Rename(old) if old == name) {
                    ui.weak(lang.t("library-invalid"));
                }
                let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui
                    .add_enabled(valid, egui::Button::new(lang.t("save")))
                    .clicked()
                    || (valid && enter)
                {
                    if let Edit::Rename(old) = edit {
                        library.rename(old, name);
                        self.filter.folder = Folder::Named(name.into());
                    } else {
                        library.folders.insert(name.into());
                    }
                    done = true;
                }
            }
        }
        if ui.button(lang.t("cancel")).clicked() || done {
            self.edit = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;
    use egui::{Context, Event, PointerButton, RawInput, pos2};
    use pixel_core::Scene;

    #[test]
    fn filters_combine_by_id_without_changing_scene_order_or_playback() {
        let mut doc = Project::default();
        let scene = Scene {
            name: "Café".into(),
            layers: vec![],
        };
        let first = doc.add_scene(scene.clone(), 1000);
        let second = doc.insert_scene(scene.clone());
        let third = doc.insert_scene(scene);
        let original = doc.clone();
        let mut browser = Browser::default();
        doc.scene_library.folders.insert("Lights".into());
        for id in [&first, &second] {
            browser.change = Some(Change::Move(id.clone(), Some("Lights".into())));
            browser.apply_change(&mut doc.scene_library);
        }
        for id in [&first, &third] {
            browser.change = Some(Change::Star(id.clone()));
            browser.apply_change(&mut doc.scene_library);
        }
        let ids = doc.scene_ids();
        browser.filter.query = " ligHTs ".into();
        assert_eq!(browser.filtered(&doc, &ids), [second.as_str(), &first]);
        browser.filter.favorites = true;
        assert_eq!(browser.filtered(&doc, &ids), [first.as_str()]);
        browser.filter.query = "CAFÉ".into();
        browser.filter.folder = Folder::Loose;
        assert_eq!(browser.filtered(&doc, &ids), [third.as_str()]);
        browser.filter.folder = Folder::Named("Lights".into());
        assert_eq!(browser.filtered(&doc, &ids), [first.as_str()]);
        browser.change = Some(Change::Move(first, None));
        browser.apply_change(&mut doc.scene_library);
        assert!(browser.filtered(&doc, &doc.scene_ids()).is_empty());
        assert_eq!(doc.scene_ids(), original.scene_ids());
        assert!(doc.same_show(&original));
    }

    #[test]
    fn star_click_toggles_only_the_star_and_controls_fit_narrow_panels() {
        let ctx = Context::default();
        let mut browser = Browser::default();
        let mut doc = Project::default();
        let id = doc.insert_scene(Scene {
            name: "Test".into(),
            layers: vec![],
        });
        let folder = "Long".repeat(16);
        doc.scene_library.folders.insert(folder.clone());
        browser.filter.folder = Folder::Named(folder);
        let lang = I18n::new(Language::German);
        let pos = pos2(12., 12.);
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for (events, expected) in [
            (vec![], false),
            (vec![Event::PointerMoved(pos), click(true)], false),
            (vec![click(false)], true),
            (vec![click(true)], true),
            (vec![click(false)], false),
        ] {
            let _ = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(165.);
                    ui.spacing_mut().button_padding = egui::vec2(7., 4.);
                    ui.horizontal(|ui| {
                        browser.star(ui, &lang, &doc.scene_library, &id);
                        assert!(!ui.button("Scene").clicked());
                    });
                    browser.search(ui, &lang);
                    browser.folders(ui, &lang, &doc, Some(&id));
                    assert!(ui.min_rect().width() <= 166., "{:?}", ui.min_rect());
                },
            );
            browser.apply_change(&mut doc.scene_library);
            assert_eq!(doc.scene_library.favorites.contains(&id), expected);
        }
    }
}
