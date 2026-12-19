use super::*;
use image::{AnimationDecoder, codecs::gif::GifDecoder};
use std::io::BufReader;

fn fixture(name: &str) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("fay-video-{name}-{}", std::process::id()));
    fs::create_dir(&path)?;
    Ok(path)
}

#[test]
fn import_is_bounded_and_only_accepts_local_video_files() {
    assert!(is_video(Path::new("One.Mp4")));
    assert!(!is_video(Path::new("One.mp4.png")));
    assert!(local_file(Path::new("https://example.invalid/a.mp4")).is_err());
    #[cfg(windows)]
    assert!(local_file(Path::new(r"\\server\share\file.mp4")).is_err());
    let mut imports = Imports::default();
    for (count, size) in [(0, (64, 16)), (33, (64, 16)), (1, (0, 0))] {
        let paths = vec![PathBuf::from("a.MKV"); count];
        assert!(
            imports
                .start_in(paths, size, Target::Library, false, PathBuf::new())
                .is_err()
        );
        assert!(!imports.busy());
    }
}

#[test]
fn cancelled_batch_never_reaches_another_project() {
    let mut imports = Imports::default();
    let start = |imports: &mut Imports| {
        imports.start_in(
            vec!["missing.avi".into()],
            (64, 16),
            Target::Layer("s".into()),
            false,
            PathBuf::new(),
        )
    };
    start(&mut imports).unwrap();
    assert!(start(&mut imports).is_err());
    assert!(imports.pending.is_some() && imports.job.is_none());
    imports.cancel();
    assert!(!imports.busy());
    start(&mut imports).unwrap();
    imports.confirm().unwrap();
    imports.cancel();
    while imports.busy() {
        assert!(imports.poll(|_, _| Ok(())).is_none());
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn matching_gif_timing_fits_panel_slots_at_all_available_rates() {
    let mut options = Options::new((64, 16));
    options.duration = 10.;
    for fps in 1..=25 {
        options.fps = fps;
        let last_pts = ((options.frames() - 1) as f64 * 100. / f64::from(fps)).round() as u64;
        assert!(options.final_delay() >= 4);
        assert_eq!(last_pts + options.final_delay(), 1000);
    }
    let item = Imported {
        path: "clip.gif".into(),
        placement: None,
        video: Some(options.clip(options.size, 10_000)),
    };
    let mut scene = item.into_scene();
    scene.layers[0].tempo = 50;
    assert_eq!(library_duration(&scene), Some(20_000));
    scene.layers[0].visible = false;
    assert_eq!(library_duration(&scene), None);
    scene.layers[0].visible = true;
    Imported {
        path: "other.png".into(),
        placement: None,
        video: None,
    }
    .replace_file(&mut scene.layers[0]);
    assert_eq!(library_duration(&scene), None);
}

#[test]
fn video_settings_bound_decoded_frames_and_preserve_layer_placement() -> Result<()> {
    let mut options = Options::new((1024, 1024));
    options.validate()?;
    assert_eq!(options.frames(), 16);
    options.duration = 17.;
    assert!(options.validate().is_err());
    options.size = (31, 9);
    options.duration = 120.;
    options.fps = 10;
    options.validate()?;
    assert_eq!(options.frames(), 1200);
    options.fps = 11;
    assert!(options.validate().is_err());
    options.duration = 1.;
    for bad in [0, 26, u32::MAX] {
        options.fps = bad;
        assert!(options.validate().is_err());
    }
    options.fps = 25;
    for bad in [-1., f64::NAN, f64::INFINITY] {
        options.start = bad;
        assert!(options.validate().is_err());
    }
    options.start = 7.5;
    options.match_cue = false;
    options.repeat = false;
    let item = Imported {
        path: "movie.gif".into(),
        placement: None,
        video: Some(options.clip((64, 16), 1000)),
    };
    assert_eq!(item.cue_ms(3456), 3456);
    let layer = item.into_scene().layers.pop().unwrap();
    assert_eq!(layer.size, Some((31, 9)));
    assert_eq!(layer.origin, [16, 3]);
    assert_eq!(layer.settings["repeat"], false);
    Ok(())
}

#[test]
fn rejected_destination_discards_staged_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("before.png");
    image::RgbaImage::new(1, 1).save(&path)?;
    let mut imports = Imports::default();
    imports.start_in(
        vec![path],
        (64, 16),
        Target::Library,
        true,
        dir.path().into(),
    )?;
    let error = loop {
        if let Some(result) = imports.poll(|_, _| bail!("Destination changed")) {
            break result.unwrap_err();
        }
        thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(error.to_string(), "Destination changed");
    for entry in fs::read_dir(dir.path().join("media"))? {
        assert_eq!(fs::read_dir(entry?.path())?.count(), 0);
    }
    Ok(())
}

#[test]
fn content_cache_never_replaces_a_linked_clip() -> Result<()> {
    let dir = fixture("cache")?;
    let original = Path::new("Two clips/movie.one.mov");
    let first = store(&dir, original, b"one")?;
    assert_eq!(first, store(&dir, original, b"one")?);
    assert_eq!(first.file_name().unwrap(), "movie.one.gif");
    let second = store(&dir, original, b"two")?;
    assert_ne!(first, second);
    assert_eq!(fs::read(&first)?, b"one");
    fs::write(&first, b"new")?;
    assert!(store(&dir, original, b"one").is_err());
    assert_eq!(fs::read(first)?, b"new");
    fs::remove_dir_all(dir)?;
    Ok(())
}

fn import_images(root: &Path, paths: Vec<PathBuf>, copy: bool) -> Result<Vec<PathBuf>> {
    let items = import_batch(root, paths, copy, Target::Library)?;
    Ok(items.into_iter().map(|item| item.path).collect())
}

fn import_batch(
    root: &Path,
    paths: Vec<PathBuf>,
    copy: bool,
    target: Target,
) -> Result<Vec<Imported>> {
    let mut imports = Imports::default();
    imports.start_in(paths, (64, 16), target.clone(), copy, root.into())?;
    while imports.busy() {
        if let Some(result) = imports.poll(|_, _| Ok(())) {
            let (destination, paths) = result?;
            assert_eq!(destination, target);
            return Ok(paths);
        }
        thread::sleep(Duration::from_millis(5));
    }
    bail!("Unexpected cancellation")
}

#[test]
fn new_media_fits_the_artwork_and_replacing_a_file_skips_placement() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let square = dir.path().join("square.png");
    image::RgbaImage::from_pixel(32, 32, image::Rgba([255; 4])).save(&square)?;
    let narrow = dir.path().join("narrow.png");
    image::RgbaImage::from_pixel(3, 11, image::Rgba([255; 4])).save(&narrow)?;
    let full = dir.path().join("full.png");
    image::RgbaImage::from_pixel(128, 32, image::Rgba([255; 4])).save(&full)?;
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    for (target, copy) in [
        (Target::Layer("s".into()), true),
        (Target::Playlist("Main".into()), false),
        (Target::Library, false),
    ] {
        let files = vec![square.clone(), narrow.clone(), full.clone()];
        let items = import_batch(dir.path(), files, copy, target)?;
        assert_eq!(items.len(), 3);
        for (item, (x, width)) in items.into_iter().zip([(24, 16), (30, 4), (0, 64)]) {
            let scene = item.into_scene();
            let layer = &scene.layers[0];
            assert_eq!(layer.origin, [x, 0]);
            assert_eq!(layer.size, (width != 64).then_some((width, 16)));
            let mut canvas = pixel_core::Canvas::default();
            scene.prepare(&registry, (64, 16))?.render(0, &mut canvas);
            for (i, &pixel) in canvas.rgb.iter().enumerate() {
                let col = (i % 64) as f32 + 0.5;
                let inside = (x..x + width as i32).contains(&(col as i32));
                assert_eq!(pixel == [255; 3], inside);
                assert_eq!(layer.contains((64, 16), col, 0.5), inside);
            }
        }
    }
    let mut existing = pixel_show::Project::media_scene(&full)
        .layers
        .pop()
        .unwrap();
    existing.size = Some((11, 12));
    existing.origin = [-1, 4];
    existing.flip = [true, false];
    existing.crop = [2, 1, 0, 0];
    let replace = Target::Replace("s".into(), 0, Box::new(existing.clone()));
    let mut items = import_batch(dir.path(), vec![square.clone()], false, replace)?;
    let mut expected = existing.clone();
    expected.settings["path"] = serde_json::json!(square);
    items.pop().unwrap().replace_file(&mut existing);
    assert_eq!(existing, expected);
    Ok(())
}

#[test]
fn trimmed_animation_preserves_all_positions_and_loop_period() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("moving.gif");
    let mut gif = image::codecs::gif::GifEncoder::new(File::create(&file)?);
    let points = [(12, 14), (3, 2)];
    for (x, y) in points {
        let mut frame = image::RgbaImage::new(16, 16);
        frame.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        gif.encode_frame(image::Frame::new(frame))?;
    }
    drop(gif);
    let target = Target::Layer("s".into());
    let mut items = import_batch(dir.path(), vec![file.clone()], false, target)?;
    let mut scene = items.pop().unwrap().into_scene();
    let layer = &scene.layers[0];
    assert_eq!(layer.size, Some((10, 13)));
    assert_eq!(layer.origin, [27, 2]);
    assert_eq!(layer.crop, [0; 4]);
    assert_eq!(layer.settings["trim"], true);
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    let old = pixel_show::Project::media_scene(&file).prepare(&registry, (64, 16))?;
    let prepared = scene.prepare(&registry, (64, 16))?;
    assert_eq!(prepared.loop_duration_ms(), Some(200));
    let wall = pixel_show::Project::default().wall()?;
    assert_eq!(
        pixel_show::sample(&prepared, &wall, 200)?,
        pixel_show::sample(&old, &wall, 200)?
    );
    for (ms, (x, y)) in [0, 100].into_iter().zip(points) {
        let mut expected = pixel_core::Canvas::default();
        let mut actual = pixel_core::Canvas::default();
        old.render(ms, &mut expected);
        prepared.render(ms, &mut actual);
        assert_eq!(actual.rgb, expected.rgb);
        assert_eq!(actual.rgb[(y * 64 + x + 24) as usize], [255, 0, 0]);
    }
    scene.layers[0].tempo = 150;
    assert_eq!(scene.prepare(&registry, (64, 16))?.loop_duration_ms(), None);
    scene.layers[0].tempo = 100;
    scene.layers.push(scene.layers[0].clone());
    assert_eq!(scene.prepare(&registry, (64, 16))?.loop_duration_ms(), None);
    Ok(())
}

