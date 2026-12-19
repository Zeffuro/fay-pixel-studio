use super::*;

pub(super) fn label_center(output: &egui::FullOutput, label: &str) -> egui::Pos2 {
    output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() / 2.),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing label {label}"))
}

pub(super) fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    }
}

#[test]
fn canvas_transform_follows_only_the_open_pixel_layer() {
    let original = Layer::new("pixel-art", json!({"repeat": true}));
    let mut edit = Editor::new(
        "demo".into(),
        Some(0),
        original.clone(),
        Clip::blank(64, 16),
    );
    let mut before = pixel_show::Project::default();
    before.scenes.insert(
        "demo".into(),
        Scene {
            name: "Demo".into(),
            layers: vec![original],
        },
    );
    let mut after = before.clone();
    let scene = after.scenes.get_mut("demo").unwrap();
    scene.layers[0].origin = [2, 4];
    scene.layers[0].angle = 45.;
    scene.layers[0].size = Some((32, 8));
    scene.layers[0].crop = [1, 0, 3, 0];
    let version = edit.previews.1;
    edit.follow_transform(&before, &after);
    assert_ne!(edit.previews.1, version);
    assert_eq!(edit.original, after.scenes["demo"].layers[0]);
    edit.follow_transform(&after, &before);
    assert_eq!(edit.original, before.scenes["demo"].layers[0]);
    edit.follow_transform(&before, &after);
    let mut scene = after.scenes["demo"].clone();
    assert_eq!(
        edit.draft
            .apply(&mut scene, edit.index, &edit.original, (64, 16)),
        Some(0)
    );
    assert_eq!(scene.layers[0].origin, [2, 4]);
    assert_eq!(scene.layers[0].size, Some((32, 8)));
    assert_eq!(scene.layers[0].crop, [1, 0, 3, 0]);
    assert_eq!(scene.layers[0].angle, 45.);
    let mut replaced = after.clone();
    replaced.scenes.insert("demo".into(), scene.clone());
    edit.follow_transform(&after, &replaced);
    assert_eq!(
        edit.draft
            .apply(&mut scene, edit.index, &edit.original, (64, 16)),
        None
    );
}

#[test]
fn an_explicitly_stretched_sprite_keeps_its_size_on_display_and_apply() {
    let mut source = Layer::new("pixel-art", json!({}));
    source.size = Some((64, 16));
    let edit = Editor::new("demo".into(), Some(0), source.clone(), Clip::blank(8, 4));
    let mut scene = Scene {
        name: "Demo".into(),
        layers: vec![source],
    };
    let request = edit.drawing_request("Live".into(), (64, 16));
    assert_eq!(request.scene.layers[0].size, Some((64, 16)));
    assert_eq!(
        edit.draft
            .apply(&mut scene, edit.index, &edit.original, (64, 16)),
        Some(0)
    );
    assert_eq!(scene.layers[0].size, Some((64, 16)));
}

#[test]
fn stroke_undo_split_and_edit_preserve_other_layers() {
    let base = Layer::new("pixel-art", json!({"repeat": true}));
    let mut e = Editor::new("demo".into(), None, base.clone(), Clip::blank(64, 16));
    e.checkpoint();
    e.stroke([0, 0], [15, 15], false);
    assert_eq!(e.draft.clip().pixel_count(), 16);
    e.undo(false);
    assert_eq!(e.draft.clip().pixel_count(), 0);
    e.undo(true);
    e.stroke([0, 0], [1, 1], true);
    e.draft.selection = Some([0, 0, 8, 8]);
    assert!(e.draft.split());
    e.draft.separate = true;
    let mut scene = Scene {
        name: "Demo".into(),
        layers: vec![],
    };
    assert_eq!(e.draft.apply(&mut scene, None, &base, (64, 16)), Some(0));
    assert_eq!(scene.layers.len(), 2);
    let a = Clip::decode(&scene.layers[0].settings["clip"]).unwrap();
    let b = Clip::decode(&scene.layers[1].settings["clip"]).unwrap();
    assert_eq!((a.pixel_count(), b.pixel_count()), (8, 6));
    scene.layers[0].locked = true;
    assert_eq!(e.draft.apply(&mut scene, Some(0), &base, (64, 16)), None);
    assert_eq!(scene.layers.len(), 2);
}

