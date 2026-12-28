use super::super::package::Scope;
use super::*;
use pixel_show::Project;
use sha2::{Digest, Sha256};

fn sources() -> Result<Registry> {
    let mut reg = Registry::default();
    pixel_sources::register(&mut reg)?;
    Ok(reg)
}

#[test]
fn midnight_sequence_tracks_local_time_and_preserves_editability() -> Result<()> {
    let reg = sources()?;
    for size in [(64, 16), (32, 32)] {
        let settings = Celebration::default();
        let doc = settings.build(size, 2027);
        let seq = doc.sequence()?;
        assert_eq!(seq.duration_ms(), 4_500_000);
        let mut start = 0;
        for (i, cue) in seq.items().iter().enumerate() {
            if i == 4 {
                assert_eq!(start, MIDNIGHT);
            }
            start += cue.duration_ms;
        }
        let bytes = package::encode(&doc, &Scope::Event)?;
        let dir = tempfile::tempdir()?;
        let (doc, kind) = package::decode(&bytes, dir.path())?;
        assert_eq!(kind, Scope::Event);
        assert_eq!(doc.schedule.calendar.len(), 1);
        assert!(!doc.schedule.calendar[0].enabled);
        let mut batch = doc.compile_rows([&doc.schedule.calendar[0].cue]);
        crate::schedule::calendar::group_loops(&doc, &reg, &mut batch);
        assert_eq!(
            batch.items[6..9]
                .iter()
                .map(|c| c.duration_ms)
                .collect::<Vec<_>>(),
            [18_000, 6000, 12_000]
        );
        assert!(batch.errors.is_empty());
        assert_eq!(
            batch.items.iter().map(|cue| cue.duration_ms).sum::<u64>(),
            4_500_000
        );
        assert!(doc.inserts(batch)?.len() > 6);
        let mut preview = Preview::new(&reg, &settings, "nye", size)?;
        let mut previous = Vec::new();
        for at in [
            0,
            3_300_000,
            MIDNIGHT - 10000,
            MIDNIGHT - 1000,
            MIDNIGHT,
            MIDNIGHT + 1000,
            MIDNIGHT + 18000,
            MIDNIGHT + 61200,
        ] {
            let frame = preview.frame(at);
            assert!(
                frame.iter().filter(|&&rgb| rgb != [0; 3]).count() > 10,
                "empty at {at}"
            );
            assert_ne!(frame, previous);
            previous = frame.to_vec();
        }
    }
    Ok(())
}

#[test]
fn library_excludes_backups_and_invalid_or_tampered_downloads() -> Result<()> {
    let doc = Project::default();
    let dir = tempfile::tempdir()?;
    let bytes = package::encode(&doc, &Scope::Backup)?;
    assert!(
        transfer::Dialog::from_library("test".into(), true, dir.path(), &bytes, (64, 16), "event")
            .is_err()
    );
    let mut entry = Entry {
        id: "sample".into(),
        name: "Example".into(),
        kind: "scene".into(),
        size: (1, 1),
        frames: vec![vec![0]],
        revision: 1,
        sha256: format!("{:x}", Sha256::digest(&bytes)),
        tags: String::new(),
    };
    assert!(entry.check(b"bad").is_err());
    entry.check(&bytes)?;
    assert!(entry.fits((1, 1)));
    assert!(!entry.fits((32, 32)));
    let style = Entry {
        kind: "style".into(),
        ..entry.clone()
    };
    assert!(style.fits((32, 32)));
    for invalid in ["../other", "a/b", "https://example.com", "%2f"] {
        entry.id = invalid.into();
        assert!(catalog::parse(&serde_json::to_vec(&[&entry])?).is_err());
    }
    Ok(())
}

#[test]
#[ignore = "downloads the public Community Library"]
fn review_published_catalog() -> Result<()> {
    let root = tempfile::tempdir()?;
    let Download::Catalog(entries) = catalog::refresh()? else {
        unreachable!()
    };
    assert!(!entries.is_empty());
    for entry in entries {
        println!("Reviewing {}", entry.id);
        entry.download(root.path(), false)?;
    }
    Ok(())
}

#[test]
fn export_starter_catalog() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let dir = std::env::var_os("FAY_CATALOG_DIR")
        .map_or_else(|| scratch.path().join("catalog"), std::path::PathBuf::from);
    std::fs::create_dir(&dir)?;
    let reg = sources()?;
    let settings = Celebration::default();
    let mut entries = vec![];
    let lang = crate::I18n::new(crate::i18n::Language::English);
    for size in [(64, 16), (32, 32)] {
        for (id, kind, label) in BUILTINS {
            if id == "gold" && size != (64, 16) {
                continue;
            }
            let name = if id == "gold" {
                label.to_string()
            } else {
                lang.t(label)
            };
            let bytes = if id == "gold" {
                crate::settings::gallery_style(&name)?
            } else {
                let (doc, scope) = settings.pack(id, size, 2027);
                package::encode(&doc, &scope)?
            };
            let demo = if id == "gold" { "nye" } else { id };
            let mut preview = Preview::new(&reg, &settings, demo, size)?;
            let frames = (0..6)
                .map(|i| {
                    let ms = match demo {
                        "nye" => MIDNIGHT + 500 + i * 250,
                        "countdown" => 9000 + i * 1000,
                        _ => 1000 + i * 250,
                    };
                    preview
                        .frame(ms)
                        .iter()
                        .map(|&[r, g, b]| u32::from_be_bytes([0, r, g, b]))
                        .collect()
                })
                .collect();
            let entry = Entry {
                id: format!("{id}-{}x{}", size.0, size.1),
                name,
                kind: kind.into(),
                tags: format!("New Year · {id}"),
                revision: if matches!(id, "nye" | "finale") { 2 } else { 1 },
                size,
                sha256: format!("{:x}", Sha256::digest(&bytes)),
                frames,
            };
            std::fs::write(dir.join(entry.file()), bytes)?;
            entries.push(entry);
        }
    }
    let bytes = serde_json::to_vec(&entries)?;
    for e in catalog::parse(&bytes)? {
        let data = std::fs::read(dir.join(e.file()))?;
        e.check(&data)?;
        if e.kind == "style" {
            crate::settings::review_style(&data)?;
        } else {
            transfer::Dialog::from_library(e.name, true, scratch.path(), &data, e.size, &e.kind)?;
        }
    }
    std::fs::write(dir.join("v1.json"), bytes)?;
    Ok(())
}
