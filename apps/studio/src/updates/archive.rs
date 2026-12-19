use super::github::Package;
use anyhow::{Context, Result, ensure};
use flate2::read::GzDecoder;
use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::Path;

const LIMIT: u64 = 256 * 1024 * 1024;
const MAX_ENTRIES: usize = 512;

pub(super) fn unpack(package: &Package, bytes: &[u8], folder: &Path) -> Result<()> {
    let mut budget = LIMIT;
    if package.name.ends_with(".zip") {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
        ensure!(archive.len() <= MAX_ENTRIES, "Too many ZIP entries");
        for i in 0..archive.len() {
            let item = archive.by_index(i)?;
            ensure!(!item.is_symlink() && !item.encrypted(), "Invalid ZIP entry");
            if item.is_dir() {
                continue;
            }
            let name = std::str::from_utf8(item.name_raw())?.to_owned();
            write_file(folder, &package.folder, &name, item, &mut budget)?;
        }
    } else {
        let mut archive = tar::Archive::new(GzDecoder::new(bytes).take(LIMIT + 1024 * 1024));
        for (i, item) in archive.entries()?.enumerate() {
            ensure!(i < MAX_ENTRIES, "Too many tar entries");
            let item = item?;
            let kind = item.header().entry_type();
            if kind.is_dir() {
                continue;
            }
            ensure!(kind.is_file(), "Invalid tar entry");
            let name = String::from_utf8(item.path_bytes().into_owned())?;
            write_file(folder, &package.folder, &name, item, &mut budget)?;
        }
    }
    Ok(())
}

fn write_file(
    folder: &Path,
    prefix: &str,
    path: &str,
    file: impl Read,
    budget: &mut u64,
) -> Result<()> {
    let (parent, name) = path.split_once('/').context("Missing archive root")?;
    ensure!(
        parent == prefix && name.len() <= 512 && name.split('/').all(valid_component),
        "Invalid archive path"
    );
    if name.starts_with("north-pole/") {
        return Ok(());
    }
    let executable = matches!(
        name,
        "fay-pixel-studio" | "fay-player" | "Fay Pixel Studio.app/Contents/MacOS/fay-pixel-studio"
    );
    ensure!(
        executable
            || matches!(
                name,
                "fay-pixel-studio.exe"
                    | "fay-player.exe"
                    | "Fay Pixel Studio.app/Contents/Info.plist"
                    | "LICENSE"
                    | "THIRD_PARTY.md"
                    | "THIRD-PARTY.txt"
                    | "getting-started.md"
            )
            || name.starts_with("licenses/"),
        "Unrecognized archive entry"
    );
    let path = folder.join(name);
    fs::create_dir_all(path.parent().context("Missing directory")?)?;
    let mut out = File::create_new(&path)?;
    let written = io::copy(&mut file.take(*budget + 1), &mut out)?;
    ensure!(written <= *budget, "Unpacked files exceed update limit");
    *budget -= written;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        out.set_permissions(fs::Permissions::from_mode(0o755))?;
    }
    out.sync_all()?;
    Ok(())
}

fn valid_component(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with(['.', ' '])
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_. +()".contains(&b))
    {
        return false;
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "NUL" | "AUX" | "CON" | "PRN")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_installed_components_can_be_created_once_within_budget() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut budget = 8;
        let mut write = |path| write_file(dir.path(), "release", path, &b"test"[..], &mut budget);
        for invalid in [
            "other/LICENSE",
            "release/../LICENSE",
            "release/licenses/../../x",
            "release/licenses/CON.txt",
            "release/licenses/c:run",
            "release/licenses/..\\x",
            "release/licenses//root",
            "release/config.json",
            "release/licenses/abc. ",
        ] {
            assert!(write(invalid).is_err(), "{invalid}");
        }
        write("release/north-pole/sample.gif")?;
        assert!(!dir.path().join("north-pole").exists());
        write("release/LICENSE")?;
        assert!(write("release/LICENSE").is_err());
        write("release/licenses/abc.txt")?;
        assert!(write("release/THIRD_PARTY.md").is_err());
        Ok(())
    }
}
