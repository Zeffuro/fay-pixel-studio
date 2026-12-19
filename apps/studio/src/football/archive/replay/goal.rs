use super::*;
use feed::visuals::{AlertMedia, Step, Visual, Visuals};
use image::{Delay, Frame, Rgba, RgbaImage, codecs::gif::GifEncoder};
use pixel_core::{Canvas, Registry};
use serde_json::json;

const PLAYER: u64 = 974_523_149;
const PHOTO: [u8; 3] = [31, 57, 193];

fn fixture() -> anyhow::Result<Match> {
    let goal = json!({
        "id": 2, "type": {"type": "goal"}, "clock": {"displayValue": "24'"}, "team": {"id": 10},
        "text": "Goal! Home 1, Away 0.", "participants": [{"athlete": {"displayName": "R. Jansen"}}]
    });
    let mut next = goal.clone();
    next["id"] = 3.into();
    next["clock"]["displayValue"] = "38'".into();
    next["text"] = "Goal! Home 2, Away 0.".into();
    next["participants"][0]["athlete"]["id"] = PLAYER.into();
    pixel_football::archive::parse(
        "ned.1",
        &json!({
            "header": {
                "id": "1",
                "competitions": [
                    {
                        "date": "2026-12-16T17:45Z",
                        "status": {
                            "type": {
                                "name": "STATUS_FULL_TIME",
                                "state": "post",
                                "completed": true
                            }
                        },
                        "competitors": [
                            {
                                "homeAway": "home",
                                "team": {"id": 10, "displayName": "Home"},
                                "score": "2"
                            },
                            {
                                "homeAway": "away",
                                "team": {"id": 20, "displayName": "Away"},
                                "score": "0"
                            }
                        ]
                    }
                ]
            },
            "keyEvents": [
                {
                    "id": 1,
                    "type": {"type": "penalty-scored"},
                    "clock": {"displayValue": "24'"},
                    "team": {"id": 10},
                    "participants": [{"athlete": {"id": PLAYER, "displayName": "R. Jansen"}}]
                },
                goal,
                next
            ]
        }),
    )
}

