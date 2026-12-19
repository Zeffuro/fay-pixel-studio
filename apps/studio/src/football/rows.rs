use super::{I18n, art, feed};
use eframe::egui::{self, ColorImage, Image, Response, TextureHandle, Ui, Vec2};
use pixel_football::{
    archive::{Event, Player},
    live::Fixture,
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Thumbnails {
    photos: HashMap<(bool, String), TextureHandle>,
    icons: HashMap<([u8; 7], [u8; 3]), TextureHandle>,
}

fn image(handle: &TextureHandle, size: f32) -> Image<'static> {
    Image::new((handle.id(), Vec2::splat(size)))
}

impl Thumbnails {
    pub fn portrait(&mut self, ui: &Ui, id: &str) -> egui::Atom<'static> {
        self.photo(ui, id, false, 18.)
            .map(Into::into)
            .unwrap_or_else(|| egui::Atom::custom(ui.id().with("portrait"), Vec2::splat(18.)))
    }

    pub fn photo(&mut self, ui: &Ui, id: &str, team: bool, size: f32) -> Option<Image<'static>> {
        let key = (team, id.to_owned());
        if let Some(texture) = self.photos.get(&key) {
            return Some(image(texture, size));
        }
        let rgba = art::cached_pixels(id, team)?;
        let texture = ui.ctx().load_texture(
            "football-photo",
            ColorImage::from_rgba_unmultiplied([16, 16], &rgba),
            egui::TextureOptions::NEAREST,
        );
        let result = image(&texture, size);
        if self.photos.len() >= 256 {
            self.photos.clear();
        }
        self.photos.insert(key, texture);
        Some(result)
    }

    fn icon(&mut self, ui: &Ui, styles: &feed::EventIcons, category: &str) -> Image<'static> {
        let (bits, color) = styles.artwork(category);
        if self.icons.len() >= 64 && !self.icons.contains_key(&(bits, color)) {
            self.icons.clear();
        }
        let handle = self.icons.entry((bits, color)).or_insert_with(|| {
            let rgba = icon_pixels(bits, color);
            ui.ctx().load_texture(
                "football-symbol",
                ColorImage::from_rgba_unmultiplied([7, 7], &rgba),
                egui::TextureOptions::NEAREST,
            )
        });
        image(handle, 14.)
    }
}

fn icon_pixels(bits: [u8; 7], [r, g, b]: [u8; 3]) -> [u8; 196] {
    let mut rgba = [0; 196];
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if bits[i / 7] & (64 >> (i % 7)) != 0 {
            pixel.copy_from_slice(&[r, g, b, 255]);
        }
    }
    rgba
}

pub(super) fn player_name(p: &Player) -> String {
    if p.jersey.is_empty() {
        p.name.clone()
    } else {
        format!("#{} {}", p.jersey, p.name)
    }
}

pub(super) struct EventRow<'a> {
    pub players: [Option<usize>; 2],
    pub caption: String,
    category: &'static str,
    portrait: &'a str,
    event: &'a Event,
}

