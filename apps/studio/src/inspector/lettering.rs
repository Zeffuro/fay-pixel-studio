use crate::I18n;
use eframe::egui::{self, ComboBox, TextEdit, Ui};
use pixel_core::Registry;
use serde_json::Value;
use std::sync::{Once, OnceLock};
mod completion;

pub(crate) fn variable_token(name: &str, field: &str) -> String {
    if name == "clock" && field == "format" {
        "{clock.format:%a %H:%M}".to_owned()
    } else {
        format!("{{{name}.{field}}}")
    }
}

fn group_title(registry: &Registry, name: &'static str) -> &'static str {
    match name {
        "widget" => "board-title",
        "music" => "music-title",
        "twitch" => "sources-twitch",
        "football" => "football",
        _ => registry.get(name).map_or(name, |source| source.title),
    }
}

fn group_header(ui: &mut Ui, mut title: String) -> egui::Response {
    if let Some(first) = title.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let accent = crate::theme::accent(ui);
    egui::Frame::new()
        .fill(accent.gamma_multiply(0.10))
        .corner_radius(3.)
        .inner_margin(egui::Margin::symmetric(7, 4))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.add(egui::Label::new(egui::RichText::new(title).strong().color(accent)).wrap());
            });
        })
        .response
}

pub(super) fn variable_picker(ui: &mut Ui, lang: &I18n, registry: &Registry) -> Option<String> {
    let button = ui.button(lang.t("text-insert"));
    let id = button.id.with("query");
    let mut picked = None;
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(265.);
            let mut query = if button.clicked() {
                String::new()
            } else {
                ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default())
            };
            let search = ui.add(
                TextEdit::singleline(&mut query)
                    .hint_text(lang.t("text-search"))
                    .char_limit(128),
            );
            if button.clicked() {
                search.request_focus();
            }
            let enter = search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut list = egui::ScrollArea::vertical().max_height(350.);
            if search.changed() || button.clicked() {
                ui.data_mut(|d| d.insert_temp(id, query.clone()));
                list = list.vertical_scroll_offset(0.);
            }
            let query = query.trim().to_lowercase();
            list.show(ui, |ui| {
                let mut last = "";
                for (name, field, label) in registry.variables.fields() {
                    let key = variable_token(name, field);
                    let group = group_title(registry, name);
                    if !query.is_empty() {
                        let mut terms = key.to_lowercase();
                        for language in lang.search_languages() {
                            for id in [group, label] {
                                terms.push(' ');
                                terms.push_str(&lang.format_in(language, id, None).to_lowercase());
                            }
                        }
                        if !query.split_whitespace().all(|word| terms.contains(word)) {
                            continue;
                        }
                    }
                    let first = last.is_empty();
                    if name != last {
                        if !first {
                            ui.add_space(5.);
                        }
                        if name == "donation" {
                            group_header(ui, lang.t("stream-donation"))
                                .on_hover_text(lang.t(group));
                        } else {
                            group_header(ui, lang.t(group));
                        }
                        last = name;
                    }
                    if ui.button(lang.t(label)).on_hover_text(&key).clicked() || (first && enter) {
                        picked = Some(key);
                        ui.close();
                        break;
                    }
                }
                if last.is_empty() {
                    ui.weak(lang.t("text-no-variables"));
                    if enter {
                        search.request_focus();
                    }
                }
            });
        });
    picked
}

pub(super) fn variable_field(ui: &mut Ui, lang: &I18n, registry: &Registry, text: &mut String) {
    let field = ui.make_persistent_id("progress-value");
    let suggestions = completion::Suggestions::before(ui, field);
    let edit = TextEdit::singleline(text)
        .id(field)
        .desired_width(f32::INFINITY)
        .show(ui);
    if let Some((_, key)) = suggestions.show(ui, &edit, text, registry, lang) {
        *text = key;
        edit.response.request_focus();
    }
}

pub(super) fn content(ui: &mut Ui, lang: &I18n, registry: &Registry, values: &mut Value) {
    let mut text = values["text"].as_str().unwrap_or("Hello!").to_owned();
    let mut token = None;
    ui.horizontal_wrapped(|ui| {
        ui.weak(lang.t("sources-field-text"));
        token = variable_picker(ui, lang, registry);
    });
    let field = ui.make_persistent_id("text-content");
    let suggestions = completion::Suggestions::before(ui, field);
    let mut edit = TextEdit::singleline(&mut text)
        .id(field)
        .desired_width(f32::INFINITY)
        .show(ui);
    let mut replace = None;
    if token.is_none()
        && let Some((range, key)) = suggestions.show(ui, &edit, &text, registry, lang)
    {
        token = Some(key);
        replace = Some(range);
    }
    if let Some(key) = token {
        use egui::text::{CCursor, CCursorRange};
        let end = text.chars().count();
        let range = if let Some(range) = replace {
            range
        } else if text == "Hello!" {
            0..end
        } else {
            edit.state
                .cursor
                .char_range()
                .map(|r| r.as_sorted_char_range())
                .map(|range| range.start.0..range.end.0)
                .unwrap_or(end..end)
        };
        let byte = |index| {
            text.char_indices()
                .nth(index)
                .map_or(text.len(), |(i, _)| i)
        };
        text.replace_range(byte(range.start)..byte(range.end), &key);
        let cursor = CCursor::new(range.start.min(end) + key.chars().count());
        edit.state
            .cursor
            .set_char_range(Some(CCursorRange::one(cursor)));
        edit.state.store(ui.ctx(), edit.response.id);
        edit.response.request_focus();
        values["input"] = "template".into();
        values["text"] = text.into();
    } else if edit.response.changed() {
        values["text"] = text.into();
    }
}