#[test]
fn media_intro_and_portrait_banner_play_once_per_confirmed_goal() -> anyhow::Result<()> {
    let m = fixture()?;
    assert_eq!(m.events.len(), 2);
    assert_eq!(m.events[0].kind, Kind::Penalty);
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("goal.gif");
    let mut encoder = GifEncoder::new(std::fs::File::create_new(&path)?);
    for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
        let frame = RgbaImage::from_pixel(1, 2, Rgba(color));
        encoder.encode_frame(Frame::from_parts(
            frame,
            0,
            0,
            Delay::from_numer_denom_ms(100, 1),
        ))?;
    }
    drop(encoder);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    AlertMedia::default().register(&mut registry)?;
    let mut live = feed::Options::default();
    live.visuals.intro = Visual::Image(path.to_string_lossy().into_owned());
    live.visuals.intro_options.duration_ms = 2000;
    live.visuals.intro_options.fit = "stretch".into();
    live.commentary.presentation = ron::from_str("(mode:Ticker)")?;
    live.commentary.symbols = serde_json::from_value(json!({
        "goal": {"template": "Goal {spelersfoto}{gap:6}{spelerfoto} {speler} {score}"}
    }))?;
    let live: feed::Options = ron::from_str(&ron::to_string(&live)?)?;
    let replay = Options {
        mode: Mode::Events,
        hidden: ["final"].into(),
        presentation: live.commentary.presentation.clone(),
        symbols: live.commentary.symbols.clone(),
        ..Default::default()
    };
    let portrait = cards::encode(&RgbaImage::from_pixel(16, 16, Rgba([31, 57, 193, 255]))).unwrap();
    let (clips, banners) = art::with_portrait(PLAYER, portrait, || {
        let clips = replay.styled(&m, Some(&live)).unwrap();
        let banners: Vec<_> = m
            .events
            .iter()
            .map(|e| live.commentary.card(&m.game, None, e))
            .collect();
        (clips, banners)
    });
    let (kickoff, goals) = clips.split_first().unwrap();
    assert_eq!(kickoff.scene.layers[0].settings["home_score"], 0);
    assert_eq!(goals.len(), 6);
    assert!(clips.iter().all(|c| c.slot.is_none()));
    for (i, [intro, banner, board]) in goals.as_chunks::<3>().0.iter().enumerate() {
        assert_eq!(intro.duration_ms, 2000);
        assert_eq!(
            intro.scene,
            live.visuals.event(Step::Intro, &m.game, Some(10)).scene
        );
        assert_eq!(banner.scene, banners[i].scene);
        let v = &banner.scene.layers[0].settings;
        assert_eq!(v["ticker"], format!("Goal R. Jansen {}-0", i + 1));
        assert_eq!(v["cards"][0]["player_id"], PLAYER.to_string());
        assert_eq!(board.scene.layers[0].settings["home_score"], i + 1);
        assert_eq!(board.scene.layers[0].settings["clock"], m.events[i].clock);
        for size in [(64, 16), (32, 32)] {
            let mut canvas = Canvas::default();
            let clip = intro.scene.prepare(&registry, size)?;
            assert!(clip.holds_last_frame());
            for (at, expected) in [(0, [255, 0, 0]), (200, [0, 255, 0]), (1800, [0, 255, 0])] {
                clip.render(at, &mut canvas);
                assert!(canvas.rgb.iter().all(|&rgb| rgb == expected));
            }
            let clip = banner.scene.prepare(&registry, size)?;
            let mut peaks = 0;
            let mut in_photo = false;
            for step in 0..=200 {
                clip.render(banner.duration_ms * step / 200, &mut canvas);
                let photo = canvas.rgb
                    [size.0 as usize * (size.1 as usize / 2) + size.0 as usize / 2]
                    == PHOTO;
                peaks += usize::from(photo && !in_photo);
                in_photo = photo;
            }
            assert_eq!(peaks, 2);
            let mut last = banner.scene.clone();
            let v = &mut last.layers[0].settings;
            v["duration_ms"] = 2000.into();
            v["ticker_parts"] = json!([{"art": "portrait"}]);
            let last = last.prepare(&registry, size)?;
            let mut project = pixel_show::Project::default();
            project.panels[0].brightness = 100;
            (project.panels[0].width, project.panels[0].height) = size;
            let wall = project.wall()?;
            let regular = pixel_show::sample(&last, &wall, 2000)?;
            assert!(regular.last().unwrap().0.pixels.contains(&PHOTO));
            for start in [0, 777] {
                let frames = pixel_show::sample_temporary(&last, &wall, start, 2000 - start)?;
                assert!(
                    frames
                        .last()
                        .unwrap()
                        .0
                        .pixels
                        .iter()
                        .all(|&rgb| rgb == [0; 3])
                );
                assert_eq!(
                    frames.iter().map(|f| u64::from(f.1)).sum::<u64>(),
                    (2000 - start).div_ceil(10)
                );
            }
            assert!(pixel_show::sample_temporary(&last, &wall, u64::MAX, 100).is_err());
            board.scene.prepare(&registry, size)?.render(0, &mut canvas);
            assert!(canvas.rgb.iter().any(|&rgb| rgb != [0; 3]));
        }
    }
    Ok(())
}