#[test]
fn moving_a_sparse_selection_then_splitting_keeps_the_other_frame_intact() -> anyhow::Result<()> {
    let clip = Clip::decode(&json!({
        "size": [8, 5], "colors": ["#ffffff", "#fa0000", "#00f000", "#0022ff"],
        "frames": [[140, [[9, 0], [11, 1], [18, 2]]], [280, [[9, 3]]]]
    }))?;
    let other = clip.frames[1].clone();
    let mut draft = Draft::new(clip.into());
    draft.selection = Some([1, 1, 4, 2]);
    assert!(draft.translate(1, 1, 0));
    assert_eq!(draft.selection, Some([2, 2, 5, 3]));
    let moved = Frame {
        ms: 140,
        pixels: [(18, [255; 4]), (20, [250, 0, 0, 255])].into(),
    };
    assert_eq!(draft.clip().frames[0], moved);
    assert!(draft.split());
    assert_eq!(draft.active, 1);
    assert_eq!(draft.clip().frames[0], moved);
    assert!(draft.clip().frames[1].pixels.is_empty());
    assert_eq!(draft.clip().frames[1].ms, 280);
    let original = &draft.drawing.layers[0].3;
    assert!(original.frames[0].pixels.is_empty());
    assert_eq!(original.frames[1], other);
    assert_eq!(Drawing::decode(&draft.drawing.encode())?, draft.drawing);
    Ok(())
}

#[test]
fn python_sprite_survives_project_save_and_export() -> anyhow::Result<()> {
    use image::AnimationDecoder;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("source.json");
    let sprite = json!({
        "size": [4, 2],
        "colors": ["#ff0000"],
        "frames": [[150, [[0, 0]]], [250, [[7, 0]]]]
    });
    let data = json!({
        "selected_list": "Main",
        "playlists": {"Main": {"items": [{"kind": "scene", "value": "Test", "duration": 1}]}},
        "scenes": {
            "Test": [
                {
                    "kind": "pixels",
                    "width": 4,
                    "height": 2,
                    "repeat": true,
                    "value": sprite.to_string()
                }
            ]
        }
    });
    std::fs::write(&path, data.to_string())?;
    let report = pixel_show::migration::import_with_pixels(&path, pixel_sources::art::normalize)?;
    let dest = dir.path().join("out.pixelproject");
    report.project.save(&dest)?;
    let project = pixel_show::Project::load(&dest)?;
    let layer = &project.scenes.values().next().unwrap().layers[0];
    assert_eq!(layer.kind, "pixel-art");
    let clip = Clip::decode(&layer.settings["clip"])?;
    assert_eq!(clip, Clip::decode(&sprite)?);
    let png = image::load_from_memory(&files::export(&Drawing::from(clip.clone()), 1, "png")?)?
        .into_rgba8();
    assert_eq!(png.get_pixel(3, 1).0, [255, 0, 0, 255]);
    assert_eq!(png.get_pixel(0, 0).0, [0; 4]);
    let mut clip = clip;
    clip.frames[0].ms = 155;
    clip.frames[1].ms = 255;
    let gif = files::export(&Drawing::from(clip), 0, "gif")?;
    let frames = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(gif))?
        .into_frames()
        .collect_frames()?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].delay().numer_denom_ms(), (160, 1));
    assert_eq!(frames[1].delay().numer_denom_ms(), (250, 1));
    assert_eq!(frames[1].buffer().get_pixel(0, 0)[3], 0);
    assert_eq!(frames[1].buffer().get_pixel(3, 1).0, [255, 0, 0, 255]);
    Ok(())
}

