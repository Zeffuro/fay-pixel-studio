use super::*;

const TARGET: &str = "x86_64-pc-windows-msvc";

fn entry(tag: &str, preview: bool) -> Entry {
    Entry {
        tag_name: tag.into(),
        draft: false,
        prerelease: preview,
        assets: vec![Asset {
            name: format!("fay-pixel-studio-{}-{TARGET}.zip", &tag[1..]),
            state: "uploaded".into(),
            size: 3,
            digest: Some(format!("sha256:{:x}", Sha256::digest(b"abc"))),
        }],
    }
}

#[test]
fn selects_highest_eligible_version_by_precedence() {
    let releases = || {
        let mut draft = entry("v5.0.0", false);
        draft.draft = true;
        vec![
            draft,
            entry("v1.9.4", false),
            entry("v1.11.0", true),
            entry("v2.0.0-rc.1", false),
            entry("v1.10.0", false),
            entry("v2.0.0+build", false),
            entry("v1.1.1/other", false),
        ]
    };
    let current = Version::new(1, 9, 3);
    let stable = select(releases(), &current, false, TARGET).unwrap();
    assert_eq!(stable.version, Version::new(1, 10, 0));
    assert!(stable.package.is_some());
    assert_eq!(
        select(releases(), &current, true, TARGET)
            .unwrap()
            .version
            .to_string(),
        "2.0.0-rc.1"
    );
    assert!(select(releases(), &stable.version, false, TARGET).is_none());
    assert!(select(releases(), &Version::new(3, 0, 0), true, TARGET).is_none());
}

#[test]
fn rejects_missing_ambiguous_or_corrupt_assets() {
    let row = entry("v1.0.0", false);
    let version = Version::new(1, 0, 0);
    let valid = package(row.assets, TARGET, &version).unwrap();
    assert!(verify(&valid, b"abc").is_ok());
    assert!(verify(&valid, b"acb").is_err());
    assert!(verify(&valid, b"ab").is_err());
    let mut row = entry("v1.0.0", false);
    row.assets[0].digest = None;
    assert!(package(row.assets, TARGET, &version).is_none());
    let mut row = entry("v1.0.0", false);
    row.assets.extend(entry("v1.0.0", false).assets);
    assert!(package(row.assets, TARGET, &version).is_none());
    assert!(
        package(
            entry("v1.0.0", false).assets,
            "aarch64-apple-darwin",
            &version
        )
        .is_none()
    );
    assert!(
        package(
            entry("v1.0.0", false).assets,
            "x86_64-unknown-linux-musl",
            &version
        )
        .is_none()
    );
}

#[test]
fn download_redirects_stay_on_github() {
    assert!(redirect("https://release-assets.githubusercontent.com/download?sig=ok").is_ok());
    for bad in [
        "http://release-assets.githubusercontent.com/x",
        "https://objects.githubusercontent.com:8443/x",
        "https://objects.githubusercontent.com.example.org",
        "https://user@objects.githubusercontent.com",
        "file:///test",
        "https://github.com/x",
    ] {
        assert!(redirect(bad).is_err());
    }
}

#[test]
#[ignore = "Reads public GitHub release assets"]
fn published_archives_match_the_updater() -> Result<()> {
    check(false)?;
    check(true)?;
    for target in [
        TARGET,
        "x86_64-unknown-linux-gnu",
        "x86_64-apple-darwin",
        "aarch64-apple-darwin",
    ] {
        let row: Entry = serde_json::from_slice(&fetch(&format!("{API}/tags/v0.1.0"))?)?;
        let release = select(vec![row], &Version::new(0, 0, 0), true, target).unwrap();
        let bytes = download(&release, |_| Ok(()))?;
        let dir = tempfile::tempdir()?;
        super::super::archive::unpack(release.package.as_ref().unwrap(), &bytes, dir.path())?;
        let file = match target {
            TARGET => "fay-pixel-studio.exe",
            "x86_64-unknown-linux-gnu" => "fay-pixel-studio",
            _ => "Fay Pixel Studio.app/Contents/MacOS/fay-pixel-studio",
        };
        assert!(dir.path().join(file).metadata()?.len() > 0);
        assert!(
            dir.path()
                .join("licenses/rust/COPYRIGHT-library.html")
                .is_file()
        );
        assert!(!dir.path().join("north-pole").exists());
        if target == env!("FAY_TARGET") {
            let root = dir.path().canonicalize()?;
            let prepared = super::super::Prepared {
                root,
                package: release.package.unwrap(),
                bytes,
                error_title: String::new(),
            };
            let staged = prepared.stage()?;
            super::super::install::preflight(&prepared.root, staged.path())?;
        }
    }
    Ok(())
}