fn installed(ui: &Ui) -> Option<&'static [String]> {
    static START: Once = Once::new();
    static FONTS: OnceLock<&[String]> = OnceLock::new();
    START.call_once(|| {
        let ctx = ui.ctx().clone();
        if std::thread::Builder::new()
            .name("installed fonts".into())
            .spawn(move || {
                let _ = FONTS.set(pixel_sources::system_fonts::names());
                ctx.request_repaint();
            })
            .is_err()
        {
            let _ = FONTS.set(&[]);
        }
    });
    FONTS.get().copied()
}

pub(super) fn picker(
    ui: &mut Ui,
    lang: &I18n,
    selected: &str,
    choices: &[(&str, &str)],
) -> Option<Value> {
    let system = selected.strip_prefix("system:");
    let current = system.map(str::to_owned).unwrap_or_else(|| {
        lang.t(choices
            .iter()
            .find(|(id, _)| *id == selected)
            .map_or("inspector-select", |(_, key)| key))
    });
    let mut change = None;
    let fonts = installed(ui).unwrap_or_default();
    let index = choices
        .iter()
        .position(|(id, _)| *id == selected)
        .or_else(|| {
            system
                .and_then(|name| fonts.iter().position(|f| f == name))
                .map(|n| choices.len() + n)
        });
    if let Some(i) =
        super::picker::stepper(ui, lang, index, choices.len() + fonts.len(), |ui, width| {
            let id = ui.make_persistent_id("font-search");
            let popup = ComboBox::from_id_salt("font")
                .selected_text(&current)
                .width(width)
                .height(330.)
                .truncate()
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show_ui(ui, |ui| {
                    ui.set_min_width(210.);
                    let mut query = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
                    if ui
                        .add(
                            TextEdit::singleline(&mut query)
                                .desired_width(210.)
                                .hint_text(lang.t("font-search")),
                        )
                        .changed()
                    {
                        ui.data_mut(|d| d.insert_temp(id, query.clone()));
                    }
                    let query = query.trim().to_lowercase();
                    let mut option = |ui: &mut Ui, id: &str, label: &str| {
                        if label.to_lowercase().contains(&query)
                            && ui.selectable_label(id == selected, label).clicked()
                        {
                            change = Some(Value::from(id));
                            ui.close();
                        }
                    };
                    ui.weak(lang.t("font-preferred"));
                    for &(id, key) in choices {
                        option(ui, id, &lang.t(key));
                    }
                    ui.separator();
                    ui.weak(lang.t("font-installed"));
                    if let Some(fonts) = installed(ui) {
                        for font in fonts {
                            option(ui, &format!("system:{font}"), font);
                        }
                    } else {
                        ui.weak(lang.t("font-loading"));
                    }
                });
            popup.response.on_hover_text(&current);
            if popup.inner.is_none() {
                ui.data_mut(|d| d.remove::<String>(id));
            }
        })
    {
        let id = if i < choices.len() {
            choices[i].0.into()
        } else {
            format!("system:{}", fonts[i - choices.len()])
        };
        change = Some(Value::from(id));
    }
    if let Some(name) = system
        && let Some(fonts) = installed(ui)
        && fonts
            .binary_search_by(|label| label.as_str().cmp(name))
            .is_err()
    {
        ui.colored_label(super::WARNING, lang.t("font-missing"));
    }
    change
}

#[test]
fn variable_search_filters_namespaces_and_translations_then_replaces_the_selection() {
    use crate::i18n::Language;
    use egui::{
        Event, Key, Modifiers, PointerButton, RawInput,
        text::{CCursor, CCursorRange},
    };
    let lang = I18n::new(Language::English);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry).unwrap();
    let ctx = egui::Context::default();
    let mut values = serde_json::json!({"text": "é旧💖!"});
    let mut frame = |events, select: bool| {
        let _ = ctx.run_ui(
            RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(300.);
                if select {
                    let id = ui.make_persistent_id("text-content");
                    let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                    state
                        .cursor
                        .set_char_range(Some(CCursorRange::two(CCursor::new(1), CCursor::new(3))));
                    state.store(ui.ctx(), id);
                }
                content(ui, &lang, &registry, &mut values);
            },
        );
        values.clone()
    };
    let pos = egui::pos2(66., 9.);
    let press = |pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let enter = || key(Key::Enter, Modifiers::NONE);
    frame(vec![], true);
    frame(vec![Event::PointerMoved(pos), press(true)], false);
    frame(vec![press(false)], false);
    assert!(egui::Popup::is_any_open(&ctx));
    frame(vec![Event::Text("missing".into())], false);
    assert_eq!(frame(vec![enter()], false)["text"], "é旧💖!");
    assert!(egui::Popup::is_any_open(&ctx));
    frame(
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("CLOCK. klok korte DAGNAAM".into()),
        ],
        false,
    );
    let result = frame(vec![enter()], false);
    assert_eq!(result["input"], "template");
    assert_eq!(result["text"], "é{clock.weekday_short}!");
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(
        frame(vec![Event::Text("x".into())], false)["text"],
        "é{clock.weekday_short}x!"
    );
}