#[test]
fn grid_accepts_a_pointer_stroke_as_one_undo_step() {
    use egui::{Event, PointerButton, RawInput, pos2};
    let ctx = egui::Context::default();
    let mut editor = Editor::new(
        "test".into(),
        None,
        Layer::new("pixel-art", json!({})),
        Clip::blank(64, 16),
    );
    let lang = I18n::new(crate::i18n::Language::Dutch);
    let button = |x, pressed| Event::PointerButton {
        pos: pos2(x, 15.),
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for events in [
        vec![],
        vec![Event::PointerMoved(pos2(15., 15.)), button(15., true)],
        vec![Event::PointerMoved(pos2(115., 15.))],
        vec![button(115., false)],
    ] {
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(640., 240.),
            )),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| editor.canvas(ui, 160., &lang));
    }
    assert_eq!(editor.draft.clip().pixel_count(), 11);
    editor.undo(false);
    assert_eq!(editor.draft.clip().pixel_count(), 0);
}

fn layered() -> Editor {
    let mut e = Editor::new(
        "demo".into(),
        None,
        Layer::new("pixel-art", json!({"repeat": true})),
        Clip::blank(4, 2),
    );
    e.color = [255, 0, 0];
    e.stroke([0, 0], [1, 0], false);
    e.draft.set_time(135);
    assert!(e.draft.add_layer(false));
    e.draft.drawing.layers[1].0 = "Sky".into();
    e.opacity = 128;
    e.color = [0, 0, 255];
    e.stroke([1, 0], [2, 0], false);
    e
}

#[test]
fn canvas_alt_samples_without_changing_tools_and_right_click_erases_the_preview_area() {
    use egui::{Event, PointerButton, RawInput, pos2};
    let ctx = egui::Context::default();
    let lang = I18n::new(crate::i18n::Language::English);
    let mut e = Editor::new(
        "test".into(),
        None,
        Layer::new("pixel-art", json!({})),
        Clip::blank(64, 16),
    );
    e.brush_size = 3;
    e.opacity = 93;
    e.stroke([1, 1], [1, 1], false);
    e.opacity = 255;
    e.color = [0; 3];
    e.choose_tool(Tool::Fill);
    let pos = pos2(15., 15.);
    let run = |e: &mut Editor, modifiers, events| {
        let input = RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(640., 240.),
            )),
            events,
            modifiers,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| e.canvas(ui, 160., &lang))
    };
    let click = |button, modifiers| {
        [true, false]
            .map(|pressed| Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            })
            .to_vec()
    };
    run(&mut e, Modifiers::NONE, vec![Event::PointerMoved(pos)]);
    run(
        &mut e,
        Modifiers::ALT,
        click(PointerButton::Primary, Modifiers::ALT),
    );
    assert_eq!((e.color, e.opacity, e.tool), ([255; 3], 93, Tool::Fill));
    assert!(e.past.is_empty());
    e.choose_tool(Tool::Pen);
    let output = run(&mut e, Modifiers::NONE, vec![Event::PointerMoved(pos)]);
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Rect(r)
        if r.stroke.color == Color32::WHITE && r.rect.size() == vec2(30., 30.)))
    );
    run(
        &mut e,
        Modifiers::NONE,
        click(PointerButton::Secondary, Modifiers::NONE),
    );
    assert_eq!(e.draft.clip().pixel_count(), 0);
    e.undo(false);
    assert_eq!(e.draft.clip().pixel_count(), 9);
    e.choose_tool(Tool::Fill);
    e.draft.drawing.layers[0].1 = false;
    run(
        &mut e,
        Modifiers::NONE,
        click(PointerButton::Primary, Modifiers::NONE),
    );
    assert!(e.past.is_empty());
    assert_eq!(e.error, lang.t("art-hidden"));
}

