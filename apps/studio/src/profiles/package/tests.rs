use super::*;
use pixel_core::Layer;
use pixel_timeline::{Cue, Playlist};
use serde_json::json;
use std::fs;
use tempfile::tempdir;

fn fixture(dir: &Path) -> Result<Project> {
    let path = dir.join("private-filename.png");
    image::RgbImage::new(4, 4).save(&path)?;
    let message = dir.join("private-filename.txt");
    fs::write(&message, "Text from disk")?;
    let mut scene = Project::media_scene(&path);
    scene.name = "Image".into();
    scene.layers.push(scene.layers[0].clone());
    scene.layers.push(Layer::new(
        "text",
        json!({"input":"file", "path":message, "text":"Fallback"}),
    ));
    let mut doc = Project::default();
    let panel = &mut doc.panels[0];
    panel.id = "private-id".into();
    panel.name = "private-name".into();
    panel.address = "private-address".into();
    panel.brightness = 77;
    panel.rotation = 90;
    doc.add_scene(scene, 2500);
    doc.schedule.base = doc.playlist().items.clone();
    doc.schedule.startup = true;
    doc.schedule.enabled = true;
    doc.schedule.football.enabled = true;
    doc.save_sprite(
        "private-sprite",
        r#"{"size":[1,1],"colors":[],"frames":[[200,[]]]}"#.into(),
    )?;
    Ok(doc)
}

#[test]
fn backup_restores_disarmed_project_with_independent_copies_and_reuses_links() -> Result<()> {
    let source = tempdir()?;
    let dest = tempdir()?;
    let archive = dest.path().join("backup.faypack");
    let mut original = fixture(source.path())?;
    original
        .scene_library
        .folders
        .extend(["Empty".into(), "Media".into()]);
    original
        .scene_library
        .assignments
        .insert("scene-1".into(), "Media".into());
    original.scene_library.favorites.insert("scene-1".into());
    export(&original, &Scope::Backup, &archive)?;
    source.close()?;
    let output = dest.path().join("imports");
    let (doc, backup) = import(&archive, &output)?;
    assert_eq!(backup, Scope::Backup);
    let links = &doc.scenes["scene-1"].layers;
    assert_eq!(links[0], links[1]);
    let media = Path::new(links[0].settings["path"].as_str().unwrap());
    assert_eq!(media.parent().unwrap().parent(), Some(output.as_path()));
    assert_eq!(media.file_name().unwrap(), "asset-0.png");
    assert_eq!(fs::read_dir(media.parent().unwrap())?.count(), 2);
    let message = Path::new(links[2].settings["path"].as_str().unwrap());
    assert_eq!(fs::read_to_string(message)?, "Text from disk");
    let mut registry = pixel_core::Registry::default();
    pixel_sources::register(&mut registry)?;
    doc.prepare(&registry, "scene-1")?;
    crate::schedule::disarm(&mut original);
    for (layer, imported) in original
        .scenes
        .get_mut("scene-1")
        .unwrap()
        .layers
        .iter_mut()
        .zip(links)
    {
        layer.settings["path"] = imported.settings["path"].clone();
    }
    assert_eq!(original, doc);
    let (another, _) = import(&archive, &output)?;
    assert_ne!(another.scenes["scene-1"], doc.scenes["scene-1"]);
    assert_eq!(fs::read_dir(output)?.count(), 2);
    Ok(())
}

