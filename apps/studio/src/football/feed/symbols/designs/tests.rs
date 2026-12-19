use super::*;
use crate::i18n::Language;
use egui::{Context, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape};
use pixel_core::{Canvas, Registry};

fn custom() -> Styles {
    let mut styles = Styles::default();
    for key in ["goal", "foul", "player"] {
        styles.0.insert(
            key.into(),
            Style {
                icon: Some([28, 62, 62, 28, 0, 62, 127]),
                color: Some([221, 175, 4]),
                ..Default::default()
            },
        );
    }
    let goal = styles.0.get_mut("goal").unwrap();
    goal.label = "My goal".into();
    goal.speed = Some(42);
    goal.template = "{home}!".into();
    styles.0.insert(
        "yellow".into(),
        Style {
            extra: "Warning".into(),
            ..Default::default()
        },
    );
    styles
}

#[test]
fn reset_preserves_custom_icons_and_leaves_other_event_settings_alone() {
    let original = custom();
    let mut styles = original.clone();
    styles.replace_message("goal", Style::default());
    assert_eq!(styles.0["yellow"], original.0["yellow"]);
    let reset = original.with_design(Design::Automatic, false);
    assert_eq!(reset.0.len(), 3);
    assert!(reset.0["goal"].template.is_empty());
    assert!(reset.0["goal"].label.is_empty());
    assert!(reset.0["goal"].speed.is_none());
    for design in [Design::Automatic, Design::Illustrated] {
        let result = original.with_design(design, true);
        for key in Styles::icon_names() {
            assert_eq!(result.artwork(key), original.artwork(key), "{key}");
        }
        let saved = ron::to_string(&result).unwrap();
        assert_eq!(ron::from_str::<Styles>(&saved).unwrap(), result);
    }
}

#[test]
fn illustrated_live_and_replay_banners_render_every_event_with_saved_artwork() -> anyhow::Result<()>
{
    let mut registry = Registry::default();
    pixel_football::register(&mut registry)?;
    for dutch in [false, true] {
        let styles = custom().with_design(Design::Illustrated, dutch);
        for key in kinds() {
            let (m, event) = sample::sample(key);
            let style = styles.style(key).unwrap();
            assert!(style.template.chars().count() <= 180);
            for size in [(64, 16), (32, 32)] {
                let mut p = Presentation::default();
                p.size = Some(size);
                p.show_banners();
                for live in [true, false] {
                    let cue = if live {
                        p.cue(&styles, &m, &event, [1, 0], 4000, true)
                    } else {
                        p.replay_cue(&styles, &m, &event, [1, 0], 4000)
                    };
                    let v = &cue.scene.layers[0].settings;
                    assert!(
                        v["ticker_parts"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|e| e["art"].is_string()),
                        "{key}"
                    );
                    assert!(
                        v["ticker"].as_str().is_some_and(|s| !s.contains('{')),
                        "{key}"
                    );
                    if matches!(key, "kickoff" | "half" | "final") {
                        assert_eq!(v["banner_icons"][key]["role"], key);
                        assert!(
                            v["ticker_parts"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .any(|e| e["art"] == format!("icon:{key}"))
                        );
                    }
                    if key == "goal" {
                        assert_eq!(
                            v["banner_icons"]["player"]["color"],
                            serde_json::json!([221, 175, 4])
                        );
                        assert!(v["ticker"].as_str().unwrap().contains("Lee de Wit"));
                    }
                    let source = cue.scene.prepare(&registry, size)?;
                    let mut frame = Canvas::default();
                    assert!(
                        [1, 2, 3].into_iter().any(|n| {
                            source.render(cue.duration_ms * n / 4, &mut frame);
                            frame.rgb.iter().any(|&p| p != [0; 3])
                        }),
                        "{key} {size:?}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn design_modal_only_changes_settings_after_confirmation() {
    let ctx = Context::default();
    let mut registry = Registry::default();
    pixel_football::register(&mut registry).unwrap();
    let lang = I18n::new(Language::English);
    let mut styles = custom();
    let mut layout = Presentation::default();
    let mut draw = |events| {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(760., 600.));
        let out = ctx.run_ui(
            RawInput {
                events,
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                let mut preview = Preview {
                    examples: Examples::default(),
                    presentation: &mut layout,
                    registry: &registry,
                    size: (64, 16),
                    mode: PreviewMode::Live,
                    dwell: 4000,
                };
                styles.designs_ui(ui, &lang, "goal", &mut preview);
            },
        );
        (out, styles.clone(), layout.scrolling())
    };
    let locate = |out: &FullOutput, label: &str| {
        out.shapes
            .iter()
            .find_map(|s| {
                if let Shape::Text(t) = &s.shape
                    && t.galley.text() == label
                {
                    return Some(t.pos + t.galley.size() * 0.5);
                }
                None
            })
            .unwrap_or_else(|| panic!("missing {label}"))
    };
    let mut click = |label: &str| {
        draw(vec![]);
        let pos = locate(&draw(vec![]).0, label);
        for pressed in [true, false] {
            draw(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::default(),
                },
            ]);
        }
        draw(vec![])
    };
    for confirm in [false, true] {
        let (_, before, scrolling) = click("Illustrated banners…");
        assert_eq!(before, custom());
        assert!(!scrolling);
        let (_, after, scrolling) = click(if confirm {
            "Apply to all events"
        } else {
            "Cancel"
        });
        assert_eq!(scrolling, confirm);
        assert_eq!(
            after,
            if confirm {
                custom().with_design(Design::Illustrated, false)
            } else {
                custom()
            }
        );
    }
}
