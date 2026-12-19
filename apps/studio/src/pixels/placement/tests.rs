use super::*;

fn sprite() -> Sprite {
    let mut clip = Clip::blank(2, 1);
    clip.frames[0].ms = 100;
    clip.frames[0].pixels.insert(1, [20, 40, 60, 127]);
    clip.frames.push(Frame {
        ms: 175,
        ..Frame::default()
    });
    clip.frames[1].pixels.insert(0, [10, 5, 0, 255]);
    let mut drawing = Drawing::from(clip.clone());
    drawing.layers[0].2 = 128;
    drawing.layers.push(("Fog".into(), false, 85, clip));
    Sprite {
        name: "Spark".into(),
        drawing: Some(drawing),
    }
}

fn editor() -> Editor {
    let mut clip = Clip::blank(5, 3);
    clip.frames[0].pixels.insert(14, [255; 4]);
    Editor::new("one".into(), None, Layer::new("pixel-art", json!({})), clip)
}

#[test]
fn drop_selection_on_buttons_instead_of_moving_or_tweening_it() {
    use crate::pixels::tests::{label_center, press};
    use egui::{Event, RawInput, pos2};
    let lang = I18n::new(crate::i18n::Language::English);
    for (key, split) in [("art-copy", false), ("art-split", true)] {
        let ctx = egui::Context::default();
        let mut edit = editor();
        edit.tool = Tool::Select;
        edit.tween = 5;
        edit.draft.selection = Some([4, 2, 5, 3]);
        let before = edit.draft.clone();
        let step = |edit: &mut Editor, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(900., 420.))),
                events,
                ..Default::default()
            };
            let mut start = egui::Pos2::ZERO;
            let output = ctx.run_ui(input, |ui| {
                edit.controls(ui, &lang);
                start = pos2(530., ui.next_widget_position().y + 100.);
                edit.canvas(ui, 120., &lang);
            });
            (start, output)
        };
        let (start, output) = step(&mut edit, vec![]);
        let end = label_center(&output, &lang.t(key));
        step(
            &mut edit,
            vec![Event::PointerMoved(start), press(start, true)],
        );
        assert!(matches!(edit.drag, Some(canvas::Drag::Move(..))));
        step(&mut edit, vec![Event::PointerMoved(end)]);
        assert!(edit.past.is_empty());
        step(&mut edit, vec![press(end, false)]);
        assert!(edit.drag.is_none());
        assert_eq!(edit.past.len(), 1);
        assert_eq!(edit.draft.drawing.layers.len(), if split { 2 } else { 1 });
        assert_eq!(edit.draft.clip().frames.len(), if split { 1 } else { 2 });
        assert_eq!(
            edit.draft.clip().frames[edit.draft.frame].pixels[&14],
            [255; 4]
        );
        edit.undo(false);
        assert_eq!(edit.draft, before);
    }
}

#[test]
fn placed_layers_preserve_alpha_names_and_times_after_undo_and_reopen() -> anyhow::Result<()> {
    let mut edit = editor();
    let lang = I18n::new(crate::i18n::Language::English);
    let sprite = sprite();
    edit.draft.selection = Some([4, 2, 5, 3]);
    edit.draft.separate = true;
    edit.playing = Some(Instant::now());
    let before = edit.draft.clone();
    let at = Some([4, 2]);
    let (preview, bounds) = sprite.placed(&before, at, true).unwrap();
    assert_eq!(bounds, [3, 2, 5, 3]);
    assert_eq!(preview.clip().frames.len(), 1);
    edit.insert_sprite(&sprite, at, &lang);
    assert!(edit.playing.is_none());
    assert!(edit.draft.selection.is_none() && edit.draft.separate);
    assert_eq!(edit.draft.active, 1);
    let after = edit.draft.clone();
    let layers = &after.drawing.layers;
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[0].3.frames[1].pixels[&14], [255; 4]);
    assert_eq!(
        (&*layers[1].0, layers[1].1, layers[1].2),
        ("Spark", true, 128)
    );
    assert_eq!(
        (&*layers[2].0, layers[2].1, layers[2].2),
        ("Fog", false, 85)
    );
    assert_eq!(layers[1].3.frames[0].pixels[&14], [20, 40, 60, 127]);
    assert_eq!(layers[2].3.frames[1].pixels[&13], [10, 5, 0, 255]);
    assert_eq!(
        after.clip().frames.iter().map(|f| f.ms).collect::<Vec<_>>(),
        [100, 175]
    );
    assert_eq!(after.drawing.composite(0), preview.drawing.composite(0));
    assert_eq!(Drawing::decode(&after.drawing.encode())?, after.drawing);
    edit.undo(false);
    assert_eq!(edit.draft, before);
    assert!(edit.past.is_empty());
    edit.undo(true);
    assert_eq!(edit.draft, after);
    Ok(())
}

