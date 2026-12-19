use super::{BOARD, Draft, I18n, Registry, Replay, Source, TextEdit, Ui, egui, json, text};

pub(super) struct Prepared {
    size: (u32, u32),
    draft: Draft,
    pub board: Box<dyn Source>,
    pub replay: anyhow::Result<Replay>,
}

pub(super) fn prepared<'a>(
    cache: &'a mut Option<Prepared>,
    registry: &Registry,
    size: (u32, u32),
    draft: &Draft,
) -> &'a Prepared {
    if cache
        .as_ref()
        .is_none_or(|p| p.size != size || p.draft != *draft)
    {
        *cache = Some(Prepared {
            size,
            draft: draft.clone(),
            board: (registry.get(BOARD).unwrap().prepare)(&draft.board, size).unwrap(),
            replay: draft.prepare(size),
        });
    }
    cache.as_ref().unwrap()
}

pub(super) fn teams(ui: &mut Ui, lang: &I18n, draft: &mut Draft, registry: &Registry) {
    for (side, label) in [
        ("home", "football-side-home"),
        ("away", "football-side-away"),
    ] {
        ui.push_id(side, |ui| {
            let mut letters = text(&draft.board[side]).to_owned();
            let color_key = format!("{side}_color");
            let score_key = format!("{side}_score");
            let mut color = pixel_sources::color(&draft.board[&color_key], [255; 3]);
            let mut score = draft.board[&score_key].as_u64().unwrap_or(0);
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([45., 23.], egui::Label::new(lang.t(label)));
                if ui.color_edit_button_srgb(&mut color).changed() {
                    draft.board[&color_key] = json!(color);
                    draft.replay[&color_key] = json!(color);
                }
                if ui
                    .add(
                        TextEdit::singleline(&mut letters)
                            .char_limit(3)
                            .desired_width(42.),
                    )
                    .changed()
                {
                    draft.board[side] = json!(letters);
                    draft.replay[side] = json!(letters);
                }
                if ui
                    .add(egui::DragValue::new(&mut score).range(0..=99))
                    .changed()
                {
                    draft.board[&score_key] = json!(score);
                }
            });
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.weak(lang.t("football-match-time"));
        let mut clock = text(&draft.board["clock"]).to_owned();
        if ui
            .add(
                TextEdit::singleline(&mut clock)
                    .char_limit(8)
                    .desired_width(59.),
            )
            .changed()
        {
            draft.board["clock"] = json!(clock);
        }
    });

    ui.collapsing(lang.t("styles-score"), |ui| {
        let board = registry.get(BOARD).unwrap();
        for field in &board.fields {
            if !matches!(
                field.key,
                "score_color"
                    | "score_font"
                    | "score_size"
                    | "clock_color"
                    | "clock_font"
                    | "clock_size"
                    | "extra_color"
            ) {
                continue;
            }
            if let Some(value) = ui
                .push_id(field.key, |ui| {
                    crate::inspector::setting(
                        ui,
                        lang,
                        field,
                        &draft.board[field.key],
                        &board.defaults[field.key],
                    )
                })
                .inner
            {
                draft.board[field.key] = value.clone();
                draft.replay[field.key] = value;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_tracks_board_edits_replay_changes_and_panel_size() {
        let mut registry = Registry::default();
        pixel_football::register(&mut registry).unwrap();
        let mut cache = None;
        let mut draft = Draft::new(&registry, true);
        let render = |preview: &Prepared| {
            let mut pixels = vec![[0; 4]; (preview.size.0 * preview.size.1) as usize];
            preview.board.paint(0, &mut pixels);
            pixels
        };
        let old = render(prepared(&mut cache, &registry, (64, 16), &draft));
        draft.board["score_font"] = json!("tiny");
        let next = render(prepared(&mut cache, &registry, (64, 16), &draft));
        assert_ne!(old, next);
        let square = prepared(&mut cache, &registry, (32, 32), &draft);
        assert_ne!(render(square), next);
        assert_ne!(square.replay.as_ref().unwrap().score(), [0, 0]);
        draft.replay["events"] = json!("");
        let empty = prepared(&mut cache, &registry, (32, 32), &draft);
        assert_eq!(empty.replay.as_ref().unwrap().score(), [0, 0]);
    }
}
