use super::{I18n, Match, Mode, Roster, Ui, Viewer, egui};
use crate::football::{archive::league_name, live::diagnostics::Inspector};
use std::sync::Arc;

pub(super) fn missing(m: &Match, side: Option<bool>, roster: Roster) -> String {
    [false, true]
        .into_iter()
        .filter(|&away| side.is_none_or(|s| s == away))
        .filter(|&away| {
            (roster != Roster::Starters && m.formations[usize::from(away)].is_empty())
                || (roster != Roster::Formations && !m.has_lineup(away))
        })
        .map(|away| {
            if away {
                m.game.away.as_str()
            } else {
                m.game.home.as_str()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn attendance(raw: &str, dutch: bool) -> String {
    if !raw.bytes().all(|c| c.is_ascii_digit()) {
        return raw.to_owned();
    }
    let mut formatted = raw.to_owned();
    for at in (1..raw.len()).rev().skip(2).step_by(3) {
        formatted.insert(at, if dutch { '.' } else { ',' });
    }
    formatted
}

pub(super) fn show(
    ui: &mut Ui,
    lang: &I18n,
    m: &Match,
    json: Option<&Arc<String>>,
    inspector: &mut Inspector,
) {
    let t = |key| lang.t(key);
    let g = &m.game;
    let date = if lang.dutch() {
        "%d-%m-%Y %H:%M"
    } else {
        "%Y-%m-%d %H:%M"
    };
    let kickoff = chrono::DateTime::from_timestamp(g.kickoff_unix, 0)
        .filter(|_| g.kickoff_unix > 0)
        .map(|d| d.with_timezone(&chrono::Local).format(date).to_string())
        .unwrap_or_else(|| g.kickoff.clone());
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!(
            "{kickoff}    {}    #{}",
            league_name(&g.league),
            g.id
        ));
        if let Some(at) = m.checked_at {
            ui.weak(format!("{}  {}", t("archive-checked"), at.format(date)));
        }
        if !m.has_summary {
            ui.weak(t("archive-no-report"));
        }
    });
    egui::CollapsingHeader::new(t("archive-facts"))
        .id_salt("archive-facts")
        .show(ui, |ui| {
            let count = attendance(&m.attendance, lang.dutch());
            let stats = format!("{} / 2", m.teams_with_stats());
            let source = if m.has_summary {
                t("archive-espn-report")
            } else {
                t("archive-espn-score")
            };
            let empty = t("archive-unknown-date");
            let checked = if m.checked_at.is_none() {
                empty.as_str()
            } else {
                ""
            };
            let width = (ui.available_width() * 0.43).clamp(74., 155.);
            for (key, value) in [
                ("archive-venue", m.venue.as_str()),
                ("archive-city", &m.city),
                ("archive-referee", &m.referee),
                ("archive-attendance", &count),
                ("archive-team-stats", &stats),
                ("archive-data", &source),
                ("archive-checked", checked),
                ("archive-supplement", &m.report_source),
            ] {
                if !value.is_empty() {
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.weak(t(key));
                        });
                        ui.add(egui::Label::new(value).wrap().selectable(true));
                    });
                }
            }
            if json.is_none() {
                ui.weak(t("match-size-limit"));
            } else if ui.button(t("archive-source")).clicked() {
                inspector.open = true;
            }
        });
    if inspector.open
        && let Some(data) = json
    {
        inspector.window(ui, lang, g, data, true, false);
    }
}

impl Viewer {
    pub fn refresh(&mut self, data: Match, json: Option<Arc<String>>) {
        let opt = &mut self.options;
        match opt.mode {
            Mode::Player => {
                let found = self
                    .data
                    .players
                    .get(opt.player)
                    .filter(|p| !p.id.is_empty())
                    .and_then(|p| data.players.iter().position(|q| p.id == q.id));
                if let Some(index) = found {
                    opt.player = index;
                    self.reveal_player = true;
                } else {
                    opt.mode = Mode::Board;
                }
            }
            Mode::One => {
                let found = self.data.events.get(opt.event).and_then(|e| {
                    let mut matches = data.events.iter().enumerate().filter(|(_, other)| {
                        e.kind == other.kind
                            && e.period == other.period
                            && if e.id.is_empty() || e.id.starts_with("seq:") {
                                (other.id.is_empty() || other.id.starts_with("seq:"))
                                    && e.detail == other.detail
                                    && e.clock == other.clock
                                    && e.player_id == other.player_id
                                    && e.player == other.player
                                    && e.second_id == other.second_id
                                    && e.second == other.second
                                    && e.code == other.code
                                    && e.away == other.away
                            } else {
                                e.id == other.id
                            }
                    });
                    let (i, _) = matches.next()?;
                    matches.next().is_none().then_some(i)
                });
                if let Some(index) = found {
                    opt.event = index;
                } else {
                    opt.mode = Mode::Board;
                }
            }
            _ => {}
        }
        self.data = data;
        self.revision = Self::next_revision();
        self.json = json;
        self.art = None;
        self.prepared = None;
        self.style = None;
        self.style_limit = false;
        self.clips = opt.build(&self.data);
        self.seek(0);
    }
}