#[test]
fn links_keep_originals_and_copies_survive_source_changes() -> Result<()> {
    let dir = fixture("images")?;
    let root = dir.join("profiles");
    let paths = vec![dir.join("still.PNG"), dir.join("two.frames.gif")];
    image::RgbaImage::new(2, 1).save(&paths[0])?;
    {
        let mut gif = image::codecs::gif::GifEncoder::new(File::create(&paths[1])?);
        for color in [0, 255] {
            gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
                2,
                1,
                image::Rgba([color; 4]),
            )))?;
        }
    }
    assert_eq!(import_images(&root, paths.clone(), false)?, paths);
    let calls = std::cell::Cell::new(0);
    let error = pixel_sources::validated_image(
        paths[1].to_str().unwrap(),
        (64, 16),
        &serde_json::Value::Null,
        || {
            calls.set(calls.get() + 1);
            calls.get() == 2
        },
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "Import cancelled");
    assert!(!root.exists());
    let copies = import_images(&root, paths.clone(), true)?;
    assert_eq!(copies, import_images(&root, paths.clone(), true)?);
    for (original, copy) in paths.iter().zip(&copies) {
        assert!(copy.starts_with(root.join("media")));
        assert_eq!(copy.file_name(), original.file_name());
        let bytes = fs::read(original)?;
        fs::write(original, b"changed")?;
        assert_eq!(fs::read(copy)?, bytes);
        fs::write(original, bytes)?;
    }
    fs::write(&copies[0], b"modified")?;
    assert!(import_images(&root, paths, true).is_err());
    assert_eq!(fs::read(&copies[0])?, b"modified");
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn invalid_images_are_never_stored_or_linked() -> Result<()> {
    let dir = fixture("bad-images")?;
    let root = dir.join("profiles");
    let path = dir.join("bad.gif");
    fs::write(&path, b"GIF89a")?;
    let good = dir.join("ok.png");
    image::RgbaImage::new(1, 1).save(&good)?;
    assert!(import_images(&root, vec![good.clone(), path.clone()], false).is_err());
    for copy in [true, false] {
        assert!(import_images(&root, vec![path.clone()], copy).is_err());
    }
    File::create(&path)?.set_len(MAX_BYTES + 1)?;
    let error = import_images(&root, vec![path.clone()], true).unwrap_err();
    assert!(format!("{error:#}").contains("64 MiB"));
    assert!(!root.exists());
    assert!(import_images(&root, vec![good, path], true).is_err());
    for entry in fs::read_dir(root.join("media"))? {
        assert_eq!(fs::read_dir(entry?.path())?.count(), 0);
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn replacement_validates_layer_dimensions_and_scale() -> Result<()> {
    let dir = fixture("replace")?;
    let image = dir.join("square.gif");
    let mut gif = image::codecs::gif::GifEncoder::new(File::create(&image)?);
    for gray in 0..17 {
        gif.encode_frame(image::Frame::new(image::RgbaImage::from_pixel(
            1,
            1,
            image::Rgba([gray; 4]),
        )))?;
    }
    drop(gif);
    for (size, mode, reason) in [
        ((1024, 1024), "stretch", "64 MiB"),
        ((52, 47), "unknown", "Unknown media scale mode"),
    ] {
        let mut layer = pixel_core::Layer::new("media", serde_json::json!({"fit": mode}));
        layer.size = Some(size);
        let target = Target::Replace("scene".into(), 1, Box::new(layer));
        let mut imports = Imports::default();
        imports.start_in(vec![image.clone()], (64, 16), target, false, dir.clone())?;
        let error = loop {
            if let Some(result) = imports.poll(|_, _| Ok(())) {
                break result.unwrap_err();
            }
            thread::sleep(Duration::from_millis(5));
        };
        assert!(format!("{error:#}").contains(reason), "{error:#}");
    }
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn managed_paths_match_only_studio_libraries() -> Result<()> {
    let root = crate::startup::dirs()?.data_local_dir().join("profiles");
    for library in ["media", "video"] {
        assert!(managed(
            &root.join(library).join("1234567890abcdef/clip.gif")
        ));
        assert!(!managed(&root.join(library).join("original/clip.gif")));
    }
    assert!(!managed(&root.join("other/1234567890abcdef/clip.gif")));
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg with fd and lavfi support"]
fn ffmpeg_import() -> Result<()> {
    let ffmpeg = executable()?;
    let dir = fixture("ffmpeg")?;
    let movie = dir.join("a short clip.mp4");
    let input = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=64x32:r=24",
        ])
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440",
            "-t",
            "11",
            "-c:v",
            "mpeg4",
        ])
        .arg(&movie)
        .output()?;
    ensure!(
        input.status.success(),
        "{}",
        String::from_utf8_lossy(&input.stderr)
    );

    let images = [dir.join("before.gif"), dir.join("after.png")];
    for path in &images {
        image::RgbaImage::new(2, 1).save(path)?;
    }
    let mut imports = Imports::default();
    imports.start_in(
        vec![images[0].clone(), movie.clone(), images[1].clone()],
        (64, 16),
        Target::Playlist("Main".into()),
        false,
        dir.clone(),
    )?;
    let prompt = imports.pending.as_mut().unwrap();
    prompt.options.duration = 10.;
    imports.confirm()?;
    let (target, paths) = loop {
        if let Some(result) = imports.poll(|_, _| Ok(())) {
            break result?;
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(matches!(target, Target::Playlist(name) if name == "Main"));
    assert_eq!(
        paths
            .iter()
            .map(|item| item.cue_ms(8000))
            .collect::<Vec<_>>(),
        [8000, 10000, 8000]
    );
    let paths = paths.into_iter().map(|item| item.path).collect::<Vec<_>>();
    assert_eq!(paths[0], images[0]);
    assert_eq!(paths[2], images[1]);
    assert_eq!(paths[1].file_name().unwrap(), "a short clip.gif");
    assert!(paths[1].starts_with(dir.join("video")));
    let gif = GifDecoder::new(BufReader::new(File::open(&paths[1])?))?;
    let frames = gif.into_frames().collect_frames()?;
    assert_eq!(frames.len(), 200);
    assert!(frames.iter().all(|f| f.delay().numer_denom_ms() == (50, 1)));
    let pixels = frames[0].buffer();
    assert_eq!(pixels.dimensions(), (64, 16));
    assert!(pixels[(15, 8)][0] < 10 && pixels[(16, 8)][0] > 240);
    assert!(pixels[(48, 8)][0] < 10 && pixels[(47, 8)][0] > 240);

    fs::write(&movie, b"#EXTM3U\n#EXTINF:1,\nmissing.ts\n")?;
    let error = convert(
        &ffmpeg,
        &movie,
        &Options::new((64, 16)),
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(error.to_string().contains("FFmpeg"));
    fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
#[ignore = "requires FFmpeg with fd and lavfi support"]
fn ffmpeg_seek_scale_and_play_past_ten_seconds() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let movie = dir.path().join("red then blue.mp4");
    let ffmpeg = executable()?;
    let pattern = "color=red:s=64x32:r=20:d=12,drawbox=w=iw:h=ih:c=blue:t=fill:enable='gte(t,10)',\
                   drawbox=y=0:w=iw:h=6:c=white:t=fill";
    let out = Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            pattern,
            "-c:v",
            "mpeg4",
        ])
        .arg(&movie)
        .output()?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut imports = Imports::default();
    imports.start_in(
        vec![movie.clone()],
        (64, 16),
        Target::Playlist("Main".into()),
        false,
        dir.path().into(),
    )?;
    imports.confirm()?;
    let item = loop {
        if let Some(result) = imports.poll(|_, _| Ok(())) {
            break result?.1.pop().unwrap();
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(item.cue_ms(8000), 12000);
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    let imported = item.into_scene();
    assert_eq!(library_duration(&imported), Some(12000));
    let scene = imported.prepare(&registry, (64, 16))?;
    assert_eq!(scene.loop_duration_ms(), Some(12000));
    let mut canvas = pixel_core::Canvas::default();
    for (time, red) in [
        (0, true),
        (9950, true),
        (10050, false),
        (11999, false),
        (12000, true),
    ] {
        scene.render(time, &mut canvas);
        let [r, _, b] = canvas.rgb[8 * 64 + 32];
        assert!(
            if red {
                r > 230 && b < 20
            } else {
                b > 230 && r < 20
            },
            "{time}: {r}, {b}"
        );
    }
    let cancel = AtomicBool::new(false);
    let mut options = Options::new((63, 15));
    for (duration, fps) in [(10., 8), (1.9, 1), (3.1, 23)] {
        options.duration = duration;
        options.fps = fps;
        let (_, ms) = convert(&ffmpeg, &movie, &options, &cancel)?;
        assert_eq!(ms, options.duration_ms());
    }
    options.start = 10.25;
    options.duration = 1.5;
    options.fps = 10;
    options.nearest = true;
    options.dither = false;
    for fit in [options::Fit::Cover, options::Fit::Stretch] {
        options.fit = fit;
        let (bytes, duration) = convert(&ffmpeg, &movie, &options, &cancel)?;
        assert_eq!(duration, 1500);
        let gif = GifDecoder::new(std::io::Cursor::new(bytes))?;
        let frames = gif.into_frames().collect_frames()?;
        assert_eq!(frames.len(), 15);
        let pixels = frames[0].buffer();
        assert!(pixels[(0, 7)][2] > 230 && pixels[(0, 7)][0] < 20);
        assert_eq!(pixels[(30, 0)][0] > 180, fit == options::Fit::Stretch);
    }
    options.start = 40.;
    assert!(convert(&ffmpeg, &movie, &options, &cancel).is_err());
    Ok(())
}
