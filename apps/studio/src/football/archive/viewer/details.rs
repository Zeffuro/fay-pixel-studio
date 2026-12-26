use super::{I18n, Mode, Ui, Viewer, egui, event_text};
use crate::football::{
    feed::{EventIcons, symbols},
    rows::{EventRow, player_name, row_height},
};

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
                if crate::theme::sub_tab(ui, self.page == p, format!("{} ({count})", t(key)))
                    .clicked()
                    && self.page != p
                {
                    self.page = p;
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
        let mut selection = (self.options.mode == Mode::Player).then_some(self.options.player);
        crate::football::players::Roster::saved(m).show(
            ui,
            area,
            lang,
            needle,
            &mut self.thumbnails,
            (&mut selection, &mut self.reveal_player),
        );
        if let Some(i) = selection {
            self.options.player = i;
            self.options.mode = Mode::Player;
        }
    }
}
