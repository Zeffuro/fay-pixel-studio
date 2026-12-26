use crate::{I18n, stream::provider};
use eframe::egui;
use pixel_stream::{Event, Provider};
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Clone)]
pub(super) struct Leader {
    pub name: String,
    pub amount: String,
    pub service: &'static str,
    pub currency: String,
    pub message: String,
}

#[derive(Default)]
struct Ranking {
    total: u64,
    top: (u64, Leader),
    largest: (u64, Leader),
}

#[derive(Default)]
pub(super) struct Leaders {
    currency: String,
    ranking: BTreeMap<String, Ranking>,
    totals: HashMap<(Provider, String, String), u64>,
}

impl Leaders {
    pub fn record(&mut self, e: &Event) {
        let currency = e.currency.trim().to_ascii_uppercase();
        if currency.is_empty()
            || (self.ranking.len() >= 128 && !self.ranking.contains_key(&currency))
        {
            return;
        }
        let micros = (e.amount * 1_000_000.).round() as u64;
        if micros == 0 {
            return;
        }
        if self.currency.is_empty() {
            self.currency.clone_from(&currency);
        }
        let rank = self.ranking.entry(currency.clone()).or_default();
        rank.total = rank.total.saturating_add(micros);
        let leader = |n: u64| Leader {
            name: e.name.clone(),
            amount: format!("{:.2}", n as f64 / 1_000_000.),
            service: provider(e.provider),
            currency: currency.clone(),
            message: e.message.clone(),
        };
        if micros > rank.largest.0 {
            rank.largest = (micros, leader(micros));
        }
        let name = e.name.trim().to_lowercase();
        if matches!(
            name.as_str(),
            "" | "anonymous" | "anonymousgifter" | "anoniem" | "anonyme"
        ) {
            return;
        }
        let id = (e.provider, currency.clone(), name);
        if self.totals.len() >= 50_000 && !self.totals.contains_key(&id) {
            return;
        }
        let sum = self.totals.entry(id).or_default();
        *sum = sum.saturating_add(micros);
        if *sum > rank.top.0 {
            rank.top = (*sum, leader(*sum));
        }
    }

    pub fn total(&self) -> String {
        let micros = self.ranking.get(&self.currency).map_or(0, |r| r.total);
        format!("{:.2}", micros as f64 / 1_000_000.)
    }

    pub fn selected(&self) -> (Leader, Leader) {
        self.ranking
            .get(&self.currency)
            .map(|r| (r.top.1.clone(), r.largest.1.clone()))
            .unwrap_or_default()
    }

    pub fn controls(&mut self, ui: &mut egui::Ui, lang: &I18n) {
        if self.ranking.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("stream-donor-currency"));
            egui::ComboBox::from_id_salt("donation-currency")
                .selected_text(&self.currency)
                .show_ui(ui, |ui| {
                    for currency in self.ranking.keys() {
                        ui.selectable_value(&mut self.currency, currency.clone(), currency);
                    }
                });
            let (top, largest) = self.selected();
            for (key, leader) in [
                ("var-donation-top-name", top),
                ("var-donation-largest-amount", largest),
            ] {
                if !leader.name.is_empty() {
                    ui.label(format!(
                        "{}  {}  {} {} · {}",
                        lang.t(key),
                        leader.name,
                        leader.amount,
                        leader.currency,
                        leader.service
                    ));
                }
            }
        });
        ui.weak(lang.t("stream-donor-note"));
    }
}

#[test]
fn leaders_separate_services_currencies_and_single_tips_and_reset() {
    let session = super::Session::default();
    let mut registry = pixel_core::Registry::default();
    session.register(&mut registry).unwrap();
    let vars = registry.variables.compile(concat!(
        "{donation.top_name}|{donation.top_amount}|{donation.top_currency}|{donation.top_service}|",
        "{donation.largest_name}|{donation.largest_amount}|{donation.largest_message}|{twitch.subs}"
    ));
    let send = |provider, id: &str, name: &str, amount, currency: &str| {
        let mut event = pixel_stream::sample(provider, pixel_stream::Kind::Donation);
        event.name = name.into();
        event.event_id = id.into();
        event.message = id.into();
        event.amount = amount;
        event.currency = currency.into();
        session.record(&event);
    };
    send(Provider::Tipeee, "1", "Sam", 3.2, "eur");
    send(Provider::Streamlabs, "2", "Amy", 4.5, "EUR");
    send(Provider::Tipeee, "3", "Sam", 2.1, "EUR");
    send(Provider::Tipeee, "3", "Sam", 2.1, "EUR");
    send(Provider::YouTube, "4", "Amy", 3.0, "EUR");
    send(Provider::YouTube, "5", "Max", 30., "USD");
    assert_eq!(vars.render(200), "Sam|5.30|EUR|TipeeeStream|Amy|4.50|2|0");
    send(Provider::Tipeee, "6", "Anonymous", 50., "EUR");
    let total = registry.variables.compile("{donation.total}");
    assert_eq!(total.render(20), "62.80");
    assert_eq!(
        vars.render(200),
        "Sam|5.30|EUR|TipeeeStream|Anonymous|50.00|6|0"
    );
    session.0.lock().unwrap().donations.leaders.currency = "USD".into();
    assert_eq!(total.render(20), "30.00");
    assert_eq!(vars.render(200), "Max|30.00|USD|YouTube|Max|30.00|5|0");
    session.reset();
    assert_eq!(total.render(20), "0.00");
    assert_eq!(vars.render(200), "|||||||0");
}
