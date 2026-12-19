use super::*;
use crate::i18n::Language;

#[test]
fn saved_styles_restore_visuals_independently_of_content_and_routing() -> anyhow::Result<()> {
    let lang = I18n::new(Language::English);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_sources::Counters::default().register(&mut registry)?;
    pixel_sources::WeatherData::default().register(&mut registry)?;
    let mut defaults: EditorDefaults = ron::from_str("()")?;
    defaults
        .text
        .0
        .insert("font".into(), json!("system:Stylish"));
    defaults.text.0.insert("shadow".into(), json!(true));
    defaults.board.0.insert(
        "clock".into(),
        json!({"pattern": "private", "blink": false, "size": 18}),
    );
    defaults
        .board
        .0
        .insert("alarm".into(), json!({"interval": 1200}));
    defaults.board.0.insert(
        "weather".into(),
        json!({"hot": [255, 12, 34], "location": true}),
    );
    defaults.widget_opacity.insert("date".into(), 52);
    defaults.widget_opacity.insert("YouTube".into(), 60);
    defaults.widget_opacity.insert("Twitch".into(), 20);
    *defaults.social.styles_mut().next().unwrap() =
        json!({"color": [3, 4, 5], "metric": "private", "hide_estimate": true});
    let mut rules = Rules::new();
    stream::visit_styles(&lang, &mut rules, |_, rule| {
        rule.template = "tip {name}".into();
        rule.prefix = "private".into();
        rule.color = [5, 4, 3];
        rule.speed = 38;
    });
    let mut football = Options::default();
    football.set_style(
        None,
        serde_json::from_value(json!({"player_font": "medium", "banner_size": 12}))?,
    );
    let mut current = Current {
        registry: &registry,
        lang: &lang,
        defaults: &mut defaults,
        rules: &mut rules,
        football: &mut football,
    };
    let mut snapshot = current.capture();
    assert!(current.defaults.styles.insert(" Custom ", snapshot.clone()));
    assert!(!current.defaults.styles.insert("custom", snapshot.clone()));
    assert!(!current.defaults.styles.insert("Rustig", snapshot.clone()));
    assert!(!ron::to_string(&current.defaults.styles)?.contains("private"));
    let saved: EditorDefaults = ron::from_str(&ron::to_string(&current.defaults)?)?;
    assert_eq!(saved.styles.0["Custom"], snapshot);
    snapshot.recolor(0);
    current.football.set_style(None, Lettering::default());
    current.apply(&snapshot, [true, true, false, true], &Wording::default());
    let (palette, lettering) = current.football.style();
    assert_eq!(json!(lettering)["player_font"], "tiny5");
    assert_eq!(json!(lettering)["banner_size"], 12);
    assert_eq!(palette, Some(Palette::new([255; 3], [255, 86, 105])));
    assert_eq!(
        current
            .defaults
            .layer_settings(registry.get("text").unwrap())["font"],
        "tiny5"
    );
    assert_eq!(current.defaults.board.0["clock"]["pattern"], "private");
    assert_eq!(current.defaults.board.0["alarm"]["interval"], 1200);
    assert_eq!(
        current.defaults.board.0["date"]["accent"],
        json!([255, 86, 105])
    );
    assert_eq!(current.defaults.widget_opacity("date"), 52);
    assert_eq!(
        current.defaults.social.styles().next().unwrap()["hide_estimate"],
        true
    );
    for rule in current.rules.values_mut() {
        assert_eq!(rule.color, [5, 4, 3]);
        rule.template = "Other".into();
        rule.priority = 12;
        rule.enabled = true;
        rule.native = true;
        rule.speed = 55;
    }
    current.apply(&snapshot, [false, false, true, false], &Wording::default());
    for rule in current.rules.values() {
        assert_eq!(rule.color, [255; 3]);
        assert_eq!(rule.template, "Other");
        assert_eq!(rule.priority, 12);
        assert!(rule.enabled && rule.native);
        assert_eq!(rule.prefix, "private");
    }
    current.defaults.widget_opacity.clear();
    current
        .defaults
        .board
        .0
        .insert("weather".into(), json!({"location": false}));
    current.apply(
        &saved.styles.0["Custom"],
        [true; 4],
        &Wording {
            stream: true,
            football: true,
        },
    );
    assert_eq!(
        current.defaults.board.0["weather"]["hot"],
        json!([255, 12, 34])
    );
    assert_eq!(current.defaults.board.0["weather"]["location"], false);
    assert_eq!(current.defaults.widget_opacity("YouTube"), 60);
    assert_eq!(current.defaults.widget_opacity("Twitch"), 20);
    assert!(current.football.style().0.is_none());
    assert_eq!(json!(current.football.style().1)["player_font"], "medium");
    assert_eq!(
        current.defaults.social.styles().next().unwrap()["color"],
        json!([3, 4, 5])
    );
    assert!(
        current
            .rules
            .values()
            .all(|r| r.template == "tip {name}" && r.speed == 38)
    );
    assert_eq!(current.capture(), saved.styles.0["Custom"]);
    Ok(())
}

