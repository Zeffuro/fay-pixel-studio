use super::*;
use serde_json::json;

fn example() -> (Project, String) {
    let mut doc = Project::default();
    let id = doc.insert_scene(Scene {
        name: "Welcome".into(),
        layers: vec![Layer::new(
            "text",
            json!({"text":"First", "color":[0,255,255], "font":"tiny5"}),
        )],
    });
    doc.scene_library.templates.insert(id.clone());
    (doc, id)
}

#[test]
fn nested_visual_edits_and_cue_only_affect_the_new_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let image = |name, rgb| -> Result<_> {
        let file = dir.path().join(name);
        image::RgbImage::from_pixel(64, 16, image::Rgb(rgb)).save(&file)?;
        Ok(file)
    };
    let first = image("first.png", [22, 44, 66])?;
    let second = image("second.png", [155, 87, 222])?;
    let (mut doc, child) = example();
    let root = doc.insert_scene(Project::media_scene(&first));
    doc.add_component(&root, &child)?;
    doc.scene_library.templates.insert(root.clone());
    let before = doc.clone();
    let mut template = Template::new(&doc, &root, false, 3456)?;
    template.name = "Custom".into();
    let layer = &mut template.draft.scenes.get_mut(&child).unwrap().layers[0];
    layer.settings["text"] = "Second".into();
    layer.settings["color"] = json!([255, 0, 0]);
    let layer = &mut template.draft.scenes.get_mut(&root).unwrap().layers[0];
    layer.settings["video_ms"] = 100.into();
    replace_image(layer, &second);
    let preview = render(template.draft.clone(), &root)?;
    assert!(
        preview
            .pixels
            .contains(&egui::Color32::from_rgb(155, 87, 222))
    );
    assert!(preview.pixels.contains(&egui::Color32::RED));
    assert_eq!(doc, before);
    let extra = doc.insert_scene(Scene {
        name: "Unrelated".into(),
        layers: vec![],
    });
    let (next, id) = template.create(&doc)?;
    assert_eq!(next.scenes[&extra], doc.scenes[&extra]);
    assert_eq!(next.scenes[&root], before.scenes[&root]);
    assert_eq!(next.scenes[&child], before.scenes[&child]);
    assert_eq!(next.scene_library.templates, before.scene_library.templates);
    assert_eq!(next.scenes[&id].name, "Custom");
    let layers = &next.scenes[&id].layers;
    assert_eq!(layers[0].settings["path"], json!(second));
    assert!(layers[0].settings.get("video_ms").is_none());
    let linked = layers[1].component_id().unwrap();
    assert_ne!(linked, child);
    assert_eq!(next.scenes[linked].layers[0].settings["text"], "Second");
    assert_eq!(
        next.scenes[linked].layers[0].settings["color"],
        json!([255, 0, 0])
    );
    assert_eq!(
        next.playlist().items,
        [Cue {
            target: Target::Scene(id),
            duration_ms: 3456
        }]
    );
    Ok(())
}

#[test]
fn default_name_stays_unique_when_a_template_reuses_an_equally_named_scene() -> Result<()> {
    let (mut doc, child) = example();
    let root = doc.insert_scene(Scene {
        name: doc.scenes[&child].name.clone(),
        layers: vec![],
    });
    doc.add_component(&root, &child)?;
    doc.add_component(&root, &child)?;
    let template = Template::new(&doc, &root, true, 2500)?;
    let (next, copy) = template.create(&doc)?;
    let layers = &next.scenes[&copy].layers;
    let linked = layers[0].component_id().unwrap();
    assert_eq!(layers[1].component_id(), Some(linked));
    assert_ne!(linked, child);
    assert_ne!(next.scenes[linked].name, next.scenes[&copy].name);
    assert_eq!(next.scenes.len(), 4);
    Ok(())
}

