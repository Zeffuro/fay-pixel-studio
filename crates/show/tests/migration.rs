use anyhow::{Result, ensure};
use pixel_show::{
    Project,
    migration::{Report, import},
};
use pixel_timeline::Target;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("fay-import-{name}-{}", std::process::id()));
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn import(&self, value: Value) -> Result<Report> {
        let path = self.0.join("project.json");
        let bytes = serde_json::to_vec(&value)?;
        fs::write(&path, &bytes)?;
        let result = import(&path);
        assert_eq!(fs::read(path)?, bytes);
        result
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["project.json", "converted.json", pixel_show::MANIFEST] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn tiny5_cues_and_layers_keep_the_python_pixel_grid() -> Result<()> {
    let dir = Fixture::new("tiny5")?;
    let Report { project, .. } = dir.import(json!({
        "selected_list": "Text", "playlists": {"Text": {"items": [
            {"kind": "text", "value": "Welkom", "font": "Tiny5", "size": 19, "duration": 2},
            {"kind": "scene", "value": "Title", "duration": 3}
        ]}},
        "scenes": {"Title": [
            {"kind": "text", "value": "Auto", "font": "Tiny5", "width": 64, "height": 16},
            {"kind": "text", "value": "Klein", "font": "Tiny5", "font_size": 5, "width": 32, "height": 8}
        ]}
    }))?;
    let seq = project.sequence()?;
    let title = &project.scenes[&seq.items()[1].scene_id].layers;
    for (layer, px) in [
        (&project.scenes[&seq.items()[0].scene_id].layers[0], 16),
        (&title[0], 0),
        (&title[1], 8),
    ] {
        assert_eq!(layer.settings["font"], "tiny5");
        assert_eq!(layer.settings["size"], px);
        assert_eq!(layer.settings["edges"], "crisp");
    }
    Ok(())
}

#[test]
fn eq_cues_keep_visuals_and_duration_without_copying_device_settings() -> Result<()> {
    let dir = Fixture::new("eq")?;
    let Report {
        project, warnings, ..
    } = dir.import(json!({
        "selected_list": "Music", "playlists": {"Music": {"items": [
            {"kind": "eq", "value": "Audiovisualizer", "duration": 12.5}
        ]}},
        "audio": {"mode": "Spiegel", "palette": "Kleurverloop", "color": "#0102ab",
                 "accent": "#ff0088", "device": "PRIVATE_DEVICE", "gain": 10}
    }))?;
    let seq = project.sequence()?;
    assert_eq!(seq.duration_ms(), 12500);
    let layer = &project.scenes[&seq.items()[0].scene_id].layers[0];
    assert_eq!(layer.kind, "audio-eq");
    assert_eq!(
        layer.settings,
        json!({
            "mode": "mirror",
            "palette": "gradient",
            "color": [1, 2, 171],
            "accent": [255, 0, 136],
            "native": false,
            "style": 0,
            "smooth": true
        })
    );
    assert!(!serde_json::to_string(&project)?.contains("PRIVATE_DEVICE"));
    assert!(warnings.iter().any(|message| message.contains("Audio EQ")));
    Ok(())
}

#[test]
fn nested_lists_and_layers_survive_round_trip_without_provider_data() -> Result<()> {
    let dir = Fixture::new("roundtrip")?;
    let Report {
        project, warnings, ..
    } = dir.import(json!({
        "panels": [
            {
                "model": "64×16",
                "brightness": 32,
                "slot": 1,
                "address": "synthetic",
                "rotation": 90
            },
            {"model": "32×32", "brightness": 70, "slot": 0}
        ],
        "selected_list": "Show",
        "playlists": {
            "Show": {
                "loop": true,
                "duration": 2.25,
                "items": [{"kind": "playlist", "value": "Child", "duration": 3}]
            },
            "Child": {
                "items": [{"kind": "scene", "value": "Title", "duration": "1.25", "tempo": 1.5}]
            }
        },
        "scenes": {
            "Title": [
                {"kind": "color", "color": "#0102ab", "width": 32, "height": 16, "locked": true},
                {
                    "kind": "text",
                    "value": "Welkom!",
                    "width": 20,
                    "height": 10,
                    "x": -3,
                    "y": 4,
                    "speed": 25.0,
                    "angle": 90,
                    "flip_y": true,
                    "crop_left": 0.2,
                    "crop_bottom": 0.1,
                    "font_size": 9,
                    "visible": false,
                    "direction": "Rechts →",
                    "ticker": true,
                    "repeat": true,
                    "opacity": 76,
                    "tempo": 0.5
                }
            ]
        },
        "rules": {"chat": {"template": "SECRET"}},
        "channel": "SECRET",
        "token": "SECRET",
        "program": {"playlist": "SECRET"}
    }))?;
    assert_eq!(project.selected, "Show");
    assert_eq!(project.wall()?.size(), (48, 64));
    let p = &project.panels[0];
    assert_eq!(
        (p.address.as_str(), p.brightness, p.rotation),
        ("synthetic", 32, 90)
    );
    let seq = project.sequence()?;
    assert!(seq.looped());
    assert_eq!(seq.duration_ms(), 2250);
    assert_eq!(seq.items()[1].duration_ms, 1000);
    let layers = &project.scenes[&seq.items()[0].scene_id].layers;
    assert!(layers[0].locked);
    assert_eq!(layers[0].settings["color"], json!([1, 2, 171]));
    let text = &layers[1];
    assert_eq!(text.settings["text"], "Welkom!");
    assert_eq!(text.settings["direction"], "right");
    assert_eq!(text.settings["speed"], 25);
    assert_eq!(text.settings["size"], 9);
    assert_eq!(text.crop, [4, 0, 0, 1]);
    assert_eq!(text.origin, [-3, 4]);
    assert_eq!(text.tempo, 75);
    assert_eq!(text.opacity, 76);
    assert!(!text.visible && text.flip[1]);
    assert_eq!(text.angle, 90.);
    let dest = dir.0.join("converted.json");
    project.save(&dest)?;
    assert!(!fs::read_to_string(&dest)?.contains("SECRET"));
    assert!(!warnings.join("").contains("SECRET"));
    assert_eq!(Project::load(&dest)?, project);
    Ok(())
}

#[test]
fn media_links_preserve_playback_and_unused_assets_are_accessible() -> Result<()> {
    let dir = Fixture::new("media")?;
    let report = dir.import(json!({
        "selected_list":"Imported library","playlists":{"Imported library":{"items":[
            {"kind":"media","value":"snow.gif","repeat":true,"duration":8,"tempo":1.25},
            {"kind":"media","value":"fx:ALARM","duration":1},
            {"kind":"media","value":"fx:UNKNOWN"},
            {"kind":"social","value":"SECRET"},
            {"kind":"media","value":"//remote/SECRET.gif"},
            {"kind":"media","value":"movie.mp4"}
        ]}},
        "fit":"cover","assets":["snow.gif","tree.png"],
        "scenes":{"Other":[
            {"kind":"pixels","value":"SECRET"},
            {"kind":"effect","value":"HEART","width":32,"height":32}
        ]},
        "board_modes":{"alarm_first":"#abc123"}
    }))?;
    let warnings = report.warnings.join(" ");
    assert!(
        warnings.contains("cue 3")
            && warnings.contains("social counter")
            && warnings.contains("pixel art")
    );
    assert!(warnings.contains("network") && warnings.contains("format"));
    assert!(!warnings.contains("SECRET"));
    let project = report.project;
    assert_eq!(project.playlists["Imported library 2"].items.len(), 2);
    assert_eq!(project.playlist().items.len(), 2);
    let seq = project.sequence()?;
    let media = &project.scenes[&seq.items()[0].scene_id].layers[0];
    assert_eq!(media.tempo, 125);
    assert_eq!(
        media.settings,
        json!({"path": dir.0.join("snow.gif"), "fit": "cover", "repeat": true})
    );
    let alarm = &project.scenes[&seq.items()[1].scene_id].layers[0];
    assert_eq!(alarm.kind, "alarm");
    assert_eq!(alarm.settings["color"], json!([171, 193, 35]));
    let dest = dir.0.join(pixel_show::MANIFEST);
    project.save(&dest)?;
    assert_eq!(Project::load(&dest)?, project);
    Ok(())
}

#[test]
fn repeated_scene_cues_keep_independent_speeds_and_shared_media_links() -> Result<()> {
    let dir = Fixture::new("detached")?;
    let project = dir
        .import(json!({
            "selected_list": "Main", "playlists": {"Main": {"items": [
                {"kind": "scene", "value": "Animation", "tempo": 0.5},
                {"kind": "scene", "value": "Animation", "tempo": 1.5},
                {"kind": "text", "value": "Welcome", "size": 12, "speed": "42", "color": "#00ff00"}
            ]}},
            "assets": ["a.webp"], "fit": "cover",
            "scenes": {"Animation": [
                {"kind": "media", "value": "a.webp", "tempo": 2, "width": 32, "height": 16}
            ]}
        }))?
        .project;
    assert_eq!(project.playlists.len(), 1);
    let seq = project.sequence()?;
    let layers: Vec<_> = seq
        .items()
        .iter()
        .map(|cue| &project.scenes[&cue.scene_id].layers[0])
        .collect();
    assert_eq!((layers[0].tempo, layers[1].tempo), (100, 300));
    assert_eq!(layers[0].settings, layers[1].settings);
    assert_eq!(layers[0].settings["fit"], "fit");
    assert_eq!(layers[2].settings["speed"], 42);
    assert_eq!(layers[2].settings["color"], json!([0, 255, 0]));
    assert_eq!(layers[2].settings["scroll"], true);
    Ok(())
}

#[test]
fn import_offers_only_known_football_switches_without_copying_styles_or_credentials() -> Result<()>
{
    let dir = Fixture::new("football-switches")?;
    for rev in [1, 2] {
        let report = dir.import(json!({"playlist": ["fx:HEART"], "football": {
            "id": "142", "style_revision": rev, "styles": {"goal": {"template": "old design"}},
            "stages": {"corner": true, "final": false, "extra_time": "false", "private": true},
            "token": "private value"
        }}))?;
        assert_eq!(
            report.football_stages,
            [("corner".into(), true), ("final".into(), false)].into()
        );
        let saved = serde_json::to_string(&report.project)?;
        assert!(!saved.contains("old design") && !saved.contains("private value"));
        assert!(!report.project.schedule.enabled);
    }
    Ok(())
}

#[test]
fn legacy_portrait_keeps_address_and_rejects_case_insensitive_duplicates() -> Result<()> {
    let dir = Fixture::new("portrait")?;
    let mut source = json!({
        "playlist": ["fx:HEART"],
        "seconds": 5,
        "size": "64×16",
        "rotation": "90",
        "address": "ABC"
    });
    let doc = dir.import(source.clone())?.project;
    assert_eq!(doc.wall()?.size(), (16, 64));
    assert_eq!(doc.panels[0].address, "ABC");
    let seq = doc.sequence()?;
    assert_eq!(seq.duration_ms(), 5000);
    assert_eq!(doc.scenes[&seq.items()[0].scene_id].layers[0].kind, "heart");
    source["panels"] = json!([
        {"slot": 0, "size": "64×16", "address": "ABC"},
        {"slot": 1, "size": "32×32", "address": "abc"}
    ]);
    assert!(dir.import(source.clone()).is_err());
    source["panels"][1]["address"] = json!("DEF");
    assert_eq!(dir.import(source)?.project.panels.len(), 2);
    Ok(())
}

#[test]
fn legacy_effect_list_uses_global_duration_and_panel() -> Result<()> {
    let dir = Fixture::new("legacy")?;
    let project = dir
        .import(json!({
            "playlist": ["fx:PULSE", "fx:HEART", "fx:RAINBOW"], "seconds": "2.5",
            "size": "64×16", "rotation": "270", "brightness": "21"
        }))?
        .project;
    assert_eq!(project.wall()?.size(), (16, 64));
    assert_eq!(project.panels[0].brightness, 21);
    assert_eq!(project.sequence()?.duration_ms(), 7500);
    Ok(())
}

#[test]
fn unsafe_to_load_projects_fail_before_use() -> Result<()> {
    let dir = Fixture::new("invalid")?;
    assert!(import(&dir.0).is_err());
    for doc in [
        json!({}),
        json!({"playlist": [], "panels": [{"slot": 1}, {"slot": 1}]}),
        json!({"playlists": {"Main": {"items": [{"kind": "scene", "value": "Missing"}]}}}),
        json!({"playlists": {"Main": {"items": [{"kind": "playlist", "value": "Main"}]}}}),
        serde_json::to_value(Project::default())?,
    ] {
        assert!(dir.import(doc).is_err());
    }
    let path = dir.0.join("project.json");
    fs::File::create(&path)?.set_len(8 * 1024 * 1024 + 1)?;
    assert!(import(&path).is_err());
    Ok(())
}

#[test]
#[ignore = "set FAY_PYTHON_PROJECT to a local Python project with GIF cues"]
fn local_project_read_only() -> Result<()> {
    let path = std::env::var_os("FAY_PYTHON_PROJECT").expect("Set FAY_PYTHON_PROJECT");
    let path = Path::new(&path);
    let before = fs::read(path)?;
    let source: Value = serde_json::from_slice(&before)?;
    let project = import(path)?.project;
    ensure!(fs::read(path)? == before, "Source file changed");
    ensure!(
        project.selected == source["selected_list"],
        "Selection changed"
    );
    ensure!(
        project.panels[0].address == source["panels"][0]["address"],
        "Panel mapping changed"
    );
    ensure!(
        project.playlist().looped == source["playlists"][&project.selected]["loop"],
        "Loop setting changed"
    );
    let items = source["playlists"][&project.selected]["items"]
        .as_array()
        .unwrap();
    ensure!(items.len() == project.playlist().items.len() && !items.is_empty());
    for (cue, original) in project.playlist().items.iter().zip(items) {
        let Target::Scene(id) = &cue.target else {
            anyhow::bail!("Expected scene")
        };
        let layer = &project.scenes[id].layers[0];
        ensure!(layer.kind == "media" && layer.settings["repeat"] == original["repeat"]);
        ensure!(
            layer.settings["path"] == original["value"],
            "Media path changed"
        );
        ensure!(
            cue.duration_ms == original["duration"].as_u64().unwrap() * 1000,
            "Cue duration changed"
        );
    }
    let roundtrip: Project = serde_json::from_slice(&serde_json::to_vec_pretty(&project)?)?;
    ensure!(project == roundtrip, "Project changed on serialization");
    Ok(())
}
