use super::*;

#[test]
fn new_readouts_show_lower_layers_while_legacy_scenes_keep_their_background() -> Result<()> {
    use pixel_core::{Canvas, Layer, Scene};
    let mut reg = Registry::default();
    crate::register(&mut reg)?;
    WeatherData::default().register(&mut reg)?;
    Counters::default().register(&mut reg)?;
    let base = Layer::new("solid", json!({"color": [12, 34, 56]}));
    for id in ["clock", "date", "weather", "social"] {
        let defaults = &reg.get(id).unwrap().defaults;
        assert_eq!(defaults["transparent"], true, "{id}");
        for (settings, transparent) in [
            (defaults.clone(), true),
            (json!({}), false),
            (json!({"transparent": false}), false),
            (json!({"transparent": true}), true),
        ] {
            let scene = Scene {
                name: id.into(),
                layers: vec![base.clone(), Layer::new(id, settings)],
            };
            let saved = serde_json::to_string(&scene)?;
            let loaded: Scene = serde_json::from_str(&saved)?;
            let mut canvas = Canvas::default();
            loaded.prepare(&reg, (64, 16))?.render(0, &mut canvas);
            assert_eq!(canvas.rgb.contains(&[12, 34, 56]), transparent, "{saved}");
            assert_eq!(loaded, scene);
        }
    }
    Ok(())
}

#[test]
fn widget_backgrounds_preserve_lower_layers_and_black_ink() -> Result<()> {
    use pixel_core::{Canvas, Layer, Scene};
    let mut reg = Registry::default();
    crate::register(&mut reg)?;
    let weather = WeatherData::default();
    let counters = Counters::default();
    weather.register(&mut reg)?;
    counters.register(&mut reg)?;
    let base = Layer::new("solid", json!({"color": [12, 34, 56]}));
    for size in [(64, 16), (32, 32)] {
        for id in ["date", "weather", "social", "clock"] {
            let mut cfg = reg.get(id).unwrap().defaults.clone();
            cfg["color"] = json!([0, 0, 0]);
            cfg["mild"] = json!([0, 0, 0]);
            cfg["blink"] = false.into();
            let mut canvas = Canvas::default();
            for transparent in [false, true] {
                cfg["transparent"] = transparent.into();
                let scene = Scene {
                    name: id.into(),
                    layers: vec![base.clone(), Layer::new(id, cfg.clone())],
                }
                .prepare(&reg, size)?;
                for n in [123456, 0] {
                    counters.set("YouTube", Some((n, false)));
                    weather.set(Some(Conditions {
                        place: "City".into(),
                        tenths: 180,
                        code: if n == 0 { 0 } else { 3 },
                        day: true,
                    }));
                    scene.render(n, &mut canvas);
                    assert_eq!(
                        canvas.rgb.contains(&[12, 34, 56]),
                        transparent,
                        "{id} {size:?}"
                    );
                    assert!(canvas.rgb.contains(&[0; 3]), "{id} {size:?}");
                }
            }
        }
        for id in ["lamp", "alarm"] {
            let mut layer = Layer::new(
                id,
                json!({
                    "transparent": true,
                    "brightness": 100,
                    "custom": true,
                    "color": [255, 0, 0]
                }),
            );
            layer.opacity = 50;
            let scene = Scene {
                name: id.into(),
                layers: vec![base.clone(), layer],
            }
            .prepare(&reg, size)?;
            let mut canvas = Canvas::default();
            scene.render(0, &mut canvas);
            let [r, g, b] = canvas.rgb[0];
            assert!(r > 12 && r < 255 && g > 0 && b > 0);
            if id == "alarm" {
                scene.render(500, &mut canvas);
                assert!(canvas.rgb.iter().all(|px| *px == [12, 34, 56]));
            }
        }
    }
    Ok(())
}

#[test]
fn weather_repaints_visible_location_when_only_the_city_changes() -> Result<()> {
    let data = WeatherData::default();
    let mut reg = Registry::default();
    data.register(&mut reg)?;
    let mut settings = reg.get("weather").unwrap().defaults.clone();
    for visible in [true, false] {
        settings["location"] = json!(visible);
        let source = reg.prepare("weather", &settings, (64, 16))?;
        let render = |place: &str| {
            data.set(Some(Conditions {
                place: place.into(),
                tenths: -10,
                code: 0,
                day: true,
            }));
            let mut pixels = vec![[0; 4]; 1024];
            source.paint(0, &mut pixels);
            pixels
        };
        assert_eq!(render("Rotterdam") != render("Delft"), visible);
    }
    Ok(())
}

