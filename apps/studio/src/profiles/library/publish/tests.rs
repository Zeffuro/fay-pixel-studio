use super::*;
use crate::profiles::{
    library::{catalog, celebration::Celebration},
    package, transfer,
};
use pixel_core::Layer;
use serde_json::json;
use std::{fs, path::Path};

fn verify(submission: &Submission, folder: &Path, scratch: &Path) -> Result<Project> {
    let path = submission.export(folder)?;
    let json = fs::read_to_string(path.join("entry.json"))?;
    let entries = catalog::parse(format!("[{json}]").as_bytes())?;
    let entry = &entries[0];
    let bytes = fs::read(path.join(entry.file()))?;
    entry.check(&bytes)?;
    assert!(entry.frames.len() <= 6);
    assert!(entry.frames.iter().flatten().any(|&v| v != 0));
    assert!(entry.frames.iter().flatten().all(|&v| v <= 0xffffff));
    transfer::Dialog::from_library(
        entry.name.clone(),
        false,
        scratch,
        &bytes,
        entry.size,
        &entry.kind,
    )?;
    Ok(package::decode(&bytes, scratch)?.0)
}

#[test]
fn prepared_scene_playlist_and_event_pass_library_review() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let folder = std::env::var_os("FAY_SUBMISSION_DIR")
        .map_or_else(|| scratch.path().join("drafts"), PathBuf::from);
    fs::create_dir(&folder)?;
    let path = scratch.path().join("test.png");
    image::RgbImage::from_pixel(64, 16, image::Rgb([14, 72, 254])).save(&path)?;
    let mut doc = Project::default();
    doc.panels[0].address = "private".into();
    doc.schedule.enabled = true;
    let mut scene = Project::media_scene(&path);
    let mut text = Layer::new("text", json!({"input": "file", "path": "private.txt"}));
    text.visible = false;
    scene.layers.push(text);
    let id = doc.add_scene(scene, 2500);
    doc.scene_library.folders.insert("personal".into());
    doc.scene_library
        .assignments
        .insert(id.clone(), "personal".into());
    doc.scene_library.favorites.insert(id.clone());
    let unrelated = doc.insert_scene(pixel_core::Scene {
        name: "unrelated".into(),
        layers: vec![],
    });
    doc.scene_library.templates.extend([id.clone(), unrelated]);
    let mut draft = Submission::prepare(doc, Choice::Scene(id.clone()))?;
    fs::write(path, b"changed after preview")?;
    assert_eq!(draft.entry.id, "test-64x16");
    assert_eq!(draft.entry.tags, "scene media text");
    assert_eq!(draft.media, 1);
    assert_eq!(draft.entry.frames, [vec![0x0e48fe; 64 * 16]]);
    draft.entry.name = "Blue".into();
    draft.entry.tags = "color".into();
    draft.entry.revision = 3;
    let scene = verify(&draft, &folder, scratch.path())?;
    assert_eq!(scene.scenes.len(), 1);
    assert!(scene.panels[0].address.is_empty());
    assert_eq!(
        scene.scene_library,
        pixel_show::SceneLibrary {
            templates: [id.clone()].into(),
            ..Default::default()
        }
    );
    assert!(!scene.schedule.enabled);
    let layer = &scene.scenes[&id].layers[1];
    assert_eq!(layer.settings["input"], "literal");
    assert!(layer.settings.get("path").is_none());
    assert!(folder.join("test-64x16-v3/test-64x16.faypack").exists());
    let mut doc = Celebration::default().build((32, 32), 2027);
    let playlist = Submission::prepare(doc.clone(), Choice::Playlist("Fireworks".into()))?;
    let list = verify(&playlist, &folder, scratch.path())?;
    assert_eq!(list.selected, "Fireworks");
    assert!(list.schedule.calendar.is_empty());
    let mut selected = doc.schedule.calendar[0].clone();
    selected.enabled = true;
    selected.at = "2028-12-31 23:00:00".into();
    doc.schedule.calendar.push(selected.clone());
    doc.schedule.enabled = true;
    let event = Submission::prepare(doc, Choice::Event(selected.clone()))?;
    let imported = verify(&event, &folder, scratch.path())?;
    selected.enabled = false;
    assert_eq!(imported.schedule.calendar, [selected]);
    assert!(!imported.schedule.enabled);
    Ok(())
}

