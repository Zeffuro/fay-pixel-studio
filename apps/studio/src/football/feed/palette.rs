use super::{Fixture, Options, Scene, board};
use crate::{I18n, inspector};
use eframe::egui::Ui;
use serde::{Deserialize, Serialize};

const COLORS: [(&str, &str); 5] = [
    ("home_color", "football-home-color"),
    ("away_color", "football-away-color"),
    ("score_color", "football-score-color"),
    ("clock_color", "football-clock-color"),
    ("extra_color", "football-added-time-color"),
];

pub(in crate::football) fn styled_board(game: &Fixture, palette: Option<Palette>) -> Scene {
    let mut scene = board(game);
    if let Some(palette) = palette {
        palette.lettering.write(&mut scene.layers[0].settings);
        for ((key, _), color) in COLORS.iter().zip(palette.colors) {
            scene.layers[0].settings[*key] = serde_json::json!(color);
        }
    }
    scene
}

impl Options {
    pub(crate) fn style(&self) -> (Option<Palette>, super::Lettering) {
        (self.visuals.palette, self.commentary.presentation.lettering)
    }

    pub(crate) fn set_style(&mut self, palette: Option<Palette>, lettering: super::Lettering) {
        self.visuals.palette = palette;
        self.commentary.presentation.lettering = lettering;
    }

    pub(in crate::football) fn palette_ui(&mut self, ui: &mut Ui, lang: &I18n) {
        eframe::egui::CollapsingHeader::new(lang.t("styles-score"))
            .default_open(true)
            .show(ui, |ui| {
                let mut active = self.visuals.palette.is_some();
                if ui.checkbox(&mut active, lang.t("styles-custom")).changed() {
                    self.visuals.palette = active.then_some(Palette {
                        lettering: Default::default(),
                        colors: [
                            [103, 226, 255],
                            [255, 159, 115],
                            [255; 3],
                            [245, 242, 187],
                            [255, 55, 50],
                        ],
                    });
                }
                if let Some(palette) = &mut self.visuals.palette {
                    palette.lettering.ui(ui, lang);
                    for ((_, label), color) in COLORS.iter().zip(&mut palette.colors) {
                        ui.push_id(label, |ui| {
                            ui.label(lang.t(label));
                            inspector::edit_color(ui, lang, color);
                        });
                    }
                }
            });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Palette {
    colors: [[u8; 3]; 5],
    #[serde(default)]
    lettering: super::typeface::BoardType,
}
impl Palette {
    pub(crate) fn new(main: [u8; 3], accent: [u8; 3]) -> Self {
        Self {
            colors: [accent, main, main, main, accent],
            lettering: Default::default(),
        }
    }
}

#[test]
fn match_boards_follow_styles_without_recoloring_custom_scenes() {
    use super::{
        MatchEvent, alerts,
        visuals::{Step, Visual},
    };
    let game = Fixture {
        home: "AZ".into(),
        away: "FEY".into(),
        away_id: "142".into(),
        ..Default::default()
    };
    let fixed = board(&game);
    let mut options = Options::default();
    options.visuals.palette = Some(Palette::new([7, 8, 9], [11, 12, 13]));
    let expected = styled_board(&game, options.visuals.palette);
    assert_eq!(
        expected.layers[0].settings["score_color"],
        serde_json::json!([7, 8, 9])
    );
    assert_eq!(
        expected.layers[0].settings["home_color"],
        serde_json::json!([11, 12, 13])
    );
    assert_eq!(
        alerts(&options, &game, &[MatchEvent::Final], None)[0].scene,
        expected
    );
    assert_eq!(
        options.visuals.test(Step::Score, Some(&game), None, "")[0].scene,
        expected
    );
    options.visuals.score = Visual::Snapshot(fixed.clone());
    assert_eq!(
        options.visuals.test(Step::Score, Some(&game), None, "")[0].scene,
        fixed
    );
}
