use super::*;

const START: i64 = 1_798_000_000;

fn setup() -> Result<(tempfile::TempDir, Profiles)> {
    let dir = tempfile::tempdir()?;
    let mut profiles = Profiles::acquire(dir.path().into(), true)?.unwrap();
    profiles.managed = true;
    Ok((dir, profiles))
}

#[test]
fn saves_keep_previous_versions_and_restore_without_touching_live_profile() -> Result<()> {
    let (dir, mut profiles) = setup()?;
    let file = dir.path().join("original.png");
    let mut original = Project::default();
    original.add_media(&file);
    original.schedule.enabled = true;
    original.schedule.startup = true;
    original.schedule.football.enabled = true;
    profiles.save_at(&original, START)?;
    let history = profiles.path(0)?.with_extension("backups");
    assert!(!history.exists());
    let latest = Project::default();
    profiles.save_at(&latest, START + 1)?;
    let mut dialog = Dialog::default();
    dialog.select(&profiles, 0);
    assert_eq!(dialog.stamps, [START + 1]);
    assert_eq!(dialog.preview.as_deref(), Some(&original));
    assert!(!dialog.valid(&profiles));
    dialog.name = " DEFAULT ".into();
    assert!(dialog.restore(&mut profiles).is_err());
    dialog.name = "Recovered".into();
    dialog.restore(&mut profiles)?;
    assert_eq!(profiles.title(), "Default");
    assert_eq!(profiles.current(&Default::default())?, latest);
    drop(profiles);
    let mut profiles = Profiles::acquire(dir.path().into(), true)?.unwrap();
    assert_eq!(profiles.title(), "Default");
    crate::schedule::disarm(&mut original);
    assert_eq!(profiles.select(1, &Default::default())?, original);
    assert_eq!(profiles.title(), "Recovered");
    assert!(!file.exists());
    Ok(())
}

fn edit(brightness: u8) -> Project {
    let mut doc = Project::default();
    doc.panels[0].brightness = brightness;
    doc
}

#[test]
fn snapshots_include_only_project_fields_and_leave_linked_files_in_place() -> Result<()> {
    let (dir, mut profiles) = setup()?;
    let media = dir.path().join("art.png");
    fs::write(&media, b"private content")?;
    let mut doc = Project::default();
    doc.add_media(&media);
    let mut fields = serde_json::to_value(&doc)?;
    fields["accounts"] = serde_json::json!({"token":"private credential"});
    fs::write(profiles.path(0)?, serde_json::to_vec(&fields)?)?;
    profiles.save_at(&edit(9), START)?;
    let history = profiles.path(0)?.with_extension("backups");
    let backup = version_path(&history, START);
    assert_eq!(Project::load(&backup)?, doc);
    assert_eq!(fs::read_dir(&history)?.count(), 1);
    let saved = fs::read_to_string(backup)?;
    assert!(!saved.contains("private content") && !saved.contains("private credential"));
    assert_eq!(fs::read(media)?, b"private content");
    Ok(())
}

#[test]
fn throttle_and_opt_out_survive_restart_and_apply_per_profile() -> Result<()> {
    let (dir, mut profiles) = setup()?;
    profiles.save_at(&edit(1), START)?;
    profiles.save_at(&edit(2), START)?;
    profiles.create("Other".into(), &edit(3))?;
    profiles.save_at(&edit(4), START)?;
    drop(profiles);
    let mut profiles = Profiles::acquire(dir.path().into(), true)?.unwrap();
    profiles.select(0, &Default::default())?;
    let history = profiles.path(0)?.with_extension("backups");
    let other = profiles.path(1)?.with_extension("backups");
    profiles.save_at(&edit(5), START + INTERVAL - 1)?;
    assert_eq!(versions(&history)?, [START]);
    assert_eq!(Project::load(&version_path(&other, START))?, edit(3));
    profiles.save_at(&edit(6), START + INTERVAL)?;
    assert_eq!(versions(&history)?, [START + INTERVAL, START]);
    assert_eq!(
        Project::load(&version_path(&history, START + INTERVAL))?,
        edit(5)
    );
    profiles.enable_backups(false)?;
    drop(profiles);
    let mut profiles = Profiles::acquire(dir.path().into(), true)?.unwrap();
    profiles.save_at(&edit(7), START + 2 * INTERVAL)?;
    assert_eq!(versions(&history)?.len(), 2);
    assert_eq!(profiles.current(&Default::default())?, edit(7));
    profiles.enable_backups(true)?;
    profiles.save_at(&edit(8), START + 2 * INTERVAL)?;
    assert_eq!(versions(&history)?.len(), 3);
    Ok(())
}

