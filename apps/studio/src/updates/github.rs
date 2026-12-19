use anyhow::{Context, Result, bail, ensure};
use pixel_http::{Status, https};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use url::Url;

pub(super) const RELEASES: &str = "https://github.com/Zeffuro/fay-pixel-studio/releases";
const API: &str = "https://api.github.com/repos/Zeffuro/fay-pixel-studio/releases";
const USER_AGENT: &str = concat!("Fay-Pixel-Studio/", env!("CARGO_PKG_VERSION"));
const MAX_BYTES: u64 = 96 * 1024 * 1024;

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) struct Release {
    pub version: Version,
    pub preview: bool,
    pub package: Option<Package>,
}

#[derive(Clone, Debug)]
pub(super) struct Package {
    pub folder: String,
    pub size: u64,
    pub name: String,
    digest: String,
}

impl Release {
    pub fn notes(&self) -> String {
        format!("{RELEASES}/tag/v{}", self.version)
    }
}

fn package(assets: Vec<Asset>, target: &str, version: &Version) -> Option<Package> {
    let ext = match target {
        "x86_64-pc-windows-msvc" => "zip",
        "x86_64-unknown-linux-gnu" | "x86_64-apple-darwin" | "aarch64-apple-darwin" => "tar.gz",
        _ => return None,
    };
    let folder = format!("fay-pixel-studio-{version}-{target}");
    let name = format!("{folder}.{ext}");
    let mut matching = assets.into_iter().filter(|a| a.name == name);
    let asset = matching.next()?;
    if matching.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_BYTES).contains(&asset.size)
    {
        return None;
    }
    let digest = asset.digest?.strip_prefix("sha256:")?.to_owned();
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Package {
        folder,
        size: asset.size,
        name,
        digest,
    })
}

fn select(
    entries: Vec<Entry>,
    installed: &Version,
    previews: bool,
    target: &str,
) -> Option<Release> {
    entries
        .into_iter()
        .filter_map(|entry| {
            let version = Version::parse(entry.tag_name.strip_prefix('v')?).ok()?;
            let preview = entry.prerelease || !version.pre.is_empty();
            if entry.draft
                || (!previews && preview)
                || !version.build.is_empty()
                || !version.cmp_precedence(installed).is_gt()
            {
                return None;
            }
            let package = package(entry.assets, target, &version);
            Some(Release {
                version,
                preview,
                package,
            })
        })
        .max_by(|a, b| a.version.cmp_precedence(&b.version))
}

fn fetch(endpoint: &str) -> Result<Vec<u8>> {
    let mut response = https(6, 20, Status::ReturnAll)
        .get(endpoint)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .call()?;
    ensure!(
        response.status().as_u16() == 200,
        "GitHub returned {}",
        response.status()
    );
    Ok(response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()?)
}

pub(super) fn check(previews: bool) -> Result<Option<Release>> {
    let installed = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let entries: Vec<Entry> = serde_json::from_slice(&fetch(&format!("{API}?per_page=30"))?)?;
    let need_stable = !previews && entries.len() == 30 && entries.iter().all(|r| r.prerelease);
    let entries = if need_stable {
        vec![serde_json::from_slice(&fetch(&format!("{API}/latest"))?)?]
    } else {
        entries
    };
    Ok(select(entries, &installed, previews, env!("FAY_TARGET")))
}

fn redirect(location: &str) -> Result<Url> {
    let url = Url::parse(location)?;
    ensure!(
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.port().is_none()
            && matches!(
                url.host_str(),
                Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
            ),
        "Unexpected release download host"
    );
    Ok(url)
}

pub(super) fn download(release: &Release, progress: impl Fn(u64) -> Result<()>) -> Result<Vec<u8>> {
    let asset = release.package.as_ref().context("No verified package")?;
    let mut url = Url::parse(&format!(
        "{RELEASES}/download/v{}/{}",
        release.version, asset.name
    ))?;
    let client = https(10, 180, Status::ReturnAll);
    for _ in 0..3 {
        progress(0)?;
        let mut response = client
            .get(url.as_str())
            .header("User-Agent", USER_AGENT)
            .call()?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .context("No download URL")?;
            url = redirect(location.to_str()?)?;
            continue;
        }
        ensure!(
            response.status().as_u16() == 200,
            "Download returned {}",
            response.status()
        );
        let mut bytes = Vec::with_capacity(asset.size as usize);
        let mut input = response.body_mut().as_reader().take(asset.size + 1);
        let mut buf = [0; 65536];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            bytes.extend_from_slice(&buf[..n]);
            progress(bytes.len() as u64)?;
        }
        verify(asset, &bytes)?;
        return Ok(bytes);
    }
    bail!("Too many download redirects")
}

fn verify(asset: &Package, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() as u64 == asset.size, "Unexpected download size");
    ensure!(
        format!("{:x}", Sha256::digest(bytes)).eq_ignore_ascii_case(&asset.digest),
        "Release digest mismatch"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
