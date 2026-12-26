use anyhow::Result;
use pixel_core::Scene;
use pixel_show::Project;
use pixel_timeline::{Cue, Playlist, Target};
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Result<Self> {
        let dir = std::env::temp_dir().join(format!("fay-{name}-{}", std::process::id()));
        fs::create_dir(&dir)?;
        Ok(Self(dir.join("sample.fay")))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir(self.0.parent().unwrap());
    }
}

fn saved_path<'a>(project: &'a Project, id: &str) -> &'a str {
    project.scenes[id].layers[0].settings["path"]
        .as_str()
        .unwrap()
}

#[test]
fn pixel_library_is_optional_copy_on_write_and_does_not_change_playback() -> Result<()> {
    let Fixture(ref path) = Fixture::new("sprites")?;
    let mut doc = Project::default();
    doc.save(path)?;
    assert!(!fs::read_to_string(path)?.contains("pixel_library"));
    let original = Project::load(path)?;
    let sprite = r##"{"size":[1,1],"colors":["#ff00aa80"],"frames":[[125,[[0,0]]]]}"##;
    assert_eq!(doc.save_sprite(" Star ", sprite.into())?, "Star");
    let first = doc.clone();
    assert_eq!(doc.save_sprite("Star", sprite.into())?, "Star (2)");
    assert_eq!(doc.save_sprite("Star", sprite.into())?, "Star (3)");
    assert_eq!(first.pixel_library.len(), 1);
    assert_ne!(doc, original);
    assert!(doc.same_show(&original));
    doc.save(path)?;
    assert_eq!(Project::load(path)?, doc);
    Ok(())
}

#[test]
fn invalid_or_oversized_sprites_leave_the_library_unchanged() -> Result<()> {
    let mut doc = Project::default();
    let name = "星".repeat(80);
    assert_eq!(doc.save_sprite(&name.repeat(2), "{}".into())?, name);
    assert_eq!(doc.save_sprite(&name, "{}".into())?, format!("{name} (2)"));
    let before = doc.clone();
    assert!(doc.save_sprite("  ", "{}".into()).is_err());
    assert!(doc.save_sprite("a\nb", "{}".into()).is_err());
    assert!(
        doc.save_sprite("Full", "x".repeat(8 * 1024 * 1024))
            .is_err()
    );
    assert_eq!(doc, before);
    Ok(())
}

#[test]
fn scene_folders_and_stars_survive_roundtrip_without_affecting_playback() -> Result<()> {
    let Fixture(ref path) = Fixture::new("scene-folders")?;
    let mut doc = Project::default();
    let scene = Scene {
        name: "Same".into(),
        layers: vec![],
    };
    let id = doc.add_scene(scene.clone(), 1500);
    doc.insert_scene(scene);
    doc.save(path)?;
    assert!(!fs::read_to_string(path)?.contains("scene_library"));
    let original = Project::load(path)?;
    let library = &mut doc.scene_library;
    library.folders.extend(["Empty".into(), "Night".into()]);
    library.favorites.insert(id.clone());
    library.assignments.insert(id.clone(), "Night".into());
    let before = library.clone();
    for invalid in ["", " Night", "a\nb", &"x".repeat(65), "Empty"] {
        assert!(!library.rename("Night", invalid));
        assert_eq!(*library, before);
    }
    assert!(library.rename("Night", "星"));
    assert_eq!(library.assignments[&id], "星");
    doc.save(path)?;
    let mut opened = Project::load(path)?;
    assert_eq!(opened, doc);
    assert_ne!(opened, original);
    assert!(opened.same_show(&original));
    opened.scene_library.remove_folder("星");
    assert_eq!(opened.scenes, original.scenes);
    assert_eq!(opened.sequence()?, original.sequence()?);
    assert!(opened.scene_library.assignments.is_empty());
    assert!(opened.scene_library.favorites.contains(&id));
    opened
        .scene_library
        .assignments
        .insert(id, "Missing".into());
    assert!(opened.save(path).is_err());
    assert_eq!(Project::load(path)?, doc);
    Ok(())
}

#[test]
fn legacy_scene_groups_give_way_to_a_saved_library_order_without_changing_the_show() -> Result<()> {
    let Fixture(ref path) = Fixture::new("scene-order")?;
    let mut doc = Project::default();
    let scene = Scene {
        name: "Same name".into(),
        layers: vec![],
    };
    let first = doc.add_scene(scene.clone(), 1500);
    let second = doc.insert_scene(scene.clone());
    let third = doc.insert_scene(scene.clone());
    doc.playlists.insert(
        second.clone(),
        Playlist {
            items: vec![Cue {
                target: Target::Scene(third.clone()),
                duration_ms: 500,
            }],
            ..Default::default()
        },
    );
    doc.playlist_mut().items.push(Cue {
        target: Target::Playlist(second.clone()),
        duration_ms: 500,
    });
    doc.save(path)?;
    assert!(!fs::read_to_string(path)?.contains("scene_order"));
    let original = Project::load(path)?;
    assert_eq!(original.scene_ids(), [second.as_str(), &first, &third]);
    doc.scene_order = vec![third.clone(), first.clone(), second.clone()];
    doc.save(path)?;
    let mut ordered = Project::load(path)?;
    assert_eq!(ordered, doc);
    assert_ne!(ordered, original);
    assert!(ordered.same_show(&original));
    assert_eq!(ordered.sequence()?, original.sequence()?);
    let fourth = ordered.insert_scene(scene);
    ordered.playlist_mut().items.clear();
    assert_eq!(
        ordered.scene_ids(),
        [third.as_str(), &first, &second, &fourth]
    );
    assert!(!ordered.same_show(&original));
    Ok(())
}