#[test]
fn cancellation_stale_templates_and_project_limits_preserve_the_project() -> Result<()> {
    let (mut doc, id) = example();
    let before = doc.clone();
    let mut draft = Template::new(&doc, &id, true, 1000)?;
    assert!(draft.create(&doc)?.0.playlist().items.is_empty());
    draft.draft.scenes.get_mut(&id).unwrap().layers[0].settings["text"] =
        "x".repeat(8 * 1024 * 1024).into();
    assert!(draft.create(&doc).is_err());
    drop(draft);
    assert_eq!(doc, before);
    let template = Template::new(&doc, &id, false, 1000)?;
    doc.scenes.get_mut(&id).unwrap().name = "Edited while open".into();
    assert!(template.create(&doc).is_err());
    let template = Template::new(&doc, &id, false, 1000)?;
    doc.playlists.insert("Other".into(), Default::default());
    doc.selected = "Other".into();
    assert!(template.create(&doc).is_err());
    doc.playlists.remove("Main");
    doc.selected = "Main".into();
    assert!(template.create(&doc).is_err());
    assert_eq!(doc.scenes.len(), 1);
    Ok(())
}

#[test]
fn template_preview_rejects_bad_media_without_reading_linked_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut doc, id) = example();
    let settings = &mut doc.scenes.get_mut(&id).unwrap().layers[0].settings;
    settings["input"] = "file".into();
    settings["path"] = json!(dir.path().join("missing.txt"));
    render(doc.clone(), &id)?;
    let bad = Project::media_scene(&dir.path().join("missing.png"));
    let bad_id = doc.insert_scene(bad);
    assert!(render(doc, &bad_id).is_err());
    Ok(())
}

#[test]
fn template_can_target_another_list_and_never_redirects_a_missing_destination() -> Result<()> {
    let (mut doc, id) = example();
    doc.playlists.insert("Snow".into(), Default::default());
    let mut template = Template::new(&doc, &id, true, 7654)?;
    template.append = true;
    template.playlist = "Snow".into();
    let (copy, new_id) = template.create(&doc)?;
    assert_eq!(copy.selected, "Snow");
    assert_eq!(
        copy.playlist().items,
        [Cue {
            target: Target::Scene(new_id),
            duration_ms: 7654
        }]
    );
    assert!(copy.playlists["Main"].items.is_empty());
    assert_eq!(doc.selected, "Main");
    doc.playlists.remove("Snow");
    assert!(template.create(&doc).is_err());
    template.append = false;
    assert!(template.create(&doc)?.0.playlist().items.is_empty());
    Ok(())
}

#[test]
fn typing_continues_across_busy_and_ready_preview_frames() -> Result<()> {
    use crate::{
        i18n::Language,
        test_ui::{primary_click, visible},
    };
    let ctx = egui::Context::default();
    let (doc, id) = example();
    let lang = I18n::new(Language::English);
    let registry = preview_registry()?;
    let mut template = Template::new(&doc, &id, true, 1000)?;
    let mut frame = |busy: bool, events| {
        ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(420.);
                let preview = &mut template.preview;
                preview.texture.get_or_insert_with(|| {
                    ui.ctx().load_texture(
                        "test",
                        egui::ColorImage::filled([64, 16], egui::Color32::BLACK),
                        egui::TextureOptions::NEAREST,
                    )
                });
                preview.refresh = busy.then(|| Instant::now() + Duration::from_secs(30));
                preview.show(ui, &template.draft, &id);
                egui::ScrollArea::vertical()
                    .id_salt(("template", &id))
                    .show(ui, |ui| fields(ui, &lang, &registry, &mut template.draft));
            },
        )
    };
    let before = frame(false, vec![]);
    for events in primary_click(visible(&before, "First").unwrap()) {
        frame(false, events);
    }
    for (busy, c) in [(false, "A"), (true, "B"), (true, "C"), (false, "D")] {
        frame(busy, vec![egui::Event::Text(c.into())]);
    }
    let text = &template.draft.scenes[&id].layers[0].settings["text"];
    assert!(text.as_str().unwrap().contains("ABCD"), "{text}");
    Ok(())
}
