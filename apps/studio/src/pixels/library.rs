use super::*;
use crate::editor::reorder::drag_source;
use fluent_bundle::FluentArgs;
use pixel_show::Project;
use placement::Sprite;
use std::sync::Arc;

#[derive(Default, Clone)]
struct Browser {
    search: String,
    selected: String,
    removing: bool,
}

impl Browser {
    fn matches<'a>(&self, doc: &'a Project) -> Vec<&'a str> {
        let query = self.search.trim().to_lowercase();
        let mut names: Vec<_> = doc
            .pixel_library
            .keys()
            .map(String::as_str)
            .filter(|name| query.is_empty() || name.to_lowercase().contains(&query))
            .collect();
        names.sort_by_cached_key(|name| name.to_lowercase());
        names
    }

    fn show(&mut self, ui: &mut Ui, lang: &I18n, doc: &mut Project, editing: bool) -> bool {
        if doc.pixel_library.is_empty() {
            ui.weak(lang.t("art-library-empty"));
            *self = Self::default();
            return false;
        }
        let query = egui::TextEdit::singleline(&mut self.search)
            .hint_text(lang.t("art-library-search"))
            .char_limit(96);
        if ui.add(query).changed() {
            self.removing = false;
        }
        let names = self.matches(doc);
        if !names.contains(&self.selected.as_str()) {
            self.selected.clear();
            self.removing = false;
        }
        if names.is_empty() {
            ui.weak(lang.t("art-library-none"));
            return false;
        }
        let height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .id_salt("sprite-rows")
            .max_height(136.)
            .show_rows(ui, height, names.len(), |ui, range| {
                for &name in &names[range] {
                    let mut row = egui::Button::selectable(self.selected == name, name).truncate();
                    if editing {
                        row = row.sense(egui::Sense::click_and_drag());
                    }
                    let row = ui
                        .add_sized([ui.available_width(), height], row)
                        .on_hover_text(name);
                    if editing {
                        drag_source(&row, || Sprite::from_library(doc, name));
                    }
                    if row.clicked() {
                        self.selected = name.to_owned();
                        self.removing = false;
                    }
                }
            });
        if self.removing {
            ui.label(lang.t("art-library-remove"));
            ui.label(&self.selected);
            ui.horizontal_wrapped(|ui| {
                if ui.button(lang.t("cancel")).clicked() {
                    self.removing = false;
                }
                if ui.button(lang.t("remove")).clicked() {
                    Arc::make_mut(&mut doc.pixel_library).remove(&self.selected);
                    self.selected.clear();
                    self.removing = false;
                }
            });
            return false;
        }
        let mut load = false;
        ui.horizontal_wrapped(|ui| {
            let enabled = !self.selected.is_empty();
            let key = if editing {
                "art-library-load"
            } else {
                "art-library-new"
            };
            let button = ui.add_enabled(enabled, egui::Button::new(lang.t(key)));
            load = button.clicked();
            if editing {
                button.on_hover_text(lang.t("art-library-replace"));
                self.removing = ui
                    .add_enabled(enabled, egui::Button::new(lang.t("remove")))
                    .clicked();
            }
        });
        load
    }

    fn drawing(&self, doc: &Project) -> Option<Drawing> {
        Sprite::from_library(doc, &self.selected).drawing
    }

    fn new_layer(&self, doc: &Project, scene: Option<&str>) -> Result<Editor, &'static str> {
        if let Some(id) = scene
            && doc
                .scenes
                .get(id)
                .is_none_or(|s| s.layers.len() >= Scene::MAX_LAYERS)
        {
            return Err("art-unavailable");
        }
        let drawing = self.drawing(doc).ok_or("art-library-invalid")?;
        let mut layer = Layer::new("pixel-art", json!({"repeat": true}));
        layer.name.clone_from(&self.selected);
        Ok(Editor::new(
            scene.unwrap_or_default().into(),
            None,
            layer,
            drawing,
        ))
    }
}

impl Sprite {
    fn from_library(doc: &Project, name: &str) -> Self {
        let drawing = doc.pixel_library.get(name).and_then(|encoded| {
            Drawing::decode(&serde_json::Value::String(encoded.to_string())).ok()
        });
        Self {
            name: name.into(),
            drawing,
        }
    }
}

