use pixel_core::{Canvas, Descriptor, Layer, Registry, Scene, SceneUpdate, Source};
use serde_json::json;

struct Pattern {
    solid: Option<[u8; 4]>,
    retained: usize,
}

impl Source for Pattern {
    fn paint(&self, _: u64, pixels: &mut [[u8; 4]]) {
        for (index, pixel) in pixels.iter_mut().enumerate() {
            *pixel = self.solid.unwrap_or([index as u8 + 1, 0, 0, 255]);
        }
    }

    fn retained_bytes(&self) -> usize {
        self.retained
    }
}

fn registry() -> Registry {
    let mut registry = Registry::default();
    registry
        .add(Descriptor {
            id: "pattern",
            title: "Pattern",
            defaults: json!({}),
            fields: vec![],
            prepare: |settings, _| {
                Ok(Box::new(Pattern {
                    solid: serde_json::from_value(settings["solid"].clone())?,
                    retained: settings["bytes"].as_u64().unwrap_or_default() as usize,
                }))
            },
        })
        .unwrap();
    registry
}

fn render(layers: Vec<Layer>, size: (u32, u32)) -> Vec<[u8; 3]> {
    let scene = Scene {
        name: "Test".into(),
        layers,
    };
    let mut canvas = Canvas::default();
    scene
        .prepare(&registry(), size)
        .unwrap()
        .render(0, &mut canvas);
    canvas.rgb
}

#[test]
fn quarter_turns_on_odd_by_even_layers_agree_with_hit_testing() {
    for (angle, expected) in [
        (90.0, [0, 4, 1, 0, 5, 2, 0, 6, 3]),
        (450.0, [0, 4, 1, 0, 5, 2, 0, 6, 3]),
        (-90.0, [0, 0, 0, 3, 6, 0, 2, 5, 0]),
        (270.0, [0, 0, 0, 3, 6, 0, 2, 5, 0]),
        (180.0, [0, 0, 0, 6, 5, 4, 3, 2, 1]),
        (360.0, [0, 0, 0, 1, 2, 3, 4, 5, 6]),
    ] {
        let layer = Layer {
            origin: [0, 1],
            size: Some((3, 2)),
            angle,
            ..Layer::new("pattern", json!({}))
        };
        let pixels = render(vec![layer.clone()], (3, 3));
        assert_eq!(pixels, expected.map(|r| [r, 0, 0]), "angle={angle}");
        for (index, value) in expected.iter().enumerate() {
            let x = (index % 3) as f32 + 0.5;
            let y = (index / 3) as f32 + 0.5;
            assert_eq!(
                layer.contains((3, 3), x, y),
                *value != 0,
                "angle={angle}, pixel={index}"
            );
        }
    }
}

#[test]
fn crop_preserves_the_background_and_combines_straight_alpha_with_opacity() {
    let blue = Layer::new("pattern", json!({"solid": [0, 0, 255, 255]}));
    let red = Layer {
        crop: [1, 1, 1, 1],
        opacity: 50,
        ..Layer::new("pattern", json!({"solid": [255, 0, 0, 128]}))
    };
    let mut expected = [[0, 0, 255]; 12];
    expected[5..7].fill([64, 0, 191]);
    assert_eq!(render(vec![blue.clone(), red.clone()], (4, 3)), expected);
    let cropped_out = Layer {
        crop: [0, 0, u32::MAX, 0],
        ..red
    };
    assert_eq!(render(vec![blue, cropped_out], (4, 3)), [[0, 0, 255]; 12]);
}

