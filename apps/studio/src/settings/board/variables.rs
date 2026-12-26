use crate::settings::Settings;
use pixel_core::Registry;
use serde_json::Value;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Values {
    lamp: Arc<Mutex<[String; 3]>>,
    alarm: Arc<Mutex<[String; 3]>>,
    active: Arc<Mutex<String>>,
}

fn hex(rgb: &Value) -> String {
    let channel = |i: usize| rgb[i].as_u64().unwrap_or(0).min(255);
    format!("#{:02X}{:02X}{:02X}", channel(0), channel(1), channel(2))
}

impl Settings {
    pub fn register_widgets(&mut self, registry: &mut Registry) -> anyhow::Result<()> {
        for mode in ["lamp", "alarm"] {
            let source = registry.get(mode).unwrap();
            let values = self.defaults.board.settings(source, "en");
            self.publish_widget(mode, &values);
        }
        let lamp = self.widgets.values.lamp.clone();
        let alarm = self.widgets.values.alarm.clone();
        let active = self.widgets.values.active.clone();
        registry
            .variables
            .register("widget", [("active", "widget-active")], move || {
                Some([active.lock().unwrap().clone()])
            })?;
        registry.variables.register(
            "lamp",
            [
                ("brightness", "sources-lamp-brightness"),
                ("kelvin", "sources-kelvin"),
                ("color", "sources-color"),
            ],
            move || Some(lamp.lock().unwrap().clone()),
        )?;
        registry.variables.register(
            "alarm",
            [
                ("interval", "sources-interval"),
                ("color", "sources-first-color"),
                ("secondary", "sources-second-color"),
            ],
            move || Some(alarm.lock().unwrap().clone()),
        )
    }

    pub fn widget_active(&self, kind: Option<&str>) {
        let selected = kind
            .filter(|id| super::MODES.contains(id) || matches!(*id, "music" | "social"))
            .unwrap_or("");
        let mut current = self.widgets.values.active.lock().unwrap();
        if current.as_str() != selected {
            selected.clone_into(&mut current);
        }
    }

    pub(in crate::settings) fn publish_widget(&self, mode: &str, s: &Value) {
        let data = &self.widgets.values;
        match mode {
            "lamp" => {
                let custom = s["custom"] == true;
                *data.lamp.lock().unwrap() = [
                    s["brightness"].as_u64().unwrap_or(65).min(100).to_string(),
                    if custom {
                        String::new()
                    } else {
                        s["kelvin"]
                            .as_u64()
                            .unwrap_or(4000)
                            .clamp(1800, 10000)
                            .to_string()
                    },
                    if custom {
                        hex(&s["color"])
                    } else {
                        String::new()
                    },
                ];
            }
            "alarm" => {
                *data.alarm.lock().unwrap() = [
                    s["interval"]
                        .as_u64()
                        .unwrap_or(500)
                        .clamp(50, 10000)
                        .to_string(),
                    hex(&s["color"]),
                    if s["transparent"] == true {
                        String::new()
                    } else {
                        hex(&s["secondary"])
                    },
                ]
            }
            _ => {}
        }
    }
}

#[test]
fn widget_values_update_in_a_compiled_template_and_keep_custom_colors_distinct()
-> anyhow::Result<()> {
    let mut reg = Registry::default();
    pixel_sources::register(&mut reg)?;
    let mut settings = Settings::default();
    settings.register_widgets(&mut reg)?;
    let text = reg.variables.compile(concat!(
        "{widget.active}|{lamp.brightness}|{lamp.kelvin}|{lamp.color}|",
        "{alarm.interval}|{alarm.color}|{alarm.secondary}"
    ));
    assert_eq!(text.render(90), "|65|4000||500|#A60009|#0C26AC");
    let mut lamp = reg.get("lamp").unwrap().defaults.clone();
    super::adjust(&mut lamp, "warmer");
    settings.publish_widget("lamp", &lamp);
    settings.widget_active(Some("lamp"));
    assert_eq!(text.render(90), "lamp|65|3500||500|#A60009|#0C26AC");
    lamp["custom"] = true.into();
    settings.publish_widget("lamp", &lamp);
    settings.widget_active(None);
    assert_eq!(text.render(90), "|65||#FFFFFF|500|#A60009|#0C26AC");
    Ok(())
}
