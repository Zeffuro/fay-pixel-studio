use super::EventIcons;
use crate::stream::{Kind, Provider, Rule, rules::kinds, window::PROVIDERS};
use pixel_core::{Canvas, Registry};
use pixel_stream::sample;
use serde_json::json;

#[test]
fn formatted_counts_and_amounts_keep_their_types() {
    let rule = Rule {
        template: "{amount:04d} {resub:02d}".into(),
        ..Default::default()
    };
    for kind in [Kind::Gift, Kind::Sub, Kind::Bits] {
        let mut event = sample(Provider::Twitch, kind);
        event.amount = 43.;
        assert!(super::validate(&rule.template, kind).is_ok());
        assert_eq!(rule.text(&event).unwrap(), "0043 00");
    }
    assert!(super::validate(&rule.template, Kind::Donation).is_err());
    let mut tip = sample(Provider::StreamElements, Kind::Donation);
    tip.amount = 3210.75;
    assert_eq!(
        super::format_alert("{bedrag:,.2f} {valuta}", &tip)
            .unwrap()
            .text,
        "3,210.75 EUR"
    );
}

#[test]
fn field_padding_has_the_same_pixels_as_explicit_spaces() -> anyhow::Result<()> {
    let reg = registry();
    for kind in [Kind::Chat, Kind::Donation] {
        let mut event = sample(Provider::Twitch, kind);
        event.name = "É".into();
        let render = |template: &str| -> anyhow::Result<_> {
            let rule = Rule {
                template: template.into(),
                lettering: [
                    ("scroll".into(), false.into()),
                    ("font".into(), "tiny".into()),
                    ("size".into(), 5.into()),
                ]
                .into(),
                ..Default::default()
            };
            let alert = rule.alert(&event, &reg).unwrap();
            let mut frame = Canvas::default();
            alert.scene.prepare(&reg, (64, 16))?.render(0, &mut frame);
            Ok(frame.rgb)
        };
        let padded = render("A{name:^7}Z")?;
        assert_eq!(padded, render("A{gap:3}{name}{gap:3}Z")?);
        assert_ne!(padded, render("A{name}Z")?);
    }
    Ok(())
}

fn registry() -> Registry {
    let mut reg = Registry::default();
    pixel_sources::register(&mut reg).unwrap();
    reg
}

#[test]
fn aliases_and_named_icons_render_for_all_alert_types_and_panel_sizes() -> anyhow::Result<()> {
    for (alias, key) in [
        ("vrije_trap", "free_kick"),
        ("blessure", "injury"),
        ("buitenspel", "offside"),
        ("wissel", "substitution"),
        ("aftrap", "kickoff"),
        ("rust", "half"),
        ("doelpunt", "goal"),
        ("rode_kaart", "red"),
        ("gele_kaart", "yellow"),
        ("schot", "shot"),
        ("strafschop", "penalty"),
        ("eindstand", "final"),
        ("blessuretijd", "added_time"),
        ("hoekschop", "corner"),
    ] {
        assert_eq!(EventIcons::icon_name(alias), Some(key));
    }
    let reg = registry();
    let mut frame = Canvas::default();
    let icons: EventIcons = serde_json::from_value(json!({
        "goal": {"icon": [127, 64, 64, 64, 64, 64, 64], "color": [215, 89, 61]}
    }))?;
    let rule = Rule {
        template: "{icoon:doelpunt}".into(),
        ..Default::default()
    };
    for provider in PROVIDERS {
        for &kind in kinds(provider) {
            for size in [(64, 16), (32, 32)] {
                let (clip, pending) = rule
                    .prepare(
                        &sample(provider, kind),
                        &reg,
                        &mut Default::default(),
                        size,
                        &icons,
                    )
                    .unwrap();
                assert!(!pending);
                let scene = clip.scene.prepare(&reg, size)?;
                scene.render(0, &mut frame);
                assert_eq!(
                    frame.rgb.iter().filter(|&&p| p == [215, 89, 61]).count(),
                    52,
                    "{provider:?}/{kind:?}"
                );
            }
        }
    }
    for key in EventIcons::icon_names() {
        let rule = Rule {
            template: format!("{{icon:{key}}}"),
            ..Default::default()
        };
        let clip = rule
            .alert(&sample(Provider::Twitch, Kind::Gift), &reg)
            .unwrap();
        clip.scene.prepare(&reg, (64, 16))?.render(0, &mut frame);
        assert!(frame.rgb.iter().any(|&p| p != [0; 3]), "{key}");
    }
    Ok(())
}

#[test]
fn gaps_and_braces_respect_the_template_boundary_and_unicode_cutoff() {
    let reg = registry();
    let mut e = sample(Provider::StreamElements, Kind::Donation);
    e.name = "{icon:goal}".into();
    e.message = "⚽{leeg:80}".into();
    let mut rule = Rule {
        template: "{{icon:goal}}{name}{gap:5}{message}{icon:player}{leeg:10}{gap:0}".into(),
        ..Default::default()
    };
    let alert = rule.alert(&e, &reg).unwrap();
    let settings = &alert.scene.layers[0].settings;
    let runs = settings["_runs"].as_array().unwrap();
    assert_eq!(runs[0], json!({"text": "{icon:goal}"}));
    assert_eq!(runs[1], json!({"text": e.name}));
    assert_eq!(runs[2], json!({"spaces": 5}));
    assert_eq!(runs[3], json!({"text": e.message}));
    assert_eq!(runs[4]["symbol"].as_array().unwrap().len(), 7);
    assert_eq!(runs[5], json!({"spaces": 10}));
    for bad in [
        "{icoon:bad}",
        "{icon:}",
        "{gap:-1}",
        "{gap:81}",
        "{gap:2.5}",
    ] {
        rule.template = bad.into();
        assert!(rule.alert(&e, &reg).is_none());
    }
    e.message = "ó".repeat(297);
    rule.template = "{message}{leeg:80}{icon:goal}".into();
    let clip = rule.alert(&e, &reg).unwrap();
    assert_eq!(clip.scene.layers[0].settings["_runs"][1]["spaces"], 3);
}