#[test]
fn square_brush_clips_every_edge_and_interpolates_without_stacking_alpha() {
    let mut e = Editor::new(
        "test".into(),
        None,
        Layer::new("pixel-art", json!({})),
        Clip::blank(8, 5),
    );
    e.color = [12, 34, 56];
    e.opacity = 128;
    e.brush_size = 3;
    assert!(e.stroke([0, 0], [7, 0], false));
    assert!(e.stroke([7, 4], [0, 4], false));
    let pixels = &e.draft.clip().frames[0].pixels;
    assert_eq!(pixels.len(), 32);
    for p in 0..40 {
        assert_eq!(
            pixels.get(&p).copied(),
            (p / 8 != 2).then_some([12, 34, 56, 128])
        );
    }
    e.brush_size = 2;
    e.checkpoint();
    assert!(e.stroke([3, 1], [3, 1], true));
    assert_eq!(e.draft.clip().pixel_count(), 28);
    for p in [2, 3, 10, 11] {
        assert!(!e.draft.clip().frames[0].pixels.contains_key(&p));
    }
    e.undo(false);
    assert_eq!(e.draft.clip().pixel_count(), 32);
    e.opacity = 0;
    e.brush_size = brush::MAX_SIZE;
    assert!(e.stroke([0, 0], [0, 0], false));
    assert_eq!(e.draft.clip().pixel_count(), 0);
}

#[test]
fn fill_respects_rgba_connectivity_layer_frame_and_history() {
    let mut e = layered();
    assert!(e.draft.insert(true));
    e.draft.clip_mut().frames[1]
        .pixels
        .insert(4, [0, 0, 255, 128]);
    e.draft.clip_mut().frames[1]
        .pixels
        .insert(3, [0, 0, 255, 127]);
    let before = e.draft.clone();
    e.color = [255, 0, 0];
    assert!(e.fill([1, 0]));
    assert!(e.fill([2, 0]));
    assert_eq!(e.past.len(), 1);
    let pixels = &e.draft.clip().frames[1].pixels;
    assert_eq!(pixels[&1], [255, 0, 0, 128]);
    assert_eq!(pixels[&2], pixels[&1]);
    assert_eq!(pixels[&3], [0, 0, 255, 127]);
    assert_eq!(pixels[&4], [0, 0, 255, 128]);
    assert_eq!(e.draft.clip().frames[0], before.clip().frames[0]);
    assert_eq!(e.draft.drawing.layers[0], before.drawing.layers[0]);
    e.undo(false);
    assert_eq!(e.draft, before);
    e.undo(true);
    e.opacity = 0;
    assert!(e.fill([2, 0]));
    assert_eq!(e.draft.clip().frames[1].pixels.len(), 2);
}

#[test]
fn over_budget_fill_is_atomic_and_brush_reports_capacity_but_allows_erasing() {
    let mut e = Editor::new(
        "test".into(),
        None,
        Layer::new("pixel-art", json!({})),
        Clip::blank(512, 512),
    );
    e.stroke([0, 0], [1, 0], false);
    assert!(e.draft.add_layer(false));
    assert!(!e.fill([0, 0]));
    assert!(e.past.is_empty());
    assert_eq!(e.draft.clip().pixel_count(), 0);
    e.draft.clip_mut().frames[0].pixels = (2..MAX_PIXELS as u32).map(|p| (p, [255; 4])).collect();
    e.brush_size = 2;
    assert!(!e.stroke([1, 1], [1, 1], false));
    assert_eq!(e.draft.drawing.pixel_count(), MAX_PIXELS);
    assert!(e.stroke([1, 1], [1, 1], true));
    assert_eq!(e.draft.drawing.pixel_count(), MAX_PIXELS - 2);
}

fn keys(keys: &[(Key, Modifiers)]) -> egui::RawInput {
    let events = keys
        .iter()
        .map(|&(key, modifiers)| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        })
        .collect();
    egui::RawInput {
        events,
        ..Default::default()
    }
}

