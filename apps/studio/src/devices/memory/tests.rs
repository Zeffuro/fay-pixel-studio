use super::*;
use pixel_core::{Layer, Scene};
use serde_json::json;

fn fixture() -> Result<(Registry, Project)> {
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    let mut doc = Project::default();
    doc.panels[0].address = "fixture".into();
    for r in [100, 160, 240] {
        doc.add_scene(
            Scene {
                name: format!("Red {r}"),
                layers: vec![Layer::new("solid", json!({"color": [r, 10, 5]}))],
            },
            8000,
        );
    }
    doc.playlist_mut().looped = true;
    Ok((registry, doc))
}

#[test]
fn playlist_transition_cannot_use_existing_slots_or_open_the_slot_index() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 5);
    doc.playlist_mut().transition.style = pixel_core::TransitionStyle::Dissolve;
    assert_eq!(slot_hint(&doc, &prefs), "scene-transition-hint");
    let delivery = choose_at(
        &doc,
        &registry,
        &prefs,
        &AtomicBool::new(false),
        vec![],
        || panic!("unexpected memory access"),
    )?;
    assert!(matches!(delivery, Delivery::Temporary));
    Ok(())
}

#[test]
fn slot_guidance_matches_playback_without_writing_memory() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let mut prefs = Startup::default();
    let route = |doc: &Project, prefs: &Startup| {
        choose_at(
            doc,
            &registry,
            prefs,
            &AtomicBool::new(false),
            vec![],
            || panic!("unexpected slot allocation"),
        )
    };
    assert_eq!(prefs.transfer, pixel_bk_light::ble::Transfer::Auto);
    assert_eq!(slot_hint(&doc, &prefs), "slot-assign");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Temporary));
    prefs.managed_slots.insert("FIXTURE".into(), 5);
    assert_eq!(slot_hint(&doc, &prefs), "slot-requirements");
    doc.playlist_mut().looped = false;
    assert_eq!(slot_hint(&doc, &prefs), "slot-loop");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Temporary));
    prefs.stream = true;
    assert_eq!(slot_hint(&doc, &prefs), "slot-stream");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Stream));
    doc.playlist_mut().looped = true;
    assert_eq!(slot_hint(&doc, &prefs), "slot-stream");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Stream));
    prefs.stream = false;
    doc.panels[0].address.clear();
    assert_eq!(slot_hint(&doc, &prefs), "slot-display");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Stream));
    doc.panels[0].address = "fixture".into();
    doc.panels
        .push(pixel_outputs::Panel::new("second", 1, 64, 16));
    assert_eq!(slot_hint(&doc, &prefs), "slot-display");
    assert!(matches!(route(&doc, &prefs)?, Delivery::Stream));
    Ok(())
}

