use super::{Alerts, I18n, PROVIDERS, Provider, Ui, egui};
use crate::{
    stream::{key, provider, rules::kinds},
    theme::{self, section_tab, sub_tab},
};

fn label(lang: &I18n, source: Provider) -> String {
    match source {
        Provider::Chat => lang.t("stream-public"),
        Provider::Twitch => "Twitch EventSub".into(),
        Provider::YouTube => "YouTube Live Chat".into(),
        _ => provider(source).into(),
    }
}

impl Alerts {
    pub(super) fn provider_tabs(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4., 4.);
            for p in PROVIDERS {
                let mut name = egui::RichText::new(label(lang, p));
                if self.feeds.contains_key(&p) {
                    name = name.color(theme::accent(ui));
                }
                if section_tab(ui, self.source == p, name).clicked() && self.source != p {
                    self.source = p;
                    self.kind = kinds(p)[0];
                    self.notice = "";
                }
            }
        });
    }

    pub(super) fn event_tabs(&mut self, ui: &mut Ui, lang: &I18n) {
        ui.horizontal_wrapped(|ui| {
            for &kind in kinds(self.source) {
                let title = lang.t(&format!("stream-{}", key(kind)));
                if sub_tab(ui, self.kind == kind, title).clicked() && self.kind != kind {
                    self.kind = kind;
                    self.notice = "";
                }
            }
        });
    }
}

#[test]
fn narrow_provider_tabs_keep_all_sources_reachable_and_reset_only_on_change() {
    use crate::i18n::Language;
    use egui::{Pos2, RawInput, Rect, Shape, vec2};
    let lang = I18n::new(Language::English);
    let mut alerts = Alerts::new(Default::default());
    let ctx = egui::Context::default();
    let draw = |alerts: &mut Alerts, events| {
        ctx.run_ui(
            RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(280., 240.))),
                ..Default::default()
            },
            |ui| alerts.provider_tabs(ui, &lang),
        )
    };
    for source in PROVIDERS.into_iter().rev() {
        let title = label(&lang, source);
        for repeated in [false, true] {
            let frame = draw(&mut alerts, vec![]);
            let pos = frame
                .shapes
                .iter()
                .find_map(|s| {
                    if let Shape::Text(t) = &s.shape
                        && t.galley.text() == title
                    {
                        let center = t.pos + t.galley.size() * 0.5;
                        return s.clip_rect.contains(center).then_some(center);
                    }
                    None
                })
                .unwrap();
            alerts.notice = "stream-invalid";
            for events in crate::test_ui::primary_click(pos) {
                draw(&mut alerts, events);
            }
            assert_eq!(alerts.source, source);
            assert_eq!(alerts.kind, kinds(source)[0]);
            assert_eq!(alerts.notice.is_empty(), !repeated);
            assert!(alerts.feeds.is_empty() && !alerts.armed);
        }
    }
}