#[test]
fn drawing_shortcuts_change_tools_size_history_and_playback() {
    let ctx = egui::Context::default();
    let mut e = layered();
    e.checkpoint();
    assert!(e.draft.insert(false));
    let press = |e: &mut Editor, key, mods| {
        let _ = ctx.run_ui(keys(&[(key, mods)]), |ui| e.shortcuts(ui));
    };
    for (key, tool) in [
        (Key::M, Tool::Select),
        (Key::G, Tool::Fill),
        (Key::E, Tool::Erase),
        (Key::I, Tool::Pick),
        (Key::B, Tool::Pen),
    ] {
        press(&mut e, key, Modifiers::NONE);
        assert_eq!(e.tool, tool);
    }
    press(&mut e, Key::G, Modifiers::COMMAND);
    assert_eq!(e.tool, Tool::Pen);
    for (key, size) in [
        (Key::Minus, 1),
        (Key::CloseBracket, 2),
        (Key::Equals, 3),
        (Key::OpenBracket, 2),
        (Key::Minus, 1),
    ] {
        press(&mut e, key, Modifiers::NONE);
        assert_eq!(e.brush_size, size);
    }
    press(&mut e, Key::Plus, Modifiers::SHIFT);
    assert_eq!(e.brush_size, 2);
    press(&mut e, Key::Z, Modifiers::COMMAND);
    assert_eq!(e.draft.clip().frames.len(), 1);
    press(&mut e, Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(e.draft.clip().frames.len(), 2);
    press(&mut e, Key::Period, Modifiers::NONE);
    assert_eq!(e.draft.frame, 0);
    press(&mut e, Key::Enter, Modifiers::NONE);
    assert!(e.playing.is_some());
    press(&mut e, Key::Comma, Modifiers::NONE);
    assert!(e.playing.is_none());
    assert_eq!(e.draft.frame, 1);
}

#[test]
fn typing_in_a_field_modal_or_drag_does_not_run_drawing_shortcuts() {
    let mut e = layered();
    e.choose_tool(Tool::Select);
    e.draft.selection = Some([0, 0, 4, 2]);
    let before = e.draft.clone();
    for mode in 0..3 {
        let ctx = egui::Context::default();
        let input = || {
            keys(&[Key::Delete, Key::E, Key::Plus, Key::Enter].map(|key| (key, Modifiers::NONE)))
        };
        for raw in [egui::RawInput::default(), input()] {
            let _ = ctx.run_ui(raw, |ui| {
                match mode {
                    0 => ui.text_edit_singleline(&mut String::new()).request_focus(),
                    1 => {
                        egui::Modal::new("dialog".into()).show(ui.ctx(), |ui| {
                            ui.label("Test");
                        });
                    }
                    _ => e.drag = Some(canvas::Drag::Select([0, 0])),
                }
                e.shortcuts(ui);
            });
        }
        assert_eq!(e.tool, Tool::Select);
        assert!(e.playing.is_none());
        assert_eq!(e.brush_size, 1);
        assert_eq!(e.draft, before);
    }
}

#[test]
fn visibility_stack_order_history_and_scene_commit_preserve_rgba() -> anyhow::Result<()> {
    let mut e = layered();
    let first = e.draft.clone();
    assert_eq!(first.drawing.composite(0).pixels[&1], [127, 0, 128, 255]);
    e.reorder(0);
    assert_eq!(e.draft.drawing.composite(0).pixels[&1], [255, 0, 0, 255]);
    e.undo(false);
    assert_eq!(e.draft, first);
    e.undo(true);
    assert_eq!(e.draft.active, 0);
    e.checkpoint();
    e.draft.drawing.layers[1].1 = false;
    e.draft.drawing.layers[0].2 = 128;
    assert_eq!(e.draft.drawing.composite(0).pixels[&1], [0, 0, 255, 64]);
    let mut scene = Scene {
        name: "Preserve".into(),
        layers: vec![Layer::new("solid", json!({}))],
    };
    assert_eq!(
        e.draft.apply(&mut scene, None, &e.original, (4, 2)),
        Some(1)
    );
    assert_eq!(scene.layers.len(), 2);
    assert_eq!(
        Drawing::decode(&scene.layers[1].settings["clip"])?,
        e.draft.drawing
    );
    let original = scene.layers[1].clone();
    scene.layers[1].origin = [2, 4];
    assert_eq!(e.draft.apply(&mut scene, Some(1), &original, (4, 2)), None);
    e.undo(false);
    assert!(e.draft.drawing.layers[1].1);
    assert_eq!(e.draft.drawing.layers[0].2, 255);
    Ok(())
}

#[test]
fn tween_copy_split_and_frame_edits_share_the_timeline() -> anyhow::Result<()> {
    let mut d = layered().draft;
    d.selection = Some([1, 0, 2, 1]);
    assert!(d.translate(2, 1, 1));
    assert_eq!(d.frame, 2);
    assert_eq!(d.clip().frames[2].pixels[&7], [0, 0, 255, 128]);
    let first = d.drawing.layers[0].3.frames[0].clone();
    assert_eq!(d.drawing.layers[0].3.frames, vec![first.clone(); 3]);
    assert!(d.copy_next());
    assert_eq!(d.frame, 3);
    assert_eq!(d.drawing.layers[0].3.frames[3], first);
    d.set_time(450);
    let before = d.drawing.flatten();
    assert!(d.split());
    assert_eq!(d.drawing.layers.len(), 3);
    assert_eq!(d.drawing.flatten(), before);
    assert!(d.insert(true));
    assert!(d.insert(false));
    assert!(d.drawing.composite(5).pixels.is_empty());
    assert_eq!(d.drawing.composite(4), before.frames[3]);
    d.remove();
    d.remove();
    for (_, _, _, clip) in &d.drawing.layers {
        assert_eq!(
            clip.frames.iter().map(|f| f.ms).collect::<Vec<_>>(),
            [135, 135, 135, 450]
        );
    }
    assert_eq!(Drawing::decode(&d.drawing.encode())?, d.drawing);
    for _ in 0..4 {
        d.remove();
    }
    assert_eq!(d.frame, 0);
    assert!(d.drawing.layers.iter().all(|l| l.3 == Clip::blank(4, 2)));
    Ok(())
}

#[test]
fn history_keeps_export_bounds_visible_and_last_layer_keeps_the_scene_name() {
    let mut e = layered();
    e.draft.selection = Some([0, 0, 2, 1]);
    e.checkpoint();
    e.draft.selection = None;
    e.tool = Tool::Pen;
    e.undo(false);
    assert!(e.tool == Tool::Select);
    let i = e.draft.active;
    e.draft.drawing.layers[i].1 = false;
    assert!(!e.draft.selected());
    e.draft.drawing.layers.truncate(1);
    e.draft.active = 0;
    e.draft.separate = true;
    e.draft.drawing.layers[0].0 = "Background".into();
    e.original.name = "Logo".into();
    let mut scene = Scene {
        name: String::new(),
        layers: vec![e.original.clone()],
    };
    assert_eq!(
        e.draft.apply(&mut scene, Some(0), &e.original, (4, 2)),
        Some(0)
    );
    assert_eq!(scene.layers[0].name, "Logo");
    e.draft.drawing.layers[0].0 = "x".repeat(129);
    assert!(Drawing::decode(&e.draft.drawing.encode()).is_err());
}

#[test]
fn aggregate_limits_reject_a_tween_without_mutating_the_draft_or_undo_stack() {
    let mut e = layered();
    for layer in &mut e.draft.drawing.layers {
        layer.3.width = 512;
        layer.3.height = 512;
        layer.3.frames[0].pixels = (0..3000).map(|p| (p, [255; 4])).collect();
    }
    e.draft.selection = Some([0, 0, 1, 1]);
    let before = e.draft.clone();
    let lang = I18n::new(crate::i18n::Language::English);
    e.change(&lang, |d| d.translate(0, 1, MAX_TWEEN));
    assert_eq!(e.draft, before);
    assert!(e.past.is_empty() && !e.error.is_empty());
    while e.draft.drawing.layers.len() < MAX_LAYERS {
        assert!(e.draft.add_layer(false));
    }
    assert!(!e.draft.add_layer(true));
    let mut scene = Scene {
        name: String::new(),
        layers: vec![e.original.clone(); Scene::MAX_LAYERS],
    };
    e.draft.separate = true;
    assert!(
        e.draft
            .apply(&mut scene, Some(0), &e.original, (4, 2))
            .is_none()
    );
    assert_eq!(scene.layers, vec![e.original; Scene::MAX_LAYERS]);
}

#[test]
fn crop_export_and_reopen_keep_all_sprite_layers_but_only_visible_pixels_in_images()
-> anyhow::Result<()> {
    use image::AnimationDecoder;
    let mut d = layered().draft;
    assert!(d.insert(false));
    d.clip_mut().frames[1].pixels.insert(1, [1, 2, 3, 127]);
    assert!(d.add_layer(false));
    d.clip_mut().frames[0].pixels.insert(2, [255; 4]);
    d.drawing.layers[2].1 = false;
    let area = d.crop([1, 0, 3, 1]);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("layered.pixelart");
    std::fs::write(&path, files::export(&area, 0, "pixelart")?)?;
    assert_eq!(files::load(&path)?, area);
    let png = image::load_from_memory(&files::export(&area, 0, "png")?)?.into_rgba8();
    assert_eq!(png.dimensions(), (2, 1));
    assert_eq!(png.get_pixel(0, 0).0, [127, 0, 128, 255]);
    assert_eq!(png.get_pixel(1, 0).0, [0, 0, 255, 128]);
    let gif = files::export(&area, 1, "gif")?;
    let frames = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(gif))?
        .into_frames()
        .collect_frames()?;
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].buffer().get_pixel(1, 0).0, [0, 0, 255, 255]);
    assert!(frames[1].buffer().pixels().all(|pixel| pixel[3] == 0));
    let ase = dir.path().join("invalid.ASEPRITE");
    std::fs::copy(&path, &ase)?;
    assert!(files::load(&ase).is_err());
    std::fs::File::create(&ase)?.set_len(16 * 1024 * 1024 + 1)?;
    assert!(
        files::load(&ase)
            .unwrap_err()
            .to_string()
            .contains("16 MiB")
    );
    Ok(())
}

#[test]
fn dock_layout_builds_distinct_composited_frame_textures_at_both_widths() {
    for width in [340., 790.] {
        let ctx = egui::Context::default();
        let lang = I18n::new(crate::i18n::Language::Dutch);
        let mut editor = layered();
        editor.onion = false;
        assert!(editor.draft.insert(false));
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(width, 980.),
            )),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| {
            editor.controls(ui, &lang);
            editor.workspace(ui, 240., &lang);
            editor.timeline(ui, &lang);
            editor.files(ui, &lang);
        });
        let images = output
            .textures_delta
            .set
            .iter()
            .filter_map(|(_, delta)| {
                let egui::ImageData::Color(image) = &delta.image;
                (image.size == [4, 2]).then_some(&image.pixels)
            })
            .collect::<Vec<_>>();
        assert!(
            images
                .iter()
                .any(|pixels| pixels[1] == Color32::from_rgb(127, 0, 128))
        );
        assert!(
            images
                .iter()
                .any(|pixels| pixels.iter().all(|&pixel| pixel == Color32::TRANSPARENT))
        );
    }
}
