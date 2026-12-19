use crate::social::Options;
use anyhow::{Context, Result, ensure};
use pixel_stream::{
    Provider,
    accounts::{Migration, Saved},
    social::{Profile, vault::Account},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};
use zeroize::{Zeroize, Zeroizing};

const MAX_BYTES: usize = 512 * 1024;
const INVALID: &str = "Invalid saved account";
const UNAVAILABLE: &str = "Saved account unavailable";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    raw: String,
    profile: Option<Profile>,
}

impl Drop for Record {
    fn drop(&mut self) {
        self.raw.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    version: u8,
    client: String,
    records: [Option<Record>; 8],
}

// The order is part of the backup format. Only local constants select filenames and services.
fn slots(client: &str) -> [Saved<'_>; 8] {
    [
        Saved::Twitch(client),
        Saved::Alert(Provider::Tipeee),
        Saved::Alert(Provider::StreamElements),
        Saved::Alert(Provider::Streamlabs),
        Saved::Alert(Provider::YouTube),
        Saved::Counter(Account::Instagram),
        Saved::Counter(Account::TikTok),
        Saved::Counter(Account::SocialBlade),
    ]
}

trait Vault {
    fn read(&self, slot: Saved<'_>) -> io::Result<Option<String>>;
    fn insert(&self, slot: Saved<'_>, raw: &str) -> bool;
    fn rollback(&self, slot: Saved<'_>, raw: &str) -> bool;
}

impl Vault for Migration {
    fn read(&self, slot: Saved<'_>) -> io::Result<Option<String>> {
        self.read(slot)
    }
    fn insert(&self, slot: Saved<'_>, raw: &str) -> bool {
        self.insert(slot, raw)
    }
    fn rollback(&self, slot: Saved<'_>, raw: &str) -> bool {
        self.rollback(slot, raw)
    }
}

fn marker_exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) => {
            ensure!(meta.is_file() && meta.len() <= 128, INVALID);
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(_) => anyhow::bail!(UNAVAILABLE),
    }
}

pub(super) fn collect(social: &Options) -> Result<Zeroizing<Vec<u8>>> {
    export(
        crate::startup::dirs()?.config_dir(),
        &Migration::begin()?,
        social,
    )
}

fn export(dir: &Path, vault: &impl Vault, social: &Options) -> Result<Zeroizing<Vec<u8>>> {
    let mut bundle = Bundle {
        version: 1,
        client: String::new(),
        records: Default::default(),
    };
    for (index, slot) in slots("").into_iter().enumerate() {
        let path = dir.join(slot.marker().context(INVALID)?);
        if !marker_exists(&path)? {
            continue;
        }
        let mut marker = String::new();
        fs::File::open(path)?
            .take(129)
            .read_to_string(&mut marker)?;
        let slot = if matches!(slot, Saved::Twitch(_)) {
            ensure!(pixel_stream::valid_client(&marker), INVALID);
            bundle.client = marker;
            Saved::Twitch(&bundle.client)
        } else {
            ensure!(marker == "1", INVALID);
            slot
        };
        let mut record = Record {
            raw: vault.read(slot)?.context(UNAVAILABLE)?,
            profile: None,
        };
        ensure!(
            record.raw.len() <= 32768 && slot.valid(&record.raw),
            INVALID
        );
        if let Saved::Counter(service) = slot {
            let (id, credentials) = service.saved_login(&record.raw).context(INVALID)?;
            record.profile = social
                .saved_profile(service, id)
                .filter(|profile| profile.validate(&credentials).is_ok());
        }
        bundle.records[index] = Some(record);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_BYTES));
    serde_json::to_writer(&mut *bytes, &bundle)?;
    ensure!(bytes.len() <= MAX_BYTES, INVALID);
    Ok(bytes)
}

pub(super) fn restore(bytes: &[u8], social: &mut Options) -> Result<usize> {
    import(
        bytes,
        crate::startup::dirs()?.config_dir(),
        &Migration::begin()?,
        social,
    )
}

fn import(bytes: &[u8], dir: &Path, vault: &impl Vault, social: &mut Options) -> Result<usize> {
    ensure!(bytes.len() <= MAX_BYTES, INVALID);
    let bundle: Bundle = serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(
        bundle.version == 1 && bundle.records[0].is_none() == bundle.client.is_empty(),
        INVALID
    );
    let mut pending = Vec::new();
    let mut updated = social.clone();
    for (slot, record) in slots(&bundle.client).into_iter().zip(&bundle.records) {
        let Some(record) = record else { continue };
        ensure!(
            record.raw.len() <= 32768 && slot.valid(&record.raw),
            INVALID
        );
        let login = if let Some(profile) = &record.profile {
            let Saved::Counter(service) = slot else {
                anyhow::bail!(INVALID)
            };
            let (id, credentials) = service.saved_login(&record.raw).context(INVALID)?;
            ensure!(
                Account::for_source(profile.platform, profile.source) == Some(service)
                    && profile.normalized() == *profile
                    && profile.validate(&credentials).is_ok(),
                INVALID
            );
            Some((profile, id))
        } else {
            None
        };
        let path = dir.join(slot.marker().context(INVALID)?);
        if marker_exists(&path)? || vault.read(slot)?.map(Zeroizing::new).is_some() {
            continue;
        }
        if let Some((profile, id)) = login {
            updated.restore_profile(profile.clone(), id);
        }
        pending.push((slot, record.raw.as_str(), path));
    }

    for (i, (slot, raw, path)) in pending.iter().enumerate() {
        let action = || -> Result<()> {
            fs::create_dir_all(dir)?;
            let mut marker = tempfile::NamedTempFile::new_in(dir)?;
            marker.write_all(match slot {
                Saved::Twitch(client) => client.as_bytes(),
                _ => b"1",
            })?;
            ensure!(vault.insert(*slot, raw), UNAVAILABLE);
            if marker.persist_noclobber(path).is_err() {
                ensure!(vault.rollback(*slot, raw), "Unable to undo account restore");
                anyhow::bail!(UNAVAILABLE);
            }
            Ok(())
        };
        if let Err(error) = action() {
            let mut undone = true;
            for (slot, raw, path) in pending[..i].iter().rev() {
                undone &= vault.rollback(*slot, raw) && fs::remove_file(path).is_ok();
            }
            ensure!(undone, "Unable to undo account restore");
            return Err(error);
        }
    }
    *social = updated;
    Ok(pending.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixel_stream::social::{Platform, Source};
    use std::{cell::RefCell, collections::HashMap};

    #[derive(Default)]
    struct Fake {
        values: RefCell<HashMap<&'static str, String>>,
        fail: Option<&'static str>,
        locked: bool,
    }

    impl Vault for Fake {
        fn read(&self, slot: Saved<'_>) -> io::Result<Option<String>> {
            if self.locked {
                return Err(io::Error::other("Locked"));
            }
            Ok(self.values.borrow().get(slot.marker().unwrap()).cloned())
        }
        fn insert(&self, slot: Saved<'_>, raw: &str) -> bool {
            self.fail != slot.marker()
                && self
                    .values
                    .borrow_mut()
                    .insert(slot.marker().unwrap(), raw.into())
                    .is_none()
        }
        fn rollback(&self, slot: Saved<'_>, raw: &str) -> bool {
            self.values
                .borrow_mut()
                .remove(slot.marker().unwrap())
                .as_deref()
                == Some(raw)
        }
    }

    fn fixture() -> Result<Zeroizing<Vec<u8>>> {
        let dir = tempfile::tempdir()?;
        let source = Fake::default();
        for (slot, raw) in slots("Demo1").into_iter().zip([
            r#"{"access_token":"sample","refresh_token":"renew"}"#,
            r#"{"key":"sample"}"#,
            r#"{"room":"abc123","token":"sample","type":"apikey"}"#,
            r#"{"socket_token":"sample"}"#,
            r#"{"video":"demo_vid123","api_key":"sample"}"#,
            r#"{"client":"","id":1,"service":"Instagram","token":"sample"}"#,
            r#"{"client":"","id":2,"service":"TikTok","token":"sample"}"#,
            r#"{"client":"app","id":3,"service":"SocialBlade","token":"sample"}"#,
        ]) {
            let marker = if let Saved::Twitch(client) = slot {
                client
            } else {
                "1"
            };
            fs::write(dir.path().join(slot.marker().unwrap()), marker)?;
            assert!(source.insert(slot, raw));
        }
        let mut social = Options::default();
        let mut profile = Profile::new(Platform::Instagram);
        profile.source = Source::Official;
        profile.account = "123456".into();
        social.restore_profile(profile, 1);
        export(dir.path(), &source, &social)
    }

    #[test]
    fn remembered_accounts_keep_references_and_skip_occupied_slots() -> Result<()> {
        let bytes = fixture()?;
        let target = tempfile::tempdir()?;
        let dir = target.path();
        let vault = Fake::default();
        let mut social = Options::default();
        assert_eq!(import(&bytes, dir, &vault, &mut social)?, 8);
        assert!(social.saved_profile(Account::Instagram, 1).is_some());
        assert!(social.saved_profile(Account::Instagram, 3).is_none());
        assert!(!serde_json::to_string(&social)?.contains("sample"));
        assert_eq!(fs::read_to_string(dir.join("twitch-client"))?, "Demo1");
        assert_eq!(import(&bytes, dir, &vault, &mut social)?, 0);
        assert!(export(dir, &vault, &social)?.as_slice() == bytes.as_slice());

        let other = tempfile::tempdir()?;
        fs::write(other.path().join("twitch-client"), "Existing")?;
        let vault = Fake::default();
        assert!(vault.insert(Saved::Alert(Provider::Tipeee), "existing"));
        assert_eq!(import(&bytes, other.path(), &vault, &mut social)?, 6);
        assert_eq!(
            fs::read_to_string(other.path().join("twitch-client"))?,
            "Existing"
        );
        assert!(vault.values.borrow()["tipeee-login"] == "existing");
        assert!(!other.path().join("tipeee-login").exists());
        Ok(())
    }

    #[test]
    fn failure_rolls_back_markers_and_credentials_without_linking_social() -> Result<()> {
        let bytes = fixture()?;
        let target = tempfile::tempdir()?;
        for vault in [
            Fake {
                fail: Some("counter-SocialBlade"),
                ..Default::default()
            },
            Fake {
                locked: true,
                ..Default::default()
            },
        ] {
            let mut social = Options::default();
            assert!(import(&bytes, target.path(), &vault, &mut social).is_err());
            assert_eq!(social, Options::default());
            assert!(vault.values.borrow().is_empty());
            assert_eq!(fs::read_dir(target.path())?.count(), 0);
        }
        Ok(())
    }

    #[test]
    fn malformed_imports_never_write_or_report_account_values() -> Result<()> {
        let bytes = fixture()?;
        let target = tempfile::tempdir()?;
        let vault = Fake::default();
        for (path, value) in [
            ("/client", "../bad"),
            (
                "/records/4/raw",
                r#"{"video":"demo_vid123","api_key":"ya29.sample"}"#,
            ),
            ("/records/5/profile/account", "file:///sample"),
            ("/records/7/raw", "sample"),
        ] {
            let mut bundle: serde_json::Value = serde_json::from_slice(&bytes)?;
            *bundle.pointer_mut(path).unwrap() = value.into();
            let error = import(
                &serde_json::to_vec(&bundle)?,
                target.path(),
                &vault,
                &mut Options::default(),
            )
            .unwrap_err();
            assert!(!error.to_string().contains("sample"));
            assert!(vault.values.borrow().is_empty());
        }
        fs::write(target.path().join("twitch-client"), "../bad")?;
        assert!(export(target.path(), &vault, &Options::default()).is_err());
        Ok(())
    }
}