#[test]
fn repeating_panel_art_ignores_hidden_slow_lettering() -> anyhow::Result<()> {
    let rule = Rule {
        native: true,
        duration: 1,
        speed: 1,
        template: "{icon:red}".into(),
        ..Default::default()
    };
    let reg = registry();
    let cue = rule
        .alert(&sample(Provider::Tipeee, Kind::Donation), &reg)
        .unwrap();
    let scene = cue.scene.prepare(&reg, (64, 16))?;
    let mut frame = Canvas::default();
    assert_eq!(cue.duration_ms, 1000);
    assert!((1..10).any(|i| {
        scene.render(i * 100, &mut frame);
        frame.rgb.contains(&[255, 58, 64])
    }));
    Ok(())
}

#[test]
fn panel_text_with_art_uses_a_rendered_single_pass_and_clears_the_last_frame() -> anyhow::Result<()>
{
    let reg = registry();
    let event = sample(Provider::Tipeee, Kind::Donation);
    let mut frame = Canvas::default();
    let rule = Rule {
        native: true,
        template: "{icon:red}{gap:5}{amount:.2f} {currency}".into(),
        duration: 1,
        speed: 12,
        lettering: [("repeat".into(), false.into())].into(),
        ..Default::default()
    };
    for size in [(64, 16), (32, 32)] {
        let (cue, _) = rule
            .prepare(
                &event,
                &reg,
                &mut Default::default(),
                size,
                &Default::default(),
            )
            .unwrap();
        assert_eq!(cue.scene.layers[0].kind, "text");
        assert!((1000..=10_000).contains(&cue.duration_ms));
        let scene = cue.scene.prepare(&reg, size)?;
        let mut seen = false;
        for i in 0..=100 {
            scene.render((cue.duration_ms - 1) * i / 100, &mut frame);
            seen |= frame.rgb.contains(&[255, 58, 64]);
        }
        assert!(seen);
        assert!(frame.rgb.iter().all(|&p| p == [0; 3]));
    }
    Ok(())
}

#[test]
fn single_pass_returns_after_the_actual_message_and_keeps_still_text_timing() -> anyhow::Result<()>
{
    use crate::i18n::{I18n, Language};
    let reg = registry();
    let event = sample(Provider::Tipeee, Kind::Donation);
    let mut rule = crate::stream::default_rule(&I18n::new(Language::English), Kind::Donation);
    assert!(rule.fit_pass);
    let old: Rule = ron::from_str("(duration:8)")?;
    assert!(!old.fit_pass);
    rule.lettering.insert("repeat".into(), false.into());
    rule.lettering.insert("ticker".into(), true.into());
    for (native, template, speed) in [
        (false, "{icon:goal} Sam", 42),
        (true, "{icon:goal} Sam", 12),
        (true, "Sam", 12),
        (
            false,
            "{icon:goal} {gap:80} {name} {message} {amount:.2f}",
            12,
        ),
    ] {
        rule.native = native;
        rule.template = template.into();
        rule.speed = speed;
        let cue = rule.alert(&event, &reg).unwrap();
        let scene = cue.scene.prepare(&reg, (64, 16))?;
        if template.contains("gap") {
            assert!((9000..=10_000).contains(&cue.duration_ms));
        } else {
            assert!(cue.duration_ms < 8000);
        }
        if cue.scene.layers[0].kind == "text" {
            let duration = scene.suggested_duration_ms().unwrap();
            assert!(duration <= cue.duration_ms && cue.duration_ms - duration < 250);
            let mut frame = Canvas::default();
            scene.render(cue.duration_ms - 1, &mut frame);
            assert!(frame.rgb.iter().all(|px| *px == [0; 3]));
        } else {
            assert!(native && template == "Sam");
        }
    }
    rule.template = "A".into();
    rule.lettering.insert("ticker".into(), false.into());
    assert_eq!(rule.alert(&event, &reg).unwrap().duration_ms, 8000);
    rule.lettering.insert("ticker".into(), true.into());
    rule.fit_pass = false;
    assert_eq!(rule.alert(&event, &reg).unwrap().duration_ms, 8000);
    Ok(())
}

#[test]
fn accelerated_single_pass_uses_actual_speed_and_compacts_oversized_text() -> anyhow::Result<()> {
    let reg = registry();
    let event = sample(Provider::Tipeee, Kind::Donation);
    let mut rule = Rule {
        template: "A".into(),
        fit_pass: true,
        speed: 2,
        lettering: [
            ("font".into(), "tiny".into()),
            ("ticker".into(), true.into()),
            ("direction".into(), "up".into()),
            ("repeat".into(), false.into()),
        ]
        .into(),
        ..Default::default()
    };
    let cue = rule.alert(&event, &reg).unwrap();
    assert_eq!(cue.scene.layers[0].settings["speed"], 3);
    assert_eq!(cue.duration_ms, 7240);
    rule.template = "A".repeat(300);
    rule.lettering.insert("direction".into(), "left".into());
    rule.lettering.insert("size".into(), 256.into());
    let cue = rule.alert(&event, &reg).unwrap();
    let scene = cue.scene.prepare(&reg, (64, 16))?;
    assert!(cue.duration_ms <= 10_000);
    assert!(scene.suggested_duration_ms().unwrap() <= cue.duration_ms);
    assert_eq!(cue.scene.layers[0].settings["size"], 12);
    assert_eq!(rule.lettering["size"], 256);
    Ok(())
}