#[test]
fn shared_pack_removes_identifiers_schedule_sprites_and_file_inputs_before_writing() -> Result<()> {
    let dir = tempdir()?;
    let mut doc = fixture(dir.path())?;
    fs::remove_file(dir.path().join("private-filename.txt"))?;
    let archive = dir.path().join("shared.faypack");
    fs::write(&archive, "previous")?;
    assert!(export(&doc, &Scope::Backup, &archive).is_err());
    assert_eq!(fs::read_to_string(&archive)?, "previous");
    doc.insert_scene(Scene {
        name: "Other".into(),
        layers: vec![],
    });
    let bytes = encode(&doc, &Scope::All)?;
    let mut raw = Vec::new();
    GzDecoder::new(bytes.as_slice()).read_to_end(&mut raw)?;
    let body = String::from_utf8_lossy(&raw);
    assert!(!body.contains("private-"));
    assert!(!body.contains("Text from disk"));
    assert!(!body.contains(dir.path().to_str().unwrap()));
    let (shared, backup) = decode(&bytes, dir.path())?;
    assert_eq!(backup, Scope::All);
    assert_eq!(shared.scenes.len(), 2);
    assert_eq!(shared.panels[0].rotation, 90);
    assert_eq!(shared.panels[0].brightness, 50);
    assert!(shared.panels[0].address.is_empty());
    assert_eq!(shared.schedule, Default::default());
    assert!(shared.pixel_library.is_empty());
    let text = &shared.scenes["scene-1"].layers[2].settings;
    assert_eq!(text["input"], "literal");
    assert_eq!(text["text"], "Fallback");
    assert!(text.get("path").is_none());
    assert_eq!(doc.scenes["scene-1"].layers[2].settings["input"], "file");
    Ok(())
}

#[test]
fn subsets_follow_only_reachable_lists_and_preserve_order_and_repeated_cues() -> Result<()> {
    let dir = tempdir()?;
    let mut doc = fixture(dir.path())?;
    doc.add_scene(
        Scene {
            name: "Extra".into(),
            layers: vec![],
        },
        1234,
    );
    doc.insert_scene(Project::media_scene(&dir.path().join("missing.png")));
    doc.scene_order = vec!["scene-2".into(), "scene-3".into(), "scene-1".into()];
    let cue = Cue {
        target: Target::Playlist("Main".into()),
        duration_ms: 3734,
    };
    doc.playlists.insert(
        "Nested".into(),
        Playlist {
            items: vec![cue.clone(), cue],
            ..Default::default()
        },
    );
    doc.playlists.insert("Unused".into(), Playlist::default());
    let bytes = encode(&doc, &Scope::Playlist("Nested".into()))?;
    let (nested, _) = decode(&bytes, dir.path())?;
    assert_eq!(nested.scene_ids(), ["scene-2", "scene-1"]);
    assert_eq!(nested.selected, "Nested");
    assert_eq!(nested.playlists.len(), 2);
    assert_eq!(nested.sequence()?.items().len(), 4);
    let bytes = encode(&doc, &Scope::Scene("scene-2".into()))?;
    let (single, _) = decode(&bytes, dir.path())?;
    assert_eq!(single.scene_ids(), ["scene-2"]);
    assert!(single.playlist().items.is_empty());
    assert!(encode(&doc, &Scope::Scene("absent".into())).is_err());
    assert!(encode(&doc, &Scope::Playlist("absent".into())).is_err());
    assert!(encode(&doc, &Scope::All).is_err());
    Ok(())
}

#[test]
fn rejects_corruption_trailing_bytes_and_forged_lengths_before_creating_directory() -> Result<()> {
    let dir = tempdir()?;
    let output = dir.path().join("absent");
    let mut bytes = encode(&fixture(dir.path())?, &Scope::Backup)?;
    let crc = bytes.len() - 8;
    bytes[crc] ^= 1;
    assert!(decode(&bytes, &output).is_err());
    bytes[crc] ^= 1;
    assert!(decode(&bytes[..crc], &output).is_err());
    bytes.push(0);
    assert!(decode(&bytes, &output).is_err());
    for signature in [SIGNATURE, b"FAYPACK\x02"] {
        let mut stream = GzEncoder::new(Vec::new(), Compression::fast());
        stream.write_all(signature)?;
        stream.write_all(&u32::MAX.to_le_bytes())?;
        assert!(decode(&stream.finish()?, &output).is_err());
    }
    assert!(!output.exists());
    Ok(())
}

