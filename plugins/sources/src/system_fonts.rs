use fontdue::{Font, FontSettings};
use std::{
    collections::{BTreeMap, VecDeque},
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};
use ttf_parser::{Face, name_id};

const MAX_FILE: u64 = 48 * 1024 * 1024;
static CATALOG: LazyLock<Catalog> = LazyLock::new(discover);
type Recent = VecDeque<(usize, Option<Arc<Font>>)>;
static RECENT: Mutex<Recent> = Mutex::new(VecDeque::new());

struct Catalog {
    names: Vec<String>,
    faces: Vec<(PathBuf, u32)>,
}

pub fn names() -> &'static [String] {
    &CATALOG.names
}

pub(crate) fn load(name: &str) -> Option<Arc<Font>> {
    let id = names()
        .binary_search_by(|label| label.as_str().cmp(name))
        .ok()?;
    let mut recent = RECENT.lock().ok()?;
    let font = if let Some(pos) = recent.iter().position(|entry| entry.0 == id) {
        recent.remove(pos)?.1
    } else {
        let (path, index) = &CATALOG.faces[id];
        read_font(path)
            .and_then(|bytes| decode(&bytes, *index, name))
            .map(Arc::new)
    };
    recent.push_front((id, font.clone()));
    recent.truncate(4);
    font
}

fn decode(bytes: &[u8], index: u32, name: &str) -> Option<Font> {
    if label(bytes, index)? != name {
        return None;
    }
    let settings = FontSettings {
        collection_index: index,
        load_substitutions: false,
        ..Default::default()
    };
    std::panic::catch_unwind(|| Font::from_bytes(bytes, settings))
        .ok()?
        .ok()
}

fn label(bytes: &[u8], index: u32) -> Option<String> {
    let face = Face::parse(bytes, index).ok()?;
    let tables = face.tables();
    if tables.cmap.is_none() || (tables.glyf.is_none() && tables.cff.is_none()) {
        return None;
    }
    face.names()
        .into_iter()
        .filter(|n| {
            matches!(n.name_id, name_id::FULL_NAME | name_id::FAMILY) && n.name.len() <= 512
        })
        .filter_map(|n| {
            let value = n.to_string()?.trim().to_owned();
            if value.is_empty() || value.contains(char::is_control) {
                return None;
            }
            Some((
                (n.name_id != name_id::FULL_NAME, n.language_id != 0x409),
                value,
            ))
        })
        .min_by_key(|entry| entry.0)
        .map(|entry| entry.1)
}

fn roots() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    #[cfg(windows)]
    {
        let windows = env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        paths.push(PathBuf::from(windows).join("Fonts"));
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            paths.push(PathBuf::from(local).join("Microsoft/Windows/Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        paths.push("/System/Library/Fonts".into());
        paths.push("/Library/Fonts".into());
        if let Some(home) = env::var_os("HOME") {
            paths.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        paths.push("/usr/share/fonts".into());
        paths.push("/usr/local/share/fonts".into());
        if let Some(home) = env::var_os("HOME") {
            paths.push(PathBuf::from(&home).join(".fonts"));
            paths.push(PathBuf::from(home).join(".local/share/fonts"));
        }
        if let Some(data) = env::var_os("XDG_DATA_HOME") {
            paths.push(PathBuf::from(data).join("fonts"));
        }
    }
    paths
}

fn regular(path: &Path) -> Option<fs::Metadata> {
    let meta = path.symlink_metadata().ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return None;
        }
    }
    (!meta.is_symlink()).then_some(meta)
}

fn read_font(path: &Path) -> Option<Vec<u8>> {
    let meta = regular(path)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_FILE).then_some(bytes)
}

fn discover() -> Catalog {
    let mut queue = VecDeque::new();
    for path in roots() {
        if path.is_absolute() && !path.to_string_lossy().replace('\\', "/").starts_with("//") {
            queue.push_back((path, 0));
        }
    }
    let mut files = Vec::new();
    let mut remaining = 16384;
    while let Some((dir, depth)) = queue.pop_front() {
        if remaining == 0 || !regular(&dir).is_some_and(|meta| meta.is_dir()) {
            continue;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.take(remaining).flatten() {
            remaining -= 1;
            let path = entry.path();
            if depth < 6 && entry.file_type().is_ok_and(|ty| ty.is_dir()) {
                queue.push_back((path, depth + 1));
            } else if let Some(ext) = path.extension().and_then(|ext| ext.to_str())
                && matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "ttf" | "otf" | "ttc" | "otc"
                )
            {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    let mut labels = BTreeMap::new();
    let mut budget = 2_u64 * 1024 * 1024 * 1024;
    for path in files {
        let Some(bytes) = read_font(&path) else {
            continue;
        };
        let Some(left) = budget.checked_sub(bytes.len() as u64) else {
            break;
        };
        budget = left;
        for index in 0..ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(64) {
            if let Some(name) = label(&bytes, index) {
                labels.entry(name).or_insert_with(|| (path.clone(), index));
            }
        }
    }
    let (names, faces) = labels.into_iter().unzip();
    Catalog { names, faces }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_face_names_and_rejects_replaced_or_invalid_fonts() {
        let bytes = include_bytes!("../fonts/Tiny5.ttf");
        let name = label(bytes, 0).unwrap();
        assert!(name.contains("Tiny5"));
        assert!(decode(bytes, 0, &name).unwrap().has_glyph('A'));
        assert!(decode(bytes, 0, "another font").is_none());
        assert!(decode(b"bad font", 0, &name).is_none());
    }

    #[test]
    fn installed_faces_are_sorted_and_cached_by_name_only() {
        assert!(names().windows(2).all(|pair| pair[0] < pair[1]));
        assert!(load("../fonts/Tiny5.ttf").is_none());
        #[cfg(windows)]
        if roots()[0].join("arial.ttf").is_file() {
            let arial = load("Arial").unwrap();
            assert!(Arc::ptr_eq(&arial, &load("Arial").unwrap()));
            let (metrics, pixels) = arial.rasterize('A', 16.0);
            assert!(metrics.width > 0 && pixels.iter().any(|&v| v > 0));
            let settings = serde_json::json!({"font": "system:Arial"});
            let strip = crate::text::Strip::for_font("Wi", &settings, 16);
            let hack = crate::text::Strip::for_font("Wi", &serde_json::Value::Null, 16);
            assert_ne!(strip.mask, hack.mask);
        }
    }
}
