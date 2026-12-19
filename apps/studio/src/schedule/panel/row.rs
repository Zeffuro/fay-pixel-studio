use super::{Change, Drag, I18n, Page, reorder};
use crate::artwork::Action;
use eframe::egui::{Align, Button, Layout, Sense, Ui};

pub(super) struct Row<'a> {
    pub page: Page,
    pub i: usize,
    pub count: usize,
    pub can_run: bool,
    pub lang: &'a I18n,
}

impl Row<'_> {
    pub(super) fn show(
        &self,
        ui: &mut Ui,
        title: String,
        enabled: Option<&mut bool>,
    ) -> Option<Change> {
        let t = |key| self.lang.t(key);
        let i = self.i;
        let mut change = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if let Some(enabled) = enabled {
                ui.checkbox(enabled, "").on_hover_text(t("schedule-row"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let compact = ui.available_width() < 355.;
                if Action::Remove.button(ui, 25., true, &t("remove")) {
                    change = Some(Change::Remove(i));
                }
                if compact {
                    ui.menu_button("...", |ui| {
                        ui.set_min_width(120.);
                        for (label, allowed, action) in [
                            ("schedule-run", self.can_run, Change::Run(i)),
                            ("up", i > 0, Change::Move(i, i.saturating_sub(1))),
                            ("down", i + 1 < self.count, Change::Move(i, i + 1)),
                            ("duplicate", self.count < 5000, Change::Copy(i)),
                        ] {
                            if ui.add_enabled(allowed, Button::new(t(label))).clicked() {
                                change = Some(action);
                                ui.close();
                            }
                        }
                    });
                } else {
                    if Action::Copy.button(ui, 25., self.count < 5000, &t("duplicate")) {
                        change = Some(Change::Copy(i));
                    }
                    if Action::Down.button(ui, 25., i + 1 < self.count, &t("down")) {
                        change = Some(Change::Move(i, i + 1));
                    }
                    if Action::Up.button(ui, 25., i > 0, &t("up")) {
                        change = Some(Change::Move(i, i - 1));
                    }
                    if ui
                        .add_enabled(self.can_run, Button::new(t("schedule-run")))
                        .on_hover_text(t("schedule-run-help"))
                        .clicked()
                    {
                        change = Some(Change::Run(i));
                    }
                }
                let response = ui
                    .add_sized(
                        [ui.available_width(), 26.],
                        Button::new("")
                            .left_text(&title)
                            .truncate()
                            .sense(Sense::click_and_drag()),
                    )
                    .on_hover_text(format!("{title}\n{}", t("schedule-edit")));
                reorder::drag_source(&response, || Drag(self.page, i));
                if response.clicked() {
                    change = Some(Change::Edit(i));
                }
            });
        });
        change
    }
}

#[test]
fn schedule_actions_stay_in_one_row_at_dock_widths() {
    use crate::i18n::Language;
    use eframe::egui;
    let ctx = egui::Context::default();
    for language in Language::ALL {
        let lang = I18n::new(language);
        for width in [190., 320., 410., 696.] {
            let _ = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = egui::vec2(7., 7.);
                ui.spacing_mut().button_padding = egui::vec2(8., 5.);
                for page in [Page::Times, Page::Rotation] {
                    let mut enabled = true;
                    let response = ui
                        .scope(|ui| {
                            Row {
                                page,
                                i: 1,
                                count: 3,
                                can_run: true,
                                lang: &lang,
                            }
                            .show(
                                ui,
                                "13:35   North Pole   ".repeat(20),
                                (page == Page::Times).then_some(&mut enabled),
                            )
                        })
                        .response;
                    assert!(response.rect.height() <= 28., "{:?}", response.rect);
                    assert!(
                        response.rect.width() <= width + 1.,
                        "{width} {:?}",
                        response.rect
                    );
                }
            });
        }
    }
}