#[test]
fn scene_budget_counts_only_prepared_layers_and_rejects_overflow() {
    let layer = Layer::new("pattern", json!({"bytes": 64 * 1024 * 1024}));
    let mut scene = Scene {
        name: "Budget".into(),
        layers: vec![layer.clone(); 4],
    };
    scene.layers.push(Layer {
        visible: false,
        ..layer.clone()
    });
    scene.layers.push(Layer {
        opacity: 0,
        ..layer
    });
    let registry = registry();
    assert!(scene.prepare(&registry, (1, 1)).is_ok());
    for bytes in [1, usize::MAX] {
        scene
            .layers
            .push(Layer::new("pattern", json!({"bytes": bytes})));
        let error = scene.prepare(&registry, (1, 1)).err().unwrap();
        assert!(error.to_string().contains("256 MiB"));
        scene.layers.pop();
    }
}

#[test]
fn layer_names_round_trip_without_changing_prepared_sources() {
    let legacy = json!({"kind": "pattern", "settings": {"name": "plugin value"}});
    let mut scene = Scene {
        name: "Test".into(),
        layers: vec![serde_json::from_value(legacy.clone()).unwrap()],
    };
    let original = scene.clone();
    let mut prepared = scene.prepare(&registry(), (2, 1)).unwrap();
    assert!(scene.layers[0].name.is_empty());
    scene.layers[0].name = "Sneeuw ❄".into();
    assert_ne!(scene, original);
    assert!(scene.same_content(&original));
    assert_eq!(
        prepared.update_transforms(&scene).unwrap(),
        SceneUpdate::Unchanged
    );
    let mut saved: Layer =
        serde_json::from_value(serde_json::to_value(&scene.layers[0]).unwrap()).unwrap();
    assert_eq!(saved.name, "Sneeuw ❄");
    assert_eq!(saved.settings, legacy["settings"]);
    saved.name.clear();
    assert_eq!(saved, original.layers[0]);
    assert!(serde_json::to_value(saved).unwrap().get("name").is_none());
}

#[test]
fn live_transforms_match_fresh_composition_and_reject_partial_changes() {
    let blue = Layer::new("pattern", json!({"solid": [0, 0, 255, 255]}));
    let mut scene = Scene {
        name: "Layers".into(),
        layers: vec![blue, Layer::new("pattern", json!({}))],
    };
    let size = (5, 3);
    let mut prepared = scene.prepare(&registry(), size).unwrap();
    let mut canvas = Canvas::default();
    assert_eq!(
        prepared.update_transforms(&scene).unwrap(),
        SceneUpdate::Unchanged
    );
    let top = &mut scene.layers[1];
    top.size = Some(size);
    top.origin = [1, 0];
    top.flip = [true, false];
    top.angle = 180.;
    top.crop = [1, 0, 1, 1];
    top.opacity = 70;
    top.tempo = 200;
    assert_eq!(
        prepared.update_transforms(&scene).unwrap(),
        SceneUpdate::Transformed
    );
    let expected = render(scene.layers.clone(), size);
    prepared.render(0, &mut canvas);
    assert_eq!(canvas.rgb, expected);

    scene.layers[0].origin = [5, 0];
    for edit in [
        Layer {
            size: Some((3, 5)),
            ..scene.layers[1].clone()
        },
        Layer {
            visible: false,
            ..scene.layers[1].clone()
        },
        Layer {
            opacity: 0,
            ..scene.layers[1].clone()
        },
        Layer::new("other", json!({})),
        Layer::new("pattern", json!({"bytes": 1})),
    ] {
        scene.layers[1] = edit;
        assert_eq!(
            prepared.update_transforms(&scene).unwrap(),
            SceneUpdate::NeedsPreparation
        );
        prepared.render(0, &mut canvas);
        assert_eq!(canvas.rgb, expected);
    }
    scene.layers[1] = Layer::new("pattern", json!({}));
    scene.layers[1].tempo = 0;
    assert!(prepared.update_transforms(&scene).is_err());
    prepared.render(0, &mut canvas);
    assert_eq!(canvas.rgb, expected);
    scene.layers[1].visible = false;
    scene.layers.resize(
        129,
        Layer {
            visible: false,
            ..Layer::default()
        },
    );
    assert!(prepared.update_transforms(&scene).is_err());
}
