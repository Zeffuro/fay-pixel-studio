use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, Weak},
    thread,
    time::Duration,
};

const LIMIT: u64 = 64 * 1024;
type Text = Mutex<Arc<str>>;
static FILES: LazyLock<Mutex<HashMap<PathBuf, Weak<Text>>>> = LazyLock::new(Mutex::default);

pub(super) struct WatchedFile(Arc<Text>);

impl WatchedFile {
    pub(super) fn open(path: &str) -> Result<Self> {
        let path = local_path(path)?;
        if let Some(text) = FILES.lock().unwrap().get(&path).and_then(Weak::upgrade) {
            return Ok(Self(text));
        }
        let initial = match read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.into()),
        };
        let mut files = FILES.lock().unwrap();
        if let Some(text) = files.get(&path).and_then(Weak::upgrade) {
            return Ok(Self(text));
        }
        if files.is_empty() {
            thread::Builder::new()
                .name("text files".into())
                .spawn(poll)?;
        }
        let text = Arc::new(Mutex::new(Arc::from(initial)));
        files.insert(path, Arc::downgrade(&text));
        Ok(Self(text))
    }

    pub(super) fn value(&self) -> Arc<str> {
        self.0.lock().unwrap().clone()
    }
}

fn poll() {
    loop {
        thread::sleep(Duration::from_millis(400));
        let snapshot = {
            let mut files = FILES.lock().unwrap();
            files.retain(|_, text| text.strong_count() > 0);
            if files.is_empty() {
                return;
            }
            files.clone()
        };
        for (path, weak) in snapshot {
            if let Some(text) = weak.upgrade()
                && let Ok(next) = read(&path)
            {
                let mut current = text.lock().unwrap();
                if current.as_ref() != next {
                    *current = Arc::from(next);
                }
            }
        }
    }
}

pub fn read_text_file(raw: &str) -> Result<String> {
    Ok(read(&local_path(raw)?)?)
}

fn local_path(raw: &str) -> Result<PathBuf> {
    ensure!(
        !raw.replace('\\', "/").starts_with("//") && !raw.contains('\0'),
        "Expected a local path"
    );
    let path = Path::new(raw);
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("txt")),
        "Expected a .txt file"
    );
    #[cfg(windows)]
    for component in path.components() {
        if let std::path::Component::Normal(part) = component {
            let name = part.to_string_lossy().to_uppercase();
            let stem = name.split('.').next().unwrap().trim_end();
            let device = matches!(stem, "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$")
                || ["COM", "LPT"].iter().any(|prefix| {
                    stem.strip_prefix(prefix).is_some_and(|n| {
                        matches!(n, "¹" | "²" | "³")
                            || (n.len() == 1 && n.as_bytes()[0].is_ascii_digit())
                    })
                });
            ensure!(!device && !name.contains(':'), "Expected a local file");
        }
    }
    let path = std::path::absolute(path)?;
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_))),
        "Expected a local drive"
    );
    Ok(path)
}

fn read(path: &Path) -> io::Result<String> {
    #[cfg(windows)]
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        use std::os::windows::fs::MetadataExt;
        if fs::symlink_metadata(part)?.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Cannot watch a reparse point"));
        }
    }
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    let mut value = String::new();
    file.take(LIMIT + 1).read_to_string(&mut value)?;
    if value.len() as u64 > LIMIT {
        return Err(io::Error::other("Text exceeds 64 KiB"));
    }
    Ok(value
        .strip_prefix('\u{feff}')
        .unwrap_or(&value)
        .trim_end()
        .chars()
        .take(300)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Instant, SystemTime};

    fn fixture() -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pixel-text-{}-{stamp}.txt", std::process::id()))
    }

    fn wait_for(condition: impl Fn() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn shares_watches_follows_replacements_and_releases_paths() -> Result<()> {
        let path = fixture();
        let raw = path.to_str().unwrap();
        let first = WatchedFile::open(raw)?;
        let second = WatchedFile::open(raw)?;
        assert!(Arc::ptr_eq(&first.0, &second.0));
        assert!(first.value().is_empty());
        fs::write(&path, "\u{feff}hello\r\n")?;
        wait_for(|| first.value().as_ref() == "hello");
        drop(first);
        fs::remove_file(&path)?;
        thread::sleep(Duration::from_millis(500));
        assert_eq!(second.value().as_ref(), "hello");
        fs::write(&path, [0xff])?;
        thread::sleep(Duration::from_millis(500));
        assert_eq!(second.value().as_ref(), "hello");
        let replacement = path.with_extension("tmp");
        fs::write(&replacement, "é".repeat(301))?;
        fs::rename(&replacement, &path)?;
        wait_for(|| second.value().as_ref() == "é".repeat(300));
        drop(second);
        wait_for(|| !FILES.lock().unwrap().contains_key(&path));
        fs::remove_file(path)?;
        Ok(())
    }

    #[test]
    fn rejects_invalid_paths_and_content() -> Result<()> {
        for raw in [
            r"\\server\share\a.txt",
            "//server/a.txt",
            r"\\.\pipe\a.txt",
            "a.log",
        ] {
            assert!(local_path(raw).is_err());
        }
        #[cfg(windows)]
        for raw in ["NUL.txt", "com1.txt", "foo:bar.txt"] {
            assert!(local_path(raw).is_err());
        }
        let path = fixture();
        let raw = path.to_str().unwrap();
        fs::create_dir(&path)?;
        assert!(WatchedFile::open(raw).is_err());
        fs::remove_dir(&path)?;
        fs::write(&path, [0xff])?;
        assert!(WatchedFile::open(raw).is_err());
        fs::write(&path, vec![b'x'; LIMIT as usize + 1])?;
        assert!(WatchedFile::open(raw).is_err());
        fs::remove_file(path)?;
        Ok(())
    }
}
