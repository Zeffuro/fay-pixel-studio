use super::{I18n, Index, Ui, egui};
use chrono::{DateTime, Datelike, Local};
use std::collections::{BTreeMap, BTreeSet};

const STATS: [&str; 8] = [
    "season-minutes",
    "live-goals",
    "archive-assist",
    "season-shots",
    "season-on-target",
    "match-yellow",
    "match-red",
    "live-play-save",
];

fn stat(key: &str) -> Option<usize> {
    match key
        .trim()
        .to_ascii_lowercase()
        .replace([' ', '_', '-'], "")
        .as_str()
    {
        "minutesplayed" | "minutes" | "min" => Some(0),
        "goals" | "totalgoals" | "g" | "gls" => Some(1),
        "goalassists" | "assists" | "a" | "ast" => Some(2),
        "shots" | "shotstotal" | "totalshots" | "sh" => Some(3),
        "shotsontarget" | "shotsongoal" | "sot" | "sog" => Some(4),
        "yellowcards" | "yellowcard" | "yc" => Some(5),
        "redcards" | "redcard" | "rc" => Some(6),
        "saves" | "totalsaves" | "sv" => Some(7),
        _ => None,
    }
}

#[derive(Default)]
struct Totals {
    starts: usize,
    rosters: usize,
    values: [(u64, usize); STATS.len()],
}

impl Totals {
    fn value(&self, i: usize) -> String {
        let (count, matches) = self.values[i];
        if matches == 0 {
            "—".into()
        } else if matches == self.rosters {
            count.to_string()
        } else {
            format!("{count} ({matches})")
        }
    }
}

fn totals(index: &Index, player: usize, calendar: bool) -> BTreeMap<i32, Totals> {
    let mut seasons = BTreeMap::<i32, Totals>::new();
    for &(m, p) in &index.players[player].rows {
        let report = &index.reports[m];
        if !report.game.finished {
            continue;
        }
        let Some(date) = DateTime::from_timestamp(report.game.kickoff_unix, 0) else {
            continue;
        };
        let local = date.with_timezone(&Local);
        let year = local.year() - i32::from(!calendar && local.month() < 7);
        let data = seasons.entry(year).or_default();
        let player = &report.players[p];
        data.rosters += 1;
        data.starts += usize::from(player.starter);
        let mut counted = [false; STATS.len()];
        for [label, raw] in &player.stats {
            if let Some(i) = stat(label)
                && !counted[i]
                && let Ok(value) = raw.trim().trim_end_matches(['\'', '′']).parse::<u32>()
            {
                data.values[i].0 += u64::from(value);
                data.values[i].1 += 1;
                counted[i] = true;
            }
        }
    }
    seasons
}

#[derive(Default)]
pub(super) struct Comparison {
    calendar: bool,
    year: Option<i32>,
    pinned: Option<usize>,
    cache: Vec<(usize, BTreeMap<i32, Totals>)>,
}

