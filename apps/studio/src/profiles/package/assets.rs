use anyhow::{Context, Result, bail, ensure};
use image::{ImageDecoder, ImageFormat, ImageReader, Limits};
use std::{
    fs::{self, File},
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Image,
    Text,
}

impl Kind {
    pub(super) fn limit(self) -> usize {
        match self {
            Self::Image => 64 * 1024 * 1024,
            Self::Text => 64 * 1024,
        }
    }
}

pub(super) struct Asset {
    pub kind: Kind,
    pub data: Vec<u8>,
    extension: &'static str,
}

impl Asset {
    pub fn name(&self, index: usize) -> String {
        format!("asset-{index}.{}", self.extension)
    }

    pub fn new(kind: Kind, data: Vec<u8>) -> Result<Self> {
        let extension = match kind {
            Kind::Image => image_extension(&data)?,
            Kind::Text => {
                std::str::from_utf8(&data)?;
                "txt"
            }
        };
        Ok(Self {
            kind,
            data,
            extension,
        })
    }

    pub fn read(kind: Kind, source: &str, remaining: usize) -> Result<Self> {
        ensure!(
            !source.replace('\\', "/").starts_with("//") && !source.contains("://"),
            "Expected local file"
        );
        let path = Path::new(source);
        if kind == Kind::Text {
            #[cfg(windows)]
            {
                use std::path::Component;
                ensure!(
                    !path.components().any(|part| matches!(
                        part, Component::Normal(name) if name.to_string_lossy().contains(':')
                    )),
                    "Expected a local text file"
                );
                reject_redirects(&std::path::absolute(path)?)?;
            }
            ensure!(
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"))
                    && path.symlink_metadata()?.is_file(),
                "Expected a regular .txt file"
            );
        }
        let limit = kind.limit().min(remaining);
        let info = path.metadata()?;
        ensure!(
            info.is_file() && info.len() <= limit as u64,
            "Invalid asset size"
        );
        let mut data = Vec::new();
        File::open(path)?
            .take(limit as u64 + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= limit, "Asset too large");
        Self::new(kind, data)
    }
}

#[cfg(windows)]
fn reject_redirects(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    for part in path.ancestors() {
        ensure!(
            part.symlink_metadata()?.file_attributes() & 0x400 == 0,
            "Unexpected reparse point"
        );
    }
    Ok(())
}

fn image_extension(data: &[u8]) -> Result<&'static str> {
    let format = image::guess_format(data)?;
    let ext = match format {
        ImageFormat::Gif => "gif",
        ImageFormat::Png => "png",
        ImageFormat::WebP => "webp",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Bmp => "bmp",
        _ => bail!("Unsupported image format"),
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        (1..=16_777_216).contains(&(u64::from(w) * u64::from(h))),
        "Invalid image size"
    );
    image::DynamicImage::from_decoder(decoder)?;
    Ok(ext)
}

pub(super) fn destination(parent: &Path) -> Result<PathBuf> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|_| anyhow::anyhow!("No system random source"))?;
    Ok(std::path::absolute(parent)?.join(format!("{:016x}", u64::from_le_bytes(random))))
}

pub(super) fn write(dir: &Path, assets: &[Asset]) -> Result<()> {
    if assets.is_empty() {
        return Ok(());
    }
    let parent = dir.parent().context("Missing destination folder")?;
    fs::create_dir_all(parent)?;
    #[cfg(windows)]
    reject_redirects(parent)?;
    ensure!(
        parent.symlink_metadata()?.is_dir(),
        "Invalid destination folder"
    );
    fs::create_dir(dir)?;
    let mut created = Vec::new();
    let result = (|| -> Result<()> {
        for (index, asset) in assets.iter().enumerate() {
            let path = dir.join(asset.name(index));
            let mut file = File::create_new(&path)?;
            created.push(path);
            file.write_all(&asset.data)?;
            file.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(dir);
    }
    result
}