#[test]
fn largest_catalog_canvas_has_a_bounded_preview() -> Result<()> {
    let mut doc = Project::default();
    doc.panels[0].width = 256;
    doc.panels[0].height = 256;
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    let layer = Layer::new("rainbow", registry.get("rainbow").unwrap().defaults.clone());
    let id = doc.insert_scene(pixel_core::Scene {
        name: "虹".into(),
        layers: vec![layer],
    });
    let entry = Submission::prepare(doc, Choice::Scene(id))?.entry;
    assert_eq!(entry.id, "scene-256x256");
    assert_eq!(entry.frames.len(), 2);
    assert_ne!(entry.frames[0], entry.frames[1]);
    let json = serde_json::to_vec(&[entry])?;
    assert!(json.len() < 4 * 1024 * 1024);
    catalog::parse(&json)?;
    Ok(())
}

#[test]
fn invalid_metadata_and_existing_folders_are_never_written() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let doc = Celebration::default().build((64, 16), 2027);
    let mut submission = Submission::prepare(doc, Choice::Playlist("Fireworks".into()))?;
    for bad in [
        "../other",
        "",
        "nul",
        "com1",
        "lpt9",
        "UPPER",
        &"a".repeat(65),
    ] {
        submission.entry.id = bad.into();
        assert!(submission.export(scratch.path()).is_err());
    }
    submission.entry.id = "mine".into();
    submission.entry.name = "é".repeat(65);
    assert!(submission.export(scratch.path()).is_err());
    submission.entry.name = "Visible".into();
    submission.entry.tags = "x".repeat(257);
    assert!(submission.export(scratch.path()).is_err());
    submission.entry.tags.clear();
    assert!(scratch.path().read_dir()?.next().is_none());
    let dir = submission.export(scratch.path())?;
    fs::write(dir.join("entry.json"), b"keep")?;
    assert!(submission.export(scratch.path()).is_err());
    assert_eq!(fs::read(dir.join("entry.json"))?, b"keep");
    Ok(())
}

#[test]
fn preview_requires_a_playable_target_and_catalog_dimensions() {
    let mut doc = Project::default();
    assert!(Submission::prepare(doc.clone(), Choice::Playlist(doc.selected.clone())).is_err());
    doc.panels[0].width = 257;
    let id = doc.add_scene(
        pixel_core::Scene {
            name: "Wide".into(),
            layers: vec![],
        },
        1000,
    );
    assert!(Submission::prepare(doc, Choice::Scene(id)).is_err());
}

#[test]
fn profile_change_waits_for_export_and_discards_review_state() {
    let mut profiles = crate::profiles::Profiles::default();
    let (release, wait) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        wait.recv().unwrap();
        Ok(PathBuf::from("pack"))
    });
    profiles.library.publisher = Some(Wizard {
        job: Some(Job::Export(handle)),
        checked: true,
        ..Default::default()
    });
    assert!(profiles.exporting_submission());
    release.send(()).unwrap();
    let wizard = profiles.library.publisher.as_mut().unwrap();
    let Some(Job::Export(handle)) = wizard.job.take() else {
        panic!()
    };
    handle.join().unwrap().unwrap();
    assert!(!profiles.exporting_submission());
    profiles.reset_submission();
    assert!(profiles.library.publisher.is_none());
}

#[test]
fn preview_samples_the_start_middle_and_end_of_the_exported_playlist() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut doc = Project::default();
    for (name, color) in [
        ("red", [255, 0, 0]),
        ("green", [0, 255, 0]),
        ("blue", [0, 0, 255]),
    ] {
        let path = dir.path().join(format!("{name}.png"));
        image::RgbImage::from_pixel(64, 16, image::Rgb(color)).save(&path)?;
        doc.add_scene(Project::media_scene(&path), 8000);
    }
    let choice = Choice::Playlist(doc.selected.clone());
    let submission = Submission::prepare(doc, choice)?;
    let pixels: Vec<_> = submission
        .entry
        .frames
        .iter()
        .map(|frame| frame[0])
        .collect();
    assert_eq!(
        pixels,
        [0xff0000, 0xff0000, 0x00ff00, 0x00ff00, 0x0000ff, 0x0000ff]
    );
    Ok(())
}
