use super::{I18n, Task, Ui, egui, league_name, store::Row};
use crate::football::{
    art,
    rows::{Thumbnails, row_height},
};
use egui::AtomExt;
use std::{collections::HashMap, ops::Range};

#[cfg(test)]
mod tests;

struct Entry {
    row: Row,
    terms: String,
}

#[derive(Default)]
pub(super) struct MatchList {
    entries: Vec<Entry>,
    clubs: Vec<(String, String)>,
    club: String,
    club_query: String,
    query: String,
    hits: Vec<usize>,
    thumbnails: Thumbnails,
    visible_range: Option<Range<usize>>,
    select_first: bool,
    reveal: bool,
}

impl MatchList {
    pub(super) fn position(&self, id: &str) -> Option<usize> {
        self.hits.iter().position(|&i| self.entries[i].row.id == id)
    }

    pub fn replace(&mut self, rows: Vec<Row>) {
        let mut clubs = HashMap::new();
        self.entries = rows
            .into_iter()
            .map(|row| {
                for (id, name) in &row.clubs {
                    if !id.is_empty() && !name.is_empty() {
                        clubs.entry(id.clone()).or_insert_with(|| name.clone());
                    }
                }
                let terms = format!(
                    "{} {} {} {} {} {}",
                    row.date,
                    row.teams,
                    row.title,
                    row.league,
                    row.id,
                    league_name(&row.league)
                )
                .to_lowercase();
                Entry { row, terms }
            })
            .collect();
        if !clubs.contains_key(&self.club) {
            self.club.clear();
        }
        let mut counts = HashMap::new();
        for name in clubs.values() {
            *counts.entry(name.to_lowercase()).or_insert(0) += 1;
        }
        self.clubs = clubs
            .into_iter()
            .map(|(id, mut name)| {
                if counts[&name.to_lowercase()] > 1 {
                    name.push_str(&format!(" (#{id})"));
                }
                (id, name)
            })
            .collect();
        self.clubs
            .sort_by_cached_key(|(_, name)| name.to_lowercase());
        self.refilter();
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        self.hits.clear();
        for (i, entry) in self.entries.iter().enumerate() {
            if (self.club.is_empty() || entry.row.clubs.iter().any(|(id, _)| id == &self.club))
                && terms.iter().all(|&word| {
                    if word
                        .split_once('-')
                        .is_some_and(|(a, b)| a.parse::<u8>().is_ok() && b.parse::<u8>().is_ok())
                    {
                        entry
                            .row
                            .title
                            .split_whitespace()
                            .any(|token| token == word)
                    } else {
                        entry.terms.contains(word)
                    }
                })
            {
                self.hits.push(i);
            }
        }
        self.select_first = true;
        self.reveal = true;
        self.visible_range = None;
    }

