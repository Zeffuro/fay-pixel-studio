use super::{I18n, Ui, egui, feed, live};
use std::{
    ops::Range,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(in crate::football) struct Inspector {
    pub(in crate::football) open: bool,
    query: String,
    source: Weak<String>,
    rows: Vec<Range<usize>>,
}

fn lines(json: &str, query: &str) -> Vec<Range<usize>> {
    let query = query.trim().to_lowercase();
    let mut rows = Vec::new();
    let mut start = 0;
    for line in json.split('\n') {
        let end = start + line.len();
        if query.is_empty() || line.to_lowercase().contains(&query) {
            while start < end {
                let next = json.floor_char_boundary((start + 2048).min(end));
                rows.push(start..next);
                start = next;
            }
        }
        start = end + 1;
    }
    rows
}

fn overview(ui: &mut Ui, lang: &I18n, summary: &live::Summary) {
    let t = |key| lang.t(key);
    let game = &summary.game;
    let stats = &summary.stats;
    let period = if stats.period == 0 {
        "–".into()
    } else {
        stats.period.to_string()
    };
    let clock = if game.clock.is_empty() {
        t("match-no-clock")
    } else {
        game.clock.clone()
    };
    ui.strong(format!(
        "{} {}–{} {}  ·  {clock}  ·  {} {period}",
        game.home,
        game.home_score,
        game.away_score,
        game.away,
        t("match-period")
    ));
    let mut coverage = Vec::new();
    for (available, key) in [
        (stats.commentary, "match-commentary"),
        (summary.key_events, "match-highlights"),
        (summary.boxscore, "archive-stats"),
    ] {
        if available {
            coverage.push(t(key));
        }
    }
    if coverage.is_empty() {
        coverage.push(t("match-score-only"));
    }
    ui.label(format!(
        "{}  ·  {}",
        t("match-coverage"),
        coverage.join(" · ")
    ));
    let mut totals = Vec::new();
    for (i, key) in [
        "match-corners",
        "match-red",
        "match-yellow",
        "match-penalties",
    ]
    .iter()
    .enumerate()
    {
        let [home, away] = stats.totals.map(|team| team[i]);
        if home.is_some() || away.is_some() {
            let value = |n: Option<u16>| n.map_or_else(|| "–".into(), |n| n.to_string());
            totals.push(format!("{} {}–{}", t(key), value(home), value(away)));
        }
    }
    if !totals.is_empty() {
        ui.label(totals.join(" · "));
    }
}

impl Inspector {
    pub fn show(&mut self, ui: &mut Ui, lang: &I18n, report: &feed::Report) {
        let t = |key| lang.t(key);
        let Some(game) = &report.game else {
            *self = Self::default();
            return;
        };
        ui.collapsing(t("match-data"), |ui| {
            if report.details_failed {
                ui.weak(t("live-history-error"));
            }
            let Some(summary) = &report.summary else {
                if !report.details_failed {
                    ui.weak(t("match-waiting"));
                }
                return;
            };
            overview(ui, lang, summary);
            if summary.json.is_none() {
                ui.weak(t("match-size-limit"));
            } else if ui.button(t("match-raw")).clicked() {
                self.open = true;
            }
            if !report.activity.is_empty() {
                ui.strong(t("match-activity"));
                egui::ScrollArea::vertical()
                    .id_salt(("activity", &game.id))
                    .max_height(170.)
                    .show_rows(
                        ui,
                        ui.text_style_height(&egui::TextStyle::Body),
                        report.activity.len(),
                        |ui, range| {
                            for i in range {
                                let text = report.activity[i].as_ref();
                                ui.add(egui::Label::new(text).truncate())
                                    .on_hover_text(text);
                            }
                        },
                    );
            }
        });
        if !self.open {
            return;
        }
        let Some(json) = report
            .summary
            .as_ref()
            .and_then(|summary| summary.json.as_ref())
        else {
            *self = Self::default();
            return;
        };
        self.window(ui, lang, game, json, false, report.details_failed);
    }

    pub(in crate::football) fn window(
        &mut self,
        ui: &Ui,
        lang: &I18n,
        game: &live::Fixture,
        json: &Arc<String>,
        saved: bool,
        stale: bool,
    ) {
        let t = |key| lang.t(key);
        let title = t(if saved {
            "archive-source"
        } else {
            "match-data"
        });
        egui::Window::new(format!(
            "{title}  ·  {} – {}  #{}",
            game.home, game.away, game.id
        ))
        .id(egui::Id::new(("football-json", saved)))
        .open(&mut self.open)
        .default_size([820., 590.])
        .show(ui.ctx(), |ui| {
            if stale {
                ui.weak(t("live-history-error"));
            }
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.query)
                            .char_limit(128)
                            .hint_text(t("match-search")),
                    )
                    .changed();
                if ui.button(t("match-copy")).clicked() {
                    ui.ctx().copy_text(json.as_ref().clone());
                }
            });
            let source = Arc::downgrade(json);
            if changed || !self.source.ptr_eq(&source) {
                self.rows = lines(json, &self.query);
                self.source = source;
            }
            if self.rows.is_empty() {
                ui.weak(t("live-none"));
                return;
            }
            let mut area = egui::ScrollArea::both()
                .id_salt(&game.id)
                .auto_shrink([false, false]);
            if changed {
                area = area.scroll_offset(egui::Vec2::ZERO);
            }
            area.show_rows(
                ui,
                ui.text_style_height(&egui::TextStyle::Monospace),
                self.rows.len(),
                |ui, range| {
                    for row in &self.rows[range] {
                        let text = egui::RichText::new(&json[row.clone()]).monospace();
                        ui.add(egui::Label::new(text).extend().selectable(true));
                    }
                },
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtering_handles_multibyte_names_and_limits_layout_per_row() {
        let text = format!(
            "{{\n  \"name\": \"Pröpper\",\n  \"text\": \"{}\"\n}}",
            "⚽".repeat(3000)
        );
        let matches = lines(&text, " PRÖPPER ");
        assert_eq!(matches.len(), 1);
        assert_eq!(&text[matches[0].clone()], "  \"name\": \"Pröpper\",");
        assert!(lines(&text, "missing").is_empty());
        let all = lines(&text, "");
        assert!(all.iter().all(|row| row.len() <= 2048));
        assert_eq!(
            all.into_iter().map(|row| &text[row]).collect::<String>(),
            text.replace('\n', "")
        );
    }
}
