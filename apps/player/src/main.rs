use anyhow::{Context, Result, ensure};
use pixel_bk_light::{
    animation::{Upload, encode, encode_once},
    ble::Display,
};
use pixel_outputs::{ClipOutput, NativeText, Output, PanelProgram, Wall};
use pixel_show::{Project, sample_temporary};
use std::{
    env,
    path::Path,
    time::{Duration, Instant},
};

enum CueData {
    File(Upload),
    Rendered(usize),
    Text(NativeText),
    Banner(NativeText, pixel_core::PreparedScene),
    Program(PanelProgram),
}

fn sources() -> Result<pixel_core::Registry> {
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    #[cfg(feature = "football")]
    pixel_football::register(&mut registry)?;
    Ok(registry)
}

fn loop_mode(show: &Project, mode: Option<&std::ffi::OsStr>) -> Result<bool> {
    match mode {
        Some(m) if m == "--loop" => Ok(true),
        Some(m) if m == "--once" => Ok(false),
        Some(_) => anyhow::bail!("Expected --once or --loop"),
        None => Ok(show.playlist().looped),
    }
}

fn prepare(
    show: &Project,
    registry: &pixel_core::Registry,
    looped: bool,
) -> Result<Vec<(String, CueData, u64)>> {
    let wall = show.wall()?;
    let sequence = show.sequence()?.with_looped(looped);
    ensure!(!sequence.items().is_empty(), "Empty playlist");
    ensure!(sequence.items().len() <= 256, "At most 256 preloaded clips");
    let mut uploads = Vec::new();
    let transitions = show.playlist().transition.active() && sequence.items().len() > 1;
    let mut previous_live = transitions
        && sequence.looped()
        && show
            .prepare(registry, &sequence.items().last().unwrap().scene_id)?
            .requires_live_input();
    for (index, cue) in sequence.items().iter().enumerate() {
        let scene = show.prepare_clip(registry, &sequence, index)?;
        let name = &show.scenes[&cue.scene_id].name;
        let refresh_intro = transitions && previous_live;
        previous_live = scene.requires_live_input();
        if wall.size() == (64, 16)
            && let Some(text) = wall.timed_text(&scene, Some(cue.duration_ms))
        {
            let size = pixel_bk_light::text_packet(&text)?.len();
            println!("{name}: native text, {} ms, {size} bytes", cue.duration_ms);
            let data = if text.has_images() {
                CueData::Banner(text, scene)
            } else {
                CueData::Text(text)
            };
            uploads.push((name.clone(), data, cue.duration_ms));
            continue;
        }
        if wall.size() == (64, 16)
            && let Some(program) = wall.panel_program(&scene)
            && pixel_bk_light::stock_program(&program)
        {
            println!("{name}: {program:?}, {} ms", cue.duration_ms);
            uploads.push((name.clone(), CueData::Program(program), cue.duration_ms));
            continue;
        }
        let [panel] = wall.panels() else {
            anyhow::bail!("Rendered clips require one display")
        };
        ensure!(
            matches!((panel.width, panel.height), (64, 16) | (32, 32)),
            "Unsupported BK-Light size"
        );
        if refresh_intro || previous_live || cue.duration_ms > 10_000 {
            println!("{name}: rendered frames, {} ms", cue.duration_ms);
            uploads.push((name.clone(), CueData::Rendered(index), cue.duration_ms));
            continue;
        }
        let frames = sample_temporary(&scene, &wall, 0, cue.duration_ms)?;
        let upload = if frames.len() > 1 && scene.holds_last_frame() {
            encode_once(&frames)
        } else {
            encode(&frames)
        };
        let data = match upload {
            Ok(upload) => {
                println!(
                    "{name}: {} frames, {} ms, {} bytes",
                    frames.len(),
                    cue.duration_ms,
                    upload.data.len()
                );
                CueData::File(upload)
            }
            Err(error) => {
                println!("{name}: rendered frames, {} ms ({error})", cue.duration_ms);
                CueData::Rendered(index)
            }
        };
        uploads.push((name.clone(), data, cue.duration_ms));
    }
    Ok(uploads)
}

