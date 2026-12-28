use super::*;
use crate::profiles::Profiles;
use pixel_core::Scene;
use pixel_timeline::{Cue, Playlist};

#[test]
fn nested_imports_remap_names_and_ids_without_touching_live_targets() -> Result<()> {
    let mut current = Project::default();
    let scene = Scene {
        name: "News".into(),
        layers: vec![],
    };
    current.add_scene(scene, 8000);
    current.panels[0].address = "test".into();
    current.schedule.base = current.playlist().items.clone();
    let mut other = current.clone();
    other.panels[0].address.clear();
    other.playlists.insert(
        "Nested".into(),
        Playlist {
            items: vec![Cue {
                duration_ms: 8000,
                target: Target::Playlist("Main".into()),
            }],
            ..Default::default()
        },
    );
    let next = merge(&current, other, &Scope::All)?;
    assert_eq!(next.playlist(), current.playlist());
    assert_eq!(next.panels, current.panels);
    assert_eq!(next.schedule, current.schedule);
    assert_eq!(
        next.playlists["Nested"].items[0].target,
        Target::Playlist("Main (2)".into())
    );
    assert_eq!(
        next.playlists["Main (2)"].items[0].target,
        Target::Scene("scene-2".into())
    );
    assert_eq!(next.scenes["scene-2"].name, "News (2)");
    Ok(())
}

#[test]
fn linked_scene_share_includes_dependencies_and_remaps_only_imported_layers() -> Result<()> {
    let mut current = Project::default();
    let make = |name: &str| Scene {
        name: name.into(),
        layers: vec![],
    };
    current.insert_scene(make("Keep"));
    let mut incoming = Project::default();
    let child = incoming.insert_scene(make("Child"));
    let parent = incoming.add_scene(make("Parent"), 1000);
    incoming.add_component(&parent, &child)?;
    let excluded = incoming.insert_scene(make("Excluded"));
    for (id, name) in [(&child, "Shared"), (&excluded, "Private")] {
        incoming.scene_library.folders.insert(name.into());
        incoming
            .scene_library
            .assignments
            .insert(id.clone(), name.into());
        incoming.scene_library.favorites.insert(id.clone());
    }
    let dir = tempfile::tempdir()?;
    for scope in [Scope::Scene(parent.clone()), Scope::Playlist("Main".into())] {
        let encoded = package::encode(&incoming, &scope)?;
        let (decoded, _) = package::decode(&encoded, dir.path())?;
        assert_eq!(decoded.scenes.len(), 2);
        assert!(!decoded.scene_library.folders.contains("Private"));
        assert_eq!(decoded.scene_library.favorites.len(), 1);
        let merged = merge(&current, decoded, &scope)?;
        let (id, _) = merged
            .scenes
            .iter()
            .find(|(_, s)| s.name == "Parent")
            .unwrap();
        let resolved = merged.resolved_scene(id)?;
        assert_eq!(resolved.layers[0].component.as_ref().unwrap().name, "Child");
        assert_eq!(merged.scenes["scene-1"], current.scenes["scene-1"]);
        let child_id = merged
            .scenes
            .iter()
            .find(|(_, s)| s.name == "Child")
            .unwrap()
            .0;
        assert_eq!(merged.scene_library.assignments[child_id], "Shared");
        assert!(merged.scene_library.favorites.contains(child_id));
        assert!(!merged.scene_library.favorites.contains("scene-1"));
    }
    Ok(())
}

#[test]
fn explicitly_exported_empty_list_is_distinct_from_a_scene_placeholder() -> Result<()> {
    let mut incoming = Project::default();
    incoming.playlist_mut().looped = true;
    let current = Project::default();
    let next = merge(&current, incoming.clone(), &Scope::Playlist("Main".into()))?;
    assert!(next.playlists["Main (2)"].looped);
    incoming.insert_scene(Scene {
        name: "News".into(),
        layers: vec![],
    });
    let next = merge(&current, incoming, &Scope::Scene("scene-1".into()))?;
    assert_eq!(next.playlists, current.playlists);
    Ok(())
}

#[test]
fn encrypted_example_restores_independently_without_replacing_active_profile() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let sample = Project::load(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../projects/north-pole/north-pole.json"),
    )?;
    let bytes = package::encode(&sample, &Scope::Backup)?;
    let path = root.join("example.faypack");
    let password = "a random example passphrase";
    encrypted::seal(&path, password, &bytes, b"dummy records")?;
    let (plain, secrets) = encrypted::open(&path, password)?;
    assert_eq!(secrets.as_slice(), b"dummy records");
    let (doc, kind) = package::decode(&plain, root)?;
    assert_eq!(kind, Scope::Backup);
    assert_eq!(doc.playlists, sample.playlists);
    let mut catalog = Profiles::acquire(root.into(), true)?.unwrap();
    catalog.add_profile("Restored".into(), &doc, false)?;
    assert_eq!(catalog.title(), "Default");
    let copy = catalog.select(1, &Default::default())?;
    for scene in copy.scenes.values() {
        let path = scene.layers[0].settings["path"].as_str().unwrap();
        assert!(
            std::path::Path::new(path).starts_with(root) && std::path::Path::new(path).is_file()
        );
    }
    assert!(
        catalog
            .add_profile("x".repeat(1024 * 1024), &doc, false)
            .is_err()
    );
    assert!(!root.join("2.pixelproject").exists());
    Ok(())
}
#[test]
fn calendar_pack_remaps_only_its_target_and_never_arms_imports() -> Result<()> {
    for playlist in [false, true] {
        let mut current = Project::default();
        let id = current.add_scene(
            Scene {
                name: "Sparks".into(),
                layers: vec![],
            },
            10000,
        );
        current.schedule.enabled = true;
        let mut incoming = current.clone();
        let target = if playlist {
            Target::Playlist("Main".into())
        } else {
            Target::Scene(id)
        };
        incoming
            .schedule
            .calendar
            .push(pixel_show::schedule::CalendarEvent {
                at: "2026-12-31 23:59:50".into(),
                yearly: true,
                protect: true,
                enabled: true,
                cue: Cue {
                    target,
                    duration_ms: 10000,
                },
            });
        let dir = tempfile::tempdir()?;
        let (doc, kind) = package::decode(&package::encode(&incoming, &Scope::Event)?, dir.path())?;
        assert!(!doc.schedule.enabled);
        let next = merge(&current, doc, &kind)?;
        assert!(next.schedule.enabled);
        assert_eq!(next.playlists.len(), 1 + usize::from(playlist));
        let event = &next.schedule.calendar[0];
        assert!(!event.enabled);
        assert!(event.yearly && event.protect);
        let batch = next.compile_rows([&event.cue]);
        assert_eq!(batch.items[0].target, Target::Scene("scene-2".into()));
        assert_eq!(next.selected, current.selected);
        assert_eq!(current.scenes["scene-1"], next.scenes["scene-1"]);
    }
    Ok(())
}