#[test]
fn timelines_share_change_points_and_keep_the_displayed_frame() {
    let mut draft = editor().draft;
    draft.set_time(150);
    assert!(draft.insert(false));
    draft.set_time(200);
    let (placed, area) = sprite().placed(&draft, None, false).unwrap();
    assert_eq!(area, [1, 1, 3, 2]);
    assert_eq!(placed.frame, 2);
    assert_eq!(
        placed
            .clip()
            .frames
            .iter()
            .map(|f| f.ms)
            .collect::<Vec<_>>(),
        [100, 50, 200]
    );
    assert_eq!(placed.drawing.layers[0].3.frames[1].pixels[&14], [255; 4]);
    assert!(placed.drawing.layers[0].3.frames[2].pixels.is_empty());
    assert_eq!(placed.clip().frames[2].pixels[&6], [10, 5, 0, 255]);
    let (preview, _) = sprite().placed(&draft, None, true).unwrap();
    assert_eq!(
        placed.drawing.composite(placed.frame),
        preview.drawing.composite(0)
    );
}

#[test]
fn static_sprites_hold_through_animation_and_interleaved_timing_stays_bounded() {
    let mut draft = editor().draft;
    draft.set_time(100);
    assert!(draft.insert(false));
    draft.set_time(260);
    let mut still = Clip::blank(1, 1);
    still.frames[0].pixels.insert(0, [100; 4]);
    let sprite = Sprite {
        name: "Still".into(),
        drawing: Some(still.into()),
    };
    let (placed, area) = sprite.placed(&draft, Some([0, 0]), false).unwrap();
    assert_eq!(area, [0, 0, 1, 1]);
    assert_eq!(placed.drawing.layers[0], draft.drawing.layers[0]);
    assert_eq!(placed.clip().frames[1].pixels[&0], [100; 4]);
    assert_eq!(placed.clip().frames[1].ms, 260);
    let mut track = Clip::blank(1, 1);
    track.frames.resize(MAX_FRAMES, Frame::default());
    assert_eq!(timeline(&track, &track).unwrap().len(), MAX_FRAMES);
    let mut other = track.clone();
    other.frames[0].ms += 50;
    assert!(matches!(timeline(&track, &other), Err("art-limit")));
}

#[test]
fn incompatible_placement_preserves_draft_and_redo() {
    let lang = I18n::new(crate::i18n::Language::English);
    let mut edit = editor();
    edit.draft.set_time(110);
    assert!(edit.draft.insert(false));
    edit.checkpoint();
    edit.draft.set_time(850);
    edit.undo(false);
    let before = edit.draft.clone();
    edit.insert_sprite(&sprite(), None, &lang);
    assert_eq!(edit.error, lang.t("art-place-timing"));
    assert_eq!(edit.draft, before);
    assert!(edit.past.is_empty());
    edit.undo(true);
    assert_eq!(edit.draft.clip().frames[1].ms, 850);
    let mut draft = Draft::new(Clip::blank(1, 1).into());
    assert_eq!(
        sprite().placed(&draft, None, true).unwrap_err(),
        "art-place-size"
    );
    draft = Draft::new(Clip::blank(512, 512).into());
    draft.clip_mut().frames[0].pixels = (0..256).map(|p| (p, [255; 4])).collect();
    let mut spark = sprite();
    let mut long = Clip::blank(1, 1);
    long.frames.resize(MAX_FRAMES, Frame::default());
    spark.drawing = Some(long.into());
    assert_eq!(spark.placed(&draft, None, true).unwrap_err(), "art-limit");
    draft
        .drawing
        .layers
        .resize(MAX_LAYERS, draft.drawing.layers[0].clone());
    assert_eq!(
        spark.placed(&draft, None, true).unwrap_err(),
        "art-place-layers"
    );
}
