use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const BASE: &str = "https://raw.githubusercontent.com/Zeffuro/fay-pixel-community/main/library";
pub(super) const PACK_LIMIT: u64 = 32 * 1024 * 1024;

pub(super) const KINDS: [(&str, &str); 6] = [
    ("event", "calendar-title"),
    ("scene", "schedule-scene"),
    ("playlist", "playlist"),
    ("widget", "board-title"),
    ("style", "gallery-styles"),
    ("collection", "pack-all"),
];

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub tags: String,
    pub revision: u32,
    pub size: (u32, u32),
    pub sha256: String,
    pub frames: Vec<Vec<u32>>,
}

impl Entry {
    pub fn display(&self, ui: &mut super::Ui, leds: &mut crate::preview::led::Leds) {
        let frame = &self.frames[(ui.input(|s| s.time) * 4.) as usize % self.frames.len()];
        let rgb: Vec<_> = frame
            .iter()
            .map(|v| [(*v >> 16) as u8, (*v >> 8) as u8, *v as u8])
            .collect();
        super::display(ui, leds, self.size, &rgb);
    }

    pub fn valid_metadata(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 64
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && self.revision > 0
            && !self.name.trim().is_empty()
            && self.name.len() <= 128
            && !self.name.contains(char::is_control)
            && self.tags.len() <= 256
    }

    pub fn fits(&self, size: (u32, u32)) -> bool {
        self.size == size || self.kind == "style"
    }

    pub fn file(&self) -> String {
        let ext = if self.kind == "style" {
            "faystyle"
        } else {
            "faypack"
        };
        format!("{}.{ext}", self.id)
    }

    pub fn check(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            format!("{:x}", Sha256::digest(bytes)) == self.sha256,
            "Download failed verification"
        );
        Ok(())
    }

    pub fn download(self, root: &std::path::Path, merge: bool) -> Result<Download> {
        let limit = if self.kind == "style" {
            128 * 1024
        } else {
            PACK_LIMIT
        };
        let bytes = fetch(&self.file(), limit)?;
        self.check(&bytes)?;
        if self.kind == "style" {
            crate::settings::review_style(&bytes)?;
            return Ok(Download::Style(self, bytes));
        }
        let mut dialog = super::transfer::Dialog::from_library(
            self.name, merge, root, &bytes, self.size, &self.kind,
        )?;
        dialog.revision = Some((self.id, self.revision));
        Ok(Download::Review(Box::new(dialog)))
    }
}

pub(super) enum Download {
    Catalog(Vec<Entry>),
    Review(Box<super::transfer::Dialog>),
    Style(Entry, Vec<u8>),
}

fn fetch(file: &str, limit: u64) -> Result<Vec<u8>> {
    let mut response = pixel_http::https(6, 30, pixel_http::Status::ReturnAll)
        .get(format!("{BASE}/{file}"))
        .header("User-Agent", "Fay-Pixel-Studio")
        .call()?;
    ensure!(
        response.status().as_u16() == 200,
        "Library unavailable (HTTP {})",
        response.status()
    );
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

pub(super) fn parse(bytes: &[u8]) -> Result<Vec<Entry>> {
    let entries: Vec<Entry> = serde_json::from_slice(bytes)?;
    let mut seen = BTreeSet::new();
    ensure!(entries.len() <= 256, "Catalog too large");
    for e in &entries {
        let (w, h) = e.size;
        ensure!(
            e.valid_metadata()
                && seen.insert(&e.id)
                && KINDS.iter().any(|(k, _)| *k == e.kind)
                && e.sha256.len() == 64
                && e.sha256.bytes().all(|c| c.is_ascii_hexdigit())
                && (1..=256).contains(&w)
                && (1..=256).contains(&h)
                && (1..=12).contains(&e.frames.len())
                && e.frames.iter().all(|f| f.len() == (w * h) as usize),
            "Invalid library entry"
        );
    }
    Ok(entries)
}

pub(super) fn refresh() -> Result<Download> {
    Ok(Download::Catalog(parse(&fetch(
        "v1.json",
        4 * 1024 * 1024,
    )?)?))
}
