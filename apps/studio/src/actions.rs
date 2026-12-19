use crate::{Editor, toolbar::Icon};
use eframe::egui::Ui;

impl Editor {
    pub(super) fn actions_menu(&mut self, ui: &mut Ui) {
        Icon::Actions.menu(ui, self.lang.t("actions-menu"), |ui| {
            if Icon::Refresh
                .button(ui, self.lang.t("actions-social"))
                .on_hover_text(self.lang.t("actions-social-hint"))
                .clicked()
            {
                self.refresh_socials();
                ui.close();
            }
            if self.settings.defaults.weather.configured()
                && Icon::Refresh
                    .button(ui, self.lang.t("deck-weather-refresh"))
                    .clicked()
            {
                self.refresh_weather();
                ui.close();
            }
            ui.separator();
            Icon::Reset.menu(ui, self.lang.t("actions-twitch"), |ui| {
                if ui.button(self.lang.t("actions-clear")).clicked() {
                    self.stream.reset_session();
                    self.message = self.lang.t("actions-cleared");
                    ui.close();
                }
            });
        });
    }
}
