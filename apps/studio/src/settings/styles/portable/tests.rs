use super::*;
use crate::settings::styles::Wording;
use serde_json::json;

#[test]
fn gallery_style_import_preserves_active_settings_and_local_wording() -> Result<()> {
    let registry = registry()?;
    let bytes = gallery_style("Midnight Gold")?;
    review_style(&bytes)?;
    let mut defaults = EditorDefaults::default();
    let text = registry.get("text").unwrap();
    let active = defaults.layer_settings(text);
    let name = defaults.styles.import("Midnight Gold", &bytes)?;
    assert_eq!(name, "Midnight Gold");
    assert_eq!(defaults.layer_settings(text), active);
    assert_eq!(
        defaults.styles.import("midnight gold", &bytes)?,
        "midnight gold (2)"
    );
    assert_eq!(defaults.styles.import("Calm", &bytes)?, "Calm (2)");
    let saved: Book = ron::from_str(&ron::to_string(&defaults.styles)?)?;
    let imported = &saved.0[&name];
    assert!(imported.visuals_only);
    assert!(imported.match_messages.is_none());
    assert_eq!(encode(imported, &registry)?, bytes);

    let lang = I18n::new(Language::English);
    let mut rules = Rules::new();
    stream::visit_styles(&lang, &mut rules, |_, rule| {
        rule.template = "Keep {name}".into();
    });
    let mut football = Options::default();
    let mut current = Current {
        registry: &registry,
        lang: &lang,
        defaults: &mut defaults,
        rules: &mut rules,
        football: &mut football,
    };
    current.apply(
        imported,
        [true; 4],
        &Wording {
            stream: true,
            football: true,
        },
    );
    assert_eq!(
        current.defaults.layer_settings(text)["color"],
        json!([255, 216, 99])
    );
    assert!(
        current
            .rules
            .values()
            .all(|rule| rule.template == "Keep {name}" && rule.color == [255, 216, 99])
    );
    assert_eq!(
        current.football.style().0,
        Some(Palette::new([255, 216, 99], [58, 217, 255]))
    );
    Ok(())
}

#[test]
fn export_is_visual_only_and_does_not_change_the_saved_style() -> Result<()> {
    let mut style = decode(&gallery_style("Calm")?)?.into_style();
    style.visuals_only = false;
    style
        .text
        .insert("font".into(), json!("system:private font"));
    style.text.insert("path".into(), json!("private.txt"));
    style.text.insert("input".into(), json!("file"));
    for msg in style.messages.values_mut() {
        msg.template = "private {name}".into();
        msg.fields.insert("token".into(), json!("private token"));
    }
    let before = style.clone();
    let dir = tempfile::tempdir()?;
    let path = dir.path().join(filename("Evening"));
    export(&style, &path)?;
    assert_eq!(style, before);
    let bytes = std::fs::read(path)?;
    review_style(&bytes)?;
    let encoded = std::str::from_utf8(&bytes)?;
    for key in ["private", "template", "token", "system:", "input", "path"] {
        assert!(!encoded.contains(key));
    }
    Ok(())
}

#[test]
fn malformed_or_unsafe_style_payloads_never_enter_the_book() -> Result<()> {
    let bytes = gallery_style("Stream")?;
    let mut book = Book::default();
    let name = book.import("Stream", &bytes)?;
    let before = book.clone();
    for (path, value) in [
        ("/version", json!(2)),
        ("/text", json!({"path":"unsafe.txt"})),
        ("/text/font", json!("system:untrusted")),
        ("/text/size", json!(10000)),
        ("/text/color", json!([-1, 255, 255])),
        ("/widgets/clock", json!({"pattern":"{secret}"})),
        ("/social/0", json!({"token":"secret"})),
        ("/opacity", json!({"date":101})),
        ("/alerts", json!({"Twitch.chat":{"template":"{name}"}})),
        ("/alerts", json!({"unknown":{"color":[1,2,3]}})),
        ("/football/lettering", json!({"path":"secret"})),
        ("/lettering/banner_size", json!(255)),
    ] {
        let mut candidate: Value = serde_json::from_slice(&bytes)?;
        *candidate.pointer_mut(path).unwrap() = value;
        let payload = serde_json::to_vec(&candidate)?;
        assert!(review_style(&payload).is_err(), "{path}");
        assert!(book.import(&name, &payload).is_err(), "{path}");
    }
    assert!(book.import(&name, &vec![b' '; LIMIT + 1]).is_err());
    assert!(book.import(&name, &bytes[..bytes.len() - 1]).is_err());
    assert!(book.import("../unsafe", &bytes).is_err());
    assert_eq!(book, before);
    Ok(())
}