#[test]
fn weather_and_social_variables_follow_the_live_sources() -> Result<()> {
    let data = WeatherData::default();
    let counters = Counters::default();
    let mut reg = Registry::default();
    data.register(&mut reg)?;
    counters.register(&mut reg)?;
    let template = reg
        .variables
        .compile("{weather.place} {weather.temperature} {weather.code} {social.twitch}");
    let settings = &reg.get("weather").unwrap().defaults;
    for dimensions in [(1, 1), (32, 32), (64, 16), (16, 64), (128, 32)] {
        let source = reg.prepare("weather", settings, dimensions)?;
        assert!(source.requires_live_input());
        let mut pixels = vec![[0; 4]; (dimensions.0 * dimensions.1) as usize];
        for (i, tenths) in [-12, 0, 100, 300, 500].into_iter().enumerate() {
            data.set(Some(Conditions {
                place: "Rotterdam".into(),
                tenths,
                code: 0,
                day: true,
            }));
            source.paint(0, &mut pixels);
            if dimensions.0 >= 32 {
                let [r, g, b] = BANDS[i].2;
                assert!(pixels.contains(&[r, g, b, 255]));
            }
        }
    }
    counters.set("Twitch", Some((1234, true)));
    assert_eq!(template.render(100), "Rotterdam 50 0 ~1234");
    data.set(None);
    counters.set("Twitch", Some((0, false)));
    assert_eq!(template.render(100), "- - - 0");
    Ok(())
}

#[test]
fn estimate_marker_is_independent_per_layer_and_does_not_change_exact_counts() -> Result<()> {
    let data = Counters::default();
    let mut reg = Registry::default();
    data.register(&mut reg)?;
    for (w, h) in [(64, 16), (32, 32)] {
        let legacy = reg.prepare("social", &json!({}), (w, h))?;
        let hidden = reg.prepare("social", &json!({"hide_estimate": true}), (w, h))?;
        let pixels = |source: &dyn Source| {
            let mut px = vec![[0; 4]; (w * h) as usize];
            source.paint(0, &mut px);
            px
        };
        data.set("YouTube", Some((3090, false)));
        let exact = pixels(&*legacy);
        assert_eq!(pixels(&*hidden), exact);
        data.set("YouTube", Some((3090, true)));
        data.hide_variable_marker("YouTube", true);
        assert_ne!(pixels(&*legacy), exact);
        assert_eq!(pixels(&*hidden), exact);
    }
    Ok(())
}

#[test]
fn social_logos_distinguish_platforms_and_turn_gold_at_a_million() -> Result<()> {
    let data = Counters::default();
    let mut reg = Registry::default();
    data.register(&mut reg)?;
    for (w, h) in [(64, 16), (16, 64)] {
        let render = |platform: &str, count, custom| -> Result<_> {
            let settings = json!({
                "platform": platform,
                "font": "tiny",
                "custom": custom,
                "accent": [1, 2, 3]
            });
            let source = reg.prepare("social", &settings, (w, h))?;
            let mut pixels = vec![[0; 4]; (w * h) as usize];
            data.set(platform, Some((count, false)));
            source.paint(0, &mut pixels);
            Ok(pixels)
        };
        let instagram = render("Instagram", 44_805, false)?;
        assert!(instagram.contains(&[244, 101, 161, 255]));
        assert_ne!(instagram, render("TikTok", 44_805, false)?);
        assert!(render("Instagram", 999_999, true)?.contains(&[1, 2, 3, 255]));
        let million = render("Instagram", 1_000_000, false)?;
        assert_eq!(million, render("Instagram", 1_000_000, true)?);
        let gold = [255, 211, 77, 255];
        let axis = |index: usize| {
            if w > h {
                index % w as usize
            } else {
                index / w as usize
            }
        };
        let positions = |ink| {
            million
                .iter()
                .enumerate()
                .filter(move |&(_, &px)| px == ink)
                .map(move |(i, _)| axis(i))
        };
        assert!(positions(gold).max().unwrap() < positions([255; 4]).min().unwrap());
        assert_ne!(million, render("Instagram", 1_000_001, false)?);
    }
    Ok(())
}

