use super::rows::{Thumbnails, player_name, row_height};
use crate::{Editor, I18n};
use eframe::egui::{self, Ui};
use pixel_football::{
    archive::{Match, Player},
    live::{Fixture, Lineup, Starter},
};

mod explorer;
mod formation;
#[cfg(test)]
mod tests;

fn role(lang: &I18n, p: &Player) -> String {
    lang.t(if p.starter {
        "archive-starter"
    } else {
        "archive-bench"
    })
}

fn stats(ui: &mut Ui, lang: &I18n, p: &Player) {
    if p.stats.is_empty() {
        ui.weak(lang.t("archive-no-stats"));
    } else {
        ui.horizontal_wrapped(|ui| {
            for [key, val] in &p.stats {
                ui.label(format!("{key} {val}"));
            }
        });
    }
}

pub(super) struct Roster<'a> {
    game: &'a Fixture,
    players: std::borrow::Cow<'a, [Player]>,
    formations: [&'a str; 2],
}

impl<'a> Roster<'a> {
    pub fn saved(data: &'a Match) -> Self {
        Self {
            game: &data.game,
            players: (&data.players[..]).into(),
            formations: data.formations.each_ref().map(String::as_str),
        }
    }

    pub fn show(
        &self,
        ui: &mut Ui,
        area: egui::ScrollArea,
        lang: &I18n,
        needle: &str,
        photos: &mut Thumbnails,
        state: (&mut Option<usize>, &mut bool),
    ) {
        let (selection, reveal) = state;
        if !self.pitch(ui, lang, needle, selection, *reveal) {
            area.show(ui, |ui| {
                self.list(ui, lang, needle, photos, selection, reveal)
            });
        }
        if let Some(p) = selection.and_then(|idx| self.players.get(idx)) {
            ui.horizontal_top(|ui| {
                if let Some(photo) = photos.photo(ui, &p.id, false, 48.) {
                    ui.add(photo);
                }
                ui.vertical(|ui| {
                    let team = if p.away {
                        &self.game.away
                    } else {
                        &self.game.home
                    };
                    ui.strong(format!(
                        "{}    {team}    {}    {}",
                        player_name(p),
                        p.position,
                        role(lang, p)
                    ));
                    stats(ui, lang, p);
                });
            });
        }
    }

    fn list(
        &self,
        ui: &mut Ui,
        lang: &I18n,
        needle: &str,
        photos: &mut Thumbnails,
        selection: &mut Option<usize>,
        reveal: &mut bool,
    ) {
        let mut found = false;
        for (away, team, name, id) in [
            (
                false,
                &self.game.home,
                &self.game.home_name,
                &self.game.home_id,
            ),
            (
                true,
                &self.game.away,
                &self.game.away_name,
                &self.game.away_id,
            ),
        ] {
            let mut header = false;
            for starter in [true, false] {
                for (i, p) in self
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
                        && !name.to_lowercase().contains(needle)
                    {
                        continue;
                    }
                    found = true;
                    if !header {
                        ui.horizontal(|ui| {
                            if let Some(badge) = photos.photo(ui, id, true, 18.) {
                                ui.add(badge);
                            }
                            ui.strong(if name.is_empty() { team } else { name });
                            ui.weak(self.formations[usize::from(away)]);
                        });
                        header = true;
                    }
                    let selected = *selection == Some(i);
                    let photo = photos.portrait(ui, &p.id);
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
                        *selection = Some(i);
                    }
                    if selected && *reveal {
                        response.scroll_to_me(Some(egui::Align::Center));
                        response.request_focus();
                        *reveal = false;
                    }
                }
            }
        }
        if !found {
            ui.weak(lang.t("archive-no-rows"));
        }
    }
}

#[derive(Default)]
pub(super) struct Browser {
    saved: bool,
    history: Option<explorer::Explorer>,
    search: String,
    photos: Thumbnails,
    game: Option<(bool, String)>,
    selected: Option<Player>,
    reveal: bool,
}

fn starter(p: &Starter, away: bool) -> Player {
    Player {
        id: p.id.clone(),
        name: p.name.clone(),
        jersey: p.number.clone(),
        starter: true,
        away,
        ..Player::default()
    }
}

fn starters(sides: &[Lineup; 2]) -> Vec<Player> {
    sides
        .iter()
        .enumerate()
        .flat_map(|(side, lineup)| lineup.starters.iter().map(move |p| starter(p, side == 1)))
        .collect()
}

fn same_player(a: &Player, b: &Player) -> bool {
    a.away == b.away
        && if a.id.is_empty() || b.id.is_empty() {
            a.name == b.name && a.jersey == b.jersey
        } else {
            a.id == b.id
        }
}

