use super::{Connection, Editor, Startup, Ui};
use pixel_bk_light::ble::{PanelInfo, RhythmReturn};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct PanelProfile {
    family: u8,
    firmware: Option<[u8; 4]>,
    defaults_applied: bool,
    pub(super) refresh: bool,
    pub(super) shared: bool,
}

impl Startup {
    pub(super) fn observe(&mut self, address: &str, info: PanelInfo) {
        let key = address.trim().to_ascii_uppercase();
        let profile = self.panel_profiles.entry(key.clone()).or_default();
        if profile.family != 0
            && (profile.family != info.family
                || matches!((profile.firmware,info.firmware), (Some(old),Some(new)) if old != new))
        {
            profile.refresh = true;
        }
        if profile.family != info.family || info.firmware.is_some() {
            profile.firmware = info.firmware;
        }
        profile.family = info.family;
        if info.action_14_2() && !profile.defaults_applied {
            self.rhythm_returns
                .entry(key.clone())
                .or_insert(RhythmReturn::Direct { delay_ms: 1900 });
            self.direct_returns.entry(key).or_insert(0);
            profile.defaults_applied = true;
        }
    }

    pub(super) fn refresh_slots(&self, address: &str) -> bool {
        self.panel_profiles
            .get(&address.trim().to_ascii_uppercase())
            .is_some_and(|p| p.refresh || p.shared)
    }

    pub(super) fn remember_panels(
        &mut self,
        connections: &[Connection],
        planned: bool,
    ) -> anyhow::Result<()> {
        let mut next = self.clone();
        for connection in connections {
            let address = connection.panel.address.trim().to_ascii_uppercase();
            next.observe(&address, connection.info);
            if planned && let Some(profile) = next.panel_profiles.get_mut(&address) {
                profile.refresh = false;
            }
        }
        if next != *self {
            next.save()?;
            *self = next;
        }
        Ok(())
    }
}

impl Editor {
    pub(super) fn panel_profile(&mut self, ui: &mut Ui) {
        let [panel] = self.doc.panels.as_slice() else {
            return;
        };
        let address = panel.address.trim().to_ascii_uppercase();
        if address.is_empty() {
            return;
        }
        let busy = self.busy();
        let prefs = &mut self.devices.startup;
        let managed = prefs.capacity(&address) > 0;
        let t = |key| self.lang.t(key);
        if managed {
            let mut profile = prefs
                .panel_profiles
                .get(&address)
                .cloned()
                .unwrap_or_default();
            if ui
                .add_enabled(
                    !busy && !profile.shared,
                    super::egui::Button::new(t(if profile.refresh {
                        "slots-cancel-refresh"
                    } else {
                        "slots-refresh"
                    })),
                )
                .clicked()
            {
                profile.refresh = !profile.refresh;
            }
            if profile.refresh || profile.shared {
                ui.label(t("slots-pending"));
            } else {
                ui.weak(t("slots-explain"));
            }
            ui.add_enabled_ui(!busy, |ui| {
                ui.checkbox(&mut profile.shared, t("slots-shared"))
                    .on_hover_text(t("slots-pending"));
            });
            if profile != PanelProfile::default() {
                prefs.panel_profiles.insert(address.clone(), profile);
            } else {
                prefs.panel_profiles.remove(&address);
            }
        }
        if let Some(p) = prefs.panel_profiles.get(&address)
            && p.family != 0
        {
            let info = PanelInfo {
                family: p.family,
                firmware: p.firmware,
                mtu: None,
            };
            let Some((w, h)) = info.dimensions() else {
                return;
            };
            ui.collapsing(
                format!("{} · {w} × {h} · 0x{:02X}", t("panel-profile"), p.family),
                |ui| {
                    if let Some([a, b, c, d]) = p.firmware {
                        ui.label(format!("{}  {a}.{b:02} / {c}.{d:02}", t("firmware")));
                    }
                    for (key, supported) in [
                        ("direct-after-eq", info.action_14_2()),
                        ("direct-after-live", info.action_14_2()),
                        (
                            "profile-images",
                            info.supports_inline_images(prefs.transfer),
                        ),
                    ] {
                        ui.label(format!("{}  {}", if supported { "✓" } else { "–" }, t(key)));
                    }
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_defaults_only_seed_once_for_matching_hardware() {
        let mut prefs = Startup::default();
        let info = PanelInfo {
            family: 0x83,
            firmware: Some([14, 2, 7, 4]),
            mtu: Some(517),
        };
        prefs.observe(
            "other",
            PanelInfo {
                firmware: None,
                ..info
            },
        );
        assert_eq!(prefs.rhythm_return("other"), RhythmReturn::Standard);
        assert!(prefs.direct_returns.is_empty());
        prefs.observe(" a ", info);
        assert_eq!(
            prefs.rhythm_return("A"),
            RhythmReturn::Direct { delay_ms: 1900 }
        );
        assert_eq!(prefs.direct_returns["A"], 0);
        assert!(prefs.handoff_ms.is_empty());
        assert_eq!(prefs.slot_delay("a"), 0);
        prefs.direct_returns.remove("A");
        prefs.rhythm_returns.remove("A");
        let mut prefs: Startup =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        prefs.observe("a", info);
        assert!(prefs.direct_returns.is_empty());
        assert_eq!(prefs.rhythm_return("A"), RhythmReturn::Standard);
        assert!(!prefs.refresh_slots("A"));
        prefs.observe(
            "A",
            PanelInfo {
                firmware: Some([14, 2, 7, 5]),
                ..info
            },
        );
        assert!(prefs.refresh_slots("a"));
        assert!(!prefs.refresh_slots("other"));
        assert_eq!(prefs.capacity("a"), 0);
    }
}