impl crate::Editor {
    pub(super) fn browse_sprites(&mut self, ui: &mut Ui) {
        ui.separator();
        ui.strong(self.lang.t("art-library"));
        let id = ui.make_persistent_id("sprite-picker");
        let mut browser = ui
            .data_mut(|d| d.remove_temp::<Browser>(id))
            .unwrap_or_default();
        if browser.show(ui, &self.lang, &mut self.doc, false) {
            match browser.new_layer(&self.doc, self.scene_id()) {
                Ok(editor) => self.pixels = Some(editor),
                Err(key) => self.message = self.lang.t(key),
            }
        }
        ui.data_mut(|d| d.insert_temp(id, browser));
    }
}

pub(super) struct Library {
    name: String,
    browser: Browser,
    saved: Option<String>,
}

impl Library {
    pub(super) fn new(name: &str) -> Self {
        Self {
            name: name.chars().take(80).collect(),
            browser: Browser::default(),
            saved: None,
        }
    }

    fn save(&mut self, doc: &mut Project, draft: &Draft) -> anyhow::Result<()> {
        let crop = draft.selection.map(|area| draft.crop(area));
        let drawing = crop.as_ref().unwrap_or(&draft.drawing);
        let label = doc.save_sprite(&self.name, drawing.encode().to_string())?;
        self.browser = Browser {
            selected: label.clone(),
            ..Default::default()
        };
        self.saved = Some(label);
        Ok(())
    }
}

impl Editor {
    pub(super) fn sprite_button(&mut self, ui: &mut Ui, lang: &I18n, doc: &Project) {
        let name = &self.library.browser.selected;
        if !doc.pixel_library.contains_key(name) {
            return;
        }
        let label = format!("{} · {name}", lang.t("art-place"));
        let button = egui::Button::new(label)
            .truncate()
            .sense(egui::Sense::click_and_drag());
        let row = ui.add(button).on_hover_text(lang.t("art-place-hint"));
        drag_source(&row, || Sprite::from_library(doc, name));
        if row.clicked() {
            self.insert_sprite(&Sprite::from_library(doc, name), None, lang);
        }
    }

    fn load_sprite(&mut self, doc: &Project) -> bool {
        let Some(drawing) = self.library.browser.drawing(doc) else {
            return false;
        };
        self.checkpoint();
        self.draft = Draft::new(drawing);
        self.drag = None;
        self.reveal_frame = true;
        self.editing_name = false;
        self.library.saved = None;
        true
    }

