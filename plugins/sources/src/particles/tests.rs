use super::*;
use crate::tests::frame;
use pixel_core::Registry;

const STYLES: [&str; 5] = ["fireworks", "confetti", "snow", "sparks", "stars"];

#[test]
fn registered_particles_loop_without_history_and_leave_space_for_lower_layers() {
    let mut registry = Registry::default();
    crate::register(&mut registry).unwrap();
    for size in [(64, 16), (32, 32), (16, 64)] {
        let mut styles = Vec::new();
        for style in STYLES {
            let settings = json!({"style":style});
            let source = registry.prepare("particles", &settings, size).unwrap();
            assert!(source.animated());
            assert!(!source.always_opaque());
            assert_eq!(source.loop_duration_ms(), Some(6000));
            let first = frame(&*source, size, 0);
            assert!(first.contains(&[0; 4]));
            assert!(first.iter().any(|p| p[3] > 128), "{style} {size:?}");
            assert!(first.iter().any(|p| (1..128).contains(&p[3])));
            assert!(!styles.contains(&first), "{style} {size:?}");
            let later = frame(&*source, size, 4213);
            assert_ne!(first, later);
            assert_eq!(frame(&*source, size, 6000), first);
            assert_eq!(frame(&*source, size, 4213), later);
            assert_eq!(
                frame(&*source, size, u64::MAX),
                frame(&*source, size, u64::MAX % 6000)
            );
            styles.push(first);
        }
    }
}

#[test]
fn particles_freeze_and_speed_use_the_same_elapsed_time() {
    let size = (64, 16);
    for style in STYLES {
        let live = prepare(&json!({"style":style}), size).unwrap();
        let fast = prepare(&json!({"style":style, "speed":200}), size).unwrap();
        let frozen = prepare(
            &json!({"style":style, "speed":200, "freeze":true, "freeze_ms":777}),
            size,
        )
        .unwrap();
        assert_eq!(fast.duration_ms(), Some(3000));
        assert_eq!(frozen.duration_ms(), None);
        assert_eq!(frozen.loop_duration_ms(), None);
        assert!(!frozen.animated());
        let target = frame(&*live, size, 1554);
        assert_eq!(target, frame(&*fast, size, 777));
        assert_eq!(target, frame(&*frozen, size, 0));
        assert_eq!(target, frame(&*frozen, size, 1000));
    }
}

#[test]
fn fireworks_have_rising_shells_colored_arcs_and_fading_trails() {
    let size = (64, 16);
    let render = |settings, ms| frame(&*prepare(&settings, size).unwrap(), size, ms);
    let fireworks = render(json!({}), 0);
    assert!(fireworks.iter().any(|p| p[..3] == GOLD && p[3] > 100));
    assert!(fireworks.iter().any(|p| p[0] < p[2] && p[3] > 100));
    let no_trail = render(json!({"trail":0}), 0);
    assert!(
        fireworks
            .iter()
            .zip(&no_trail)
            .any(|(a, b)| a[3] > 0 && b[3] == 0)
    );
    assert!(fireworks.iter().zip(&no_trail).all(|(a, b)| a[3] >= b[3]));
    let red = render(json!({"color":[255,0,0]}), 0);
    for (a, b) in red.iter().zip(&fireworks) {
        assert_eq!(*a, [b[0], 0, 0, b[3]]);
    }
    for change in [
        json!({"seed":10}),
        json!({"gravity":0}),
        json!({"density":50}),
    ] {
        assert_ne!(render(change, 0), fireworks);
    }
}

#[test]
fn particles_validate_dimensions_clamp_settings_and_clip_to_the_layer() {
    for size in [(0, 16), (4097, 1), (1025, 1024)] {
        assert!(prepare(&json!({}), size).is_err());
    }
    let size = (1, 23);
    for style in STYLES {
        let extreme = prepare(
            &json!({
                "style":style,"seed":i64::MAX,"speed":0,"density":5000,"trail":999,"gravity":999
            }),
            size,
        )
        .unwrap();
        let clamped = prepare(
            &json!({
                "style":style,"seed":9999,"speed":25,"density":300,"trail":200,"gravity":200
            }),
            size,
        )
        .unwrap();
        assert_eq!(extreme.duration_ms(), Some(24000));
        assert_eq!(
            frame(&*extreme, size, u64::MAX),
            frame(&*clamped, size, u64::MAX)
        );
        let mut short = [[255; 4]; 22];
        extreme.paint(33, &mut short);
        assert_eq!(short, [[0; 4]; 22]);
    }
}

#[test]
fn single_firework_rises_bursts_falls_and_fades() {
    let size = (64, 16);
    let render = |gravity, ms| {
        let source = prepare(&json!({"density":10, "gravity":gravity}), size).unwrap();
        frame(&*source, size, ms)
    };
    let bounds = |pixels: &[[u8; 4]]| {
        let visible = pixels.iter().enumerate().filter(|(_, p)| p[3] > 45);
        let top = visible.clone().map(|(i, _)| i / 64).min().unwrap();
        let bottom = visible.clone().map(|(i, _)| i / 64).max().unwrap();
        let left = visible.clone().map(|(i, _)| i % 64).min().unwrap();
        let right = visible.map(|(i, _)| i % 64).max().unwrap();
        (top, bottom, right - left)
    };
    let start = bounds(&render(100, 5050));
    let rising = bounds(&render(100, 5350));
    let burst = bounds(&render(100, 0));
    assert!(start.0 > rising.0);
    assert!(rising.2 <= 2 && burst.2 >= 8);
    assert!(bounds(&render(100, 320)).1 > bounds(&render(0, 320)).1);
    assert!(render(100, 1800).iter().all(|p| *p == [0; 4]));
}
