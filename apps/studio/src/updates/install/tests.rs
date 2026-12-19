use super::*;
use tempfile::TempDir;

const STAGED: &str = ".download/release";

fn package(root: &Path, version: &[u8]) -> Result<()> {
    fs::create_dir_all(root.join("licenses/rust"))?;
    for file in files() {
        fs::create_dir_all(root.join(file).parent().unwrap())?;
        fs::write(root.join(file), version)?;
    }
    Ok(())
}

fn files() -> &'static [&'static str] {
    &[
        "licenses/rust/license.txt",
        "LICENSE",
        "THIRD_PARTY.md",
        "THIRD-PARTY.txt",
        "getting-started.md",
        PLAYER,
        EXECUTABLE,
        #[cfg(target_os = "macos")]
        "Fay Pixel Studio.app/Contents/Info.plist",
    ]
}

fn fixture() -> Result<(TempDir, PathBuf, PathBuf)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let staged = root.join(STAGED);
    package(&root, b"old")?;
    package(&staged, b"new")?;
    Ok((temp, root, staged))
}

fn check(root: &Path, expected: &[u8]) -> Result<()> {
    for file in files() {
        assert_eq!(fs::read(root.join(file))?, expected, "{file}");
    }
    Ok(())
}

fn recovery(root: &Path) -> Result<PathBuf> {
    for item in fs::read_dir(root)? {
        let item = item?;
        if item.file_name().to_string_lossy().starts_with(RECOVERY) {
            return Ok(item.path());
        }
    }
    anyhow::bail!("Recovery folder was not retained")
}

#[test]
fn original_names_and_portable_markers_are_required() -> Result<()> {
    let (_temp, root, _) = fixture()?;
    let exe = root.join(EXECUTABLE);
    assert_eq!(portable_root(&exe)?, root);
    assert!(portable_root(&root.join("renamed")).is_err());
    for name in [PLAYER, EDITOR, "licenses", "THIRD_PARTY.md"] {
        fs::rename(root.join(name), root.join("missing"))?;
        assert!(portable_root(&exe).is_err());
        fs::rename(root.join("missing"), root.join(name))?;
    }
    fs::create_dir(root.join(".fingerprint"))?;
    assert!(portable_root(&exe).is_err());
    Ok(())
}

#[test]
fn preflight_refuses_incomplete_downloads_and_reserved_folders() -> Result<()> {
    let (_temp, root, staged) = fixture()?;
    preflight(&root, &staged)?;
    fs::create_dir(root.join(LOCK))?;
    assert!(preflight(&root, &staged).is_err());
    fs::rename(root.join(LOCK), root.join(PREVIOUS))?;
    assert!(preflight(&root, &staged).is_err());
    fs::rename(root.join(PREVIOUS), root.join("other"))?;
    fs::write(staged.join(PLAYER), b"")?;
    assert!(preflight(&root, &staged).is_err());
    fs::remove_file(staged.join(PLAYER))?;
    assert!(preflight(&root, &staged).is_err());
    check(&root, b"old")
}

#[test]
fn only_managed_entries_rotate() -> Result<()> {
    let (_temp, root, staged) = fixture()?;
    for dir in ["north-pole", "profiles", "custom"] {
        fs::create_dir(root.join(dir))?;
        fs::create_dir(staged.join(dir))?;
        fs::write(root.join(dir).join("user.json"), "keep")?;
        fs::write(staged.join(dir).join("user.json"), "ignore")?;
    }
    fs::remove_file(root.join("getting-started.md"))?;
    replace(&root, &staged, |exe| {
        assert_eq!(exe, root.join(EXECUTABLE));
        check(&root, b"new")
    })?;
    let backup = root.join(PREVIOUS);
    assert!(!backup.join("getting-started.md").exists());
    assert_eq!(fs::read(backup.join(PLAYER))?, b"old");
    package(&staged, b"next")?;
    replace(&root, &staged, |_| Ok(()))?;
    check(&root, b"next")?;
    check(&backup, b"new")?;
    for dir in ["north-pole", "profiles", "custom"] {
        assert_eq!(fs::read(root.join(dir).join("user.json"))?, b"keep");
        assert_eq!(fs::read(staged.join(dir).join("user.json"))?, b"ignore");
        assert!(!backup.join(dir).exists());
    }
    assert!(!root.join(LOCK).exists());
    Ok(())
}

#[test]
fn failed_spawn_restores_prior_backup_and_entire_installation() -> Result<()> {
    let (_temp, root, staged) = fixture()?;
    replace(&root, &staged, |_| Ok(()))?;
    package(&staged, b"invalid executable")?;
    let error = apply(&root, &staged).unwrap_err();
    assert!(error.to_string().contains("Cannot restart"), "{error:#}");
    check(&staged, b"invalid executable")?;
    check(&root, b"new")?;
    check(&root.join(PREVIOUS), b"old")?;
    assert!(!root.join(LOCK).exists());
    Ok(())
}

