use super::{I18n, Player, Roster, Ui, egui, player_name};
use egui::{Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};

fn rank(position: &str) -> u8 {
    let pos = position.to_ascii_lowercase();
    if pos.contains("keeper") || pos == "gk" || pos == "g" {
        0
    } else if pos.contains("defen")
        || pos.contains("back")
        || matches!(pos.as_str(), "d" | "df" | "cb" | "lb" | "rb")
    {
        1
    } else if pos.contains("forward")
        || pos.contains("striker")
        || matches!(pos.as_str(), "fw" | "f" | "st")
    {
        3
    } else {
        2
    }
}

fn lines(players: &[Player], away: bool, formation: &str) -> Vec<Vec<usize>> {
    let mut starters: Vec<_> = players
        .iter()
        .enumerate()
        .filter_map(|(i, p)| (p.away == away && p.starter).then_some(i))
        .collect();
    if starters.is_empty() || starters.len() > 11 {
        return vec![];
    }
    let mut widths: Vec<_> = formation
        .split(['-', '–'])
        .filter_map(|s| s.trim().parse::<usize>().ok())
        .collect();
    if widths.iter().all(|n| (1..=6).contains(n)) && widths.iter().sum::<usize>() == 10 {
        widths.insert(0, 1);
        let mut places = [None; 11];
        if starters.iter().all(|&i| {
            players[i].formation_place.is_some_and(|n| {
                (1..=11).contains(&n) && places[usize::from(n) - 1].replace(i).is_none()
            })
        }) {
            let mut rows = vec![];
            let mut offset = 0;
            for n in widths {
                rows.push(
                    places[offset..offset + n]
                        .iter()
                        .flatten()
                        .copied()
                        .collect(),
                );
                offset += n;
            }
            return rows;
        }
        starters.sort_by_key(|&i| rank(&players[i].position));
        if starters.len() == 11 {
            let mut iter = starters.into_iter();
            return widths
                .into_iter()
                .map(|n| iter.by_ref().take(n).collect())
                .collect();
        }
    }
    let mut rows = vec![];
    for role in 0..4 {
        let group: Vec<_> = starters
            .iter()
            .copied()
            .filter(|&i| rank(&players[i].position) == role)
            .collect();
        rows.extend(group.chunks(4).map(<[_]>::to_vec));
    }
    rows
}

