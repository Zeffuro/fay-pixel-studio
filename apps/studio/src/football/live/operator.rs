use super::{Color32, Editor, I18n, Options, Tab, Target, Ui, egui, feed};
use crate::artwork::Action;
use feed::{Report, plan::Secondary};

pub(super) fn favorites(ui: &mut Ui, lang: &I18n, options: &mut Options, report: &Report) {
    let t = |key| lang.t(key);
    let count = report.rows.len();
    let mut remove = None;
    let mut promote = None;
    let selected = report.game.as_ref().and_then(|main| {
        report
            .rows
            .iter()
            .position(|row| row.game.as_ref().is_some_and(|game| game.id == main.id))
    });
    if count > 1 {
        ui.weak(t("live-order"));
    }
    for (index, (target, row)) in options.targets().zip(&report.rows).enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if count > 1 {
                if Action::Up.button(ui, 24., index > 0, &t("up")) {
                    promote = Some(index);
                }
                if Action::Down.button(ui, 24., index + 1 < count, &t("down")) {
                    promote = Some(index + 1);
                }
            }
            let name = ui.strong(target.name());
            if let Some(checked) = row.checked {
                name.on_hover_text(format!(
                    "{} {} s",
                    t("live-age"),
                    checked.elapsed().as_secs()
                ));
            }
            if let Target::Match { date, .. } = target {
                ui.weak(date);
            }
            if let Some(game) = &row.game {
                let score = if game.live || game.finished {
                    format!(
                        "{} {}-{} {}  {}",
                        game.home, game.home_score, game.away_score, game.away, game.clock
                    )
                } else {
                    format!("{} - {}  {}", game.home, game.away, game.kickoff)
                };
                let label = if selected == Some(index) {
                    ui.colored_label(crate::theme::accent(ui), score)
                } else {
                    ui.label(score)
                };
                label.on_hover_text(format!("{} - {}", game.home_name, game.away_name));
            } else if row.failed.is_empty() && row.next.is_none() {
                if row.checked.is_some() {
                    ui.weak(t(if matches!(target, Target::Club { .. }) {
                        "live-no-game"
                    } else {
                        "live-none"
                    }));
                } else {
                    ui.spinner();
                }
            }
            if let Some(next) = &row.next
                && let Some(at) = chrono::DateTime::from_timestamp(next.kickoff_unix, 0)
            {
                let date = at
                    .with_timezone(&chrono::Local)
                    .format("%d-%m  %H:%M")
                    .to_string();
                ui.label(format!(
                    "{}  {} - {}  {date}",
                    t("live-upcoming"),
                    next.home,
                    next.away
                ))
                .on_hover_text(format!(
                    "{} - {}  {}",
                    next.home_name, next.away_name, next.league
                ));
            }
            if row.next_failed {
                ui.weak(t("live-upcoming-error"));
            }
            if !row.failed.is_empty() {
                ui.colored_label(Color32::LIGHT_YELLOW, t("live-failed"))
                    .on_hover_text(row.failed.join(", "));
            }
            if Action::Remove.button(ui, 24., true, &t("live-stop")) {
                remove = Some(target.clone());
            }
        });
    }
    if let Some(target) = remove {
        options.unfollow(&target);
    } else if let Some(index) = promote {
        options.move_up(index);
    }
    if count > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.label(t("live-secondary"));
            for (policy, key) in [
                (Secondary::Full, "live-all"),
                (Secondary::Brief, "live-brief"),
                (Secondary::Silent, "live-silent"),
            ] {
                ui.selectable_value(&mut options.secondary, policy, t(key))
                    .on_hover_text(t("live-secondary-hint"));
            }
        });
    }
}

pub(super) enum Command {
    Board,
    Hold,
    Replay,
    Next,
    Resume,
}

pub(super) fn controls(
    ui: &mut Ui,
    lang: &I18n,
    report: &Report,
    ready: bool,
    automatic: bool,
    transport: bool,
) -> Option<Command> {
    let mut action = None;
    ui.horizontal_wrapped(|ui| {
        for (command, key, available) in [
            (Command::Board, "live-show", report.game.is_some()),
            (Command::Hold, "live-hold-board", report.game.is_some()),
            (Command::Replay, "deck-goal", report.last_goal.is_some()),
            (Command::Next, "live-next", transport && !automatic),
        ] {
            if ui
                .add_enabled(ready && available, egui::Button::new(lang.t(key)))
                .on_hover_text(lang.t("live-output-hint"))
                .clicked()
            {
                action = Some(command);
            }
        }
        if automatic && ui.button(lang.t("deck-return")).clicked() {
            action = Some(Command::Resume);
        }
    });
    action
}

impl Editor {
    pub(super) fn run_live_action(&mut self, command: Command) {
        let live = &mut self.live_match;
        let shown = match command {
            Command::Board => live.feed.show_board(&self.snapshot),
            Command::Hold => {
                if live.options.enabled && live.feed.report().game.is_some() {
                    self.present(crate::held::Request {
                        id: None,
                        scene: pixel_core::Scene {
                            name: self.lang.t("live-scoreboard"),
                            layers: vec![pixel_core::Layer::new(
                                super::score::ID,
                                serde_json::json!({}),
                            )],
                        },
                    });
                }
                return;
            }
            Command::Replay => live.deck_alert(&self.snapshot, true),
            Command::Next => {
                self.player.next();
                return;
            }
            Command::Resume => {
                live.feed.cancel_alerts();
                live.dismiss_match();
                return;
            }
        };
        if shown {
            self.output = true;
            self.focus = Some(Tab::Stage);
        } else {
            self.message = self.lang.t("live-busy");
        }
    }
}