#[test]
fn untrusted_packages_cannot_supply_external_paths_or_mismatched_asset_types() -> Result<()> {
    let dir = tempdir()?;
    let output = dir.path().join("absent");
    let mut manifest = Manifest {
        scope: Scope::Backup,
        project: fixture(dir.path())?,
    };
    for key in ["../x", "C:\\private", "//host/share", "1", "+0", "00"] {
        manifest.project.scenes.get_mut("scene-1").unwrap().layers[0].settings["path"] = key.into();
        let err = decode(&pack(&manifest, &[])?, &output).unwrap_err();
        assert!(err.to_string().contains("asset"));
    }
    let image = Asset::new(
        Kind::Image,
        fs::read(dir.path().join("private-filename.png"))?,
    )?;
    map_links(&mut manifest.project, |_, _| Ok("0".into()))?;
    let bytes = pack(&manifest, &[image])?;
    assert!(
        decode(&bytes, &output)
            .unwrap_err()
            .to_string()
            .contains("Conflicting")
    );
    manifest.project.version += 1;
    assert!(
        decode(&pack(&manifest, &[])?, &output)
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    assert!(!output.exists());
    Ok(())
}

#[test]
fn nested_paths_and_private_media_sources_are_rejected_even_in_invisible_layers() -> Result<()> {
    let dir = tempdir()?;
    let output = dir.path().join("absent");
    for (kind, settings) in [
        ("football.alert-media", json!({"path":"outside.png"})),
        ("unknown", json!({"options":[{"path":"outside.txt"}]})),
        ("text", json!({"font_path":"outside.ttf"})),
    ] {
        let mut project = Project::default();
        project.insert_scene(Scene {
            name: "Example".into(),
            layers: vec![Layer {
                visible: false,
                ..Layer::new(kind, settings)
            }],
        });
        assert!(encode(&project, &Scope::All).is_err());
        let bytes = pack(
            &Manifest {
                scope: Scope::Backup,
                project,
            },
            &[],
        )?;
        assert!(decode(&bytes, &output).is_err());
    }
    assert!(!output.exists());
    Ok(())
}

#[test]
fn shared_gif_survives_with_template_source_and_without_stale_text_link() -> Result<()> {
    let dir = tempdir()?;
    let image = dir.path().join("animation.gif");
    image::RgbaImage::new(4, 4).save(&image)?;
    let original = fs::read(&image)?;
    let mut scene = Project::media_scene(&image);
    scene.layers.push(Layer::new(
        "text",
        json!({
            "input":"template", "text":"{clock.time}", "path":"missing.txt", "font":"tiny5"
        }),
    ));
    let mut project = Project::default();
    project.add_scene(scene, 5000);
    let bytes = encode(&project, &Scope::All)?;
    fs::remove_file(image)?;
    let (copy, _) = decode(&bytes, dir.path())?;
    let layers = &copy.scenes["scene-1"].layers;
    let path = Path::new(layers[0].settings["path"].as_str().unwrap());
    assert_eq!(path.file_name().unwrap(), "asset-0.gif");
    assert_eq!(fs::read(path)?, original);
    assert_eq!(
        layers[1].settings,
        json!({
            "input":"template", "text":"{clock.time}", "font":"tiny5"
        })
    );
    Ok(())
}

#[test]
fn malformed_media_and_excessive_text_fail_before_any_asset_is_written() -> Result<()> {
    let dir = tempdir()?;
    let output = dir.path().join("absent");
    let mut project = fixture(dir.path())?;
    map_links(&mut project, |kind, _| {
        Ok(if kind == Kind::Image { "0" } else { "1" }.into())
    })?;
    let manifest = Manifest {
        scope: Scope::Backup,
        project,
    };
    let image = Asset::new(
        Kind::Image,
        fs::read(dir.path().join("private-filename.png"))?,
    )?;
    let text = Asset::new(Kind::Text, vec![])?;
    let mut assets = [image, text];
    assets[1].data = vec![b'x'; Kind::Text.limit() + 1];
    assert!(decode(&pack(&manifest, &assets)?, &output).is_err());
    assets[1].data = vec![0xff];
    assert!(decode(&pack(&manifest, &assets)?, &output).is_err());
    assets[1].data.clear();
    assets[0].data.truncate(8);
    assert!(decode(&pack(&manifest, &assets)?, &output).is_err());
    assert!(!output.exists());
    Ok(())
}
