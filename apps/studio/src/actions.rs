use crate::{Editor, Tab, toolbar::Icon};
use eframe::egui::Ui;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Action {
    Social,
    Weather,
    ClearSession,
}

impl Action {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Social => "actions-social",
            Self::Weather => "deck-weather-refresh",
            Self::ClearSession => "actions-clear",
        }
    }

    pub(crate) fn run(self, editor: &mut Editor) {
        match self {
            Self::Social => editor.refresh_socials(),
            Self::Weather => {
                editor.refresh_weather();
            }
            Self::ClearSession => {
                editor.stream.reset_session();
                editor.message = editor.lang.t("actions-cleared");
            }
        }
    }
}

impl Editor {
    pub(crate) fn open_tool(&mut self, tab: Tab) {
        if tab == Tab::Preflight {
            self.run_preflight();
        }
        self.focus = Some(tab);
    }

    pub(crate) fn output_tools(&mut self, ui: &mut Ui) {
        for tab in [Tab::OutputInspector, Tab::Preflight, Tab::Library] {
            if ui.button(self.lang.t(tab.key())).clicked() {
                self.open_tool(tab);
                ui.close();
            }
        }
    }

    pub(super) fn actions_menu(&mut self, ui: &mut Ui) {
        Icon::Actions.menu(ui, self.lang.t("actions-menu"), |ui| {
            if ui.button(self.lang.t("assets-title")).clicked() {
                self.focus = Some(Tab::Assets);
                ui.close();
            }
            if ui
                .selectable_label(self.broadcast.active(), self.lang.t("obs-title"))
                .clicked()
            {
                self.focus = Some(Tab::Broadcast);
                ui.close();
            }
            ui.separator();
            self.output_tools(ui);
            if ui.button(self.lang.t("history-title")).clicked() {
                self.open_history();
                ui.close();
            }
            if ui.button(self.lang.t("diagnostics-title")).clicked() {
                self.open_diagnostics();
                ui.close();
            }
            ui.separator();
            if Icon::Refresh
                .button(ui, self.lang.t(Action::Social.label()))
                .on_hover_text(self.lang.t("actions-social-hint"))
                .clicked()
            {
                Action::Social.run(self);
                ui.close();
            }
            if self.settings.defaults.weather.configured()
                && Icon::Refresh
                    .button(ui, self.lang.t(Action::Weather.label()))
                    .clicked()
            {
                Action::Weather.run(self);
                ui.close();
            }
            ui.separator();
            Icon::Reset.menu(ui, self.lang.t("actions-twitch"), |ui| {
                if ui
                    .button(self.lang.t(Action::ClearSession.label()))
                    .clicked()
                {
                    Action::ClearSession.run(self);
                    ui.close();
                }
            });
        });
    }
}
