use anyhow::{Context, Result, ensure};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
const EXECUTABLE: &str = "fay-pixel-studio.exe";
#[cfg(target_os = "macos")]
const EXECUTABLE: &str = "Fay Pixel Studio.app/Contents/MacOS/fay-pixel-studio";
#[cfg(not(any(windows, target_os = "macos")))]
const EXECUTABLE: &str = "fay-pixel-studio";

#[cfg(target_os = "macos")]
const EDITOR: &str = "Fay Pixel Studio.app";
#[cfg(not(target_os = "macos"))]
const EDITOR: &str = EXECUTABLE;
#[cfg(windows)]
const PLAYER: &str = "fay-player.exe";
#[cfg(not(windows))]
const PLAYER: &str = "fay-player";

const PARTS: &[&str] = &[
    "licenses",
    "LICENSE",
    "THIRD_PARTY.md",
    "THIRD-PARTY.txt",
    "getting-started.md",
    PLAYER,
    EDITOR,
];
const PREVIOUS: &str = ".fay-pixel-studio-previous";
const LOCK: &str = ".fay-pixel-studio-updating";
const RECOVERY: &str = ".fay-pixel-studio-recovery-";
const MARKER: &str = ".portable-backup";
const SIGNATURE: &[u8] = b"Fay Pixel Studio portable backup v1\n";

pub(super) fn root() -> Result<PathBuf> {
    portable_root(&std::env::current_exe()?)
}

fn portable_root(executable: &Path) -> Result<PathBuf> {
    let root = executable
        .ancestors()
        .nth(Path::new(EXECUTABLE).components().count())
        .context("Missing portable installation folder")?;
    ensure!(
        executable == root.join(EXECUTABLE),
        "Expected the original portable Studio executable"
    );
    validate_root(root)?;
    Ok(root.to_owned())
}

fn entry(path: &Path) -> Result<Option<fs::Metadata>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| path.display().to_string()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        ensure!(
            metadata.file_attributes() & REPARSE_POINT == 0,
            "Cannot update through a reparse point at {}",
            path.display()
        );
    }
    ensure!(
        metadata.is_file() || metadata.is_dir(),
        "Unexpected link or special file at {}",
        path.display()
    );
    Ok(Some(metadata))
}

fn require(path: &Path, directory: bool) -> Result<()> {
    ensure!(
        entry(path)?.is_some_and(|metadata| metadata.is_dir() == directory),
        "Missing or invalid portable package entry at {}",
        path.display()
    );
    Ok(())
}

fn validate_root(root: &Path) -> Result<()> {
    ensure!(root.is_absolute(), "Expected an absolute installation path");
    let mut path = PathBuf::new();
    for component in root.components() {
        path.push(component);
        match component {
            Component::Prefix(_) | Component::RootDir => {}
            Component::Normal(_) => require(&path, true)?,
            _ => anyhow::bail!("Invalid installation path"),
        }
    }
    ensure!(
        entry(&root.join(".fingerprint"))?.is_none() && entry(&root.join("Cargo.toml"))?.is_none(),
        "Updates are only available for portable releases"
    );
    validate_package(root, false)
}