    pub(super) fn library_ui(&mut self, ui: &mut Ui, lang: &I18n, doc: &mut Project) {
        let title = format!("{} ({})", lang.t("art-library"), doc.pixel_library.len());
        egui::CollapsingHeader::new(title)
            .id_salt("sprite-library")
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let field = egui::TextEdit::singleline(&mut self.library.name)
                        .hint_text(lang.t("name"))
                        .char_limit(80);
                    if ui.add(field).changed() {
                        self.library.saved = None;
                    }
                    let key = if self.draft.selection.is_some() {
                        "art-library-crop"
                    } else {
                        "art-library-save"
                    };
                    let name = self.library.name.trim();
                    let enabled = !name.is_empty() && !name.contains(char::is_control);
                    if ui
                        .add_enabled(enabled, egui::Button::new(lang.t(key)))
                        .clicked()
                    {
                        self.library.saved = None;
                        if self.library.save(doc, &self.draft).is_err() {
                            self.error = lang.t("art-project-limit");
                        } else {
                            self.error.clear();
                        }
                    }
                });
                ui.weak(lang.t("art-library-hint"));
                if !doc.pixel_library.is_empty() {
                    ui.weak(lang.t("art-place-hint"));
                }
                if let Some(label) = &self.library.saved
                    && doc.pixel_library.contains_key(label)
                {
                    let mut args = FluentArgs::new();
                    args.set("name", label.as_str());
                    ui.label(lang.format("art-library-saved", Some(&args)));
                }
                if self.library.browser.show(ui, lang, doc, true) && !self.load_sprite(doc) {
                    self.error = lang.t("art-library-invalid");
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;

    fn example() -> Editor {
        let mut clip = Clip::blank(5, 3);
        clip.frames[0].pixels.insert(1, [12, 34, 56, 78]);
        clip.frames[0].pixels.insert(4, [255; 4]);
        clip.frames.push(Frame {
            ms: 175,
            ..Default::default()
        });
        let mut edit = Editor::new("one".into(), None, Layer::new("pixel-art", json!({})), clip);
        assert!(edit.draft.add_layer(false));
        edit.draft.clip_mut().frames[1]
            .pixels
            .insert(7, [0, 100, 200, 15]);
        edit.draft.drawing.layers[1].0 = "Fog".into();
        edit.draft.drawing.layers[1].1 = false;
        edit.draft.drawing.layers[1].2 = 82;
        edit.library.name = "Spark".into();
        edit
    }

    #[test]
    fn drag_a_library_row_previews_then_commits_only_on_the_visible_drawing() {
        use crate::pixels::tests::{label_center, press};
        use egui::{Event, RawInput, Rect, pos2};
        let mut doc = Project::default();
        let mut clip = Clip::blank(2, 1);
        clip.frames[0].pixels.insert(1, [255, 0, 0, 128]);
        doc.save_sprite("Spark", clip.encode().to_string()).unwrap();
        let mut edit = Editor::new(
            "one".into(),
            None,
            Layer::new("pixel-art", json!({})),
            Clip::blank(5, 3),
        );
        let ctx = egui::Context::default();
        let lang = I18n::new(crate::i18n::Language::English);
        let mut step = |edit: &mut Editor, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(240., 300.))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                edit.canvas(ui, 120., &lang);
                edit.library.browser.show(ui, &lang, &mut doc, true);
            })
        };
        let output = step(&mut edit, vec![]);
        let start = label_center(&output, "Spark");
        let target = pos2(210., 101.);
        for end in [pos2(5., 101.), target] {
            step(
                &mut edit,
                vec![Event::PointerMoved(start), press(start, true)],
            );
            step(&mut edit, vec![Event::PointerMoved(target)]);
            let output = step(&mut edit, vec![Event::PointerMoved(target)]);
            assert!(output.textures_delta.set.iter().any(|(_, delta)| {
                let egui::ImageData::Color(image) = &delta.image;
                image.size == [5, 3]
                    && image.pixels[14] == Color32::from_rgba_unmultiplied(255, 0, 0, 128)
            }));
            assert!(edit.past.is_empty());
            assert_eq!(edit.draft.drawing.layers.len(), 1);
            step(&mut edit, vec![Event::PointerMoved(end), press(end, false)]);
            if end != target {
                assert!(edit.past.is_empty());
                assert_eq!(edit.draft.drawing.layers.len(), 1);
            }
        }
        assert_eq!(edit.past.len(), 1);
        assert_eq!(edit.draft.drawing.layers.len(), 2);
        assert_eq!(edit.draft.clip().frames[0].pixels[&14], [255, 0, 0, 128]);
    }

    #[test]
    fn animated_selection_retains_all_layers_and_loading_is_one_undo_step() -> Result<()> {
        let mut doc = Project::default();
        let mut edit = example();
        edit.library.save(&mut doc, &edit.draft)?;
        edit.draft.selection = Some([1, 0, 3, 2]);
        edit.draft.frame = 1;
        let original = edit.draft.clone();
        edit.library.save(&mut doc, &edit.draft)?;
        assert_eq!(edit.library.browser.selected, "Spark (2)");
        assert_eq!(edit.draft, original);
        assert!(edit.past.is_empty());
        edit.playing = Some(Instant::now());
        assert!(edit.load_sprite(&doc));
        assert!(edit.playing.is_none());
        assert_eq!(edit.draft.frame, 0);
        assert!(edit.draft.selection.is_none());
        let layers = &edit.draft.drawing.layers;
        assert_eq!(layers.len(), 2);
        assert_eq!((layers[0].3.width, layers[0].3.height), (2, 2));
        assert_eq!(layers[0].3.pixel_count(), 1);
        assert_eq!(layers[0].3.frames[0].pixels[&0], [12, 34, 56, 78]);
        assert_eq!(
            (&*layers[1].0, layers[1].1, layers[1].2),
            ("Fog", false, 82)
        );
        assert_eq!(layers[1].3.frames[1].ms, 175);
        assert_eq!(layers[1].3.frames[1].pixels[&3], [0, 100, 200, 15]);
        let crop = edit.draft.clone();
        edit.undo(false);
        assert_eq!(edit.draft, original);
        assert!(edit.past.is_empty());
        edit.undo(true);
        assert_eq!(edit.draft, crop);
        assert_eq!(doc.pixel_library.len(), 2);
        Ok(())
    }

    #[test]
    fn idle_library_stages_a_named_new_layer_without_replacing_scene_content() -> Result<()> {
        let mut doc = Project::default();
        let mut edit = example();
        edit.library.save(&mut doc, &edit.draft)?;
        let original = Layer::new("solid", json!({}));
        let id = doc.insert_scene(Scene {
            name: "Test".into(),
            layers: vec![original.clone()],
        });
        let browser = &edit.library.browser;
        let new = browser.new_layer(&doc, Some(&id)).unwrap();
        assert_eq!(new.scene, id);
        let scene = doc.scenes.get_mut(&id).unwrap();
        assert_eq!(scene.layers, std::slice::from_ref(&original));
        assert_eq!(
            new.draft.apply(scene, new.index, &new.original, (64, 16)),
            Some(1)
        );
        assert_eq!(scene.layers[0], original);
        let layer = &scene.layers[1];
        assert_eq!(layer.name, "Spark");
        assert_eq!(layer.size, Some((5, 3)));
        assert_eq!(layer.origin, [29, 6]);
        assert_eq!(
            Drawing::decode(&layer.settings["clip"])?,
            edit.draft.drawing
        );
        scene.layers.resize(Scene::MAX_LAYERS, original);
        assert!(matches!(
            browser.new_layer(&doc, Some(&id)),
            Err("art-unavailable")
        ));
        assert!(browser.new_layer(&doc, None).unwrap().scene.is_empty());
        Ok(())
    }

    #[test]
    fn missing_or_malformed_sprite_does_not_replace_a_draft_or_its_redo_history() {
        let mut doc = Project::default();
        let mut edit = example();
        edit.checkpoint();
        edit.draft.set_time(900);
        edit.undo(false);
        let before = edit.draft.clone();
        edit.library.browser.selected = "broken".into();
        assert!(!edit.load_sprite(&doc));
        Arc::make_mut(&mut doc.pixel_library).insert("broken".into(), r#"{"layers":[]}"#.into());
        assert!(!edit.load_sprite(&doc));
        assert!(matches!(
            edit.library.browser.new_layer(&doc, None),
            Err("art-library-invalid")
        ));
        assert_eq!(edit.draft, before);
        edit.undo(true);
        assert_eq!(edit.draft.clip().frames[0].ms, 900);
    }

    #[test]
    fn python_library_normalizes_valid_entries_only_and_preserves_input() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("project.json");
        let sprite = r##"{"size":[2,1],"colors":["#AABBCC"],"frames":[[125,[[1,0]]]]}"##;
        let source = json!({
            "playlist": [],
            "pixel_library": {
                "Spark": sprite,
                "étoile": sprite,
                "ALPHA": sprite,
                "bad-name\n": sprite,
                "invalid": "PRIVATE"
            }
        })
        .to_string();
        std::fs::write(&path, &source)?;
        let report =
            pixel_show::migration::import_with_pixels(&path, pixel_sources::art::normalize)?;
        assert_eq!(std::fs::read_to_string(path)?, source);
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("omitted") && w.contains('2'))
        );
        assert!(!report.warnings.join("").contains("PRIVATE"));
        let dest = dir.path().join("converted.pixelproject");
        report.project.save(&dest)?;
        let doc = Project::load(&dest)?;
        assert_eq!(doc, report.project);
        assert!(doc.scenes.is_empty() && doc.playlist().items.is_empty());
        let mut browser = Browser::default();
        assert_eq!(browser.matches(&doc), ["ALPHA", "Spark", "étoile"]);
        browser.search = " ÉT ".into();
        assert_eq!(browser.matches(&doc), ["étoile"]);
        browser.selected = "étoile".into();
        assert_eq!(
            browser.drawing(&doc).unwrap().composite(0).pixels[&1],
            [170, 187, 204, 255]
        );
        Ok(())
    }
}
