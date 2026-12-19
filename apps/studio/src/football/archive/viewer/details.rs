use super::{I18n, Mode, Ui, Viewer, egui, event_text};
use crate::football::{
    feed::{EventIcons, symbols},
    rows::{EventRow, player_name, row_height},
};
use pixel_football::archive::Player;

fn role(lang: &I18n, p: &Player) -> String {
    lang.t(if p.starter {
        "archive-starter"
    } else {
        "archive-bench"
    })
}

impl Viewer {
    pub(super) fn rows(&mut self, ui: &mut Ui, lang: &I18n, styles: &EventIcons) {
        let t = |key| lang.t(key);
        let m = &self.data;
        ui.horizontal_wrapped(|ui| {
            for (p, key, count) in [
                (0, "archive-events", m.events.len()),
                (1, "archive-players", m.players.len()),
                (2, "archive-stats", m.stats.len()),
            ] {
                if ui
                    .selectable_value(&mut self.page, p, format!("{} ({count})", t(key)))
                    .changed()
                {
                    self.search.clear();
                    self.reveal_player = false;
                }
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text(t("archive-find"))
                    .desired_width(125.),
            );
        });
        let needle = self.search.trim().to_lowercase();
        let area = egui::ScrollArea::vertical()
            .id_salt(("archive-details", self.page, &m.game.id))
            .max_height(164.);
        match self.page {
            0 => self.events(ui, area, lang, styles, &needle),
            1 => self.roster(ui, area, lang, &needle),
            _ => {
                area.show(ui, |ui| {
                    egui::Grid::new("match-stats").striped(true).show(ui, |ui| {
                        ui.label("");
                        ui.strong(&m.game.home);
                        ui.strong(&m.game.away);
                        ui.end_row();
                        for [key, h, a] in &m.stats {
                            if key.to_lowercase().contains(&needle) {
                                ui.label(key);
                                ui.label(h);
                                ui.label(a);
                                ui.end_row();
                            }
                        }
                    });
                });
            }
        }
    }

