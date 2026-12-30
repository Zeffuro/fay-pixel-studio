use crate::i18n::I18n;
use eframe::egui::{self, Ui};
use pixel_bk_light::ble::{PanelInfo, Transfer, Writes};

pub(super) fn rhythm_picker(ui: &mut Ui, lang: &I18n, prefs: &mut super::Startup, address: &str) {
    use pixel_bk_light::ble::RhythmReturn::*;
    let mut delay = prefs.slot_delay(address);
    ui.horizontal_wrapped(|ui| {
        ui.label(lang.t("slot-delay"))
            .on_hover_text(lang.t("slot-delay-hint"));
        ui.add(
            egui::DragValue::new(&mut delay)
                .range(0..=10000)
                .speed(10.0)
                .suffix(" ms"),
        );
        if ui.small_button(lang.t("slot-delay-reset")).clicked() {
            delay = 0;
        }
    });
    if delay != prefs.slot_delay(address) {
        let key = address.trim().to_ascii_uppercase();
        if delay == 0 {
            prefs.slot_delays.remove(&key);
        } else {
            prefs.slot_delays.insert(key, delay);
        }
    }
    let mut mode = prefs.rhythm_return(address);
    let old = mode;
    let mut direct = matches!(mode, Direct { .. });
    if ui
        .checkbox(&mut direct, lang.t("direct-after-eq"))
        .on_hover_text(lang.t("direct-after-eq-hint"))
        .changed()
    {
        mode = if direct {
            Direct { delay_ms: 0 }
        } else {
            Standard
        };
    }
    if let Direct { delay_ms } = &mut mode {
        ui.horizontal_wrapped(|ui| {
            ui.label(lang.t("eq-preview-delay"));
            ui.add(
                egui::DragValue::new(delay_ms)
                    .range(0..=10000)
                    .speed(10.0)
                    .suffix(" ms"),
            );
        });
    } else {
        let mut finish = mode == FinishPrevious;
        if ui.checkbox(&mut finish, lang.t("eq-previous")).changed() {
            mode = if finish { FinishPrevious } else { Standard };
        }
    }
    if mode != old {
        let key = address.trim().to_ascii_uppercase();
        if mode == Standard {
            prefs.rhythm_returns.remove(&key);
        } else {
            prefs.rhythm_returns.insert(key, mode);
        }
    }
}

pub(super) struct Connection {
    pub route: usize,
    pub panel: pixel_outputs::Panel,
    pub info: PanelInfo,
    pub fallback: bool,
    pub writes: Writes,
    pub progress: pixel_bk_light::ble::SlotProgress,
    pub handoff: Option<pixel_bk_light::ble::Handoff>,
}

impl Connection {
    pub(super) fn show(&self, ui: &mut Ui, lang: &I18n) {
        let t = |key| lang.t(key);
        let info = self.info;
        let writes = self.writes;
        ui.push_id(("ble", self.panel.slot), |ui| {
            let label = format!(
                "{} {}   0x{:02X}",
                t("device"),
                self.panel.slot + 1,
                info.family
            );
            ui.collapsing(label, |ui| {
                if let Some(handoff) = &self.handoff {
                    let (lead, count) = handoff.timing();
                    ui.label(format!(
                        "{}  {lead} ms · {count} {}",
                        t("handoff-lead"),
                        t("handoff-samples")
                    ));
                }
                if let Some([a, b, c, d]) = info.firmware {
                    ui.label(format!("{}  {a}.{b:02}", t("firmware")));
                    ui.label(format!("{}  {c}.{d:02}", t("module-firmware")));
                }
                if let Some(mtu) = info.mtu {
                    ui.label(format!("MTU  {mtu}"));
                }
                ui.label(t(if writes.confirmed {
                    "transfer-confirmed"
                } else {
                    "transfer-fast"
                }));
                ui.label(format!("PNG  {} B     GIF  {} B", writes.png, writes.gif));
                ui.label(format!("{}  {} B", t("transfer-stored"), writes.stored));
                if self.fallback {
                    ui.weak(format!(
                        "{} · {}",
                        t("transfer-stored"),
                        t("transfer-confirmed")
                    ));
                }
            });
        });
    }
}

pub(crate) fn transfer_picker(ui: &mut Ui, lang: &I18n, mode: &mut Transfer) -> egui::Response {
    let title = |mode| {
        lang.t(match mode {
            Transfer::Auto => "transfer-auto",
            Transfer::Confirmed => "transfer-confirmed",
            Transfer::Compatible => "transfer-compatible",
        })
    };
    egui::ComboBox::from_id_salt("transfer-mode")
        .selected_text(title(*mode))
        .width(170.)
        .show_ui(ui, |ui| {
            for option in [Transfer::Auto, Transfer::Confirmed, Transfer::Compatible] {
                ui.selectable_value(mode, option, title(option));
            }
        })
        .response
}