#[test]
fn rollback_conflict_preserves_original_and_reports_recovery_location() -> Result<()> {
    let (_temp, root, staged) = fixture()?;
    let error = replace(&root, &staged, |_| {
        fs::write(staged.join(PLAYER), b"conflict")?;
        anyhow::bail!("restart failed")
    })
    .unwrap_err();
    assert!(error.to_string().contains("Rollback incomplete"));
    let workspace = recovery(&root)?;
    assert!(error.to_string().contains(&workspace.display().to_string()));
    assert!(root.join(LOCK).exists());
    assert_eq!(fs::read(workspace.join("fresh").join(PLAYER))?, b"old");
    assert_eq!(fs::read(staged.join(PLAYER))?, b"conflict");
    assert_eq!(fs::read(root.join(EXECUTABLE))?, b"old");
    Ok(())
}

#[cfg(windows)]
#[test]
fn locked_retired_file_does_not_prevent_later_updates() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let (_temp, root, staged) = fixture()?;
    replace(&root, &staged, |_| Ok(()))?;
    package(&staged, b"next")?;
    let mut locked = None;
    replace(&root, &staged, |_| {
        let retired = recovery(&root)?.join("prior").join(PLAYER);
        locked = Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(retired)?,
        );
        Ok(())
    })?;
    drop(locked);
    check(&root, b"next")?;
    check(&root.join(PREVIOUS), b"new")?;
    assert!(!root.join(LOCK).exists());
    package(&staged, b"latest")?;
    replace(&root, &staged, |_| Ok(()))?;
    check(&root, b"latest")?;
    check(&root.join(PREVIOUS), b"next")?;
    Ok(())
}

#[test]
fn reserved_name_collisions_and_invalid_staging_leave_originals_alone() -> Result<()> {
    let (_temp, root, staged) = fixture()?;
    assert!(apply(&root, &root).is_err());
    assert!(apply(&root, &root.join("licenses/../.download/release")).is_err());
    let (_other, outside, _) = fixture()?;
    assert!(apply(&root, &outside).is_err());
    for name in [LOCK, PREVIOUS] {
        let occupied = root.join(name);
        fs::create_dir(&occupied)?;
        fs::write(occupied.join("mine"), b"user")?;
        assert!(apply(&root, &staged).is_err());
        assert_eq!(fs::read(occupied.join("mine"))?, b"user");
        fs::rename(&occupied, root.join(format!("{name}.saved")))?;
    }
    fs::remove_file(staged.join("LICENSE"))?;
    assert!(apply(&root, &staged).is_err());
    check(&root, b"old")?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn refuse_links_in_installed_and_staged_paths() -> Result<()> {
    use std::os::unix::fs::symlink;
    let (_temp, root, staged) = fixture()?;
    symlink(&staged, root.join("alias"))?;
    assert!(apply(&root, &root.join("alias")).is_err());
    symlink(root.join(PLAYER), staged.join("licenses/link"))?;
    assert!(apply(&root, &staged).is_err());
    fs::remove_file(root.join(PLAYER))?;
    symlink(staged.join(PLAYER), root.join(PLAYER))?;
    assert!(portable_root(&root.join(EXECUTABLE)).is_err());
    check(&staged, b"new")?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn locked_player_rolls_back_earlier_moves() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let (_temp, root, staged) = fixture()?;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(root.join(PLAYER))?;
    let error = apply(&root, &staged).unwrap_err();
    drop(locked);
    assert!(error.to_string().contains(PLAYER), "{error:#}");
    assert!(error.to_string().contains("Cannot move"), "{error:#}");
    check(&staged, b"new")?;
    check(&root, b"old")?;
    assert!(!root.join(PREVIOUS).exists());
    assert!(!root.join(LOCK).exists());
    Ok(())
}

#[test]
fn replace_running_executable_and_relaunch() -> Result<()> {
    const PHASE: &str = "FAY_PORTABLE_INSTALL_TEST_PHASE";
    fn run(exe: &Path, phase: &str) -> Result<()> {
        let module = module_path!().split_once("::").unwrap().1;
        let output = Command::new(exe)
            .arg("--exact")
            .arg(format!("{module}::replace_running_executable_and_relaunch"))
            .env(PHASE, phase)
            .output()?;
        ensure!(output.status.success(), "{output:?}");
        Ok(())
    }

    match std::env::var(PHASE).as_deref() {
        Ok("old") => {
            let install = root()?;
            replace(&install, &install.join(STAGED), |exe| run(exe, "new"))?;
        }
        Ok("new") => {
            let install = root()?;
            assert_eq!(fs::read(install.join(PLAYER))?, b"new");
            assert_eq!(fs::read(install.join(PREVIOUS).join(PLAYER))?, b"old");
            fs::write(install.join("restarted"), b"yes")?;
        }
        _ => {
            let (_temp, install, staged) = fixture()?;
            for path in [&install, &staged] {
                fs::copy(std::env::current_exe()?, path.join(EXECUTABLE))?;
            }
            run(&install.join(EXECUTABLE), "old")?;
            assert_eq!(fs::read(install.join("restarted"))?, b"yes");
            assert!(install.join(PREVIOUS).join(EXECUTABLE).is_file());
            assert!(!install.join(LOCK).exists());
        }
    }
    Ok(())
}
