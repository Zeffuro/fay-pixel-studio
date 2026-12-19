use super::*;
use crate::i18n::Language;
use egui::{Context, Id, RawInput};

#[test]
fn unfinished_fields_stay_local_across_resizes_and_can_be_repaired_or_reset() {
    let lang = I18n::new(Language::English);
    let ctx = Context::default();
    let mut saved = "OK".to_owned();
    let mut frame = |key: &str, panel: &str, before: &str, change: Option<&str>, reset: bool| {
        let id = Id::new(("template", key));
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            ui.push_id(panel, |ui| {
                if reset {
                    discard(ui, id);
                }
                edit(
                    ui,
                    id,
                    &lang,
                    &mut saved,
                    |s| tokens(s).try_for_each(|t| t.map(|_| ())),
                    |_, text| {
                        assert_eq!(text, before);
                        if let Some(s) = change {
                            *text = s.into();
                        }
                    },
                );
            });
        });
        saved.clone()
    };
    assert_eq!(frame("A", "wide", "OK", Some("{gap:"), false), "OK");
    assert_eq!(frame("B", "narrow", "OK", None, false), "OK");
    assert_eq!(frame("A", "narrow", "{gap:", Some("{gap:81}"), false), "OK");
    assert_eq!(
        frame("A", "wide", "{gap:81}", Some("A{gap:80}B"), false),
        "A{gap:80}B"
    );
    assert_eq!(
        frame("A", "wide", "A{gap:80}B", Some("{"), false),
        "A{gap:80}B"
    );
    assert_eq!(frame("A", "wide", "A{gap:80}B", None, true), "A{gap:80}B");
}

#[test]
fn insertion_replaces_a_unicode_selection_and_leaves_the_caret_after_the_field() {
    let ctx = Context::default();
    let mut line = "⚽é李Z".to_owned();
    for step in 0..3 {
        let _ = ctx.run_ui(RawInput::default(), |ui| {
            let mut insertion = Insertion::show(ui, &mut line, "", 10);
            match step {
                0 => {
                    insertion
                        .edit
                        .state
                        .cursor
                        .set_char_range(Some(CCursorRange::two(CCursor::new(1), CCursor::new(3))));
                    insertion
                        .edit
                        .state
                        .store(ui.ctx(), insertion.edit.response.id);
                }
                1 => {
                    assert_eq!(insertion.room, 8);
                    insertion.insert(ui, &mut line, "{player}");
                }
                _ => assert_eq!(insertion.range, 9..9),
            }
        });
    }
    assert_eq!(line, "⚽{player}Z");
}

#[test]
fn field_messages_show_literal_braces_in_both_languages() {
    for (language, sample) in [
        (Language::English, "{{player}}"),
        (Language::Dutch, "{{speler}}"),
    ] {
        let lang = I18n::new(language);
        assert!(lang.t("alert-literal").contains(sample));
        for (invalid, issue) in [
            ("{", Issue::Braces("{")),
            ("}", Issue::Braces("}")),
            ("{icoon:bad}", Issue::Icon("{icoon:bad}")),
            ("{gap:81}", Issue::Gap("{gap:81}")),
        ] {
            assert_eq!(tokens(invalid).next(), Some(Err(issue)));
            let message = issue.label(&lang);
            assert!(message.ends_with(invalid) && !message.starts_with("alert-"));
        }
    }
}