#[test]
fn match_styles_keep_icons_timing_and_wording_unless_requested() -> anyhow::Result<()> {
    let lang = I18n::new(Language::English);
    let registry = Registry::default();
    let mut defaults = EditorDefaults::default();
    let mut rules = Rules::new();
    let mut football: Options = serde_json::from_value(json!({
        "prematch": {
            "notice": {"template": "{home} plays {away}", "logos": false, "speed_tenths": 384},
            "clock": {"caption": "START", "accent": [55, 98, 123]}
        },
        "commentary": {
            "symbols": {
                "goal": {
                    "icon": [7, 7, 7, 7, 7, 7, 7],
                    "template": "Saved {home}",
                    "banner_color": [1, 2, 3],
                    "font": {"font": "arcade", "size": 10},
                    "speed": 31
                },
                "yellow": {"extra": "Look out", "label": "CARD"}
            }
        }
    }))?;
    let mut current = Current {
        registry: &registry,
        lang: &lang,
        defaults: &mut defaults,
        rules: &mut rules,
        football: &mut football,
    };
    let style = current.capture();
    let serialized = ron::to_string(&style)?;
    let restored: Style = ron::from_str(&serialized)?;
    assert_eq!(style, restored);
    assert!(!serialized.contains("icon:"));

    *current.football = serde_json::from_value(json!({
        "prematch": {"notice": {"template": "Local {time}"}, "clock": {"caption": "Soon"}},
        "commentary": {"enabled": ["yellow"], "symbols": {
            "goal": {"icon": [1, 2, 3, 4, 5, 6, 7], "template": "Edited", "speed": 42, "right": true},
            "yellow": {"template": "Again", "banner_color": [4, 5, 6]},
            "player": {"icon": [2, 0, 0, 0, 0, 0, 0]}
        }}
    }))?;
    let before = current.football.clone();
    let groups = [false, false, false, true];
    let wording = Wording {
        stream: false,
        football: true,
    };
    current.apply(&style, [true, true, true, false], &wording);
    assert_eq!(*current.football, before);
    let mut legacy = serde_json::to_value(&style)?;
    legacy.as_object_mut().unwrap().remove("match_messages");
    current.apply(&serde_json::from_value(legacy)?, groups, &wording);
    assert_eq!(*current.football, before);

    current.apply(&restored, groups, &Wording::default());
    let result = json!(current.football);
    assert_eq!(result["prematch"]["clock"]["caption"], "Soon");
    assert_eq!(result["prematch"]["clock"]["accent"], json!([55, 98, 123]));
    let notice = &result["prematch"]["notice"];
    assert_eq!(notice["template"], "Local {time}");
    assert_eq!(notice["logos"], false);
    assert_eq!(notice["speed_tenths"], 384);
    let events = &result["commentary"]["symbols"];
    assert_eq!(events["goal"]["template"], "Edited");
    assert_eq!(events["goal"]["banner_color"], json!([1, 2, 3]));
    assert_eq!(events["goal"]["font"]["size"], 10);
    assert_eq!(events["yellow"]["template"], "Again");
    assert!(events["yellow"]["banner_color"].is_null());

    current.apply(&restored, groups, &wording);
    let result = json!(current.football);
    assert_eq!(result["prematch"]["clock"]["caption"], "START");
    assert_eq!(
        result["prematch"]["notice"]["template"],
        "{home} plays {away}"
    );
    let events = &result["commentary"]["symbols"];
    assert_eq!(events["goal"]["template"], "Saved {home}");
    assert_eq!(events["goal"]["icon"], json!([1, 2, 3, 4, 5, 6, 7]));
    assert_eq!(events["goal"]["speed"], 42);
    assert_eq!(events["goal"]["right"], true);
    assert!(events["scored_penalty"].is_null());
    assert_eq!(events["player"]["icon"][0], 2);
    assert_eq!(events["yellow"]["label"], "CARD");
    assert_eq!(events["yellow"]["extra"], "Look out");
    assert_eq!(result["commentary"]["enabled"], json!(["yellow"]));
    Ok(())
}

#[test]
fn invalid_field_values_cannot_inject_input_or_change_widget_behavior() {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry).unwrap();
    let mut result = json!({"color": [1, 2, 3]});
    let data: Fields = serde_json::from_value(json!({
        "input": "file",
        "path": "secret",
        "color": [1, 300, 4],
        "blink": true,
        "language": "nl",
        "size": -2
    }))
    .unwrap();
    for id in ["clock", "text"] {
        merge(registry.get(id).unwrap(), &mut result, &data);
    }
    assert_eq!(result, json!({"color": [1, 2, 3], "blink": true}));
}