impl Comparison {
    pub(super) fn show(&mut self, ui: &mut Ui, lang: &I18n, index: &Index, current: usize) {
        let t = |key| lang.t(key);
        ui.horizontal_wrapped(|ui| {
            if let Some(id) = self.pinned {
                ui.label(format!(
                    "A · {} ({})",
                    index.latest(id).1.name,
                    index.latest(id).1.id
                ));
                if ui.small_button(t("remove")).clicked() {
                    self.pinned = None;
                }
            } else if ui.button(t("season-compare")).clicked() {
                self.pinned = Some(current);
            }
        });
        if self.pinned == Some(current) {
            ui.weak(t("season-choose"));
        }
        if ui
            .checkbox(&mut self.calendar, t("season-calendar"))
            .changed()
        {
            self.year = None;
            self.cache.clear();
        }
        let ids: Vec<_> = self
            .pinned
            .filter(|&p| p != current)
            .into_iter()
            .chain([current])
            .collect();
        if self.cache.iter().map(|(i, _)| *i).ne(ids.iter().copied()) {
            self.cache = ids
                .iter()
                .map(|&i| (i, totals(index, i, self.calendar)))
                .collect();
        }
        let years: BTreeSet<_> = self
            .cache
            .iter()
            .flat_map(|(_, data)| data.keys().copied())
            .collect();
        let Some(&latest) = years.last() else {
            ui.weak(t("archive-no-stats"));
            return;
        };
        let year = self.year.filter(|y| years.contains(y)).unwrap_or(latest);
        let label = |year: i32| {
            if self.calendar {
                year.to_string()
            } else {
                format!("{year}/{}", year + 1)
            }
        };
        egui::ComboBox::from_id_salt("season")
            .selected_text(label(year))
            .show_ui(ui, |ui| {
                for &y in years.iter().rev() {
                    if ui.selectable_label(y == year, label(y)).clicked() {
                        self.year = Some(y);
                    }
                }
            });
        if ids.len() == 2 {
            ui.label(format!(
                "B · {} ({})",
                index.latest(current).1.name,
                index.latest(current).1.id
            ));
        }
        ui.weak(t("season-hint"));
        egui::Grid::new("season-table")
            .striped(true)
            .min_col_width(32.)
            .show(ui, |ui| {
                ui.strong(t("archive-stats"));
                ui.strong("A");
                if ids.len() == 2 {
                    ui.strong("B");
                }
                ui.end_row();
                for (i, key) in ["archive-lineups", "archive-starter"]
                    .into_iter()
                    .chain(STATS)
                    .enumerate()
                {
                    ui.label(t(key));
                    for (_, seasons) in &self.cache {
                        let value = match (seasons.get(&year), i) {
                            (None, _) => "—".into(),
                            (Some(data), 0) => data.rosters.to_string(),
                            (Some(data), 1) => data.starts.to_string(),
                            (Some(data), _) => data.value(i - 2),
                        };
                        ui.label(value);
                    }
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::football::{
        archive::history_fixture,
        players::explorer::{BUDGET, Progress},
    };

    #[test]
    fn pinning_a_player_keeps_both_columns_after_a_different_search() -> anyhow::Result<()> {
        use crate::{i18n::Language, test_ui::visible};
        use egui::{Context, RawInput, Rect};
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("matches.sqlite3");
        history_fixture(&path)?;
        let index = Index::read(&path, &Progress::default(), BUDGET).unwrap();
        let mut results = super::super::Results::new(index, "7");
        let lang = I18n::new(Language::English);
        let ctx = Context::default();
        let draw = |results: &mut super::super::Results, events| {
            ctx.run_ui(
                RawInput {
                    events,
                    screen_rect: Some(Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280., 730.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    results
                        .season
                        .show(ui, &lang, &results.index, results.player.unwrap())
                },
            )
        };
        let pos = visible(&draw(&mut results, vec![]), "Pin for comparison").unwrap();
        for events in crate::test_ui::primary_click(pos) {
            draw(&mut results, events);
        }
        results.search("71");
        let frame = draw(&mut results, vec![]);
        assert!(visible(&frame, "A · Alex (7)").is_some());
        assert!(visible(&frame, "B · Alex (71)").is_some());
        Ok(())
    }

    #[test]
    fn totals_separate_namesakes_and_seasons_without_counting_missing_stats_or_live_games()
    -> anyhow::Result<()> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("matches.sqlite3");
        history_fixture(&path)?;
        let mut index = Index::read(&path, &Progress::default(), BUDGET).unwrap();
        let id = index.search("7")[0];
        let other = index.search("71")[0];
        let (m, p) = index.players[id].rows[0];
        index.reports[m].players[p].stats.extend([
            ["SH".into(), "8".into()],
            ["G".into(), "0".into()],
            ["Assists".into(), "—".into()],
            ["Shots on target".into(), "2".into()],
            ["Minutes".into(), "61'".into()],
        ]);
        let data = totals(&index, id, false);
        let season = &data[&2025];
        assert_eq!((season.rosters, season.starts), (2, 1));
        assert_eq!(season.value(3), "4");
        assert_eq!(season.value(1), "0 (1)");
        assert_eq!(season.value(2), "—");
        assert_eq!(season.value(4), "2 (1)");
        assert_eq!(season.value(0), "61 (1)");
        assert_eq!(totals(&index, other, false)[&2025].value(3), "—");
        index.reports[m].game.kickoff_unix = "2026-07-04T10:00:00Z"
            .parse::<DateTime<chrono::Utc>>()?
            .timestamp();
        assert_eq!(totals(&index, id, false)[&2026].value(3), "3");
        assert_eq!(totals(&index, id, true)[&2026].value(3), "4");
        index.reports[m].game.finished = false;
        assert_eq!(totals(&index, id, true)[&2026].value(3), "1");
        Ok(())
    }
}
