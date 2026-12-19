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
    Text(NativeText),
    Banner(NativeText, pixel_core::PreparedScene),
    Program(PanelProgram),
}

fn prepare(show: &Project) -> Result<Vec<(String, CueData, u64)>> {
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    #[cfg(feature = "football")]
    pixel_football::register(&mut registry)?;
    let wall = show.wall()?;
    let sequence = show.sequence()?;
    ensure!(!sequence.items().is_empty(), "Empty playlist");
    ensure!(sequence.items().len() <= 256, "At most 256 preloaded clips");
    let mut uploads = Vec::new();
    for cue in sequence.items() {
        let scene = show.prepare(&registry, &cue.scene_id)?;
        let name = &show.scenes[&cue.scene_id].name;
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
        let frames = sample_temporary(&scene, &wall, 0, cue.duration_ms)?;
        let upload = if frames.len() > 1 && scene.holds_last_frame() {
            encode_once(&frames)?
        } else {
            encode(&frames)?
        };
        println!(
            "{name}: {} frames, {} ms, {} bytes",
            frames.len(),
            cue.duration_ms,
            upload.data.len()
        );
        uploads.push((name.clone(), CueData::File(upload), cue.duration_ms));
    }
    Ok(uploads)
}

fn stream_banner(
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
    let clips = prepare(&show)?;
    let Some(mode) = mode else { return Ok(()) };
    ensure!(
        args.next().is_none() && (mode == "--once" || mode == "--loop"),
        "Expected --once or --loop"
    );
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
            CueData::File(_) | CueData::Banner(..) => true,
            CueData::Text(text) => panel.supports_text_run(text),
            CueData::Program(program) => panel.supports_program(program),
        }),
        "This display does not support one of the selected panel features"
    );
    loop {
        for (name, upload, ms) in &clips {
            let start = Instant::now();
            match upload {
                CueData::File(file) => panel.upload(file.kind, &file.data)?,
                CueData::Banner(text, scene) if !panel.supports_text_run(text) => {
                    println!("Rendering {name} for this display");
                    stream_banner(&mut panel, &wall, scene, *ms)?;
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
        if mode == "--once" {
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
        let clips = prepare(&doc)?;
        let CueData::Banner(_, scene) = &clips[0].1 else {
            panic!("expected a banner")
        };
        let mut sink = Sink::default();
        stream_banner(&mut sink, &doc.wall()?, scene, ms)?;
        assert!(sink.lit && sink.black);
        Ok(())
    }

    #[test]
    fn christmas_roundtrip() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../projects/north-pole/north-pole.json");
        let show = Project::load(&path).unwrap();
        let clips = prepare(&show).unwrap();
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