#[test]
fn goal_video_and_linked_gif_share_trim_timing_across_live_and_replay() -> anyhow::Result<()> {
    let m = fixture()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("start.gif");
    let mut encoder = GifEncoder::new(std::fs::File::create_new(&path)?);
    for color in [[0, 0, 0, 255], [217, 45, 63, 255]] {
        encoder.encode_frame(Frame::from_parts(
            RgbaImage::from_pixel(1, 1, Rgba(color)),
            0,
            0,
            Delay::from_numer_denom_ms(200, 1),
        ))?;
    }
    drop(encoder);
    let mut registry = Registry::default();
    pixel_sources::register(&mut registry)?;
    pixel_football::register(&mut registry)?;
    AlertMedia::default().register(&mut registry)?;
    let mut live = feed::Options::default();
    let old: feed::Options = ron::from_str("(visuals:(intro_options:(duration_ms:1500)))")?;
    assert!(!old.visuals.intro_options.trim_intro);
    assert!(live.visuals.intro_options.trim_intro);
    let target = live.goal_intro();
    live.visuals.intro = Visual::Image(path.to_string_lossy().into_owned());
    assert!(!live.accepts_intro(&target));
    let mut scene = pixel_show::Project::media_scene(&path);
    scene.layers[0].settings["repeat"] = false.into();
    scene.layers[0].settings["trim_intro"] = true.into();
    live.install_intro(&target, scene.clone());
    assert!(matches!(live.visuals.intro, Visual::Image(_)));
    let replay = Options {
        mode: Mode::Events,
        ..Default::default()
    };
    for converted in [false, true] {
        if converted {
            live.install_intro(&live.goal_intro(), scene.clone());
            assert!(matches!(live.visuals.intro, Visual::Snapshot(_)));
        }
        for trim in [true, false] {
            live.visuals.intro_options.trim_intro = trim;
            let saved: feed::Options = ron::from_str(&ron::to_string(&live)?)?;
            let cue = saved.visuals.event(Step::Intro, &m.game, Some(10));
            let clips = replay.styled(&m, Some(&saved)).unwrap();
            assert_eq!(cue.scene, clips[1].scene);
            assert!(cue.slot.is_none());
            for size in [(64, 16), (32, 32)] {
                let clip = cue.scene.prepare(&registry, size)?;
                let mut frame = Canvas::default();
                clip.render(0, &mut frame);
                assert_eq!(frame.rgb.iter().any(|pixel| pixel[0] > 180), trim);
                clip.render(cue.duration_ms - 1, &mut frame);
                assert!(frame.rgb.iter().any(|pixel| pixel[0] > 180));
            }
            if !trim {
                for (speed, ms) in [(50, 400), (200, 100)] {
                    let fast = Options {
                        speed,
                        ..replay.clone()
                    }
                    .styled(&m, Some(&saved))
                    .unwrap();
                    let clip = fast[1].scene.prepare(&registry, (64, 16))?;
                    let mut frame = Canvas::default();
                    clip.render(ms - 1, &mut frame);
                    assert!(frame.rgb.iter().all(|px| *px == [0; 3]));
                    clip.render(ms, &mut frame);
                    assert!(frame.rgb.iter().any(|px| px[0] > 180));
                }
            }
        }
    }
    Ok(())
}

#[test]
fn legacy_visuals_keep_their_fit_and_custom_intros_keep_short_durations() -> anyhow::Result<()> {
    let old: Visuals = ron::from_str(r#"(intro:Image("goal.gif"),score:Image("board.gif"))"#)?;
    assert!(!old.intro_options.trim_intro);
    let m = fixture()?;
    let intro = old.event(Step::Intro, &m.game, None);
    assert_eq!(intro.duration_ms, 1600);
    assert_eq!(intro.scene.layers[0].settings["fit"], "fit");
    let board = old.event(Step::Score, &m.game, None);
    assert_eq!(board.scene.layers[0].settings["repeat"], true);
    let mut live = feed::Options::default();
    live.visuals = old;
    let replay = Options {
        mode: Mode::One,
        ..Default::default()
    };
    for (input, expected) in [(0, 100), (350, 350), (u64::MAX, 10_000)] {
        live.visuals.intro_options.duration_ms = input;
        let clips = replay.styled(&m, Some(&live)).unwrap();
        assert_eq!(clips[0].duration_ms, expected);
    }
    Ok(())
}
