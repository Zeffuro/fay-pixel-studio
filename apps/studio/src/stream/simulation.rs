use super::{
    Alerts, Event, EventIcons, I18n, Interrupt, Kind, Provider, Rules, default_rule, egui, key,
    provider, route, rules::kinds,
};
use pixel_core::Registry;
use pixel_stream::sample;

#[derive(Clone, PartialEq)]
pub(crate) struct StreamSample(Event);

impl Default for StreamSample {
    fn default() -> Self {
        Self(sample(Provider::Twitch, Kind::Sub))
    }
}

impl Alerts {
    pub(crate) fn simulation_sample(&self) -> StreamSample {
        let mut event = sample(self.source, self.kind);
        if !self.sample_name.trim().is_empty() {
            event.name = self.sample_name.trim().into();
        }
        if !self.sample_message.trim().is_empty() {
            event.message = self.sample_message.trim().into();
        }
        event.chatter.moderator = self.sample_mod;
        event.chatter.subscriber = self.sample_sub;
        StreamSample(event)
    }
}

impl StreamSample {
    pub(crate) fn label(&self, lang: &I18n) -> String {
        let e = &self.0;
        format!(
            "{} · {} · {}",
            provider(e.provider),
            lang.t(&format!("stream-{}", key(e.kind))),
            e.name
        )
    }

    pub(crate) fn controls(&mut self, ui: &mut egui::Ui, lang: &I18n) {
        let e = &mut self.0;
        let label = |kind| lang.t(&format!("stream-{}", key(kind)));
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("provider")
                .selected_text(provider(e.provider))
                .show_ui(ui, |ui| {
                    for source in [
                        Provider::Twitch,
                        Provider::Tipeee,
                        Provider::YouTube,
                        Provider::StreamElements,
                        Provider::Streamlabs,
                    ] {
                        if ui
                            .selectable_label(source == e.provider, provider(source))
                            .clicked()
                        {
                            let kinds = kinds(source);
                            let kind = if kinds.contains(&e.kind) {
                                e.kind
                            } else {
                                kinds[0]
                            };
                            *e = sample(source, kind);
                        }
                    }
                });
            egui::ComboBox::from_id_salt("kind")
                .selected_text(label(e.kind))
                .show_ui(ui, |ui| {
                    for &kind in kinds(e.provider) {
                        if ui.selectable_label(e.kind == kind, label(kind)).clicked() {
                            e.kind = kind;
                            e.amount = sample(e.provider, kind).amount;
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("name"));
            ui.add(
                egui::TextEdit::singleline(&mut e.name)
                    .desired_width(110.)
                    .char_limit(80),
            );
            if e.kind != Kind::Chat {
                ui.label(lang.t("sim-amount"));
                let (min, decimals) = if e.kind == Kind::Donation {
                    (0.01, 2)
                } else {
                    (1.0, 0)
                };
                ui.add(
                    egui::DragValue::new(&mut e.amount)
                        .range(min..=1_000_000.)
                        .max_decimals(decimals),
                );
                if e.kind == Kind::Donation {
                    ui.add(
                        egui::TextEdit::singleline(&mut e.currency)
                            .desired_width(40.)
                            .char_limit(12),
                    );
                }
            }
        });
        ui.add(
            egui::TextEdit::singleline(&mut e.message)
                .hint_text(lang.t("stream-sample-message"))
                .char_limit(450),
        );
    }

    pub(crate) fn cues(
        &self,
        rules: &Rules,
        lang: &I18n,
        registry: &Registry,
        size: (u32, u32),
        icons: &EventIcons,
        filter: bool,
    ) -> Result<Vec<Interrupt>, &'static str> {
        let event = &self.0;
        let mut rule = rules
            .get(&route(event.provider, event.kind))
            .cloned()
            .unwrap_or_else(|| default_rule(lang, event.kind));
        if filter && !rule.applies(event) {
            return Ok(vec![]);
        }
        rule.third_party = false;
        rule.twitch_emotes = false;
        let (alert, _) = rule
            .prepare(event, registry, &mut Default::default(), size, icons)
            .ok_or("stream-invalid")?;
        Ok(rule.sequence(alert))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Language;

    #[test]
    fn rehearsals_use_saved_intros_and_filters_without_changing_provider_settings()
    -> anyhow::Result<()> {
        let mut registry = Registry::default();
        pixel_sources::register(&mut registry)?;
        let lang = I18n::new(Language::English);
        let sample = StreamSample(sample(Provider::StreamElements, Kind::Donation));
        let mut rule = default_rule(&lang, Kind::Donation);
        rule.enabled = true;
        rule.min = 6.;
        rule.opening = super::super::intro::Intro::Scene(pixel_core::Scene {
            name: "thanks".into(),
            layers: vec![],
        });
        let rules = Rules::from([(route(sample.0.provider, sample.0.kind), rule)]);
        let run = |filter| {
            sample
                .cues(
                    &rules,
                    &lang,
                    &registry,
                    (64, 16),
                    &Default::default(),
                    filter,
                )
                .unwrap()
        };
        assert!(run(true).is_empty());
        let cues = run(false);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].scene.name, "thanks");
        let text = cues[1].scene.layers[0].settings["text"].as_str().unwrap();
        assert!(text.contains("Alex") && text.contains("5.00"));
        assert!(rules.values().all(|r| r.third_party && r.twitch_emotes));
        Ok(())
    }
}