impl Browser {
    pub(super) fn open_starter(&mut self, game: &Fixture, p: &Starter, away: bool) {
        self.select_match(false);
        self.game = Some((false, game.id.clone()));
        self.search.clear();
        self.selected = Some(starter(p, away));
        self.reveal = true;
    }

    pub(super) fn select_match(&mut self, saved: bool) {
        self.saved = saved;
        self.history = None;
    }

    fn show(&mut self, ui: &mut Ui, lang: &I18n, roster: Roster<'_>) {
        let game = roster.game;
        let key = (self.saved, game.id.clone());
        if self.game.as_ref() != Some(&key) {
            self.selected = None;
            self.reveal = false;
            self.search.clear();
            self.game = Some(key);
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{}  –  {}", game.home, game.away));
            ui.weak(&game.kickoff);
        });
        if roster.players.is_empty() {
            ui.weak(lang.t(if self.saved {
                "archive-no-players"
            } else {
                "lineup-unavailable"
            }));
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} ({})",
                lang.t("archive-players"),
                roster.players.len()
            ));
            let field = egui::TextEdit::singleline(&mut self.search)
                .hint_text(lang.t("live-player-search"))
                .desired_width(ui.available_width().min(250.));
            if ui.add(field).changed() {
                self.selected = None;
            }
            if !self.search.is_empty() && ui.small_button(lang.t("settings-clear")).clicked() {
                self.search.clear();
            }
        });
        let needle = self.search.trim().to_lowercase();
        let area = egui::ScrollArea::vertical()
            .id_salt(("players", &self.game, &needle))
            .max_height((ui.available_height() - 94.).clamp(155., 540.));
        let current = self
            .selected
            .as_ref()
            .and_then(|p| roster.players.iter().position(|row| same_player(p, row)));
        let mut selected = current;
        self.reveal &= current.is_some();
        roster.show(
            ui,
            area,
            lang,
            &needle,
            &mut self.photos,
            (&mut selected, &mut self.reveal),
        );
        if current != selected || selected.is_none() {
            self.selected = selected.map(|i| roster.players[i].clone());
        }
    }
}

impl Editor {
    pub(crate) fn open_player_history(&mut self) {
        self.open_football(super::Page::Players);
        self.live_match.players.history.get_or_insert_default();
    }

    pub(super) fn football_players(&mut self, ui: &mut Ui) {
        let live = &mut self.live_match;
        let browser = &mut live.players;
        let t = |key| self.lang.t(key);
        ui.horizontal_wrapped(|ui| {
            for (saved, label) in [(false, "live-preview-feed"), (true, "archive-title")] {
                if crate::theme::sub_tab(
                    ui,
                    browser.history.is_none() && browser.saved == saved,
                    t(label),
                )
                .clicked()
                {
                    browser.select_match(saved);
                }
            }
            if crate::theme::sub_tab(ui, browser.history.is_some(), t("explorer-title")).clicked() {
                browser.history.get_or_insert_default();
            }
        });
        if let Some(history) = &mut browser.history {
            history.show(ui, &self.lang, &mut browser.photos);
            return;
        }
        if browser.saved {
            if let Some(data) = self.archive.player_match(ui, &self.lang) {
                browser.show(ui, &self.lang, Roster::saved(data));
            }
            return;
        }
        let following = live.options.enabled && live.options.target.is_some();
        ui.horizontal_wrapped(|ui| {
            if ui.button(t("live-open")).clicked() {
                live.page = super::Page::Live;
            }
            if following && ui.button(t("live-refresh")).clicked() {
                live.feed.refresh();
            }
        });
        if !following {
            ui.weak(t(if live.options.enabled {
                "lineup-follow"
            } else {
                "live-offline"
            }));
            return;
        }
        let report = live.feed.report();
        let Some(game) = report.game.as_ref() else {
            ui.weak(t("live-no-game"));
            return;
        };
        let report_data = report.summary.as_deref().filter(|s| s.game.id == game.id);
        let sides = report
            .lineups
            .as_ref()
            .and_then(|l| l.as_deref().ok())
            .or_else(|| report_data.map(|d| &d.lineups));
        if report.details_failed || matches!(report.lineups, Some(Err(_))) {
            ui.weak(t("lineup-failed"));
        }
        let Some(sides) = sides else {
            ui.strong(format!("{}  –  {}", game.home, game.away));
            if report.lineups.is_none() && !report.details_failed {
                ui.weak(t("lineup-loading"));
            }
            return;
        };
        let players = match report_data {
            Some(data) if !data.players.is_empty() => data.players.as_slice().into(),
            _ => starters(sides).into(),
        };
        browser.show(
            ui,
            &self.lang,
            Roster {
                game,
                players,
                formations: sides.each_ref().map(|side| side.formation.as_str()),
            },
        );
    }
}
