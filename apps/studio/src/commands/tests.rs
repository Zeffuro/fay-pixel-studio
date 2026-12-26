use super::*;
use crate::{Project, i18n::Language, settings::Settings};
use eframe::egui::{Context, Event, RawInput};
use pixel_core::Scene;

fn catalog(lang: &I18n) -> Palette {
    let mut doc = Project::default();
    for (id, name) in [("s1", "Blue Sky"), ("s2", "Blue Sky"), ("s3", "")] {
        doc.scenes.insert(
            id.into(),
            Scene {
                name: name.into(),
                layers: vec![],
            },
        );
    }
    doc.scene_order = vec!["s2".into(), "s1".into()];
    doc.playlists.insert("Blue".into(), Default::default());
    Palette::new(lang, &doc, &mut Settings::default())
}

fn find<'a>(palette: &'a mut Palette, text: &str) -> Vec<&'a Entry> {
    palette.query = text.into();
    palette.filter();
    palette
        .results
        .iter()
        .map(|&index| &palette.entries[index])
        .collect()
}

#[test]
fn exact_playlist_precedes_duplicates_and_scene_order_and_ids_survive_filtering() {
    let mut palette = catalog(&I18n::new(Language::English));
    let results = find(&mut palette, "  BLUE  ");
    assert!(results[0].command == Command::Playlist("Blue".into()));
    let results = find(&mut palette, "sCenes sky");
    assert_eq!(results.len(), 2);
    assert_ne!(results[0].title, results[1].title);
    assert!(results[0].command == Command::Scene("s2".into()));
    assert!(results[1].command == Command::Scene("s1".into()));
    assert_eq!(find(&mut palette, "scenes s3")[0].title, "s3");
}

#[test]
fn localized_search_includes_plugin_pages_and_setting_keywords() {
    let mut palette = catalog(&I18n::new(Language::German));
    for page in Page::ALL {
        assert!(
            find(&mut palette, "plugins football")
                .iter()
                .any(|entry| entry.command == Command::Football(page))
        );
    }
    assert!(find(&mut palette, "players football")[0].command == Command::Football(Page::Players));
    assert!(find(&mut palette, "match dashboard")[0].command == Command::Football(Page::Live));
    assert!(find(&mut palette, "player history")[0].command == Command::PlayerHistory);
    assert!(find(&mut palette, "event history")[0].command == Command::History);
    assert!(find(&mut palette, "display diagnostics")[0].command == Command::Diagnostics);
    assert!(
        find(&mut palette, "output inspector")[0].command == Command::Tab(Tab::OutputInspector)
    );
    assert!(find(&mut palette, "preflight")[0].command == Command::Tab(Tab::Preflight));
    assert!(find(&mut palette, "asset browser")[0].command == Command::Tab(Tab::Assets));
    assert!(find(&mut palette, "obs browser")[0].command == Command::Tab(Tab::Broadcast));
    assert!(find(&mut palette, "obs automation")[0].command == Command::Tab(Tab::Broadcast));
    let settings = find(&mut palette, "Größe der Oberfläche");
    assert!(matches!(settings[0].command, Command::Setting(_)));
    assert!(
        find(&mut palette, "stream deck")
            .iter()
            .any(|entry| matches!(entry.command, Command::Setting(_)))
    );
    assert!(find(&mut palette, "stream alerts")[0].command == Command::Tab(Tab::Stream));
    assert!(find(&mut palette, "reset twitch")[0].command == Command::Action(Action::ClearSession));
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

fn frame(ctx: &Context, palette: &mut Palette, lang: &I18n, events: Vec<Event>) -> Choice {
    let mut choice = Choice::Stay;
    let _ = ctx.run_ui(
        RawInput {
            events,
            ..Default::default()
        },
        |ui| {
            choice = palette.show(ui, lang);
        },
    );
    choice
}

#[test]
fn keyboard_search_wraps_resets_and_never_activates_an_empty_result() {
    let lang = I18n::new(Language::English);
    let mut palette = catalog(&lang);
    let ctx = Context::default();
    frame(&ctx, &mut palette, &lang, vec![]);
    let press = |p: &mut Palette, k| frame(&ctx, p, &lang, vec![key(k, Modifiers::NONE)]);
    press(&mut palette, Key::ArrowUp);
    assert_eq!(palette.selected, palette.results.len() - 1);
    frame(&ctx, &mut palette, &lang, vec![Event::Text("sky".into())]);
    assert_eq!(palette.query, "sky");
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.results.len(), 2);
    press(&mut palette, Key::ArrowDown);
    assert_eq!(palette.selected, 1);
    assert!(matches!(press(&mut palette, Key::Enter),
        Choice::Run(Command::Scene(id)) if id == "s1"));
    frame(&ctx, &mut palette, &lang, vec![Event::Text("xyz".into())]);
    assert!(matches!(press(&mut palette, Key::Enter), Choice::Stay));
    assert!(matches!(press(&mut palette, Key::Escape), Choice::Close));
}

#[test]
fn sensitive_actions_stop_for_confirmation_and_escape_cancels() {
    let lang = I18n::new(Language::English);
    for (query, expected) in [
        ("clear session", Action::ClearSession),
        ("refresh active social", Action::Social),
    ] {
        let mut palette = catalog(&lang);
        let ctx = Context::default();
        frame(&ctx, &mut palette, &lang, vec![]);
        frame(&ctx, &mut palette, &lang, vec![Event::Text(query.into())]);
        let result = frame(
            &ctx,
            &mut palette,
            &lang,
            vec![key(Key::Enter, Modifiers::NONE)],
        );
        assert!(matches!(result, Choice::Stay));
        assert!(palette.confirm == Some(expected));
        let result = frame(
            &ctx,
            &mut palette,
            &lang,
            vec![key(Key::Escape, Modifiers::NONE)],
        );
        assert!(matches!(result, Choice::Close));
    }
}

#[test]
fn command_k_is_consumed_once_and_respects_other_modals_and_modifiers() {
    for (modal, modifiers, expected) in [
        (false, Modifiers::CTRL, true),
        (false, Modifiers::COMMAND, true),
        (true, Modifiers::COMMAND, false),
        (false, Modifiers::CTRL | Modifiers::SHIFT, false),
        (false, Modifiers::NONE, false),
    ] {
        let ctx = Context::default();
        if modal {
            let _ = ctx.run_ui(RawInput::default(), |ui| {
                egui::Modal::new("other".into()).show(ui.ctx(), |ui| ui.label("Test"));
            });
        }
        let raw = RawInput {
            events: vec![key(Key::K, modifiers)],
            ..Default::default()
        };
        let _ = ctx.run_ui(raw, |ui| {
            assert_eq!(shortcut(ui), expected);
            assert!(!shortcut(ui));
        });
    }
}