    fn events(
        &mut self,
        ui: &mut Ui,
        area: egui::ScrollArea,
        lang: &I18n,
        styles: &EventIcons,
        needle: &str,
    ) {
        let m = &self.data;
        let opt = &mut self.options;
        let row = |index: usize| {
            let e = &m.events[index];
            EventRow::new(lang, &m.game, &m.players, e, symbols::replay_category(m, e))
        };
        let filtered: Vec<_> = m
            .events
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (needle.is_empty()
                    || e.detail.to_lowercase().contains(needle)
                    || event_text(e).to_lowercase().contains(needle)
                    || row(i).caption.to_lowercase().contains(needle))
                .then_some(i)
            })
            .collect();
        if filtered.is_empty() {
            ui.weak(lang.t(if needle.is_empty() {
                "archive-no-data"
            } else {
                "archive-no-rows"
            }));
            return;
        }
        let mut open = None;
        area.show_rows(ui, row_height(ui), filtered.len(), |ui, range| {
            for &i in &filtered[range] {
                let item = row(i);
                let selected = opt.mode == Mode::One && opt.event == i;
                let response = ui
                    .push_id(i, |ui| {
                        item.show(ui, &mut self.thumbnails, styles, selected)
                    })
                    .inner;
                if response.double_clicked() && selected {
                    open = item.players.into_iter().flatten().next();
                }
                if response.clicked() {
                    response.request_focus();
                    opt.event = i;
                    opt.mode = Mode::One;
                }
                if item.players.iter().any(Option::is_some) {
                    response.context_menu(|ui| {
                        ui.weak(lang.t("archive-open-player"));
                        for idx in item.players.into_iter().flatten() {
                            if ui.button(player_name(&m.players[idx])).clicked() {
                                open = Some(idx);
                                ui.close();
                            }
                        }
                    });
                }
            }
        });
        if opt.mode == Mode::One && filtered.contains(&opt.event) {
            let item = row(opt.event);
            if item.players.iter().any(Option::is_some) {
                ui.horizontal_wrapped(|ui| {
                    ui.weak(lang.t("archive-player"));
                    for idx in item.players.into_iter().flatten() {
                        let p = &m.players[idx];
                        let button =
                            if let Some(photo) = self.thumbnails.photo(ui, &p.id, false, 18.) {
                                egui::Button::new((photo, player_name(p)))
                            } else {
                                egui::Button::new(player_name(p))
                            };
                        if ui
                            .add(button)
                            .on_hover_text(lang.t("archive-open-player"))
                            .clicked()
                        {
                            open = Some(idx);
                        }
                    }
                });
            }
        }
        if let Some(index) = open {
            opt.player = index;
            opt.mode = Mode::Player;
            self.page = 1;
            self.search.clear();
            self.reveal_player = true;
            ui.ctx().request_repaint();
        }
    }

    fn roster(&mut self, ui: &mut Ui, area: egui::ScrollArea, lang: &I18n, needle: &str) {
        let m = &self.data;
        if m.players.is_empty() {
            ui.weak(lang.t("archive-no-players"));
            return;
        }
        let opt = &mut self.options;
        let mut found = false;
        area.show(ui, |ui| {
            for (away, team, id) in [
                (false, &m.game.home, &m.game.home_id),
                (true, &m.game.away, &m.game.away_id),
            ] {
                let mut header = false;
                for starter in [true, false] {
                    for (i, p) in m
                        .players
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| p.away == away && p.starter == starter)
                    {
                        let label =
                            format!("{}    {}    {}", player_name(p), p.position, role(lang, p));
                        if !needle.is_empty()
                            && !label.to_lowercase().contains(needle)
                            && !team.to_lowercase().contains(needle)
                        {
                            continue;
                        }
                        found = true;
                        if !header {
                            ui.horizontal(|ui| {
                                if let Some(badge) = self.thumbnails.photo(ui, id, true, 18.) {
                                    ui.add(badge);
                                }
                                ui.strong(team);
                                ui.weak(&m.formations[usize::from(away)]);
                            });
                            header = true;
                        }
                        let selected = opt.mode == Mode::Player && opt.player == i;
                        let photo = self.thumbnails.portrait(ui, &p.id);
                        let button = egui::Button::selectable(
                            selected,
                            (photo, label.as_str(), egui::Atom::grow()),
                        );
                        let response = ui
                            .push_id(i, |ui| {
                                ui.add(
                                    button
                                        .min_size(egui::vec2(ui.available_width(), row_height(ui)))
                                        .truncate(),
                                )
                            })
                            .inner
                            .on_hover_text(&label);
                        if response.clicked() {
                            opt.player = i;
                            opt.mode = Mode::Player;
                        }
                        if selected && self.reveal_player {
                            response.scroll_to_me(Some(egui::Align::Center));
                            response.request_focus();
                            self.reveal_player = false;
                        }
                    }
                }
            }
            if !found {
                ui.weak(lang.t("archive-no-rows"));
            }
        });
        if opt.mode == Mode::Player
            && let Some(p) = m.players.get(opt.player)
        {
            ui.horizontal_top(|ui| {
                if let Some(photo) = self.thumbnails.photo(ui, &p.id, false, 48.) {
                    ui.add(photo);
                }
                ui.vertical(|ui| {
                    let team = if p.away { &m.game.away } else { &m.game.home };
                    ui.strong(format!(
                        "{}    {team}    {}    {}",
                        player_name(p),
                        p.position,
                        role(lang, p)
                    ));
                    if p.stats.is_empty() {
                        ui.weak(lang.t("archive-no-stats"));
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            for [key, val] in &p.stats {
                                ui.label(format!("{key} {val}"));
                            }
                        });
                    }
                });
            });
        }
    }
}