#[test]
fn live_counter_changes_without_rebuilding_the_layer() -> Result<()> {
    let data = Counters::default();
    let source = Readout::prepare(
        &json!({"font": "tiny"}),
        (64, 16),
        Input::Counter(data.clone(), 0, 0),
    )?;
    assert!(source.requires_live_input());
    let mut px = vec![[0; 4]; 1024];
    source.paint(0, &mut px);
    let absent = px.clone();
    data.set("YouTube", Some((0, false)));
    source.paint(1, &mut px);
    assert_ne!(absent, px);
    data.set("YouTube", Some((1_000_000, true)));
    source.paint(2, &mut px);
    assert!(px.contains(&[255, 211, 77, 255]));
    data.set("YouTube", None);
    source.paint(3, &mut px);
    assert_eq!(absent, px);
    Ok(())
}

#[test]
fn explicit_metrics_remain_independent_for_layers_and_variables() -> Result<()> {
    let counters = Counters::default();
    let mut reg = Registry::default();
    counters.register(&mut reg)?;
    let layer = |metric: &str| {
        reg.prepare(
            "social",
            &json!({"platform": "TikTok", "metric": metric}),
            (64, 16),
        )
    };
    let shared = reg.prepare("social", &json!({"platform": "TikTok"}), (64, 16))?;
    let likes = layer("likes")?;
    let followers = layer("followers")?;
    let template = reg.variables.compile(
        "{social.tiktok}/{social.tiktok_likes}/{social.tiktok_followers}/{social.instagram_followers}",
    );
    let pixels = |source: &dyn Source| {
        let mut pixels = vec![[0; 4]; 1024];
        source.paint(0, &mut pixels);
        pixels
    };
    let absent = pixels(&*likes);
    counters.set("TikTok", Some((64, false)));
    counters.set_metric("TikTok", "followers", Some((42, true)));
    counters.set_metric("Instagram", "followers", Some((31, false)));
    assert_eq!(template.render(100), "64//~42/31");
    assert_eq!(pixels(&*likes), absent);
    let old = pixels(&*followers);
    assert_ne!(old, absent);
    assert_ne!(pixels(&*shared), old);
    assert_eq!(pixels(&*layer("")?), pixels(&*shared));
    counters.set_metric("TikTok", "likes", Some((0, false)));
    assert_ne!(pixels(&*likes), absent);
    assert_eq!(pixels(&*followers), old);
    assert_eq!(template.render(100), "64/0/~42/31");
    counters.set_metric("TikTok", "followers", None);
    assert_eq!(pixels(&*followers), absent);
    assert_eq!(template.render(100), "64/0//31");
    assert!(layer("posts").is_err());
    assert!(
        reg.prepare("social", &json!({"metric": false}), (64, 16))
            .is_err()
    );
    Ok(())
}

#[test]
fn every_social_choice_has_a_variable_and_a_valid_live_layer() -> Result<()> {
    let counters = Counters::default();
    let mut reg = Registry::default();
    counters.register(&mut reg)?;
    let fields = &reg.get("social").unwrap().fields;
    assert_eq!((fields[0].key, fields[1].key), ("platform", "metric"));
    let mut total = 0;
    for (platform, _) in PLATFORMS {
        for &(metric, _) in Counters::metrics(platform) {
            let settings = json!({"platform": platform, "metric": metric});
            assert!(
                reg.prepare("social", &settings, (32, 32))?
                    .requires_live_input()
            );
            let key = if metric.is_empty() {
                platform.to_ascii_lowercase()
            } else {
                format!("{}_{metric}", platform.to_ascii_lowercase())
            };
            counters.set_metric(platform, metric, Some((total, false)));
            let template = reg.variables.compile(&format!("{{social.{key}}}"));
            assert_eq!(template.render(100), total.to_string());
            total += 1;
        }
    }
    assert_eq!(total as usize, COUNTER_FIELDS.len());
    Ok(())
}