#[test]
fn stale_duplicate_and_missing_order_entries_never_hide_or_repeat_a_scene() -> Result<()> {
    let Fixture(ref path) = Fixture::new("stale-order")?;
    let mut doc = Project::default();
    let scene = Scene {
        name: String::new(),
        layers: vec![],
    };
    let first = doc.insert_scene(scene.clone());
    let second = doc.insert_scene(scene);
    doc.scene_order = vec!["scene-3".into(), second.clone(), second.clone()];
    fs::write(path, serde_json::to_vec(&doc)?)?;
    let opened = Project::load(path)?;
    assert_eq!(opened.scene_order, [second, first]);
    assert!(opened.same_show(&doc));
    Ok(())
}

#[test]
fn save_uses_relative_local_paths_and_preserves_external_paths() -> Result<()> {
    let Fixture(ref path) = Fixture::new("paths")?;
    let dir = path.parent().unwrap();
    let local = dir.join("assets").join("local.gif");
    let external = dir.parent().unwrap().join("elsewhere.png");
    let mut project = Project::default();
    project.add_media(&local);
    project.add_media(&external);
    let initial = project.clone();
    project.save(path)?;
    assert_eq!(project, initial);

    let disk: Project = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(saved_path(&disk, "scene-1"), "assets/local.gif");
    assert_eq!(Path::new(saved_path(&disk, "scene-2")), external);
    let opened = Project::load(path)?;
    assert_eq!(Path::new(saved_path(&opened, "scene-1")), local);
    assert_eq!(Path::new(saved_path(&opened, "scene-2")), external);
    Ok(())
}

#[test]
fn watched_text_paths_follow_the_project_without_embedding_text() -> Result<()> {
    let Fixture(ref path) = Fixture::new("text-paths")?;
    let local = path.parent().unwrap().join("now-playing.txt");
    let mut project = Project::default();
    let id = project.insert_scene(Scene {
        name: "Music".into(),
        layers: vec![pixel_core::Layer::new(
            "text",
            serde_json::json!({"input": "file", "path": local}),
        )],
    });
    project.save(path)?;
    let disk: Project = serde_json::from_slice(&fs::read(path)?)?;
    assert_eq!(saved_path(&disk, &id), "now-playing.txt");
    assert_eq!(Project::load(path)?, project);
    Ok(())
}

#[test]
fn invalid_versions_and_inactive_dangling_references_fail_save_and_load() -> Result<()> {
    let Fixture(ref path) = Fixture::new("validation")?;
    let mut bad = vec![
        Project {
            version: 2,
            ..Project::default()
        },
        Project {
            selected: "unknown".into(),
            ..Project::default()
        },
    ];
    for target in [
        Target::Scene("missing".into()),
        Target::Playlist("missing".into()),
        Target::Playlist("Unused".into()),
    ] {
        let mut project = Project::default();
        project.playlists.insert(
            "Unused".into(),
            Playlist {
                items: vec![Cue {
                    target,
                    duration_ms: 500,
                }],
                ..Playlist::default()
            },
        );
        assert!(project.sequence().is_ok());
        bad.push(project);
    }
    for project in bad {
        fs::write(path, b"preserve")?;
        assert!(project.save(path).is_err());
        assert_eq!(fs::read(path)?, b"preserve");
        fs::write(path, serde_json::to_vec(&project)?)?;
        assert!(Project::load(path).is_err());
    }
    Ok(())
}

#[test]
fn project_size_limit_applies_to_encoded_document_and_input_bytes() -> Result<()> {
    const LIMIT: usize = 8 * 1024 * 1024;
    let Fixture(ref path) = Fixture::new("size")?;
    let mut bytes = serde_json::to_vec(&Project::default())?;
    bytes.resize(LIMIT, b' ');
    fs::write(path, &bytes)?;
    assert_eq!(Project::load(path)?, Project::default());
    fs::OpenOptions::new()
        .write(true)
        .open(path)?
        .set_len(LIMIT as u64 + 1)?;
    assert_eq!(
        Project::load(path).unwrap_err().to_string(),
        "Project too large"
    );

    fs::write(path, b"keep original")?;
    let mut large = Project::default();
    large.add_scene(
        Scene {
            name: "x".repeat(LIMIT),
            layers: vec![],
        },
        500,
    );
    assert_eq!(
        large.save(path).unwrap_err().to_string(),
        "Project too large"
    );
    assert_eq!(fs::read(path)?, b"keep original");
    Ok(())
}

#[test]
fn project_rejects_non_files_before_opening() {
    let error = Project::load(&std::env::temp_dir()).unwrap_err();
    assert_eq!(error.to_string(), "Expected a regular project file");
}
