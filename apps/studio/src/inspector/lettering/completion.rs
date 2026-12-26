use super::{I18n, Registry, variable_token};
use eframe::egui::{self, Key, Modifiers, Ui, text_edit::TextEditOutput};
use std::ops::Range;

fn fragment(text: &str, caret: usize) -> Option<(Range<usize>, &str)> {
    let pos = text
        .char_indices()
        .nth(caret)
        .map_or(text.len(), |(i, _)| i);
    let start = text[..pos].rfind('{')?;
    let query = &text[start + 1..pos];
    let valid = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '-');
    if !query.chars().all(valid) {
        return None;
    }
    let rest = text[pos..].trim_start_matches(valid);
    let end = if rest.starts_with('}') {
        text.len() - rest.len() + 1
    } else if rest.starts_with(':') {
        return None;
    } else {
        pos
    };
    Some((
        text[..start].chars().count()..text[..end].chars().count(),
        query,
    ))
}

#[derive(Default, Clone)]
pub(super) struct Suggestions {
    selected: usize,
    query: String,
    dismissed: bool,
    accept: bool,
    open: bool,
}

impl Suggestions {
    pub fn before(ui: &Ui, field: egui::Id) -> Self {
        let mut state = ui
            .data_mut(|d| d.remove_temp::<Self>(field))
            .unwrap_or_default();
        if state.open && ui.memory(|m| m.has_focus(field)) {
            ui.input_mut(|input| {
                let mut take = |key| input.consume_key(Modifiers::NONE, key);
                if take(Key::Escape) {
                    state.dismissed = true;
                } else if take(Key::ArrowDown) {
                    state.selected += 1;
                } else if take(Key::ArrowUp) {
                    state.selected = state.selected.saturating_sub(1);
                }
                state.accept = take(Key::Tab) || take(Key::Enter);
            });
        }
        state
    }

    pub fn show(
        mut self,
        ui: &Ui,
        edit: &TextEditOutput,
        text: &str,
        registry: &Registry,
        lang: &I18n,
    ) -> Option<(Range<usize>, String)> {
        let field = &edit.response;
        if !field.has_focus() && !self.open {
            return None;
        }
        let cursor = edit.state.cursor.char_range()?.as_sorted_char_range();
        if !cursor.is_empty() {
            return None;
        }
        let (range, query) = fragment(text, cursor.start.0)?;
        if self.query != query {
            self = Self {
                query: query.into(),
                ..Self::default()
            };
        }
        if self.dismissed {
            self.open = false;
            ui.data_mut(|d| d.insert_temp(field.id, self));
            return None;
        }
        let needle = query.to_lowercase();
        let mut items = vec![];
        for (name, key, label) in registry.variables.fields() {
            let token = variable_token(name, key);
            let id = token[1..].to_lowercase();
            let title = lang.t(label);
            if id.contains(&needle) || title.to_lowercase().contains(&needle) {
                items.push((!id.starts_with(&needle), token, title));
            }
        }
        if items.is_empty() {
            return None;
        }
        items.sort_by_key(|i| i.0);
        self.selected = self.selected.min(items.len() - 1);
        let mut chosen = self.accept.then_some(self.selected);
        let popup = egui::Popup::from_response(field)
            .id(field.id.with("variables"))
            .open(true)
            .width(field.rect.width().max(200.))
            .show(|ui| {
                let offset = self.selected.saturating_sub(5);
                for (i, (_, token, title)) in items.iter().enumerate().skip(offset).take(6) {
                    let row = ui.add(
                        egui::Button::selectable(i == self.selected, token)
                            .truncate()
                            .min_size(egui::vec2(ui.available_width(), 22.)),
                    );
                    if row.on_hover_text(title).clicked() {
                        chosen = Some(i);
                    }
                }
            });
        if let Some(i) = chosen {
            return Some((range, items.swap_remove(i).1));
        }
        if field.has_focus()
            || popup.is_some_and(|p| {
                p.response.contains_pointer() && ui.input(|i| i.pointer.any_down())
            })
        {
            self.open = true;
            ui.data_mut(|d| d.insert_temp(field.id, self));
        }
        None
    }
}

#[test]
fn fragments_preserve_unicode_text_closers_and_formats() {
    assert_eq!(fragment("日🎨{clock.h}!", 7), Some((2..11, "cloc")));
    assert_eq!(fragment("a {tw z", 5), Some((2..5, "tw")));
    assert_eq!(fragment("{clock.format:%H}", 5), None);
    assert_eq!(fragment("{clock.format:%H}", 15), None);
    assert_eq!(fragment("{done} t", 8), None);
    assert_eq!(fragment("{", 1), Some((0..1, "")));
}

#[test]
fn typing_a_prefix_and_pressing_enter_completes_the_field() {
    use egui::{
        Event, RawInput, TextEdit,
        text::{CCursor, CCursorRange},
    };
    let lang = I18n::new(crate::i18n::Language::English);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry).unwrap();
    let ctx = egui::Context::default();
    let mut values = serde_json::json!({"text":"日{clock.weekday_sh!"});
    for first in [true, false] {
        let mut input = RawInput::default();
        if !first {
            input.events.push(Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            });
        }
        let _ = ctx.run_ui(input, |ui| {
            let field = ui.make_persistent_id("text-content");
            if first {
                ui.memory_mut(|m| m.request_focus(field));
                let mut state = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(
                        "日{clock.weekday_sh".chars().count(),
                    ))));
                state.store(ui.ctx(), field);
            }
            super::content(ui, &lang, &registry, &mut values);
        });
    }
    assert_eq!(values["text"], "日{clock.weekday_short}!");
    assert_eq!(values["input"], "template");
}