impl<'a> EventRow<'a> {
    pub fn new(
        lang: &I18n,
        game: &Fixture,
        roster: &'a [Player],
        e: &'a Event,
        category: &'static str,
    ) -> Self {
        let other = e.partner();
        let [first, second] = e.participants(roster);
        let portrait = first.map_or(e.player_id.as_str(), |i| roster[i].id.as_str());
        let neutral = matches!(
            category,
            "kickoff" | "half" | "final" | "extra_time" | "added_time"
        ) || matches!(category, "other" | "shootout")
            && e.player.is_empty()
            && e.player_id.is_empty();
        let team = if neutral {
            ""
        } else if e.away {
            &game.away
        } else {
            &game.home
        };
        let mut parts = vec![e.clock.clone(), team.to_owned()];
        if let Some([home, away]) = e.score {
            parts.push(format!("{home}-{away}"));
        }
        parts.push(match category {
            "goal" => lang.t("archive-goal"),
            "other" if !e.label.is_empty() => e.label.clone(),
            "other" if !e.detail.is_empty() && e.player.is_empty() => e.detail.clone(),
            _ => feed::stage_label(lang, category),
        });
        if let Some(minutes) = e.announced_minutes() {
            parts.push(format!("+{minutes} min"));
        }
        let name = first.map_or_else(|| e.player.clone(), |i| player_name(&roster[i]));
        let partner = second.map_or_else(|| other.to_owned(), |i| player_name(&roster[i]));
        if !name.is_empty() {
            parts.push(if category == "substitution" {
                format!("{} {name}", lang.t("archive-in"))
            } else {
                name.clone()
            });
        }
        let duplicate = if second.is_some() {
            false
        } else if !e.second_id.is_empty() {
            e.second_id == e.player_id
        } else {
            other.eq_ignore_ascii_case(&e.player) || other.eq_ignore_ascii_case(&name)
        };
        if !partner.is_empty() && !duplicate {
            let role = match category {
                "substitution" => lang.t("archive-out"),
                "foul" => lang.t("archive-against"),
                _ if e.score.is_some() || !e.assist.is_empty() => lang.t("archive-assist"),
                _ => String::new(),
            };
            parts.push(format!("{role} {partner}").trim_start().to_owned());
        }
        parts.retain(|s| !s.is_empty());
        Self {
            players: [first, second],
            caption: parts.join("   "),
            category,
            portrait,
            event: e,
        }
    }

    pub fn show(
        &self,
        ui: &mut Ui,
        thumbs: &mut Thumbnails,
        styles: &feed::EventIcons,
        selected: bool,
    ) -> Response {
        let icon = thumbs.icon(ui, styles, self.category);
        let photo = thumbs.portrait(ui, self.portrait);
        let button = egui::Button::selectable(
            selected,
            (icon, photo, self.caption.as_str(), egui::Atom::grow()),
        );
        ui.add(
            button
                .min_size(egui::vec2(ui.available_width(), row_height(ui)))
                .truncate(),
        )
        .on_hover_ui(|ui| {
            ui.strong(&self.caption);
            if !self.event.detail.is_empty() && !self.caption.contains(&self.event.detail) {
                ui.label(&self.event.detail);
            }
        })
    }
}

pub(super) fn row_height(ui: &Ui) -> f32 {
    ui.spacing().interact_size.y.max(
        18_f32.max(ui.text_style_height(&egui::TextStyle::Button))
            + 2. * ui.spacing().button_padding.y,
    )
}

#[test]
fn custom_icon_preserves_orientation_color_and_transparency() {
    let style: feed::EventIcons = serde_json::from_value(serde_json::json!({
        "goal": {"icon": [64, 32, 16, 8, 4, 2, 1], "color": [34, 98, 220]}
    }))
    .unwrap();
    let (bits, color) = style.artwork("scored_penalty");
    for (i, pixel) in icon_pixels(bits, color)
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
    {
        assert_eq!(
            *pixel,
            if i % 8 == 0 {
                [34, 98, 220, 255]
            } else {
                [0; 4]
            }
        );
    }
}

#[test]
fn restarts_do_not_default_to_the_home_team() {
    let lang = I18n::new(crate::i18n::Language::English);
    let game = Fixture {
        home: "AZ".into(),
        ..Default::default()
    };
    let e = Event {
        code: "start-2nd-half".into(),
        detail: "Second half begins".into(),
        ..Default::default()
    };
    let row = EventRow::new(&lang, &game, &[], &e, feed::symbols::category(&e));
    assert_eq!(row.caption, "Second half begins");
}

#[test]
fn event_participants_prefer_ids_and_never_link_an_ambiguous_name() {
    let roster = ["Jay", "Jay", "Kai"].map(|name| Player {
        name: name.into(),
        ..Default::default()
    });
    let lang = I18n::new(crate::i18n::Language::English);
    let mut play = Event {
        player: "Jay".into(),
        assist: "Kai".into(),
        score: Some([2, 1]),
        ..Default::default()
    };
    let row = EventRow::new(&lang, &Fixture::default(), &roster, &play, "goal");
    assert_eq!(row.players, [None, Some(2)]);
    assert!(row.caption.contains("2-1") && row.caption.contains("Assist Kai"));
    play.second_id = "missing".into();
    let row = EventRow::new(&lang, &Fixture::default(), &roster, &play, "goal");
    assert_eq!(row.players, [None, None]);
}
