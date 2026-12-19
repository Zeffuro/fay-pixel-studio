use crate::{held::Held, i18n::I18n};
use eframe::egui::{self, Ui};

pub(super) fn playlist_row(
    ui: &mut Ui,
    lang: &I18n,
    live: Option<&mut Held>,
    selected: &str,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        if let Some(held) = live {
            let width = (ui.available_width() * 0.35).min(115.);
            ui.allocate_ui(egui::vec2(width, 24.), |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                held.live_edits(ui, lang);
            });
        }
        let title = format!("{} · {selected}", lang.t("scene-add-to-playlist"));
        ui.add_sized(
            [ui.available_width(), 26.],
            egui::Button::new(&title).right_text("⏷").truncate(),
        )
        .on_hover_text(title)
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{held::Request, i18n::Language};
    use pixel_core::{Layer, Registry, Scene};
    use pixel_show::{Project, playback::Playback};

    #[test]
    fn long_playlist_and_live_edit_labels_fit_one_row() -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let player = Playback::new(registry.into());
        let scene = Scene {
            name: "Clock".into(),
            layers: vec![Layer::new("clock", serde_json::json!({}))],
        };
        let mut held = Held::default();
        held.attach(
            player.play_scene(Project::default(), scene.clone(), vec![])?,
            Request {
                id: Some("clock".into()),
                scene,
            },
        );
        let ctx = egui::Context::default();
        for language in [Language::English, Language::German, Language::French] {
            let lang = I18n::new(language);
            for width in [165., 255., 300.] {
                let _ = ctx.run_ui(Default::default(), |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().interact_size.y = 23.;
                    ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
                    ui.spacing_mut().button_padding = egui::vec2(7., 4.);
                    let button =
                        playlist_row(ui, &lang, Some(&mut held), &"North Pole ".repeat(20));
                    assert!(button.rect.right() <= width + 1., "{:?}", button.rect);
                    assert!(button.rect.width() > width * 0.5);
                    assert!(ui.min_rect().height() <= 28.);
                });
            }
        }
        held.stop();
        Ok(())
    }
}
