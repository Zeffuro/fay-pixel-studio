use crate::{Editor, I18n, Tab, theme};
use eframe::egui::{self, Ui};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) enum Page {
    Live,
    Players,
    Scoreboard,
    Alerts,
    Manual,
    Archive,
    Simulator,
}

impl Page {
    pub(crate) const ALL: [Self; 7] = [
        Self::Live,
        Self::Players,
        Self::Scoreboard,
        Self::Alerts,
        Self::Manual,
        Self::Archive,
        Self::Simulator,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Live => "live-football",
            Self::Players => "archive-players",
            Self::Scoreboard => "live-scoreboard",
            Self::Alerts => "live-events",
            Self::Manual => "football-manual",
            Self::Archive => "archive-title",
            Self::Simulator => "sim-title",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Live => "nav-live",
            Self::Players => "nav-players",
            Self::Scoreboard => "nav-board",
            Self::Alerts => "nav-alerts",
            Self::Manual => "nav-manual",
            Self::Archive => "nav-archive",
            Self::Simulator => "sim-hint",
        }
    }

    pub(super) fn navigation(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
            for page in Self::ALL {
                if theme::section_tab(ui, *self == page, lang.t(page.title()).into())
                    .on_hover_text(lang.t(page.hint()))
                    .clicked()
                {
                    *self = page;
                }
            }
        });
    }
}

impl Editor {
    pub(crate) fn open_football(&mut self, page: Page) {
        self.select_football_page(page);
        self.focus = Some(Tab::Football);
    }

    fn select_football_page(&mut self, page: Page) {
        if page == Page::Players && self.live_match.page != page {
            let saved = !self.live_match.options.enabled
                || self.live_match.page == Page::Archive
                || (self.live_match.feed.report().game.is_none()
                    && self.archive.selected_match().is_some());
            self.live_match.players.select_match(saved);
        }
        self.live_match.page = page;
    }

    pub(crate) fn football_ui(&mut self, ui: &mut Ui) {
        let mut page = self.live_match.page;
        page.navigation(ui, &self.lang);
        self.select_football_page(page);
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt((Tab::Football, page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if page != Page::Live {
                    ui.weak(self.lang.t(page.hint()));
                }
                if matches!(page, Page::Live | Page::Scoreboard | Page::Alerts) {
                    self.football_status(ui, page);
                }
                match page {
                    Page::Live if !self.live_match.options.enabled => self.offline_football(ui),
                    Page::Live => self.live_football(ui),
                    Page::Players => self.football_players(ui),
                    Page::Scoreboard => self.football_scoreboard(ui),
                    Page::Alerts => self.football_alerts(ui),
                    Page::Manual => self.manual_match(ui),
                    Page::Archive => self.archive_ui(ui),
                    Page::Simulator => self.simulator_ui(ui),
                }
            });
    }

    fn offline_football(&mut self, ui: &mut Ui) {
        for page in [Page::Simulator, Page::Manual, Page::Archive, Page::Players] {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                if ui.button(self.lang.t(page.title())).clicked() {
                    self.select_football_page(page);
                }
                ui.weak(self.lang.t(page.hint()));
            });
        }
    }

    fn football_status(&mut self, ui: &mut Ui, page: Page) {
        let t = |key| self.lang.t(key);
        let mut schedule = false;
        ui.horizontal_wrapped(|ui| {
            let options = &mut self.live_match.options;
            ui.checkbox(&mut options.enabled, t("live-enable"));
            if page != Page::Live {
                if let Some(target) = &options.target {
                    ui.label(format!("{}  {}", t("live-following"), target.name()));
                }
                if ui.small_button(t("live-open")).clicked() {
                    self.live_match.page = Page::Live;
                }
            }
            if ui
                .small_button(format!("{}  >  {}", t("schedule"), t("schedule-events")))
                .on_hover_text(t("match-auto-help"))
                .clicked()
            {
                schedule = true;
            }
        });
        if !self.alert_sources().football {
            ui.colored_label(ui.visuals().warn_fg_color, t("live-filtered"));
        }
        if !self.live_match.options.enabled {
            ui.weak(t("live-offline"));
        } else if page == Page::Alerts {
            let status = &self.snapshot;
            let key = if status.blanked || status.paused {
                "tray-resume"
            } else if self.connecting() {
                "connecting"
            } else if self.busy() || status.uploading {
                "quick-busy"
            } else if !status.playing {
                "live-start-output"
            } else if self.devices.live {
                "live"
            } else {
                "preview"
            };
            ui.horizontal_wrapped(|ui| {
                if status.playing
                    && !status.paused
                    && !status.blanked
                    && !self.busy()
                    && !status.uploading
                {
                    ui.colored_label(theme::accent(ui), t(key));
                    ui.label(status.event.as_ref().unwrap_or(&status.scene));
                } else {
                    ui.weak(t(key));
                }
            });
        }
        if schedule {
            self.open_match_schedule();
        }
        ui.separator();
    }
}