    fn picker(&mut self, ui: &mut Ui, lang: &I18n) -> bool {
        let all = lang.t("archive-all");
        let label = self
            .clubs
            .iter()
            .find(|(id, _)| *id == self.club)
            .map_or(&all, |(_, name)| name);
        let mut changed = false;
        let popup = egui::ComboBox::from_id_salt("saved-club")
            .selected_text(label)
            .width(165.)
            .truncate()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.club_query)
                        .hint_text(lang.t("archive-find"))
                        .desired_width(165.),
                );
                if ui
                    .selectable_value(&mut self.club, String::new(), all.as_str())
                    .clicked()
                {
                    changed = true;
                    ui.close();
                }
                let query = self.club_query.trim().to_lowercase();
                for (id, name) in &self.clubs {
                    if (query.is_empty() || name.to_lowercase().contains(&query) || id == &query)
                        && ui
                            .selectable_value(&mut self.club, id.clone(), name.as_str())
                            .clicked()
                    {
                        changed = true;
                        ui.close();
                    }
                }
            });
        if popup.inner.is_none() {
            self.club_query.clear();
        }
        changed
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        lang: &I18n,
        selected: Option<&str>,
        ready: bool,
    ) -> (bool, Option<Task>) {
        let mut task = None;
        ui.horizontal_wrapped(|ui| {
            let club = self.picker(ui, lang);
            if ui.available_size_before_wrap().x < 211. {
                ui.end_row();
            }
            let search = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(lang.t("archive-search"))
                    .desired_width(195.),
            );
            if club || search.changed() {
                self.refilter();
            }
            if (!self.query.is_empty() || !self.club.is_empty())
                && ui.small_button(lang.t("settings-clear")).clicked()
            {
                self.query.clear();
                self.club.clear();
                self.refilter();
            }
            let count = format!(
                "{} / {} {}",
                self.hits.len(),
                self.entries.len(),
                lang.t("archive-games")
            );
            ui.add(egui::Label::new(egui::RichText::new(count).weak()).extend());
            if ui
                .add_enabled(ready, egui::Button::new(lang.t("archive-list")))
                .clicked()
            {
                task = Some(Task::List(selected.map(str::to_owned)));
            }
        });
        if self.hits.is_empty() {
            if ready {
                ui.weak(lang.t("archive-empty"));
            }
            return (false, task);
        }
        let row_at = |i: usize| &self.entries[self.hits[i]].row;
        let current = selected.and_then(|id| self.position(id));
        let height = row_height(ui);
        let mut area = egui::ScrollArea::vertical()
            .id_salt("games")
            .max_height(136.);
        if self.reveal {
            area = area.vertical_scroll_offset(
                current.unwrap_or_default().saturating_sub(2) as f32
                    * (height + ui.spacing().item_spacing.y),
            );
            self.reveal = false;
        }
        area.show_rows(ui, height, self.hits.len(), |ui, range| {
            if self.visible_range.as_ref() != Some(&range) {
                let ids = range
                    .clone()
                    .flat_map(|i| row_at(i).clubs.iter().map(|(id, _)| id.as_str()));
                art::warm_badges(ids, ui.ctx());
                self.visible_range = Some(range.clone());
            }
            for i in range {
                let r = row_at(i);
                let clicked = ui
                    .push_id(&r.id, |ui| {
                        game_button(ui, lang, r, current == Some(i), &mut self.thumbnails, ready)
                    })
                    .inner;
                if clicked {
                    task = Some(Task::Load(r.id.clone()));
                }
            }
        });
        if ready && std::mem::take(&mut self.select_first) && current.is_none() && task.is_none() {
            task = Some(Task::Load(row_at(0).id.clone()));
        }
        (
            current.is_some() && !matches!(task, Some(Task::Load(_))),
            task,
        )
    }
}

fn game_button(
    ui: &mut Ui,
    lang: &I18n,
    row: &Row,
    selected: bool,
    thumbs: &mut Thumbnails,
    ready: bool,
) -> bool {
    let phase = lang.t(match row.phase {
        "final" => "live-final",
        "half" => "live-half",
        "pre" => "archive-phase-pre",
        "live" => "archive-phase-live",
        _ => "archive-phase-unknown",
    });
    let [home, away] = row.clubs.each_ref().map(|(id, name)| {
        thumbs
            .photo(ui, id, true, 18.)
            .map(egui::Atom::from)
            .unwrap_or_else(|| {
                let code = name.chars().take(2).collect::<String>().to_uppercase();
                egui::RichText::new(code)
                    .weak()
                    .size(10.)
                    .atom_size(egui::vec2(18., 12.))
            })
    });
    let details = format!("{}    {phase}    {}", row.date, league_name(&row.league));
    let label = if ui.available_width() < 360. {
        format!("{}   {phase}   {}", row.title, row.date)
    } else {
        format!("{}    {details}", row.title)
    };
    let button = egui::Button::selectable(
        selected,
        (home, away, label.atom_shrink(true), egui::Atom::grow()),
    )
    .min_size(egui::vec2(ui.available_width(), row_height(ui)))
    .truncate();
    ui.add_enabled(ready, button)
        .on_hover_ui(|ui| {
            ui.strong(&row.title);
            ui.label(format!("{}  /  {}", row.clubs[0].1, row.clubs[1].1));
            ui.label(details);
        })
        .clicked()
}