#[test]
fn long_loop_reuses_compiled_cues_and_limits_writes_to_managed_capacity() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let dir = std::env::temp_dir().join(format!("studio-long-loop-{}", std::process::id()));
    let cancelled = AtomicBool::new(false);
    let mut prefs = Startup::default();
    doc.playlist_mut().items = doc
        .playlist()
        .items
        .iter()
        .cycle()
        .take(5000)
        .cloned()
        .collect();
    let choose = |prefs: &Startup| {
        choose_at(&doc, &registry, prefs, &cancelled, vec![], || {
            Ok(dir.clone())
        })
    };
    assert!(matches!(choose(&prefs)?, Delivery::Temporary));
    assert!(!dir.exists());
    std::fs::create_dir(&dir)?;
    prefs.managed_slots.insert("FIXTURE".into(), 3);
    let batch = Batch::render(&doc, &registry, &cancelled)?.unwrap();
    assert!(!batch.partial);
    assert_eq!(batch.frames.len(), 3);
    assert_eq!(batch.indices.len(), 5000);
    {
        let Delivery::Stored(plan, Some(mut memory)) = choose(&prefs)? else {
            panic!("Expected stored loop")
        };
        plan.check(&doc)?;
        assert_eq!(plan.write_count(), 3);
        assert_eq!(&plan.order()[4995..], [1, 2, 3, 1, 2]);
        memory.seed_once(&batch.keys[..3])?;
    }
    prefs.managed_slots.insert("FIXTURE".into(), 2);
    {
        let Delivery::Stored(plan, _) = choose(&prefs)? else {
            panic!("Expected mixed loop")
        };
        plan.check(&doc)?;
        assert_eq!(plan.write_count(), 0);
        assert_eq!(&plan.order()[4995..], [1, 2, 0, 1, 2]);
    }
    cancelled.store(true, Ordering::Release);
    assert!(choose(&prefs).is_err());
    for item in std::fs::read_dir(&dir)? {
        std::fs::remove_file(item?.path())?;
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn bounded_preflight_keeps_late_repeats_and_preserves_unexamined_slots() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let cancelled = AtomicBool::new(false);
    let original = Batch::render(&doc, &registry, &cancelled)?.unwrap();
    let dir = std::env::temp_dir().join(format!("studio-budget-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut memory = Memory::open(&dir, "fixture", 3)?;
    memory.seed_once(&original.keys[1..])?;
    let mut cue = doc.playlist().items[0].clone();
    doc.playlist_mut().items.clear();
    for index in 0..=MAX_CANDIDATES {
        cue.duration_ms = 100 + 10 * index as u64;
        doc.playlist_mut().items.push(cue.clone());
    }
    let first = doc.playlist().items[0].clone();
    doc.playlist_mut().items.push(first);
    let batch = Batch::render(&doc, &registry, &cancelled)?.unwrap();
    assert!(batch.partial);
    assert_eq!(batch.frames.len(), 10);
    assert_eq!(batch.keys.len(), MAX_CANDIDATES + 1);
    let plan = batch.plan(&memory, vec![]).unwrap();
    plan.check(&doc)?;
    assert_eq!(plan.write_count(), 1);
    assert_eq!(plan.order()[0], 3);
    assert_eq!(plan.order()[MAX_CANDIDATES + 1], 3);
    assert!(
        plan.order()[1..=MAX_CANDIDATES]
            .iter()
            .all(|slot| *slot == 0)
    );
    drop(memory);
    for item in std::fs::read_dir(&dir)? {
        std::fs::remove_file(item?.path())?;
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn single_pass_tickers_never_recall_a_looping_slot_in_mixed_playlists_or_alerts() -> Result<()> {
    let (registry, doc) = fixture()?;
    let cancelled = AtomicBool::new(false);
    for repeat in [false, true] {
        let mut event = crate::football::feed::intro(None);
        event.scene.layers = vec![Layer::new(
            "text",
            json!({
                "text": "Test", "font": "tiny5", "ticker": true, "repeat": repeat, "speed": 23
            }),
        )];
        event.duration_ms = 5000;
        let mut mixed = doc.clone();
        mixed.add_scene(event.scene.clone(), event.duration_ms);
        let batch = Batch::render(&mixed, &registry, &cancelled)?.unwrap();
        assert_eq!(batch.indices.contains(&3), repeat);
        assert_eq!(&batch.indices[..3], &[0, 1, 2]);
        let events = prepare_events(&doc.wall()?, &registry, vec![event], 10, &cancelled)?;
        assert_eq!(events.len(), usize::from(repeat));
    }
    Ok(())
}

#[test]
fn native_and_live_alerts_are_not_rendered_into_event_slots() -> Result<()> {
    let (registry, doc) = fixture()?;
    let wall = doc.wall()?;
    for kind in ["clock", "panel-clock", pixel_sources::PANEL_TEXT] {
        let mut event = crate::football::feed::intro(None);
        event.scene.layers = vec![Layer::new(
            kind,
            registry.get(kind).unwrap().defaults.clone(),
        )];
        let events = prepare_events(&wall, &registry, vec![event], 10, &AtomicBool::new(false))?;
        assert!(events.is_empty(), "{kind}");
    }
    Ok(())
}

#[test]
fn goal_and_updated_score_fit_both_panel_formats() -> Result<()> {
    let (mut registry, mut doc) = fixture()?;
    pixel_football::register(&mut registry)?;
    let goal = crate::football::feed::intro(None);
    let board = crate::football::feed::board(&pixel_football::live::Fixture {
        home: "AZ".into(),
        away: "FEY".into(),
        away_id: "142".into(),
        away_score: 1,
        clock: "71'".into(),
        ..Default::default()
    });
    for (width, height) in [(64, 16), (32, 32)] {
        doc.panels[0].width = width;
        doc.panels[0].height = height;
        let wall = doc.wall()?;
        for (scene, delay) in [(&goal.scene, goal.duration_ms), (&board, 4500)] {
            let frames = sample(&scene.prepare(&registry, wall.size())?, &wall, delay)?;
            assert_eq!(frames.len() > 1, delay == goal.duration_ms);
            encode(&frames)?;
        }
    }
    Ok(())
}

#[test]
fn rendered_clips_reuse_tracks_pixels_and_timing_instead_of_names_or_order() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let render = |project: &Project| {
        Batch::render(project, &registry, &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    };
    let first = render(&doc);
    let frames = &first.frames[&first.keys[0]];
    assert_eq!(frames.iter().map(|(_, ticks)| *ticks).sum::<u16>(), 800);
    assert_eq!(frames.len(), 2);
    let dir = std::env::temp_dir().join(format!("studio-plan-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut memory = Memory::open(&dir, "fixture", 10)?;
    memory.seed_once(&first.keys)?;
    let writes = |project: &Project| render(project).plan(&memory, vec![]).unwrap().write_count();
    doc.scenes.get_mut("scene-2").unwrap().name = "renamed".into();
    doc.playlist_mut().items.reverse();
    let duplicate = doc.playlist().items[0].clone();
    doc.playlist_mut().items.push(duplicate);
    assert_eq!(writes(&doc), 0);
    let wall = doc.wall()?;
    let alert = || {
        prepare_events(
            &wall,
            &registry,
            vec![crate::football::feed::intro(None)],
            10,
            &AtomicBool::new(false),
        )
    };
    let plan = render(&doc).plan(&memory, alert()?).unwrap();
    assert_eq!(plan.write_count(), 1);
    plan.check(&doc)?;
    let small = Memory::open(&dir, "small", 3)?;
    let plan = render(&doc).plan(&small, alert()?).unwrap();
    assert_eq!(plan.write_count(), 3);
    assert_eq!(plan.order(), [1, 2, 0, 1]);
    plan.check(&doc)?;
    drop(small);
    doc.playlist_mut().items[1].duration_ms = 5010;
    assert_eq!(writes(&doc), 1);
    doc.scenes.get_mut("scene-3").unwrap().layers[0].settings = json!({"color": [0, 255, 255]});
    assert_eq!(writes(&doc), 2);
    doc.panels[0].brightness = 90;
    assert_eq!(writes(&doc), 3);
    drop(memory);
    for entry in std::fs::read_dir(&dir)? {
        std::fs::remove_file(entry?.path())?;
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn clock_uses_temporary_program_or_streams_composites_without_slot_writes() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 10);
    let clock = Layer::new(
        "panel-clock",
        registry.get("panel-clock").unwrap().defaults.clone(),
    );
    doc.playlist_mut().items.drain(2..);
    doc.playlist_mut().items.remove(0);
    doc.scenes.get_mut("scene-2").unwrap().layers = vec![clock.clone()];
    let route = |doc: &Project| choose(doc, &registry, &prefs, &AtomicBool::new(false), vec![]);
    assert!(matches!(route(&doc)?, Delivery::Temporary));
    doc.panels[0].brightness = 0;
    assert!(matches!(route(&doc)?, Delivery::Stream));
    doc.panels[0].brightness = 50;
    doc.scenes.get_mut("scene-2").unwrap().layers[0].settings["native"] = json!(false);
    assert!(matches!(route(&doc)?, Delivery::Stream));
    doc.scenes.get_mut("scene-2").unwrap().layers.push(clock);
    assert!(matches!(route(&doc)?, Delivery::Stream));
    Ok(())
}

#[test]
fn panel_banner_and_cards_share_temporary_playback_without_slot_writes() -> Result<()> {
    let (mut registry, mut doc) = fixture()?;
    pixel_football::register(&mut registry)?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 10);
    let route = |project: &Project| {
        choose_at(
            project,
            &registry,
            &prefs,
            &AtomicBool::new(false),
            vec![],
            || panic!("unexpected slot allocation"),
        )
    };
    doc.playlist_mut().items.clear();
    let card = pixel_football::cards::info(&Default::default(), false, "Game", "Home", 3500);
    doc.add_scene(card.clone(), 3500);
    let mut banner = card;
    let settings = &mut banner.layers[0].settings;
    settings["ticker_parts"] = json!([{"art": "badge"}, " ABC"]);
    settings["panel_banner_speed"] = 38.into();
    let ms = pixel_football::cards::ticker_ms(settings, 38);
    settings["duration_ms"] = ms.into();
    doc.add_scene(banner, ms);
    assert!(matches!(route(&doc)?, Delivery::Temporary));
    doc.playlist_mut().items[1].duration_ms -= 100;
    assert!(matches!(route(&doc)?, Delivery::Stream));
    Ok(())
}

#[test]
fn native_text_cues_keep_automatic_storage_untouched() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 10);
    doc.scenes.get_mut("scene-2").unwrap().layers = vec![Layer::new(
        pixel_sources::PANEL_TEXT,
        registry
            .get(pixel_sources::PANEL_TEXT)
            .unwrap()
            .defaults
            .clone(),
    )];
    let mut native = doc.clone();
    native.playlist_mut().items = vec![doc.playlist().items[1].clone()];
    assert!(matches!(
        choose(&native, &registry, &prefs, &AtomicBool::new(false), vec![])?,
        Delivery::Temporary
    ));
    doc.scenes.get_mut("scene-3").unwrap().layers = vec![Layer::new(
        "rainbow",
        registry.get("rainbow").unwrap().defaults.clone(),
    )];
    let batch = Batch::render(&doc, &registry, &AtomicBool::new(false))?.unwrap();
    assert_eq!(batch.indices, [0]);
    Ok(())
}

#[test]
fn live_eq_uses_temporary_rhythm_only_for_an_untransformed_panel_source() -> Result<()> {
    let (mut registry, mut doc) = fixture()?;
    let _audio = crate::audio::Audio::new(&mut registry)?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 10);
    let route = |doc: &Project| choose(doc, &registry, &prefs, &AtomicBool::new(false), vec![]);
    let layer = Layer::new("audio-eq", json!({"native": true}));
    doc.playlist_mut().items.truncate(1);
    doc.scenes.get_mut("scene-1").unwrap().layers = vec![layer];
    assert!(matches!(route(&doc)?, Delivery::Temporary));
    doc.scenes.get_mut("scene-1").unwrap().layers[0].origin[0] = 1;
    assert!(matches!(route(&doc)?, Delivery::Stream));
    let eq = &mut doc.scenes.get_mut("scene-1").unwrap().layers[0];
    eq.origin[0] = 0;
    eq.settings["native"] = json!(false);
    assert!(matches!(route(&doc)?, Delivery::Stream));
    Ok(())
}

#[test]
fn live_sources_bypass_storage_even_in_non_looping_shows() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    let mut prefs = Startup::default();
    let choose = |doc: &Project, prefs: &Startup| {
        super::choose(doc, &registry, prefs, &AtomicBool::new(false), vec![])
    };
    assert!(matches!(choose(&doc, &prefs)?, Delivery::Temporary));
    prefs.managed_slots.insert("OTHER".into(), 10);
    assert!(matches!(choose(&doc, &prefs)?, Delivery::Temporary));
    prefs.managed_slots.insert("FIXTURE".into(), 10);
    doc.scenes.get_mut("scene-3").unwrap().layers[0].kind = "clock".into();
    let batch = Batch::render(&doc, &registry, &AtomicBool::new(false))?.unwrap();
    assert_eq!(batch.indices, [0, 1]);
    doc.playlist_mut().items.drain(0..2);
    assert!(matches!(choose(&doc, &prefs)?, Delivery::Stream));
    doc.playlist_mut().looped = false;
    assert!(matches!(choose(&doc, &prefs)?, Delivery::Stream));
    doc.scenes.get_mut("scene-3").unwrap().layers[0].visible = false;
    assert!(matches!(choose(&doc, &prefs)?, Delivery::Temporary));
    Ok(())
}

#[test]
fn live_scene_preserves_six_cached_gifs_and_maps_later_writes() -> Result<()> {
    let (registry, _) = fixture()?;
    let mut doc = Project::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../projects/north-pole/north-pole.json"),
    )?;
    let render = |doc: &Project| {
        Batch::render(doc, &registry, &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    };
    let original = render(&doc);
    assert_eq!(original.indices.len(), 6);
    let dir = std::env::temp_dir().join(format!("studio-mixed-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut memory = Memory::open(&dir, "mixed", 10)?;
    memory.seed_once(&original.keys)?;
    doc.add_scene(
        Scene {
            name: "Live".into(),
            layers: vec![Layer::new("clock", json!({}))],
        },
        8000,
    );
    let plan = render(&doc).plan(&memory, vec![]).unwrap();
    plan.check(&doc)?;
    assert_eq!(plan.order(), [1, 2, 3, 4, 5, 6, 0]);
    assert_eq!(plan.write_count(), 0);
    let scene = doc.scenes.get_mut("scene-7").unwrap();
    scene.layers.push(Layer::new("matrix", json!({})));
    let plan = render(&doc).plan(&memory, vec![]).unwrap();
    plan.check(&doc)?;
    assert_eq!(plan.order(), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(plan.write_count(), 1);
    let scene = doc.scenes.get_mut("scene-7").unwrap();
    let mut prepared = scene.prepare(&registry, (64, 16))?;
    assert!(!prepared.requires_live_input());
    assert!(prepared.contributing_kinds().eq(["matrix"]));
    scene.layers[1].origin[0] = 1;
    prepared.update_transforms(scene)?;
    assert!(prepared.requires_live_input());
    assert!(prepared.contributing_kinds().eq(["clock", "matrix"]));
    scene.layers[1].origin[0] = 0;
    scene.layers[1].settings["transparent"] = true.into();
    assert!(scene.prepare(&registry, (64, 16))?.requires_live_input());
    doc.playlist_mut().items.rotate_right(1);
    doc.playlist_mut().items[2].duration_ms = 4500;
    let plan = render(&doc).plan(&memory, vec![]).unwrap();
    plan.check(&doc)?;
    assert_eq!(plan.order()[0], 0);
    assert_eq!(plan.write_count(), 1);
    drop(memory);
    for entry in std::fs::read_dir(&dir)? {
        std::fs::remove_file(entry?.path())?;
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn refresh_replaces_only_planned_clips_and_keeps_live_cues_live() -> Result<()> {
    let (registry, mut doc) = fixture()?;
    doc.scenes.get_mut("scene-2").unwrap().layers[0].kind = "clock".into();
    let dir = std::env::temp_dir().join(format!("studio-refresh-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let mut prefs = Startup::default();
    prefs.managed_slots.insert("FIXTURE".into(), 2);
    let cancel = AtomicBool::new(false);
    let keys = Batch::render(&doc, &registry, &cancel)?.unwrap().keys;
    Memory::open(&dir, "fixture", 2)?.seed_once(&keys)?;
    let check = |prefs: &Startup| -> Result<usize> {
        let Delivery::Stored(plan, _) =
            choose_at(&doc, &registry, prefs, &cancel, vec![], || Ok(dir.clone()))?
        else {
            panic!()
        };
        plan.check(&doc)?;
        assert_eq!(plan.order(), [1, 0, 2]);
        Ok(plan.write_count())
    };
    assert_eq!(check(&prefs)?, 0);
    prefs
        .panel_profiles
        .entry("FIXTURE".into())
        .or_default()
        .refresh = true;
    assert_eq!(check(&prefs)?, 2);
    assert_eq!(
        Memory::open(&dir, "fixture", 2)?
            .allocate(&keys)
            .unwrap()
            .changes
            .len(),
        2
    );
    prefs.panel_profiles.get_mut("FIXTURE").unwrap().refresh = false;
    prefs.panel_profiles.get_mut("FIXTURE").unwrap().shared = true;
    assert!(prefs.refresh_slots(" fixture "));
    assert!(!prefs.refresh_slots("second"));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