impl Roster<'_> {
    pub(super) fn pitch(
        &self,
        ui: &mut Ui,
        lang: &I18n,
        needle: &str,
        selection: &mut Option<usize>,
        reveal: bool,
    ) -> bool {
        let id = ui.make_persistent_id(("formation", &self.game.id));
        if reveal || !needle.is_empty() {
            ui.data_mut(|d| d.remove::<Option<bool>>(id));
            return false;
        }
        let mut side = ui.data_mut(|d| d.get_temp::<Option<bool>>(id)).flatten();
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut side, None, lang.t("archive-lineups"));
            ui.label(lang.t("lineup-formations"));
            for (away, label) in [(false, &self.game.home), (true, &self.game.away)] {
                if ui.selectable_value(&mut side, Some(away), label).changed()
                    && selection
                        .and_then(|i| self.players.get(i))
                        .is_some_and(|p| p.away != away || !p.starter)
                {
                    *selection = None;
                }
            }
        });
        ui.data_mut(|d| d.insert_temp(id, side));
        let Some(away) = side else { return false };
        let formation = self.formations[usize::from(away)];
        let rows = lines(&self.players, away, formation);
        if rows.is_empty() {
            ui.weak(lang.t("lineup-unavailable"));
            return true;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(formation);
            ui.weak(lang.t("pitch-hint"));
        });
        let width = ui.available_width().clamp(100., 500.);
        let height = (width * 0.96)
            .clamp(240., 365.)
            .max(rows.len() as f32 * 46.);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter_at(rect);
        let field = rect.shrink(5.);
        let line = Stroke::new(1., Color32::from_rgb(107, 171, 148));
        painter.rect_filled(rect, 5., Color32::from_rgb(19, 83, 64));
        painter.rect_stroke(field, 0., line, StrokeKind::Inside);
        painter.hline(field.x_range(), field.center().y, line);
        painter.circle_stroke(field.center(), width * 0.11, line);
        for y in [field.top() + height * 0.07, field.bottom() - height * 0.07] {
            painter.rect_stroke(
                Rect::from_center_size(
                    pos2(field.center().x, y),
                    vec2(width * 0.52, height * 0.14),
                ),
                0.,
                line,
                StrokeKind::Inside,
            );
        }
        let h = field.height() / rows.len() as f32;
        for (row, group) in rows.iter().enumerate() {
            let w = field.width() / group.len().max(1) as f32;
            for (col, &i) in group.iter().enumerate() {
                let p = &self.players[i];
                let pos = pos2(
                    field.left() + (col as f32 + 0.5) * w,
                    field.bottom() - (row as f32 + 0.5) * h,
                );
                let cell = Rect::from_center_size(pos, vec2(w, h)).shrink(1.);
                let response = ui
                    .interact(cell, id.with(i), Sense::click())
                    .on_hover_text(format!("{}  {}", player_name(p), p.position));
                if response.clicked() {
                    *selection = Some(i);
                }
                let paint = painter.with_clip_rect(cell);
                let fill = if *selection == Some(i) {
                    Color32::GOLD
                } else if response.hovered() || response.has_focus() {
                    Color32::LIGHT_BLUE
                } else {
                    Color32::WHITE
                };
                let dot = pos - vec2(0., 7.);
                paint.circle_filled(dot, 12., fill);
                paint.text(
                    dot,
                    Align2::CENTER_CENTER,
                    if p.jersey.is_empty() { "·" } else { &p.jersey },
                    FontId::proportional(12.),
                    Color32::BLACK,
                );
                let name = p.name.split_whitespace().next_back().unwrap_or(&p.name);
                let caption = paint.layout(
                    name.to_owned(),
                    FontId::proportional(11.),
                    fill,
                    f32::INFINITY,
                );
                let x = (pos.x - caption.size().x * 0.5).max(cell.left());
                paint.galley(pos2(x, pos.y + 6.), caption, fill);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{i18n::Language, test_ui::visible};
    use egui::{Context, RawInput};
    use pixel_football::archive::Match;

    #[test]
    fn published_slots_keep_partial_rows_and_bad_input_falls_back_to_roles() {
        let mut players: Vec<_> = (1..=11)
            .rev()
            .map(|n| Player {
                starter: true,
                formation_place: Some(n),
                ..Default::default()
            })
            .collect();
        players[6].starter = false;
        assert_eq!(
            lines(&players, false, "4-2-3-1"),
            [vec![10], vec![9, 8, 7], vec![5, 4], vec![3, 2, 1], vec![0]]
        );
        players[3].formation_place = Some(0);
        players[10].position = "GK".into();
        let fallback = lines(&players, false, "4-2-3-1");
        assert_eq!(fallback[0], [10]);
        assert_eq!(fallback.iter().flatten().count(), 10);
        assert!(lines(&players, true, "0-10-99").is_empty());
    }

    #[test]
    fn clicking_away_shirt_opens_the_corresponding_player_stats() {
        let mut data = Match::default();
        data.game.home = "ABC".into();
        data.game.away = "XYZ".into();
        data.players.push(Player {
            starter: true,
            away: true,
            jersey: "24".into(),
            name: "Alex".into(),
            stats: vec![["Shots".into(), "7".into()]],
            ..Default::default()
        });
        let ctx = Context::default();
        let mut selection = None;
        let lang = I18n::new(Language::English);
        let mut draw = |events| {
            ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(280., 600.))),
                    ..Default::default()
                },
                |ui| {
                    Roster::saved(&data).show(
                        ui,
                        egui::ScrollArea::vertical(),
                        &lang,
                        "",
                        &mut Default::default(),
                        (&mut selection, &mut false),
                    )
                },
            )
        };
        for label in ["XYZ", "24"] {
            let pos = visible(&draw(vec![]), label).unwrap();
            for events in crate::test_ui::primary_click(pos) {
                draw(events);
            }
        }
        assert!(visible(&draw(vec![]), "Shots 7").is_some());
        assert_eq!(selection, Some(0));
    }
}