#[test]
fn retention_only_replaces_old_versions_after_a_successful_save_and_backup() -> Result<()> {
    let (_dir, mut profiles) = setup()?;
    let path = profiles.path(0)?;
    let history = path.with_extension("backups");
    profiles.save_at(&edit(0), START)?;
    for n in 1..=KEEP {
        profiles.save_at(&edit(n as u8), START + n as i64 * INTERVAL)?;
    }
    let unrelated = history.join("custom.pixelproject");
    fs::write(&unrelated, b"private")?;
    let old = versions(&history)?;
    let now = START + (KEEP + 1) as i64 * INTERVAL;
    let mut blocker = path.clone();
    blocker.add_extension(format!("{}.tmp", std::process::id()));
    fs::write(&blocker, b"busy")?;
    assert!(profiles.save_at(&edit(20), now).is_err());
    assert_eq!(versions(&history)?, old);
    assert_eq!(Project::load(&path)?, edit(KEEP as u8));
    fs::remove_file(blocker)?;

    let collision = version_path(&history, now);
    fs::create_dir(&collision)?;
    profiles.save_at(&edit(21), now)?;
    assert_eq!(Project::load(&path)?, edit(21));
    assert!(profiles.backup_error.is_some());
    assert_eq!(versions(&history)?, old);
    assert!(collision.is_dir());

    profiles.save_at(&edit(22), now + 1)?;
    assert!(profiles.backup_error.is_none());
    assert_eq!(versions(&history)?.len(), KEEP);
    assert_eq!(Project::load(&version_path(&history, now + 1))?, edit(21));
    assert!(!version_path(&history, START + INTERVAL).exists());
    assert_eq!(fs::read(unrelated)?, b"private");
    Ok(())
}

#[test]
fn corrupted_profile_can_be_recovered_and_damaged_or_changed_previews_are_rejected() -> Result<()> {
    let (dir, mut profiles) = setup()?;
    let path = profiles.path(0)?;
    let history = path.with_extension("backups");
    profiles.save_at(&edit(1), START)?;
    profiles.save_at(&edit(2), START)?;
    profiles.save_at(&edit(3), START + INTERVAL)?;
    fs::write(version_path(&history, START + INTERVAL), b"corrupt")?;
    fs::write(&path, b"unreadable")?;
    drop(profiles);
    let mut profiles = Profiles::acquire(dir.path().into(), true)?.unwrap();
    assert!(profiles.current(&Default::default()).is_err());
    assert!(!profiles.managed);
    let mut dialog = Dialog::default();
    dialog.select(&profiles, 0);
    dialog.name = "Recovered".into();
    assert!(!dialog.error.is_empty());
    assert!(dialog.restore(&mut profiles).is_err());
    dialog.load(&profiles, 1);
    assert_eq!(dialog.preview.as_deref(), Some(&edit(1)));
    edit(4).save(&version_path(&history, START))?;
    assert!(dialog.restore(&mut profiles).is_err());
    assert!(!profiles.path(1)?.exists());
    dialog.load(&profiles, 1);
    dialog.restore(&mut profiles)?;
    assert_eq!(profiles.catalog.active, 0);
    assert_eq!(fs::read(path)?, b"unreadable");
    assert_eq!(Project::load(&profiles.path(1)?)?, edit(4));
    Ok(())
}

#[test]
fn catalog_failures_stale_ownership_and_orphaned_files_cannot_overwrite_profiles() -> Result<()> {
    let (dir, mut profiles) = setup()?;
    profiles.save_at(&edit(1), START)?;
    profiles.save_at(&edit(2), START)?;
    let mut dialog = Dialog::default();
    dialog.select(&profiles, 0);
    dialog.name = "Recovered".into();
    let mut no_lock = Profiles::read(dir.path().into())?;
    assert!(dialog.restore(&mut no_lock).is_err());
    assert!(no_lock.enable_backups(false).is_err());
    let orphan = profiles.path(1)?;
    fs::write(&orphan, b"private")?;
    assert!(save_new(&edit(0), &orphan).is_err());
    let archived = profiles.path(2)?.with_extension("backups");
    fs::create_dir(&archived)?;
    let index = dir.path().join("profiles.json");
    let mut blocker = index.clone();
    blocker.add_extension(format!("{}.tmp", std::process::id()));
    fs::write(&blocker, b"busy")?;
    assert!(dialog.restore(&mut profiles).is_err());
    assert!(!profiles.path(3)?.exists());
    assert!(!profiles.catalog.backups_disabled);
    assert!(profiles.enable_backups(false).is_err());
    assert!(!profiles.catalog.backups_disabled);
    fs::remove_file(blocker)?;
    dialog.restore(&mut profiles)?;
    assert_eq!(profiles.catalog.ids, [0, 3]);
    assert_eq!(fs::read(orphan)?, b"private");
    assert!(archived.is_dir());
    let mut changed = profiles.catalog.clone();
    changed.names[0] = "Changed".into();
    let bytes = serde_json::to_vec(&changed)?;
    fs::write(&index, &bytes)?;
    dialog.name = "Next".into();
    assert!(dialog.restore(&mut profiles).is_err());
    assert_eq!(fs::read(&index)?, bytes);
    assert!(!profiles.path(4)?.exists());
    Ok(())
}
