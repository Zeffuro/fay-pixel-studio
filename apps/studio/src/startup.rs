use anyhow::{Context, Result, ensure};
use directories::ProjectDirs;
use pixel_bk_light::ble::{RhythmReturn, Transfer};
use pixel_show::{Project, atomic_write};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

mod launch;
pub(crate) use launch::Launch;

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Startup {
    pub address: String,
    pub autoplay: bool,
    pub retry_limit: u8,
    pub direct_returns: std::collections::BTreeMap<String, u16>,
    pub handoff_ms: std::collections::BTreeMap<String, u16>,
    #[serde(alias = "compatible", deserialize_with = "read_transfer")]
    pub transfer: Transfer,
    pub stream: bool,
    pub raw_rgb: bool,
    pub rhythm_returns: std::collections::BTreeMap<String, RhythmReturn>,
    pub slot_delays: std::collections::BTreeMap<String, u16>,
    pub north_pole_slots: bool,
    pub panel_profiles: std::collections::BTreeMap<String, crate::devices::PanelProfile>,
    pub managed_slots: std::collections::BTreeMap<String, u8>,
}

fn read_transfer<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Transfer, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Mode(Transfer),
        Legacy(bool),
    }
    Ok(match Saved::deserialize(input)? {
        Saved::Mode(mode) => mode,
        Saved::Legacy(true) => Transfer::Compatible,
        Saved::Legacy(false) => Transfer::Auto,
    })
}

pub(crate) fn dirs() -> Result<ProjectDirs> {
    ProjectDirs::from("", "Fay", "Fay Pixel Studio Rust").context("No application data folder")
}

impl Startup {
    pub fn apply_profile(&self, doc: &mut Project, explicit: bool) -> bool {
        if let [panel] = doc.panels.as_slice()
            && !panel.address.eq_ignore_ascii_case(self.address.trim())
        {
            return false;
        }
        self.apply(doc, explicit)
    }
    pub fn memory_dir() -> Result<PathBuf> {
        Ok(dirs()?.data_local_dir().join("bk-light/slots-v1"))
    }

    pub fn capacity(&self, address: &str) -> u8 {
        self.managed_slots
            .get(&address.trim().to_ascii_uppercase())
            .copied()
            .filter(|n| (1..=10).contains(n))
            .unwrap_or_default()
    }

    pub fn rhythm_return(&self, address: &str) -> RhythmReturn {
        self.rhythm_returns
            .get(&address.trim().to_ascii_uppercase())
            .copied()
            .unwrap_or_default()
    }

    pub fn slot_delay(&self, address: &str) -> u16 {
        self.slot_delays
            .get(&address.trim().to_ascii_uppercase())
            .copied()
            .unwrap_or_default()
            .min(10_000)
    }

    pub fn same_show(&self, mut sample: Project, doc: &Project) -> bool {
        self.apply(&mut sample, false);
        sample.same_show(doc)
    }

