use crate::{I18n, inspector};
use eframe::egui::Ui;
use pixel_core::{Control, Field, Scene};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Face {
    #[default]
    Classic,
    Hack,
    Tiny5,
    Tiny,
    Medium,
    Arcade,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Names {
    #[default]
    Original,
    Auto,
    Full,
    Initial,
    Surname,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct BoardType {
    score_font: Face,
    clock_font: Face,
    score_size: u8,
    clock_size: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Lettering {
    player_font: Face,
    name_style: Names,
    name_color: [u8; 3],
    banner_font: Face,
    banner_size: u8,
    pub(in crate::football) report_gap: u8,
}

impl Default for Lettering {
    fn default() -> Self {
        Self {
            player_font: Face::Tiny5,
            name_style: Names::Original,
            name_color: [255; 3],
            banner_font: Face::Tiny5,
            banner_size: 0,
            report_gap: 10,
        }
    }
}

pub(in crate::football) fn edit<T: Serialize + DeserializeOwned>(
    ui: &mut Ui,
    lang: &I18n,
    key: &'static str,
    title: &'static str,
    kind: Control,
    current: &mut T,
    default: T,
) {
    let field = Field { key, title, kind };
    if let Some(value) = ui
        .push_id(key, |ui| {
            inspector::setting(ui, lang, &field, &json!(*current), &json!(default))
        })
        .inner
        && let Ok(value) = serde_json::from_value(value)
    {
        *current = value;
    }
}

impl BoardType {
    pub(super) fn write(self, settings: &mut Value) {
        for (prefix, font, size) in [
            ("score", self.score_font, self.score_size),
            ("clock", self.clock_font, self.clock_size),
        ] {
            if font != Face::Classic {
                settings[format!("{prefix}_font")] = json!(font);
            }
            if size > 0 {
                settings[format!("{prefix}_size")] = size.min(64).into();
            }
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, lang: &I18n) {
        let faces = || Control::Choice(pixel_sources::CLOCK_FONTS);
        edit(
            ui,
            lang,
            "score_font",
            "football-score-font",
            faces(),
            &mut self.score_font,
            Face::Classic,
        );
        edit(
            ui,
            lang,
            "score_size",
            "football-score-size",
            Control::Number(0, 64),
            &mut self.score_size,
            0,
        );
        edit(
            ui,
            lang,
            "clock_font",
            "football-clock-font",
            faces(),
            &mut self.clock_font,
            Face::Classic,
        );
        edit(
            ui,
            lang,
            "clock_size",
            "football-clock-size",
            Control::Number(0, 64),
            &mut self.clock_size,
            0,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct BannerType {
    font: Face,
    size: u8,
}

impl BannerType {
    pub(super) fn use_tiny5(&mut self) {
        self.font = Face::Tiny5;
    }

    pub(super) fn write(self, settings: &mut Value) {
        settings["banner_font"] = json!(self.font);
        settings["banner_size"] = self.size.min(64).into();
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, lang: &I18n) {
        edit(
            ui,
            lang,
            "banner_font",
            "live-banner-font",
            Control::Choice(&pixel_sources::CLOCK_FONTS[1..]),
            &mut self.font,
            Face::Tiny5,
        );
        edit(
            ui,
            lang,
            "banner_size",
            "live-banner-size",
            Control::Number(0, 64),
            &mut self.size,
            0,
        );
    }
}

impl Lettering {
    pub(crate) fn recolor(&mut self, color: [u8; 3]) {
        self.player_font = Face::Tiny5;
        self.banner_font = Face::Tiny5;
        self.name_color = color;
    }

    pub(super) fn banner(self) -> BannerType {
        BannerType {
            font: self.banner_font,
            size: self.banner_size,
        }
    }

    pub(in crate::football) fn apply(self, scene: &mut Scene) {
        let [layer] = scene.layers.as_mut_slice() else {
            return;
        };
        if !matches!(
            layer.kind.as_str(),
            pixel_football::cards::ID | pixel_football::lineup::ID
        ) {
            return;
        }
        let v = &mut layer.settings;
        if self.player_font != Face::Tiny5 {
            v["player_font"] = json!(self.player_font);
        }
        if self.name_style != Names::Original {
            v["name_style"] = json!(self.name_style);
        }
        if self.name_color != [255; 3] {
            v["name_color"] = json!(self.name_color);
        }
        if self.banner_font != Face::Tiny5 {
            v["banner_font"] = json!(self.banner_font);
        }
        if self.banner_size > 0 {
            v["banner_size"] = self.banner_size.min(64).into();
        }
    }

    pub(in crate::football) fn ui(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.collapsing(lang.t("live-lettering"), |ui| {
            ui.weak(lang.t("live-lettering-hint"));
            let faces = || Control::Choice(&pixel_sources::CLOCK_FONTS[1..]);
            edit(
                ui,
                lang,
                "player_font",
                "live-player-font",
                faces(),
                &mut self.player_font,
                Face::Tiny5,
            );
            let names = Control::Choice(&[
                ("original", "live-names-original"),
                ("auto", "live-names-auto"),
                ("full", "live-names-full"),
                ("initial", "live-names-initial"),
                ("surname", "live-names-surname"),
            ]);
            edit(
                ui,
                lang,
                "name_style",
                "live-player-names",
                names,
                &mut self.name_style,
                Names::Original,
            );
            edit(
                ui,
                lang,
                "name_color",
                "live-player-tint",
                Control::Color,
                &mut self.name_color,
                [255; 3],
            );
            let mut banner = self.banner();
            banner.ui(ui, lang);
            self.banner_font = banner.font;
            self.banner_size = banner.size;
            edit(
                ui,
                lang,
                "report_gap",
                "live-report-gap",
                Control::Number(0, 80),
                &mut self.report_gap,
                10,
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::feed::{Options, styled_board};
    use pixel_football::live::Fixture;

    #[test]
    fn old_palette_and_presentation_still_work_and_all_faces_round_trip() {
        let mut options: Options = ron::from_str(
            "(visuals:(palette:Some((colors:((1,2,3),(4,5,6),(7,8,9),(10,11,12),(13,14,15))))),
              commentary:(presentation:(mode:Cards,speed:38)))",
        )
        .unwrap();
        let original = styled_board(&Fixture::default(), options.visuals.palette);
        assert_eq!(original.layers[0].settings["score_color"], json!([7, 8, 9]));
        assert!(original.layers[0].settings["score_font"].is_null());
        assert_eq!(
            options.commentary.presentation.lettering,
            Lettering::default()
        );
        for &(name, _) in pixel_sources::CLOCK_FONTS {
            let face: Face = serde_json::from_value(json!(name)).unwrap();
            assert_eq!(json!(face), name);
            if face != Face::Classic {
                options.commentary.presentation.lettering = Lettering {
                    player_font: face,
                    name_style: Names::Surname,
                    banner_font: face,
                    banner_size: 12,
                    ..Default::default()
                };
                let saved = ron::to_string(&options).unwrap();
                assert_eq!(ron::from_str::<Options>(&saved).unwrap(), options);
            }
        }
    }
}
