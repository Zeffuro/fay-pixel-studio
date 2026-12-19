use super::package;
use anyhow::{Context, Result, ensure};
use aws_lc_rs::{
    aead::{AES_256_GCM, Aad, Nonce, RandomizedNonceKey},
    pbkdf2,
};
use std::{fs::File, io::Read, num::NonZeroU32, path::Path};
use zeroize::Zeroizing;

type Buffer = Zeroizing<Vec<u8>>;

const MAGIC: &[u8; 8] = b"FAYLOCK\x01";
const SALT: usize = 16;
const NONCE: usize = 12;
const MAX_ACCOUNTS: u64 = 512 * 1024;
const MAX: u64 = package::MAX_FILE + MAX_ACCOUNTS + 64;

pub(super) fn protected(path: &Path) -> bool {
    let mut tag = [0; 8];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut tag))
        .is_ok()
        && &tag == MAGIC
}

fn derive(password: &str, salt: &[u8]) -> Result<RandomizedNonceKey> {
    let mut bytes = Zeroizing::new([0; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).unwrap(),
        salt,
        password.as_bytes(),
        bytes.as_mut(),
    );
    RandomizedNonceKey::new(&AES_256_GCM, bytes.as_ref())
        .ok()
        .context("Backup encryption unavailable")
}

pub(super) fn seal(path: &Path, password: &str, project: &[u8], accounts: &[u8]) -> Result<()> {
    ensure!(
        password.trim().chars().count() >= 12,
        "Choose a longer password"
    );
    ensure!(
        accounts.len() as u64 <= MAX_ACCOUNTS && project.len() as u64 <= package::MAX_FILE,
        "Backup too large"
    );
    let mut salt = [0; SALT];
    getrandom::fill(&mut salt)
        .ok()
        .context("Secure random unavailable")?;
    let key = derive(password, &salt)?;
    let mut body = Zeroizing::new(Vec::with_capacity(4 + accounts.len() + project.len() + 16));
    body.extend_from_slice(&(accounts.len() as u32).to_le_bytes());
    body.extend_from_slice(accounts);
    body.extend_from_slice(project);
    let nonce = key
        .seal_in_place_append_tag(Aad::from(MAGIC), &mut *body)
        .ok()
        .context("Cannot encrypt backup")?;
    let out = [MAGIC.as_slice(), &salt, nonce.as_ref(), &body].concat();
    pixel_show::atomic_write(path, &out)
}

pub(super) fn open(path: &Path, password: &str) -> Result<(Buffer, Buffer)> {
    let mut file = File::open(path)?;
    let info = file.metadata()?;
    ensure!(info.is_file() && info.len() <= MAX, "Invalid backup");
    let mut header = [0; 8 + SALT + NONCE];
    file.read_exact(&mut header)?;
    ensure!(&header[..8] == MAGIC, "Unsupported backup");
    let key = derive(password, &header[8..8 + SALT])?;
    let nonce = Nonce::try_assume_unique_for_key(&header[8 + SALT..])
        .ok()
        .context("Invalid header")?;
    let mut body = Zeroizing::new(Vec::new());
    file.take(MAX + 1).read_to_end(&mut body)?;
    ensure!(body.len() as u64 <= MAX, "Backup too large");
    let plain = key
        .open_in_place(nonce, Aad::from(MAGIC), &mut body)
        .ok()
        .context("Cannot unlock backup")?;
    let length = plain.first_chunk::<4>().context("Missing account data")?;
    let n = u32::from_le_bytes(*length) as usize;
    ensure!(
        n as u64 <= MAX_ACCOUNTS && 4 + n < plain.len(),
        "Invalid account data"
    );
    let accounts = Zeroizing::new(plain[4..4 + n].to_vec());
    let end = plain.len();
    let mut project = Zeroizing::new(body.split_off(4 + n));
    project.truncate(end - 4 - n);
    Ok((project, accounts))
}

#[test]
fn encrypted_backups_require_the_right_password_and_intact_contents() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.faypack");
    let password = "orchids across rivers";
    let token = b"fictional token";
    let doc = b"a small fictional project";
    assert!(seal(&path, "short", doc, token).is_err());
    assert!(!path.exists());
    seal(&path, password, doc, token)?;
    assert!(protected(&path));
    let bytes = std::fs::read(&path)?;
    assert!(!bytes.windows(token.len()).any(|part| part == token));
    assert!(!bytes.windows(doc.len()).any(|part| part == doc));
    let (a, b) = open(&path, password)?;
    assert_eq!(a.as_slice(), doc);
    assert_eq!(b.as_slice(), token);
    assert!(open(&path, "incorrect passphrase").is_err());
    seal(&path, password, doc, token)?;
    let mut fresh = std::fs::read(&path)?;
    assert_ne!(bytes, fresh);
    *fresh.last_mut().unwrap() ^= 1;
    std::fs::write(&path, fresh)?;
    assert!(open(&path, password).is_err());
    Ok(())
}