    fn path() -> Result<PathBuf> {
        Ok(dirs()?.config_dir().join("startup.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let info = std::fs::metadata(&path)?;
        ensure!(
            info.is_file() && info.len() <= 65536,
            "Invalid startup file"
        );
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        std::fs::create_dir_all(path.parent().unwrap())?;
        let bytes = serde_json::to_vec_pretty(self)?;
        ensure!(bytes.len() <= 65536, "Panel settings too large");
        atomic_write(&path, &bytes)?;
        Ok(())
    }

    pub fn apply(&self, doc: &mut Project, explicit: bool) -> bool {
        if explicit
            || !matches!(doc.panels.as_slice(), [panel] if (panel.width,panel.height)==(64,16))
            || self.address.trim().is_empty()
        {
            return false;
        }
        doc.panels[0].address = self.address.clone();
        self.autoplay && !doc.playlist().items.is_empty()
    }
}

macro_rules! asset {
    ($file:literal) => {
        (
            $file,
            include_bytes!(concat!("../../../projects/north-pole/", $file)),
        )
    };
}

const MEDIA: &[(&str, &[u8])] = &[
    asset!("north-pole.json"),
    asset!("01 Winter Village.gif"),
    asset!("02 Midnight Sleigh.gif"),
    asset!("03 Ho Ho Ho.gif"),
    asset!("04 Skate Break.gif"),
    asset!("05 Surprise Gifts.gif"),
    asset!("06 Merry Xmas.gif"),
];

fn install(dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for (name, data) in MEDIA {
        let path = dir.join(name);
        if path.try_exists()? {
            let info = std::fs::metadata(&path)?;
            ensure!(
                info.is_file() && info.len() == data.len() as u64 && std::fs::read(&path)? == *data,
                "Modified sample file at {}. Move it before restoring North Pole.",
                path.display()
            );
        } else {
            atomic_write(&path, data)?;
        }
    }
    Ok(dir.join("north-pole.json"))
}

pub fn north_pole() -> Result<Project> {
    let path = install(&dirs()?.data_local_dir().join("samples/north-pole-v1"))?;
    Project::load(&path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eq_timing_is_local_to_one_display() {
        let mut prefs = Startup::default();
        let calibrated = RhythmReturn::Direct { delay_ms: 1900 };
        prefs.rhythm_returns.insert("ONE".into(), calibrated);
        let saved: Startup = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert_eq!(saved.rhythm_return(" one "), calibrated);
        assert_eq!(saved.rhythm_return("two"), RhythmReturn::Standard);
        assert_eq!(saved.rhythm_return(""), RhythmReturn::Standard);
    }
    #[test]
    fn legacy_write_settings_keep_their_meaning() {
        for (saved, mode) in [
            (r#"{"compatible":true}"#, Transfer::Compatible),
            (r#"{"compatible":false}"#, Transfer::Auto),
            (r#"{"transfer":"confirmed"}"#, Transfer::Confirmed),
            ("{}", Transfer::Auto),
        ] {
            let prefs: Startup = serde_json::from_str(saved).unwrap();
            assert_eq!(prefs.transfer, mode);
            let roundtrip: Startup =
                serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
            assert_eq!(roundtrip.transfer, mode);
        }
    }

    #[test]
    fn only_the_default_show_can_start_automatically() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("fay-north-pole-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let mut sample = Project::load(&install(&dir)?)?;
        assert_eq!(sample.sequence()?.duration_ms(), 48_000);
        assert!(sample.sequence()?.looped());
        assert_eq!(sample.sequence()?.items().len(), 6);
        for scene in sample.scenes.values() {
            assert!(Path::new(scene.layers[0].settings["path"].as_str().unwrap()).is_file());
        }
        let mut options = Startup {
            autoplay: true,
            ..Default::default()
        };
        assert!(!options.apply(&mut sample, false));
        options.address = "local-test".into();
        assert!(!options.apply_profile(&mut sample, false));
        assert!(!options.apply(&mut sample, true));
        assert!(sample.panels[0].address.is_empty());
        assert!(options.apply(&mut sample, false));
        assert!(options.apply_profile(&mut sample, false));
        assert_eq!(sample.panels[0].address, "local-test");
        let original = Project::load(&install(&dir)?)?;
        assert!(options.same_show(original.clone(), &sample));
        sample.scene_order = sample.scenes.keys().rev().cloned().collect();
        assert!(options.same_show(original.clone(), &sample));
        sample.panels[0].brightness = 51;
        assert!(!options.same_show(original.clone(), &sample));
        sample.panels[0].brightness = 50;
        sample.playlist_mut().items.swap(0, 1);
        assert!(!options.same_show(original.clone(), &sample));
        sample.playlist_mut().items.swap(0, 1);
        options.address = "different-panel".into();
        assert!(!options.apply_profile(&mut sample, false));
        assert_eq!(sample.panels[0].address, "local-test");
        assert!(!options.same_show(original, &sample));
        options.autoplay = false;
        assert!(!options.apply(&mut sample, false));
        let path = install(&dir)?;
        std::fs::write(&path, "user edits")?;
        assert!(install(&dir).is_err());
        assert_eq!(std::fs::read_to_string(path)?, "user edits");
        for (name, _) in MEDIA {
            std::fs::remove_file(dir.join(name))?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