fn validate_package(path: &Path, complete: bool) -> Result<()> {
    for &name in PARTS {
        let part = path.join(name);
        let required = complete || matches!(name, "licenses" | "THIRD_PARTY.md" | PLAYER | EDITOR);
        if required || entry(&part)?.is_some() {
            let directory = name == "licenses" || (cfg!(target_os = "macos") && name == EDITOR);
            require(&part, directory)?;
            if complete && !directory {
                ensure!(part.metadata()?.len() > 0, "Empty package file {name}");
            }
            if directory {
                validate_tree(&part)?;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        require(&path.join(EXECUTABLE), false)?;
        require(&path.join(EDITOR).join("Contents/Info.plist"), false)?;
    }
    Ok(())
}

fn validate_tree(directory: &Path) -> Result<()> {
    let mut pending = vec![directory.to_owned()];
    while let Some(folder) = pending.pop() {
        for item in fs::read_dir(folder)? {
            let path = item?.path();
            if entry(&path)?.context("Package entry disappeared")?.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

fn validate_stage(root: &Path, staged: &Path) -> Result<()> {
    let relative = staged.strip_prefix(root)?;
    let mut path = root.to_owned();
    for component in relative.components() {
        ensure!(
            matches!(component, Component::Normal(_)),
            "Invalid update staging path"
        );
        if path == root {
            let name = component.as_os_str();
            ensure!(
                !PARTS
                    .iter()
                    .chain([&PREVIOUS, &LOCK])
                    .any(|part| name.eq_ignore_ascii_case(part)),
                "Update staging overlaps an installation folder"
            );
        }
        path.push(component);
        require(&path, true)?;
    }
    ensure!(path != root, "Missing update staging folder");
    validate_package(staged, true)
}

fn has_backup(backup: &Path) -> Result<bool> {
    if entry(backup)?.is_none() {
        return Ok(false);
    }
    require(backup, true)?;
    let marker = backup.join(MARKER);
    require(&marker, false)?;
    ensure!(
        marker.metadata()?.len() == SIGNATURE.len() as u64 && fs::read(marker)? == SIGNATURE,
        "Unrecognized backup folder"
    );
    for item in fs::read_dir(backup)? {
        let name = item?.file_name();
        ensure!(
            name == MARKER || PARTS.iter().any(|part| name == *part),
            "Unexpected files in {}",
            backup.display()
        );
    }
    validate_package(backup, false)?;
    Ok(true)
}

fn move_entry(from: &Path, to: &Path) -> Result<()> {
    ensure!(
        entry(to)?.is_none(),
        "File already exists at {}",
        to.display()
    );
    fs::rename(from, to)
        .with_context(|| format!("Cannot move {} to {}", from.display(), to.display()))
}

pub(super) fn preflight(root: &Path, staged: &Path) -> Result<()> {
    validate_root(root)?;
    validate_stage(root, staged)?;
    ensure!(
        entry(&root.join(LOCK))?.is_none(),
        "An update is already in progress"
    );
    has_backup(&root.join(PREVIOUS))?;
    Ok(())
}

pub(super) fn apply(root: &Path, staged: &Path) -> Result<()> {
    replace(root, staged, |executable| {
        Command::new(executable)
            .spawn()
            .context("Cannot restart the updated Studio")?;
        Ok(())
    })
}

fn replace(root: &Path, staged: &Path, restart: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    validate_root(root)?;
    validate_stage(root, staged)?;
    let backup = root.join(PREVIOUS);
    let lock = root.join(LOCK);
    let workspace = tempfile::Builder::new().prefix(RECOVERY).tempdir_in(root)?;
    fs::create_dir(&lock).with_context(|| format!("Cannot reserve {}", lock.display()))?;
    let prior = workspace.path().join("prior");
    let fresh = workspace.path().join("fresh");
    let mut moves = Vec::new();
    let mut transfer = |from: PathBuf, to: PathBuf| -> Result<()> {
        move_entry(&from, &to)?;
        moves.push((from, to));
        Ok(())
    };
    let result: Result<()> = (|| {
        let rotate = has_backup(&backup)?;
        fs::create_dir(&fresh)?;
        fs::write(fresh.join(MARKER), SIGNATURE)?;
        if rotate {
            transfer(backup.clone(), prior)?;
        }
        transfer(fresh, backup.clone())?;
        for &name in PARTS {
            let current = root.join(name);
            if entry(&current)?.is_some() {
                transfer(current.clone(), backup.join(name))?;
            }
            transfer(staged.join(name), current)?;
        }
        restart(&root.join(EXECUTABLE))
    })();

    if let Err(error) = &result {
        let mut failures = Vec::new();
        for (from, to) in moves.into_iter().rev() {
            if let Err(failure) = move_entry(&to, &from) {
                failures.push(format!("{failure:#}"));
            }
        }
        if !failures.is_empty() {
            anyhow::bail!(
                "Rollback incomplete after {error:#}. Recovery files in {} and {}. {}",
                workspace.keep().display(),
                backup.display(),
                failures.join("\n")
            );
        }
    }
    let _ = fs::remove_dir(lock);
    result
}

#[cfg(test)]
mod tests;