fn stream_scene(
    panel: &mut impl Output,
    wall: &Wall,
    scene: &pixel_core::PreparedScene,
    ms: u64,
) -> Result<()> {
    let mut canvas = pixel_core::Canvas::default();
    let start = Instant::now();
    loop {
        let at = (start.elapsed().as_millis() as u64).min(ms - 1);
        scene.render(at, &mut canvas);
        let frame = wall
            .split(&canvas.rgb)
            .map_err(anyhow::Error::msg)?
            .remove(0);
        panel.send(&frame).map_err(anyhow::Error::msg)?;
        if at == ms - 1 {
            return Ok(());
        }
        std::thread::sleep(
            Duration::from_millis((at + 50).min(ms - 1)).saturating_sub(start.elapsed()),
        );
    }
}

fn main() -> Result<()> {
    let mut args = env::args_os().skip(1);
    let path = args.next().context(
        "Usage: fay-player PROJECT [--once | --loop] or --import-python SOURCE DESTINATION",
    )?;
    if path == "--import-python" {
        let source = args.next().context("Missing Python project.json")?;
        let target = args.next().context("Missing destination")?;
        let target = Path::new(&target);
        ensure!(
            args.next().is_none() && !target.try_exists()?,
            "Choose a new project file"
        );
        let report = pixel_show::migration::import_with_pixels(
            Path::new(&source),
            pixel_sources::art::normalize,
        )?;
        report.project.save(target)?;
        println!(
            "Imported {} playlists, {} scenes and {} panels.",
            report.project.playlists.len(),
            report.project.scenes.len(),
            report.project.panels.len()
        );
        for warning in report.warnings {
            println!("{warning}");
        }
        return Ok(());
    }
    let mode = args.next();
    let show = Project::load(&pixel_show::manifest(Path::new(&path)))?;
    let looped = loop_mode(&show, mode.as_deref())?;
    ensure!(args.next().is_none(), "Expected --once or --loop");
    let registry = sources()?;
    let clips = prepare(&show, &registry, looped)?;
    if mode.is_none() {
        return Ok(());
    }
    let address =
        env::var("FAY_PANEL").context("Set FAY_PANEL to the selected Bluetooth identifier")?;
    let mut panel = Display::connect(&address, env::var_os("FAY_COMPATIBLE").is_none())?;
    let wall = show.wall()?;
    let [target] = wall.panels() else {
        anyhow::bail!("Select one display")
    };
    ensure!(
        panel.info().dimensions() == Some((target.width, target.height)),
        "Panel dimensions do not match the selected display"
    );
    ensure!(
        clips.iter().all(|(_, c, _)| match c {
            CueData::File(_) | CueData::Banner(..) | CueData::Rendered(_) => true,
            CueData::Text(text) => panel.supports_text_run(text),
            CueData::Program(program) => panel.supports_program(program),
        }),
        "This display does not support one of the selected panel features"
    );
    let sequence = show.sequence()?.with_looped(looped);
    loop {
        for (name, upload, ms) in &clips {
            let start = Instant::now();
            match upload {
                CueData::File(file) => panel.upload(file.kind, &file.data)?,
                CueData::Rendered(index) => {
                    let mut scene = show.prepare_clip(&registry, &sequence, *index)?;
                    scene.begin_cue();
                    stream_scene(&mut panel, &wall, &scene, *ms)?;
                    continue;
                }
                CueData::Banner(text, scene) if !panel.supports_text_run(text) => {
                    println!("Rendering {name} for this display");
                    stream_scene(&mut panel, &wall, scene, *ms)?;
                    continue;
                }
                CueData::Text(text) | CueData::Banner(text, _) => {
                    panel.send_text(text).map_err(anyhow::Error::msg)?
                }
                CueData::Program(program) => {
                    panel.send_program(program).map_err(anyhow::Error::msg)?
                }
            }
            let status = if matches!(upload, CueData::Program(_)) {
                "Sent"
            } else {
                "Panel acknowledged"
            };
            println!("{status} {name} in {} ms", start.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(*ms));
        }
        if !looped {
            if matches!(clips.last(), Some((_, CueData::Banner(..), _))) {
                let frame = wall
                    .split(&vec![[0; 3]; (target.width * target.height) as usize])
                    .map_err(anyhow::Error::msg)?
                    .remove(0);
                panel.send(&frame).map_err(anyhow::Error::msg)?;
            }
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "football")]
    #[test]
    fn panel_banner_fallback_has_visible_artwork_then_clears() -> Result<()> {
        #[derive(Default)]
        struct Sink {
            lit: bool,
            black: bool,
        }
        impl Output for Sink {
            fn send(&mut self, frame: &pixel_outputs::WireFrame) -> Result<(), String> {
                self.black = frame.pixels.iter().all(|p| *p == [0; 3]);
                self.lit |= !self.black;
                Ok(())
            }
        }
        let mut doc = Project::default();
        let mut banner =
            pixel_football::cards::info(&Default::default(), false, "Game", "Home", 3500);
        let settings = &mut banner.layers[0].settings;
        settings["ticker"] = "Lee".into();
        settings["panel_banner_speed"] = 50.into();
        let ms = pixel_football::cards::ticker_ms(settings, 50);
        settings["duration_ms"] = ms.into();
        doc.add_scene(banner, ms);
        let clips = prepare(&doc, &sources()?, doc.playlist().looped)?;
        let CueData::Banner(_, scene) = &clips[0].1 else {
            panic!("expected a banner")
        };
        let mut sink = Sink::default();
        stream_scene(&mut sink, &doc.wall()?, scene, ms)?;
        assert!(sink.lit && sink.black);
        Ok(())
    }

    #[test]
    fn preloaded_fade_bakes_the_previous_scene_and_live_layers_refresh() -> Result<()> {
        let mut show = Project::default();
        for color in [[200, 0, 0], [0, 0, 100]] {
            let mut layer = pixel_core::Layer::new("solid", Default::default());
            layer.settings["color"] = color.to_vec().into();
            show.add_scene(
                pixel_core::Scene {
                    name: format!("{color:?}"),
                    layers: vec![layer],
                },
                1000,
            );
        }
        show.playlist_mut().transition.style = pixel_core::TransitionStyle::Fade;
        let clips = prepare(&show, &sources()?, show.playlist().looped)?;
        let CueData::File(upload) = &clips[1].1 else {
            panic!("expected rendered animation")
        };
        let mut reader = gif::DecodeOptions::new();
        reader.set_color_output(gif::ColorOutput::RGBA);
        let mut gif = reader.read_info(upload.data.as_slice())?;
        let mut colors = vec![];
        while let Some(frame) = gif.read_next_frame()? {
            colors.push(frame.buffer[..3].to_vec());
        }
        assert_eq!(colors[0], [100, 0, 0]);
        assert_eq!(colors[5], [50, 0, 25]);
        assert_eq!(colors.last().unwrap(), &[0, 0, 50]);
        show.scenes.get_mut("scene-1").unwrap().layers[0].kind = "clock".into();
        let clips = prepare(&show, &sources()?, show.playlist().looped)?;
        assert!(matches!(clips[1].1, CueData::Rendered(1)));
        Ok(())
    }

    #[test]
    fn long_panel_text_with_a_transition_uses_rendered_frames() -> Result<()> {
        let mut show = Project::default();
        let kind = pixel_sources::PANEL_TEXT;
        let settings = sources()?.get(kind).unwrap().defaults.clone();
        for duration in [12_000, 10_001, 10_000] {
            show.add_scene(
                pixel_core::Scene {
                    name: "Text".into(),
                    layers: vec![pixel_core::Layer::new(kind, settings.clone())],
                },
                duration,
            );
        }
        show.playlist_mut().transition.style = pixel_core::TransitionStyle::Wipe;
        let clips = prepare(&show, &sources()?, show.playlist().looped)?;
        assert!(matches!(clips[0].1, CueData::Text(_)));
        assert!(matches!(clips[1].1, CueData::Rendered(1)));
        assert_eq!(clips[1].2, 10_001);
        assert!(matches!(clips[2].1, CueData::File(_)));
        Ok(())
    }

    #[test]
    fn loop_flag_controls_the_transition_into_the_first_cue() -> Result<()> {
        let mut show = Project::default();
        let registry = sources()?;
        let kind = pixel_sources::PANEL_TEXT;
        for text in ["A", "B"] {
            let mut settings = registry.get(kind).unwrap().defaults.clone();
            settings["text"] = text.into();
            show.add_scene(
                pixel_core::Scene {
                    name: text.into(),
                    layers: vec![pixel_core::Layer::new(kind, settings)],
                },
                15_000,
            );
        }
        show.playlist_mut().transition.style = pixel_core::TransitionStyle::Fade;
        for saved in [true, false] {
            show.playlist_mut().looped = saved;
            assert_eq!(loop_mode(&show, None)?, saved);
            for flag in ["--once", "--loop"] {
                let looped = loop_mode(&show, Some(flag.as_ref()))?;
                let clips = prepare(&show, &registry, looped)?;
                assert_eq!(matches!(clips[0].1, CueData::Rendered(0)), flag == "--loop");
                assert_eq!(matches!(clips[0].1, CueData::Text(_)), flag == "--once");
                assert!(matches!(clips[1].1, CueData::Rendered(1)));
            }
        }
        Ok(())
    }

    #[test]
    fn palette_and_size_overflow_stream_but_unsupported_panels_are_rejected() -> Result<()> {
        struct Pattern(bool);
        impl pixel_core::Source for Pattern {
            fn holds_last_frame(&self) -> bool {
                self.0
            }
            fn paint(&self, ms: u64, pixels: &mut [[u8; 4]]) {
                let mut n = ms as u32 + 1;
                for (i, p) in pixels.iter_mut().enumerate() {
                    n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                    *p = if self.0 {
                        [(n >> 24) as u8, 0, 0, 255]
                    } else {
                        [i as u8, (i >> 8) as u8, ms as u8, 255]
                    };
                }
            }
        }
        let mut show = Project::default();
        show.panels[0].brightness = 100;
        let mut registry = sources()?;
        for (index, kind) in ["palette", "noise"].into_iter().enumerate() {
            registry.bind_private(kind, move |_, _| Ok(Box::new(Pattern(index == 1))))?;
            show.add_scene(
                pixel_core::Scene {
                    name: kind.into(),
                    layers: vec![pixel_core::Layer::new(kind, Default::default())],
                },
                if index == 1 { 5000 } else { 200 },
            );
        }
        let clips = prepare(&show, &registry, false)?;
        assert!(matches!(clips[0].1, CueData::Rendered(0)));
        assert!(matches!(clips[1].1, CueData::Rendered(1)));
        show.panels[0].width = 10;
        assert!(prepare(&show, &registry, false).is_err());
        Ok(())
    }

    #[test]
    fn christmas_roundtrip() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../projects/north-pole/north-pole.json");
        let show = Project::load(&path).unwrap();
        let clips = prepare(&show, &sources().unwrap(), show.playlist().looped).unwrap();
        assert_eq!(clips.len(), 6);
        let mut registry = pixel_core::Registry::default();
        pixel_sources::register(&mut registry).unwrap();
        for ((_, upload, ms), cue) in clips.iter().zip(show.sequence().unwrap().items()) {
            let CueData::File(upload) = upload else {
                panic!("Expected an animation")
            };
            assert_eq!(*ms, 8000);
            let scene = show.prepare(&registry, &cue.scene_id).unwrap();
            let wall = show.wall().unwrap();
            let expected = pixel_show::sample(&scene, &wall, *ms).unwrap();
            let mut reader = gif::DecodeOptions::new();
            reader.set_color_output(gif::ColorOutput::RGBA);
            let mut gif = reader.read_info(upload.data.as_slice()).unwrap();
            assert!(gif.global_palette().is_some());
            let mut total = 0;
            for (wire, delay) in expected {
                let frame = gif.read_next_frame().unwrap().unwrap();
                assert_eq!(
                    (frame.left, frame.top, frame.width, frame.height),
                    (0, 0, 64, 16)
                );
                assert!(frame.palette.is_none() && frame.transparent.is_none());
                assert_eq!(frame.delay, delay);
                assert!(
                    frame
                        .buffer
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(wire.pixels)
                        .all(|(p, rgb)| p[..3] == rgb && p[3] == 255)
                );
                total += u64::from(delay) * 10;
            }
            assert!(gif.read_next_frame().unwrap().is_none());
            assert_eq!(total, *ms);
        }
    }
}
